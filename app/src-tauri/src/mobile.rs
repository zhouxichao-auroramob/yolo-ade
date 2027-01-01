//! 账号服务只匹配同一账号的在线设备。任务数据在第二层 TLS 内传输，密钥只在设备上。
use super::*;
use base64::Engine;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use security_framework::passwords::{
    delete_generic_password, get_generic_password,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

const HOST: &str = "ade.apitonx.com";
const READ_TIMEOUT: Duration = Duration::from_secs(12);
const KEYCHAIN: &str = "dev.yoloade.mobile";
static SERVICE: Mutex<Option<Arc<Service>>> = Mutex::new(None);
static CHANGES: AtomicUsize = AtomicUsize::new(0);
static QUICK_CACHE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
static SLASH_CACHE: Mutex<Option<std::collections::HashMap<(String, String), (Instant, Vec<SlashCmd>)>>> = Mutex::new(None);
static USAGE_CACHE: Mutex<Option<(Instant, Vec<yade_core::usage::Usage>)>> = Mutex::new(None);
type Cloud = StreamOwned<ClientConnection, TcpStream>;

/// 算起来慢的（扫所有对话记录要好几秒）：过期了先给上次的，在后台重算，算好叫一声手机。
/// 手机打开任务等的就是第一屏，不能让它等这些。还没算过 = None
fn behind<T: Clone + Send>(cache: &'static Mutex<Option<(Instant, T)>>, busy: &'static AtomicBool, ttl: u64, make: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let cur = cache.lock().unwrap().clone();
    if cur.as_ref().is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(ttl)) && !busy.swap(true, Ordering::SeqCst) {
        std::thread::spawn(move || {
            struct Done(&'static AtomicBool);
            impl Drop for Done {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::SeqCst);
                }
            }
            let _done = Done(busy);
            let v = make();
            *cache.lock().unwrap() = Some((Instant::now(), v));
            changed();
        });
    }
    cur.map(|x| x.1)
}

fn usage_soon(app: &Shared) -> Option<Vec<yade_core::usage::Usage>> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let app = app.clone();
    behind(&USAGE_CACHE, &BUSY, 60, move || usage_of(&app))
}

fn quick_prompts_soon() -> Option<Vec<String>> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    behind(&QUICK_CACHE, &BUSY, 300, || yade_core::prompts::top(5))
}

/// 要拿它做决定的（挑剩得最多的那家）：没有新鲜的就等它算完
pub(crate) fn cached_usage(app: &App) -> Vec<yade_core::usage::Usage> {
    if let Some((at, list)) = USAGE_CACHE.lock().unwrap().as_ref() {
        if at.elapsed() < Duration::from_secs(120) {
            return list.clone();
        }
    }
    let list = usage_of(app);
    *USAGE_CACHE.lock().unwrap() = Some((Instant::now(), list.clone()));
    list
}

fn cached_slash_commands(cli: &str, cwd: &str) -> Vec<SlashCmd> {
    let key = (cli.to_owned(), cwd.to_owned());
    if let Ok(mut guard) = SLASH_CACHE.lock() {
        let map = guard.get_or_insert_with(Default::default);
        if let Some((at, list)) = map.get(&key) {
            if at.elapsed() < Duration::from_secs(120) {
                return list.clone();
            }
        }
        let mut list = slash_commands(cli.to_owned(), (!cwd.is_empty()).then(|| cwd.to_owned()));
        list.truncate(30);
        map.insert(key, (Instant::now(), list.clone()));
        return list;
    }
    vec![]
}

pub(super) fn changed() {
    CHANGES.fetch_add(1, Ordering::Release);
}

const MAX_CLIENTS: usize = 12;
/// 所有手机加起来最多订阅几路（一部手机界面一路、通知一路），剩下的名额留给新连接和写操作。
/// 手机换网时旧连接没有道别，这边十几分钟都看不出它断了；不清掉就会占满 [`MAX_CLIENTS`]，谁也连不上
const MAX_WATCHES: usize = 8;
static WATCHES: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

/// 一路订阅的登记：结束时自己注销
struct Watching(u64);
impl Watching {
    fn begin(phone: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let me = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut all = WATCHES.lock().unwrap();
        all.push((phone.to_owned(), me));
        if all.len() > MAX_WATCHES {
            // 占得最多的那部手机让出最早的一路
            let count = |p: &str| all.iter().filter(|w| w.0 == p).count();
            let oldest = (0..all.len()).max_by_key(|i| (count(&all[*i].0), std::cmp::Reverse(*i))).unwrap_or(0);
            all.remove(oldest);
        }
        Self(me)
    }
    fn current(&self) -> bool {
        WATCHES.lock().unwrap().iter().any(|w| w.1 == self.0)
    }
}
impl Drop for Watching {
    fn drop(&mut self) {
        WATCHES.lock().unwrap().retain(|w| w.1 != self.0);
    }
}

/// 正在服务的一条手机连接：处理时出错退出也要把名额还回来
struct Client(Arc<Service>);
impl Client {
    fn new(svc: &Arc<Service>) -> Self {
        svc.clients.fetch_add(1, Ordering::Relaxed);
        Self(svc.clone())
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 窗口被挡住、屏幕关了，系统会让 App「小睡」，定时和网络都变慢，手机那边就当电脑离线了。
/// 手机联动开着时声明一直在干活；不妨碍电脑自己睡眠
#[cfg(target_os = "macos")]
fn stay_responsive() {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &NSString::from_str("手机联动"),
        );
        std::mem::forget(activity); // 放掉就失效了
    });
}
#[cfg(not(target_os = "macos"))]
fn stay_responsive() {}

struct Service {
    stopped: AtomicBool,
    waiting: AtomicUsize,
    clients: AtomicUsize,
    token: String,
    email: String,
}

fn cloud(body: Value) -> anyhow::Result<Cloud> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(
        include_bytes!("mobile/cloud.der").to_vec(),
    ))?;
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
    let address = (HOST, 443)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.find(|x| x.is_ipv4()))
        .unwrap_or("121.43.132.225:443".parse()?);
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(6))?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(READ_TIMEOUT))?;
    socket.set_write_timeout(Some(Duration::from_secs(8)))?;
    socket.write_all(b"A")?;
    let mut stream = StreamOwned::new(
        ClientConnection::new(Arc::new(config), HOST.try_into()?)?,
        socket,
    );
    stream.write_all(format!("{body}\n").as_bytes())?;
    stream.flush()?;
    Ok(stream)
}

fn receive(reader: &mut impl BufRead) -> anyhow::Result<Value> {
    let mut line = String::new();
    reader.take(32768).read_line(&mut line)?;
    anyhow::ensure!(line.ends_with('\n'), "连接已断开或请求过长");
    Ok(serde_json::from_str(&line)?)
}

fn call(req: Value) -> Result<Value, String> {
    let value = cloud(req)
        .and_then(|c| receive(&mut BufReader::new(c)))
        .map_err(|_| "连接账号服务失败，请检查网络")?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.to_owned());
    }
    Ok(value)
}

fn start(
    handle: tauri::AppHandle,
    app: Shared,
    email: String,
    token: String,
    device: String,
) -> Result<Arc<Service>, String> {
    // 手机跟这台电脑之间的第二层 TLS 用的证书：固定一份存在本机（以前每次启动都换一张），
    // 手机记住它的指纹（扫码登录时从二维码里拿，邮箱登录时第一次连上记住），之后换了就拒绝连接——
    // 中转服务器只转加密后的字节，就算它把证书换成自己的，手机也不会认
    let (cert_der, key_der) = identity()?;
    let cert = rustls::pki_types::CertificateDer::from(cert_der);
    let name = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "Mac".into());
    let offer = json!({"action":"offer","device":device,"token":token,"name":name,
        "cert":base64::engine::general_purpose::STANDARD.encode(&cert)});
    let config = server_config(cert.to_vec(), key_der)?;
    let service = Arc::new(Service {
        stopped: AtomicBool::new(false),
        waiting: AtomicUsize::new(0),
        clients: AtomicUsize::new(0),
        token,
        email,
    });
    stay_responsive();
    // 一个连接用于订阅，另一个可随时接收写请求。连接被取走后立即补位。
    for _ in 0..2 {
        let (svc, config, app, handle, offer) = (
            service.clone(),
            config.clone(),
            app.clone(),
            handle.clone(),
            offer.clone(),
        );
        std::thread::spawn(move || {
            while !svc.stopped.load(Ordering::Acquire) {
                if svc.clients.load(Ordering::Relaxed) >= MAX_CLIENTS {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let result = accept(&svc, &offer);
                if let Ok(Some(link)) = result {
                    let (client, config, app, handle) =
                        (Client::new(&svc), config.clone(), app.clone(), handle.clone());
                    std::thread::spawn(move || {
                        let _ = respond(link, config, &client.0, &handle, &app);
                    });
                } else if result.is_err() {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
    }
    Ok(service)
}

/// 内层 TLS：电脑出示固定证书，也要手机出示自己的（见 phones.rs）
fn server_config(cert: Vec<u8>, key: Vec<u8>) -> Result<Arc<ServerConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(err)?
        .with_client_cert_verifier(Arc::new(crate::phones::AnyPhone(provider)))
        .with_single_cert(vec![CertificateDer::from(cert)], PrivatePkcs8KeyDer::from(key).into())
        .map_err(err)?;
    // 每次都重新握手、重新证明身份，不走会话复用
    config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok(Arc::new(config))
}

fn login_path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/mobile-login.json")
}

/// 手机联动的登录（邮箱 + token）：只有自己能读的文件
fn read_login(device: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(login_path()).ok()?).ok()?;
    (v["device"].as_str() == Some(device)).then(|| (v["email"].as_str().unwrap_or("").to_string(), v["token"].as_str().unwrap_or("").to_string())).filter(|x| !x.1.is_empty())
}

fn write_login(device: &str, email: &str, token: &str) -> Result<(), String> {
    let p = login_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new(".")));
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, json!({"device": device, "email": email, "token": token}).to_string()).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(err)?;
    }
    std::fs::rename(&tmp, &p).map_err(err)
}

fn identity_path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/mobile-id.json")
}

/// 固定的证书和私钥（DER）：有就读，没有就生成一份存起来（只有自己能读）
fn identity() -> Result<(Vec<u8>, Vec<u8>), String> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let p = identity_path();
    if let Some(v) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        if let (Some(c), Some(k)) = (v["cert"].as_str().and_then(|x| b64.decode(x).ok()), v["key"].as_str().and_then(|x| b64.decode(x).ok())) {
            return Ok((c, k));
        }
    }
    let id = rcgen::generate_simple_self_signed(vec!["desktop.local".to_owned()]).map_err(err)?;
    let (c, k) = (id.cert.der().to_vec(), id.key_pair.serialize_der());
    let body = json!({"cert": b64.encode(&c), "key": b64.encode(&k)}).to_string();
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new(".")));
    std::fs::write(&p, body).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok((c, k))
}

/// 证书指纹（SHA-256，十六进制）
fn fingerprint(der: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, der).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// 给人对的安全码：指纹前 24 位，四个一组
pub(crate) fn safety_code() -> Option<String> {
    let (c, _) = identity().ok()?;
    let f = fingerprint(&c);
    Some(f[..24].as_bytes().chunks(4).map(|x| String::from_utf8_lossy(x).to_uppercase()).collect::<Vec<_>>().join(" "))
}

fn accept(svc: &Service, offer: &Value) -> anyhow::Result<Option<BufReader<Cloud>>> {
    let mut reader = BufReader::new(cloud(offer.clone())?);
    let initial = receive(&mut reader)?;
    if initial["error"] == "请重新登录" {
        svc.stopped.store(true, Ordering::Release);
        return Ok(None);
    }
    anyhow::ensure!(initial["waiting"] == true);
    // 中转每 2 秒报一次平安。电脑换了网、刚睡醒时旧连接已经断了，早点发现早点补上
    reader.get_ref().sock.set_read_timeout(Some(Duration::from_secs(6)))?;
    svc.waiting.fetch_add(1, Ordering::Relaxed);
    while !svc.stopped.load(Ordering::Acquire) {
        match receive(&mut reader) {
            Ok(v) if v["waiting"] == true => continue,
            Ok(v) if v["connected"] == true => {
                svc.waiting.fetch_sub(1, Ordering::Relaxed);
                reader.get_ref().sock.set_read_timeout(Some(READ_TIMEOUT))?;
                return Ok(Some(reader));
            }
            _ => break,
        }
    }
    svc.waiting.fetch_sub(1, Ordering::Relaxed);
    Ok(None)
}

fn status(slot: &Option<Arc<Service>>) -> Value {
    match slot.as_ref().filter(|s| !s.stopped.load(Ordering::Acquire)) {
        Some(s) => {
            json!({"enabled":true,"email":s.email,"online":s.waiting.load(Ordering::Relaxed)>0 || s.clients.load(Ordering::Relaxed)>0,"safety":safety_code(),"phones":identity().map(|(c, _)| crate::phones::list(&fingerprint(&c))).unwrap_or_default()})
        }
        None => json!({"enabled":false}),
    }
}

#[tauri::command]
pub(super) fn mobile_access(
    handle: tauri::AppHandle,
    app: State<'_, Shared>,
    action: String,
) -> Result<Value, String> {
    let mut slot = SERVICE.lock().map_err(err)?;
    if action == "boot" {
        if let Some(device) = app.store.setting("mobile-device") {
            // 登录信息存在本机一个只有自己能读的文件里（以前在钥匙串：自签名的包每换一次版本钥匙串都要再问一次密码）。
            // 老的还在钥匙串里：读出来挪到文件（这一次会问），以后不再碰钥匙串
            let saved = read_login(&device).or_else(|| {
                let data = get_generic_password(KEYCHAIN, &device).ok()?;
                let v: (String, String) = serde_json::from_slice(&data).ok()?;
                let _ = write_login(&device, &v.0, &v.1);
                Some(v)
            });
            if let Some((email, token)) = saved {
                *slot = Some(start(handle, app.inner().clone(), email, token, device)?);
            }
        }
    }
    Ok(status(&slot))
}

#[tauri::command]
pub(super) async fn mobile_login(
    handle: tauri::AppHandle,
    app: State<'_, Shared>,
    action: String,
    email: String,
    password: String,
    code: String,
) -> Result<Value, String> {
    let app = app.inner().clone();
    blocking(move || -> Result<Value,String> {
        let mut slot = SERVICE.lock().map_err(err)?;
        let device = app.store.setting("mobile-device").unwrap_or_else(|| Uuid::new_v4().to_string());
        if action == "logout" {
            if let Some(s) = slot.as_ref() {
                let _ = std::fs::remove_file(login_path());
                let _ = delete_generic_password(KEYCHAIN,&device);
                s.stopped.store(true,Ordering::Release);
                let token = s.token.clone();
                std::thread::spawn(move || { let _ = call(json!({"action":"logout","token":token})); });
            }
            *slot = None;
            return Ok(status(&slot))
        }
        if action == "qr" {
            let svc = slot.as_ref().ok_or("请先登录")?;
            let result = call(json!({"action":"qr","token":svc.token}))?;
            let ticket = result["ticket"].as_str().ok_or("二维码生成失败")?;
            // v2：后面带上这台电脑证书的指纹，手机扫码时直接记住（不经过服务器）
            let fp = identity().map(|(c, _)| fingerprint(&c)).unwrap_or_default();
            // v3：再带一个一次性密钥（中转不知道），手机连上后交回来，这台电脑就认下这部手机
            let secret = crate::phones::new_secret()?;
            let qr = qrcode::QrCode::new(format!("ade-login:v3:{ticket}:{fp}:{secret}")).map_err(err)?;
            return Ok(json!({"width":qr.width(),"pixels":qr.to_colors().iter().map(|c| *c==qrcode::Color::Dark).collect::<Vec<_>>() }));
        }
        if !matches!(action.as_str(),"register"|"login"|"mail"|"code") || status(&slot)["enabled"] == true {
            return Err("当前状态不可执行此操作".into());
        }
        let result = call(json!({"action":action,"kind":"mac","email":email,"password":password,"code":code}))?;
        if action == "mail" { return Ok(result); }
        let token = result["token"].as_str().ok_or("登录失败")?.to_owned();
        let email = result["email"].as_str().ok_or("登录失败")?.to_owned();
        app.store.set_setting("mobile-device",&device).map_err(err)?;
        write_login(&device,&email,&token)?;
        *slot = Some(start(handle,app,email,token,device)?);
        Ok(status(&slot))
    }).await?
}

fn respond(
    link: BufReader<Cloud>,
    config: Arc<ServerConfig>,
    svc: &Service,
    handle: &tauri::AppHandle,
    app: &Shared,
) -> anyhow::Result<()> {
    // 保留云端握手后可能已被缓冲的首个内层 TLS 帧。
    let mut stream = ServerConnection::new(config)?;
    let mut link = link;
    let mut transport = Relay(&mut link);
    let mut secure = rustls::Stream::new(&mut stream, &mut transport);
    // 一行一个请求；手机传图（upload）一行就是整张图的 base64，所以上限放到 12MB（只有登录过的设备连得进来）
    let mut input = BufReader::new(&mut secure).take(12 << 20);
    let mut first = String::new();
    input.read_line(&mut first)?;
    anyhow::ensure!(first.ends_with('\n') && !svc.stopped.load(Ordering::Acquire));
    if first == "GET /events HTTP/1.1\r\n" {
        let mut id = String::new();
        let mut limit = 60usize;
        let mut have = None;
        let mut zip = false;
        let mut name = String::new();
        loop {
            let mut header = String::new();
            input.read_line(&mut header)?;
            anyhow::ensure!(header.ends_with("\r\n"));
            if header == "\r\n" {
                break;
            }
            if let Some(value) = header.strip_prefix("X-ADE-Task: ") {
                id = value.trim().to_owned();
            } else if let Some(value) = header.strip_prefix("X-ADE-Limit: ") {
                if let Ok(n) = value.trim().parse::<usize>() {
                    limit = n.clamp(60, 600);
                }
            } else if let Some(value) = header.strip_prefix("X-ADE-Phone: ") {
                name = value.trim().to_owned();
            } else if header.starts_with("X-ADE-Zip: ") {
                zip = true;
            } else if let Some(value) = header.strip_prefix("X-ADE-Have: ") {
                have = serde_json::from_str(value.trim()).ok();
            }
        }
        let fp = phone_of(&secure);
        if let Some(e) = refuse(handle, fp.as_deref(), &name) {
            return say(&mut secure, json!({"error": e}));
        }
        write!(secure, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
        return watch(&mut secure, svc, handle, app, &id, limit, have, zip, fp.as_deref());
    }
    let req: Value = serde_json::from_str(&first)?;
    let fp = phone_of(&secure);
    let name = req["phone"].as_str().unwrap_or("");
    if req["action"] == "pair" {
        let r = crate::phones::pair(fp.as_deref(), name, req["secret"].as_str().unwrap_or(""));
        if r.is_ok() {
            crate::twomac::kick();
            let _ = handle.emit("phones", ());
        }
        return say(&mut secure, r.map(|_| json!({"ok": true})).unwrap_or_else(|e| json!({"error": e})));
    }
    if let Some(e) = refuse(handle, fp.as_deref(), name) {
        return say(&mut secure, json!({"error": e}));
    }
    let value = dispatch(handle, app, &req).unwrap_or_else(|e| json!({"error":e}));
    say(&mut secure, value)
}

type Secure<'a, 'b> = rustls::Stream<'a, ServerConnection, Relay<'b>>;

fn say(secure: &mut Secure, v: Value) -> anyhow::Result<()> {
    secure.write_all(format!("{v}\n").as_bytes())?;
    secure.conn.send_close_notify();
    secure.flush()?;
    Ok(())
}

/// 连进来的手机的证书指纹（它已经证明了手里有对应的私钥）；老版本手机没有
fn phone_of(secure: &Secure) -> Option<String> {
    secure.conn.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c))
}

/// 不让进就给原因；刚冒出来一部没见过的，叫页面提示
fn refuse(handle: &tauri::AppHandle, fp: Option<&str>, name: &str) -> Option<String> {
    let (gate, new) = crate::phones::enter(fp, name);
    if new {
        let _ = handle.emit("phones", ());
    }
    match gate {
        crate::phones::Gate::No(e) => Some(e),
        _ => None,
    }
}

struct Relay<'a>(&'a mut BufReader<Cloud>);
impl Read for Relay<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}
impl Write for Relay<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.get_mut().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.get_mut().flush()
    }
}

// 重连发全量。之后只发改动的字段，连续输出只替换有变化的消息尾部。
fn changes_since(last: &Value, next: &Value) -> Value {
    if last.is_null() {
        return next.clone();
    }
    let mut delta = json!({});
    for key in ["projects", "tasks", "quickPrompts", "models", "badModels", "usage", "hosts", "detail"] {
        if next[key] != last[key] {
            delta[key] = next[key].clone();
        }
    }
    if let (Some(old), Some(new)) = (
        last["detail"]["messages"].as_array(),
        next["detail"]["messages"].as_array(),
    ) {
        if !delta["detail"].is_null() {
            let keep = old.iter().zip(new).take_while(|(a, b)| a == b).count();
            delta["detail"]["keep"] = json!(keep);
            delta["detail"]["messages"] = json!(&new[keep..]);
        }
    }
    delta
}

const LIST_FIELDS: [&str; 7] = ["projects", "tasks", "quickPrompts", "models", "badModels", "usage", "hosts"];

fn mark(v: &Value) -> String {
    fingerprint(v.to_string().as_bytes())[..12].to_owned()
}

/// 手机存着上次的内容、连上时报了各段的指纹（have：各列表字段一个，msgs 每条消息一个）：只发不一样的。
/// 对话从后往前滑：先丢掉开头 skip 条，再留 keep 条，后面接上 messages。返回要发的和手机收到后手里的指纹
fn changes_from(have: &Value, next: &Value) -> (Value, Value) {
    let (mut delta, mut now) = (json!({"hash": {}}), json!({}));
    for key in LIST_FIELDS {
        let h = json!(mark(&next[key]));
        if have[key] != h {
            delta[key] = next[key].clone();
            delta["hash"][key] = h.clone();
        }
        now[key] = h;
    }
    delta["detail"] = next["detail"].clone();
    if let Some(new) = next["detail"]["messages"].as_array() {
        let marks: Vec<Value> = new.iter().map(|m| json!(mark(m))).collect();
        let old = have["msgs"].as_array().map(Vec::as_slice).unwrap_or_default();
        let same = |skip: usize| old[skip..].iter().zip(&marks).take_while(|(a, b)| a == b).count();
        let skip = marks.first().and_then(|first| (0..old.len()).filter(|i| old[*i] == *first).max_by_key(|i| (same(*i), std::cmp::Reverse(*i)))).unwrap_or(0);
        let keep = same(skip);
        delta["detail"]["skip"] = json!(skip);
        delta["detail"]["keep"] = json!(keep);
        delta["detail"]["messages"] = new[keep..].iter().zip(&marks[keep..]).map(|(m, h)| {
            let mut m = m.clone();
            m["h"] = h.clone();
            m
        }).collect();
        now["msgs"] = json!(marks);
    }
    (delta, now)
}

/// 同一条连接里，跟上一次比没变的就不重发：任务、项目没变的那行写成「上次的第几行」，
/// 对话里除消息外没变的几项只写名字（same）。一个任务在跑时每秒都有更新，整份列表一百多 KB 不能每次都带
fn slim(update: &mut Value, last: &Value, next: &Value) {
    for key in ["projects", "tasks"] {
        let (Some(old), Some(rows)) = (last[key].as_array(), update.get_mut(key).and_then(Value::as_array_mut)) else { continue };
        let at: std::collections::HashMap<&str, usize> = old.iter().enumerate().filter_map(|(i, r)| Some((r["id"].as_str()?, i))).collect();
        for r in rows {
            if let Some(i) = r["id"].as_str().and_then(|id| at.get(id)).filter(|i| old[**i] == *r) {
                *r = json!(i);
            }
        }
    }
    let (Some(old), Some(new), Some(d)) = (last["detail"].as_object(), next["detail"].as_object(), update.get_mut("detail").and_then(Value::as_object_mut)) else { return };
    let same: Vec<&String> = new.iter().filter(|(k, v)| *k != "messages" && old.get(*k) == Some(v)).map(|x| x.0).collect();
    for k in &same {
        d.remove(*k);
    }
    d.insert("same".into(), json!(same));
}

/// 发给手机的一行：大一点的压缩了再发（对话大约能压到三成）
fn packed(update: &Value) -> String {
    let t = update.to_string();
    if t.len() < 1024 {
        return format!("data: {t}");
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    match z.write_all(t.as_bytes()).and_then(|_| z.finish()) {
        Ok(b) => format!("dataz: {}", base64::engine::general_purpose::STANDARD.encode(b)),
        Err(_) => format!("data: {t}"),
    }
}

fn watch(
    stream: &mut impl Write,
    svc: &Service,
    handle: &tauri::AppHandle,
    app: &Shared,
    id: &str,
    limit: usize,
    have: Option<Value>,
    zip: bool,
    phone: Option<&str>,
) -> anyhow::Result<()> {
    // 算内容和发数据分开：电脑忙的时候算一次可能要好几秒，这期间照样报平安，手机不会当成断了
    let (tx, rx) = std::sync::mpsc::sync_channel(0);
    let over = AtomicBool::new(false);
    let ended = || over.load(Ordering::Acquire) || svc.stopped.load(Ordering::Acquire);
    std::thread::scope(|s| {
        s.spawn(move || {
            let mut revision = None;
            let mut checked = Instant::now();
            while !ended() {
                let next = CHANGES.load(Ordering::Acquire);
                // 终端变化时立即刷新，还要覆盖其他程序直接修改会话记录的情况。
                if revision != Some(next) || checked.elapsed() >= Duration::from_millis(1500) {
                    revision = Some(next);
                    // 那头不收了（手机断开）就停
                    if tx.send(snapshot(handle, app, id, limit)).is_err() {
                        break;
                    }
                    checked = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        });
        let mut book = crate::phones::REV.load(Ordering::Acquire);
        let watching = Watching::begin(phone.unwrap_or(""));
        let done = push(stream, rx, have, zip, || {
            // 名单变了：刚被移除的手机马上断开
            let now = crate::phones::REV.load(Ordering::Acquire);
            if now != book {
                book = now;
                anyhow::ensure!(crate::phones::still(phone), "这部手机不能再连了");
            }
            Ok(!svc.stopped.load(Ordering::Acquire) && watching.current())
        });
        over.store(true, Ordering::Release);
        done
    })
}

/// 手机要看的全部内容：列表，加上打开着的那个任务
fn snapshot(handle: &tauri::AppHandle, app: &Shared, id: &str, limit: usize) -> Result<Value, String> {
    let mut all = dispatch(handle, app, &json!({"action":"list"}))?;
    if !id.is_empty() {
        all["detail"] = dispatch(handle, app, &json!({"action":"detail","id":id,"limit":limit})).unwrap_or(Value::Null);
    }
    Ok(all)
}

/// 把算好的内容发给手机，只发变了的；没东西发时每 2 秒报一次平安。`go` 说停就停
fn push(
    stream: &mut impl Write,
    rx: std::sync::mpsc::Receiver<Result<Value, String>>,
    mut have: Option<Value>,
    zip: bool,
    mut go: impl FnMut() -> anyhow::Result<bool>,
) -> anyhow::Result<()> {
    use std::sync::mpsc::RecvTimeoutError;
    let mut last = Value::Null;
    let mut sent = Instant::now();
    while go()? {
        let snapshot = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(s) => Some(s.map_err(anyhow::Error::msg)?).filter(|s| *s != last),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if let Some(snapshot) = snapshot {
            let mut update = match &mut have {
                Some(h) => {
                    let (mut delta, now) = changes_from(h, &snapshot);
                    if !last.is_null() && last["detail"] == snapshot["detail"] {
                        delta.as_object_mut().map(|d| d.remove("detail"));
                    }
                    *h = now;
                    delta
                }
                None => changes_since(&last, &snapshot),
            };
            // 先序列化再写，避免把每个 JSON 字段封装成单独的 TLS 记录。
            if zip {
                slim(&mut update, &last, &snapshot);
                stream.write_all(format!("{}\n\n", packed(&update)).as_bytes())?;
            } else {
                stream.write_all(format!("data: {update}\n\n").as_bytes())?;
            }
            stream.flush()?;
            last = snapshot;
            sent = Instant::now();
        } else if sent.elapsed() >= Duration::from_secs(2) {
            stream.write_all(b": ping\n\n")?;
            stream.flush()?;
            sent = Instant::now();
        }
    }
    Ok(())
}

fn decision_preview(text: &str) -> Option<String> {
    let lines: Vec<_> = text.lines().collect();
    let header = crate::ask_head(text)?;
    let inline = lines[header]
        .split_once(['：', ':'])
        .map(|(_, v)| v)
        .unwrap_or("");
    let first = std::iter::once(inline)
        .chain(lines[header + 1..].iter().copied())
        .map(|line| line.trim_matches([' ', '*', '#', '-']))
        .find(|line| !line.is_empty() && !is_notice(line))?;
    Some(yade_core::transcript::shorten(first, 90))
}

/// 手机发的话。Gemini 的「!命令」要等命令跑完（最长两分钟），放到后台，别让手机一直等着回应
fn send_from_phone(handle: &tauri::AppHandle, app: &App, id: &str, text: &str) -> Result<(), String> {
    if bang_cmd(text).is_none() || !is_agy(app, id) {
        return send_to_live_task(app, id.to_string(), text.to_owned());
    }
    let (h, id, text) = (handle.clone(), id.to_string(), text.to_owned());
    std::thread::spawn(move || {
        let app = h.state::<Shared>().inner().clone();
        if let Err(why) = send_to_live_task(&app, id.clone(), text.clone()) {
            let _ = h.emit("send-stuck", json!({"id": id, "tries": 1, "why": why, "text": text, "hung": true}));
        }
    });
    Ok(())
}

fn active_prompt_for(app: &App, id: &str, is_root: bool) -> (Option<Value>, Option<Value>) {
    let inspect = |tid: &str, from_role: Option<String>| -> (Option<Value>, Option<Value>) {
        let asking = asking_now(app, tid).map(|a| {
            json!({
                "targetId": tid,
                "fromRole": from_role,
                "tool": a.tool,
                "questions": a.questions,
            })
        });
        let menu = if asking.is_none() {
            term_menu_of(app, tid).map(|m| {
                let screen = if m.options.is_empty() {
                    app.terminals.tail(tid, 16)
                } else {
                    None
                };
                json!({
                    "targetId": tid,
                    "fromRole": from_role,
                    "question": m.question,
                    "title": m.title,
                    "detail": m.detail,
                    "options": m.options,
                    "shown": m.shown,
                    "screen": screen,
                })
            })
        } else {
            None
        };
        (asking, menu)
    };
    let (a, m) = inspect(id, None);
    if a.is_some() || m.is_some() || !is_root {
        return (a, m);
    }
    for kid in app
        .store
        .tasks()
        .into_iter()
        .filter(|t| !t.archived && t.parent.as_deref() == Some(id))
    {
        if !app.terminals.activity(&kid.id).is_some_and(|(alive, _)| alive) {
            continue;
        }
        let role = kid.role.clone().unwrap_or_else(|| "子任务".to_owned());
        let (ka, km) = inspect(&kid.id, Some(role));
        if ka.is_some() || km.is_some() {
            return (ka, km);
        }
    }
    (None, None)
}

/// @ 了别的任务时，附在你的话后面的那段背景从这里开始
pub(crate) const MENTION_BLOCK: &str = "\n\n[ADE · 提到的任务]";

/// 话里的 @「标题」：附上被提到的主任务最近的结论和怎么看它（跟电脑上 withMentions 一样的格式）
fn with_mentions(app: &Shared, text: &str, mentions: &Value) -> String {
    let Some(map) = mentions.as_object() else { return text.to_string() };
    let tasks = app.store.tasks();
    let projects = app.store.projects();
    let mut lines = vec![];
    for (title, id) in map {
        let Some(id) = id.as_str() else { continue };
        if !text.contains(&format!("@「{title}」")) { continue }
        let Some(t) = tasks.iter().find(|t| t.id == id && t.parent.is_none()) else { continue };
        let last = app.scanner.detail_n(&app.store, id, 8).and_then(|d| d.messages.into_iter().rev().find(|m| m.role == "assistant" && m.text.trim().chars().count() > 20)).map(|m| yade_core::blocks::plain(&m.text)).unwrap_or_default();
        let flat = last.split_whitespace().collect::<Vec<_>>().join(" ");
        let n = flat.chars().count();
        let tail: String = flat.chars().skip(n.saturating_sub(600)).collect();
        let pname = projects.iter().find(|p| p.id == t.project).map(|p| p.name.clone()).unwrap_or_default();
        let where_ = if t.host.is_some() { "在另一台电脑上跑，只能看".to_string() } else { format!("看全文用 `ade read {id}`，确实需要它帮忙时再用 `ade send {id} \"…\"`") };
        lines.push(format!("- 「{title}」（{pname}，id {id}）{}；{where_}", if tail.is_empty() { "还没有结论".to_string() } else { format!("它最近的结论（末尾一段）：{tail}") }));
    }
    if lines.is_empty() { text.to_string() } else { format!("{text}{MENTION_BLOCK}\n{}", lines.join("\n")) }
}

/// 电脑左栏的项目顺序（rail 设置里的项目，没在里面的新项目按加进来的先后、新的在前，放最上面）
fn rail_order(app: &Shared, ids: &[String]) -> Vec<String> {
    let rail: Vec<Value> = app.store.setting("rail").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let known: Vec<String> = rail.iter().filter_map(|x| x["p"].as_str().map(String::from)).filter(|p| ids.contains(p)).collect();
    let mut out: Vec<String> = ids.iter().filter(|p| !known.contains(p)).rev().cloned().collect();
    out.extend(known);
    out
}

/// 左栏的分割线在哪个项目上面：项目 → 线上的字（可以没字）。置顶的项目不在原来的位置，线算给它后面那个
fn dividers(rail: &[Value], pinned: &dyn Fn(&str) -> bool) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut line: Option<String> = None;
    for x in rail {
        if x["d"].is_string() {
            line = Some(x["label"].as_str().unwrap_or("").to_string());
        } else if let Some(p) = x["p"].as_str().filter(|p| !pinned(p)) {
            if let Some(l) = line.take() {
                out.insert(p.to_string(), l);
            }
        }
    }
    out
}

/// 手机现在用的外观：(深浅, 哪种)。不认识的按深灰
fn look_of(req: &Value) -> (&'static str, &'static str) {
    const LOOKS: [(&str, &str); 12] = [("light", "light"), ("light", "mist"), ("light", "paper"), ("light", "green"), ("dark", "dark"), ("dark", "night"), ("dark", "coffee"), ("dark", "black"), ("dark", "dracula"), ("dark", "nord"), ("dark", "tokyo"), ("dark", "gruvbox")];
    let want = req["look"].as_str().unwrap_or("dark");
    LOOKS.into_iter().find(|(_, k)| *k == want).unwrap_or(("dark", "dark"))
}

/// 手机上拖好的新顺序写回电脑左栏：分割线留在原来的位置，项目按新的顺序填进去
fn set_rail_order(app: &Shared, order: &[String]) -> Result<(), String> {
    let mut rail: Vec<Value> = app.store.setting("rail").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    // 没在 rail 里的项目先补到最前面（跟左栏显示的一样）
    let have: Vec<String> = rail.iter().filter_map(|x| x["p"].as_str().map(String::from)).collect();
    let mut front: Vec<Value> = order.iter().filter(|p| !have.contains(p)).map(|p| json!({"p": p})).collect();
    front.append(&mut rail);
    let present: Vec<String> = order.iter().filter(|p| front.iter().any(|x| x["p"].as_str() == Some(p.as_str()))).cloned().collect();
    let mut next = present.iter();
    let out: Vec<Value> = front
        .into_iter()
        .map(|x| if x["p"].is_string() && order.iter().any(|o| Some(o.as_str()) == x["p"].as_str()) { next.next().map(|p| json!({"p": p})).unwrap_or(x) } else { x })
        .collect();
    app.store.set_setting("rail", &Value::Array(out).to_string()).map_err(err)
}

fn dispatch(handle: &tauri::AppHandle, app: &Shared, req: &Value) -> Result<Value, String> {
    let action = req["action"].as_str().unwrap_or("");
    let id = req["id"].as_str().unwrap_or("");
    if action == "list" {
        let mut ov = merged_overview(app);
        for c in &mut ov.conversations {
            if c.attention
                .as_deref()
                .is_some_and(|a| a.starts_with("要你定 ") || a.contains("decision(s) for you"))
            {
                if let Some(line) = app.scanner.detail(&app.store, &c.id).and_then(|d| {
                    crate::open_ask(&c.id, &d.messages)
                        .and_then(|m| decision_preview(&yade_core::blocks::without(&m.text)).or_else(|| crate::uiblocks::waiting(&c.id, m).filter(|t| !t.is_empty())))
                }) {
                    c.attention = Some(line);
                }
            }
        }
        let moved = app.store.settings_with_prefix("moved-to:");
        let pins = crate::pins_of(app);
        let pin_of = |kind: &str, id: &str| pins[kind].get(id).and_then(|v| v.as_i64()).unwrap_or(0);
        let tasks: Vec<_> = ov.conversations.iter().filter(|c| !c.archived && !moved.iter().any(|(k,_)| k == &c.id))
            .map(|c| json!({"id":c.id,"project":c.project,"title":c.title,"status":c.status,
                // 接待闲着时写最近一条是谁说的什么，比「在等消息」有用
                "note":c.brief.as_ref().filter(|_| c.status == "listen" && c.attention.is_none()).or(c.note.as_ref()),"attention":c.attention,"doing":c.doing,
                "lastAt":c.last_at,"createdAt":c.created_at,"tags":c.tags,"parent":c.parent,"role":c.role,"cli":c.cli,
                "model":c.model,"effort":c.effort,"terminal":c.terminal,"jobs":c.jobs.len(),"jobCmds":c.jobs,
                "report":c.report,"pinned":pin_of("tasks", &c.id),
                // CLI 自己开的子代理：在跑的、做完 5 分钟内的
                "subs":c.subs.iter().filter(|x| x.running || yade_core::now_ms() - x.last < 300_000).map(|x| json!({"id":x.id,"name":x.name,"running":x.running})).collect::<Vec<_>>()})).collect();
        // 跟电脑左栏一样的顺序（你排的；没排过的新项目在最上面）：手机上不再按最近动静跳来跳去
        let rail = rail_order(app, &ov.projects.iter().map(|p| p.id.clone()).collect::<Vec<_>>());
        let raw: Vec<Value> = app.store.setting("rail").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        // 已经不在的项目不占着分割线
        let raw: Vec<Value> = raw.into_iter().filter(|x| x["p"].as_str().is_none_or(|p| ov.projects.iter().any(|o| o.id == p))).collect();
        let lines = dividers(&raw, &|p| pin_of("projects", p) != 0);
        let projects: Vec<_> = ov
            .projects
            .iter()
            .map(|p| json!({"id":p.id,"name":p.name,"divider":lines.get(&p.id),"addedAt":p.added_at,"pathDisplay":p.path_display,"status":p.status,"pinned":pin_of("projects", &p.id),
                "order": rail.iter().position(|x| x == &p.id).unwrap_or(usize::MAX >> 1)}))
            .collect();
        let models: Vec<_> = app
            .store
            .models()
            .into_iter()
            .filter(|m| m.host.is_none() && m.kind != "none" && m.works != Some(false))
            .map(|mut m| {
                // 本机 agy 没选型号时用它自己的默认（跟电脑上的模型按钮一样，手机才写得出「Gemini 4 Neon 高」）
                if m.id == "agy" {
                    if let Some((v, e)) = yade_core::models::agy_default(&m.variants) {
                        m.default_variant.get_or_insert(v);
                        m.default_effort.get_or_insert(e);
                    }
                }
                json!({
                    "cli": m.cli(),
                    "name": m.name,
                    "defaultVariant": m.default_variant,
                    "defaultEffort": m.default_effort,
                    "variants": m.variants,
                })
            })
            .collect();
        // 装了但检测没过的：手机选模型时收在「用不了的」里，点开看原因
        let bad_models: Vec<_> = app
            .store
            .models()
            .into_iter()
            .filter(|m| m.host.is_none() && m.kind != "none" && m.works == Some(false))
            .map(|m| json!({"name": m.name, "fail": m.fail}))
            .collect();
        let all_models = app.store.models();
        let hosts: Vec<_> = app
            .store
            .hosts()
            .into_iter()
            .map(|h| {
                // 这台机器上的模型（能不能用、为什么），手机交接时判断任务的模型那边能不能接
                let ms: Vec<_> = all_models
                    .iter()
                    .filter(|m| m.host.as_deref() == Some(h.id.as_str()) && m.kind != "none")
                    .map(|m| json!({"cli": m.cli(), "name": m.name, "works": m.works, "fail": m.fail, "variants": m.variants}))
                    .collect();
                json!({"id": h.id, "name": h.name, "target": h.target, "models": ms})
            })
            .collect();
        return Ok(json!({
            "projects": projects,
            "tasks": tasks,
            "quickPrompts": quick_prompts_soon(),
            "models": models,
            "badModels": bad_models,
            "usage": usage_soon(app),
            "hosts": hosts,
        }));
    }
    // 用量统计：跟电脑上「用量」面板同一份；tz 是手机时区比 UTC 快多少毫秒
    // 手机 App 的新版：手机自己连不上下载地址时，由这台电脑告诉它、代下
    if action == "update_info" {
        return Ok(json!({"android": crate::selfup::phone_info()}));
    }
    if action == "update_part" {
        return crate::selfup::phone_part(req["offset"].as_u64().unwrap_or(0));
    }
    if action == "schedules" {
        return Ok(crate::schedules::for_phone(handle.clone(), app.clone()));
    }
    if action == "stats" {
        let tz = req["tz"].as_i64().unwrap_or(8 * 3_600_000);
        return serde_json::to_value(crate::stats_of(app, tz)).map_err(err);
    }
    if action == "detail" {
        let limit = req["limit"].as_u64().map(|n| (n as usize).clamp(60, 600)).unwrap_or(60);
        let mut d = app.scanner.detail_n(&app.store, id, limit).ok_or("没有找到任务")?;
        let queued: Vec<Value> = crate::recall::waiting(app, id, &d.messages).into_iter().map(|t| json!({"text": crate::translate::said(id, &t), "sent": t})).collect();
        crate::prefs::fill_swap(app, &mut d);
        crate::stepsum::attach(app, handle, &mut d);
        let (asking, term_menu) = active_prompt_for(app, id, d.conversation.parent.is_none());
        let menu = in_menu(app, id) || asking_now(app, id).is_some();
        let slash = cached_slash_commands(&d.conversation.cli, &d.conversation.cwd);
        let live = live::snapshot(id);
        let review_spec = app
            .store
            .setting(&format!("review-spec:{id}"))
            .and_then(|v| serde_json::from_str::<ModelSpec>(&v).ok())
            .filter(valid_spec);
        let terminal_screen = app
            .terminals
            .activity(id)
            .filter(|(alive, _)| *alive)
            .and_then(|_| app.terminals.tail(id, 28));
        // 猜的下一句（跟电脑上同一份；一轮做完才有）
        let last_key = d.messages.iter().rev().find(|m| m.role == "assistant").map(|m| format!("{}:{}", m.at, m.text.len())).unwrap_or_default();
        let suggest = if d.conversation.host.is_none() { crate::suggest::peek_or_start(app, id, d.conversation.status == "busy", &last_key) } else { None };
        crate::uiblocks::attach(id, &mut d.messages);
        crate::translate::attach(app, handle, &mut d);
        crate::askhelp::attach(app, handle, &mut d);
        crate::voiced::attach(id, &mut d.messages);
        // 手机上命令只看个大概：每条留开头，流量省一点
        let mut messages = d.messages;
        // 定时任务要做的事全文很长，手机上只带开头
        for m in messages.iter_mut().filter(|m| m.role == "command" && m.text.chars().count() > 320) {
            m.text = m.text.chars().take(300).chain(['…']).collect::<String>().replace('\n', " ");
        }
        for s in messages.iter_mut().flat_map(|m| m.ran.iter_mut()) {
            // 输出只带没成的那几步，看得出为什么
            s.out = s.out.take().filter(|_| s.failed).map(|o| yade_core::transcript::shorten(&o, 240));
        }
        for s in messages.iter_mut().flat_map(|m| m.ran.iter_mut()) {
            // 编号只给用得上的：看改动、复制截过的命令 / 报错
            let cut = s.out.is_some() || s.cmd.as_ref().is_some_and(|c| c.chars().count() > 300);
            s.id = s.id.take().filter(|_| cut || s.denied || !s.files.is_empty());
        }
        for c in messages.iter_mut().flat_map(|m| m.ran.iter_mut()).filter_map(|s| s.cmd.as_mut()) {
            if let Some((i, _)) = c.char_indices().nth(300) {
                c.truncate(i);
                c.push('…');
            }
        }
        return Ok(json!({
            "suggest": suggest,
            "messages": messages,
            "menu": menu,
            "secrets": crate::secret::cards(app, id),
            "approvals": crate::reception::approvals(app, id),
            "context": d.context,
            "swap": d.swap,
            "nudge": d.nudge,
            "activity": d.activity,
            "perm": perm_of(app, id),
            // 只有 Claude 有；空的就不显示这个开关
            "ultra": (d.conversation.cli == "claude").then(|| crate::ultra_of(app, id)),
            "translate": crate::translate::conf(app, id),
            "more": d.more,
            "asking": asking,
            "termMenu": term_menu,
            "slash": slash,
            "live": live,
            "kidSpec": kid_spec(app, id),
            "reviewSpec": review_spec,
            "reviewOff": review_off(app, id),
            "compactAt": compact_at(app),
            "terminalScreen": terminal_screen,
            // 终端起来又关了、你的话还没送到：手机上写「还没送到」，能取回
            "stuck": crate::stuck_of(app, id),
            // 它在干活时发的、还排着没收到的：手机上能撤回（sent 是真正送进去的，开了翻译时是英文）
            "queued": queued,
        }));
    }
    // 只读的几样：交接状态 / 日志、git 情况、Codex 免费重置还有几次、CLI 版本、使用说明
    if action == "handoff" {
        let act = req["text"].as_str().unwrap_or("status");
        if !matches!(act, "status" | "log") {
            return Err("不支持这个操作".into());
        }
        let project = task_dir(app, id).ok_or("找不到这个任务的目录")?;
        let host = req["host"].as_str().unwrap_or("");
        return crate::handoff_of(app, &project, host, act).map(|t| json!({"text": t}));
    }
    if action == "git" {
        let dir = task_dir(app, id).ok_or("找不到这个任务的目录")?;
        let g = |args: &[&str]| {
            std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().ok()
                .filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let Some(branch) = g(&["rev-parse", "--abbrev-ref", "HEAD"]) else { return Ok(json!({"repo": false})) };
        let changed = g(&["status", "--porcelain"]).map_or(0, |t| t.lines().filter(|l| !l.trim().is_empty()).count());
        let ahead = g(&["rev-list", "--count", "@{u}..HEAD"]).and_then(|t| t.parse::<u64>().ok());
        let last = g(&["log", "-1", "--format=%h %s"]).unwrap_or_default();
        return Ok(json!({"repo": true, "branch": branch, "changed": changed, "ahead": ahead, "last": last}));
    }
    // 接待：别人的消息、怎么回的、等你定的
    if action == "reception" {
        let c = crate::reception::get(app, id).ok_or("找不到这个接待")?;
        let mut feed = crate::reception::feed_all(app, id);
        crate::translate::feed(app, handle, id, &mut feed);
        if let Some(l) = feed.as_array_mut() {
            l.drain(..l.len().saturating_sub(60));
            // 译文接在原文下面
            for m in l.iter_mut() {
                if let (Some(t), Some(x)) = (m["tr"].as_str().map(|t| format!("译：{t}")), m["texts"].as_array_mut()) {
                    x.push(t.into());
                }
                for r in m["replies"].as_array_mut().into_iter().flatten() {
                    if let Some(t) = r["tr"].as_str() {
                        r["text"] = format!("{}\n译：{t}", r["text"].as_str().unwrap_or("")).into();
                    }
                }
            }
            // 还在处理的：它做到哪一步了，手机上也看得到
            for m in l.iter_mut().filter(|m| m["state"] != "done" && m["handler"].is_string()) {
                let steps: Vec<_> = crate::steps_between(m["handler"].as_str().unwrap_or(""), m["at"].as_i64().unwrap_or(0), None).into_iter().flat_map(|x| x.ran).collect();
                m["count"] = steps.len().into();
                m["steps"] = steps.iter().rev().take(3).rev().map(|s| json!({"text": yade_core::transcript::shorten(&s.text, 80), "at": s.at, "done": s.done, "failed": s.failed})).collect();
            }
        }
        let (model, effort) = crate::reception::model_of(app, &c);
        return Ok(json!({"name": c.name, "bot": c.bot, "duty": c.duty, "on": c.on && !c.relogin, "relogin": c.relogin, "err": c.err,
            "spec": {"cli": "claude", "model": model, "effort": effort}, "own": c.model.is_some() || c.effort.is_some(),
            "running": crate::reception::running(id), "asks": crate::reception::asks_shown(app, id), "targets": crate::reception::targets(app, id), "feed": feed}));
    }
    if action == "people" {
        return Ok(json!({"list": crate::reception::people(req["text"].as_str().unwrap_or(""))?}));
    }
    if action == "step_text" {
        let g = |k: &str| req[k].as_str().unwrap_or("");
        let t = app.scanner.step_text(&app.store, id, g("step"), req["out"] == true, g("shown")).ok_or("记录里找不到这一步")?;
        let n = t.chars().count();
        return Ok(json!({"text": t.chars().take(100_000).collect::<String>(), "cut": n > 100_000}));
    }
    if action == "step_diff" {
        let steps: Vec<String> = req["steps"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect();
        return Ok(crate::diff_of(app, id, &steps, req["path"].as_str(), 800, 300));
    }
    if action == "codex_resets" {
        return tauri::async_runtime::block_on(crate::codex_account::codex_resets(false));
    }
    if action == "cli_updates" {
        let list: Vec<_> = crate::updater::list(app).into_iter().filter(|u| u.host.is_none()).collect();
        return Ok(json!({"list": list, "auto": crate::updater::auto_on(app)}));
    }
    if action == "trash" {
        return Ok(json!({"list": crate::trash_of(app)}));
    }
    // 子代理的来往：手机上点开看
    if action == "subagent" {
        let mut msgs = crate::subagent_read(req["path"].as_str().unwrap_or(""))?;
        crate::translate::attach_to(app, handle, id, &mut msgs);
        let list: Vec<_> = msgs.iter().filter(|m| m.role == "user" || m.role == "assistant").map(|m| json!({"role": m.role, "text": m.text, "at": m.at})).collect();
        // 只要最近的：手机屏小，网也可能慢；头一条是交给它的任务，留着
        let skip = list.len().saturating_sub(60);
        let list: Vec<_> = list.into_iter().enumerate().filter(|(i, _)| *i == 0 || *i > skip).map(|x| x.1).collect();
        return Ok(json!({"messages": list}));
    }
    if action == "habits_page" {
        let page = std::fs::read_to_string(crate::suggest::habits_html_path()).map_err(|_| "还没总结过。你在 ADE 里多说几天话就有了，也可以在电脑的「我的习惯」里点「重新总结」".to_string())?;
        return Ok(json!({"kind": "html", "name": "我的习惯", "text": page}));
    }
    if action == "guide" {
        // 电脑上「使用说明」那一页，配上 ADE 的样式（跟着手机选的外观）给手机的 WebView 看
        const GUIDE: &str = include_str!("../../ui/guide.html");
        const CSS: &str = include_str!("../../ui/app.css");
        let (base, skin) = look_of(req);
        return Ok(json!({"kind": "html", "name": "使用说明",
            "text": format!("<!doctype html><html data-theme=\"{base}\" data-skin=\"{skin}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><style>{CSS}</style></head><body style=\"background:var(--bg);margin:0;padding:14px\"><div class=\"pop-body guide\">{GUIDE}</div></body></html>")}));
    }
    // 手机录的一段话（手机没有能用的语音识别）：电脑转成字还回去，录音不留
    if action == "transcribe" {
        let data = base64::engine::general_purpose::STANDARD.decode(req["data"].as_str().unwrap_or("").as_bytes()).map_err(|_| "录音读不出来".to_string())?;
        if data.is_empty() || data.len() > 8 << 20 {
            return Err("录音太长了，分几次说".into());
        }
        let dir = yade_core::store::workspace_root().join("run/voice");
        std::fs::create_dir_all(&dir).map_err(err)?;
        let path = dir.join(format!("{}.m4a", Uuid::new_v4()));
        std::fs::write(&path, &data).map_err(err)?;
        let r = crate::asr::transcribe_file(app, id, &path);
        let _ = std::fs::remove_file(&path);
        return r.map(|t| json!({"text": t}));
    }
    // 手机语音转出来的字：用这个任务那一家最便宜的模型改错字、补标点（改不了就是 null，手机保留原文）
    // 手机说完一段：跟电脑上一样交给模型读（整理全文、看是不是指令、说完了没有）
    if action == "voice_end" {
        crate::asr::session_end(app);
        // 手机这次听写的经过（什么时候停的、识别报了什么错、为什么发）：只留在这台电脑上，排查用
        if let Some(l) = req["log"].as_str().filter(|l| !l.is_empty()) {
            note("voice.log", &l.chars().take(20_000).collect::<String>());
        }
        return Ok(json!({"ok": true}));
    }
    // 手机上刚发的这句是语音说的
    if action == "voiced" {
        crate::voiced::add(id, req["text"].as_str().unwrap_or(""));
        return Ok(json!({"ok": true}));
    }
    if action == "voice_read" {
        return Ok(json!({"res": crate::asr::read_for(app, id, req["text"].as_str().unwrap_or(""), &req["ctx"])}));
    }
    // 手机说着话：边说边改错字
    if action == "voice_live" {
        let text = req["text"].as_str().unwrap_or("");
        let also = crate::asr::also_of(id, req["dictated"].as_str().unwrap_or(text));
        let s = |k: &str| req[k].as_str().unwrap_or("");
        return Ok(json!({"res": crate::hearfix::fix(s("done"), text, s("shown"), &also)}));
    }
    if action == "ask_help" {
        let not: Vec<String> = req["not"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
        let res = crate::askhelp::ask(app, id, req["text"].as_str().unwrap_or(""), &not)?;
        // 0.7.31 及以前的手机不认识 fine，当一句提示给它
        if res["fine"] == true && req["fine"] != true {
            return Err("都说清楚了，没有要改的".into());
        }
        return Ok(res);
    }
    if action == "ask_help_warm" {
        crate::askhelp::warm(app, id);
        return Ok(json!({"ok": true}));
    }
    if action == "voice_polish" {
        return Ok(json!({"text": crate::asr::fix_for(app, id, req["text"].as_str().unwrap_or(""))}));
    }
    // 手机开始说话：先把改错字的模型起好（第一句要等它起来）
    if action == "voice_warm" {
        crate::asr::warm(app);
        // 对话也先给它看过，松手后那次判断就不用从头读
        crate::asr::prime(app, id);
        crate::hearfix::prime(app, id);
        return Ok(json!({"ok": true}));
    }
    if action == "file" {
        return file_for(app, id, req["path"].as_str().unwrap_or(""));
    }
    if action == "media_part" {
        return crate::media::part_for(app, id, req["path"].as_str().unwrap_or(""), req["offset"].as_u64().unwrap_or(0));
    }
    if action == "image" {
        return crate::media::image_for(app, id, req["path"].as_str().unwrap_or(""), req["size"].as_u64().unwrap_or(480));
    }
    if !matches!(
        action,
        "send"
            | "create"
            | "tags"
            | "interrupt"
            | "stop_job"
            | "secret_answer"
            | "secret_cancel"
            | "ade_sent"
            | "perm"
            | "ultra"
            | "translate"
            | "choose_menu"
            | "term_key"
            | "answer_question"
            | "set_task_model"
            | "model_swap_back"
            | "set_kid_spec"
            | "set_review_spec"
            | "set_review_off"
            | "cross_review"
            | "set_compact_at"
            | "take_back"
            | "recall"
            | "upload"
            | "upload_part"
            | "rename"
            | "move"
            | "pin"
            | "set_order"
            | "archive"
            | "trash_restore"
            | "remove"
            | "switch_vendor"
            | "handoff_stop"
            | "add_project"
            | "rename_project"
            | "codex_reset"
            | "update_cli"
            | "reception_reply"
            | "reception_move"
            | "reception_say"
            | "reception_answer"
            | "reception_push"
            | "reception_read"
            | "reception_send"
            | "reception_on"
            | "reception_model"
            | "schedule_set"
            | "schedule_delete"
            | "schedule_undo"
            | "schedule_cancel"
    ) {
        return Err("不支持的操作".into());
    }
    let request =
        Uuid::parse_str(req["requestId"].as_str().unwrap_or("")).map_err(|_| "缺少请求编号")?;
    // 在写终端前落盘。若进程中断导致结果未知，重试只返回状态，不冒险再打一次。
    // 要做很久的（更新工具、传文件）单独排队，不让新建、发消息在后面干等
    static WRITE: Mutex<()> = Mutex::new(());
    static SLOW: Mutex<()> = Mutex::new(());
    let slow = matches!(action, "update_cli" | "upload" | "upload_part" | "codex_reset");
    let _guard = if slow { &SLOW } else { &WRITE }.lock().unwrap_or_else(|e| e.into_inner());
    let began = std::time::Instant::now();
    let key = format!("mobile-receipt:{request}");
    if let Some(reply) = app.store.setting(&key) {
        return serde_json::from_str(&reply).map_err(err);
    }
    app.store
        .set_setting(&key, r#"{"error":"提交结果未知，请先核对电脑会话"}"#)
        .map_err(err)?;
    let result = mutate(handle, app, action, id, req).unwrap_or_else(|e| json!({"error":e}));
    app.store
        .set_setting(&key, &result.to_string())
        .map_err(err)?;
    let _ = handle.emit("tasks-changed", ());
    note("mobile.log", &format!("{} {action} {}ms {}", yade_core::now_ms(), began.elapsed().as_millis(), result["error"].as_str().unwrap_or("ok")));
    Ok(result)
}

/// 记一笔到 ~/.yolo/ade/run 下，超过 300KB 就从头记
fn note(name: &str, line: &str) {
    use std::io::Write;
    let p = yade_core::store::workspace_root().join("run").join(name);
    let big = std::fs::metadata(&p).is_ok_and(|m| m.len() > 300_000);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!big).truncate(big).open(&p) {
        let _ = writeln!(f, "{line}");
    }
}

/// 任务在电脑上的目录（主任务看项目目录，子任务看它自己的 cwd）
pub(crate) fn task_dir(app: &Shared, id: &str) -> Option<String> {
    let t = app.store.tasks().into_iter().find(|t| t.id == id)?;
    t.cwd.clone().filter(|c| !c.is_empty()).or_else(|| app.store.projects().into_iter().find(|p| p.id == t.project).map(|p| p.path))
}

/// 手机打开回复里提到的文件（HTML 汇报、.md、日志……）：只给文本文件、4MB 以内，
/// 而且只给这个任务对话里出现过的、或者 ADE 汇报目录里的（不能拿它读电脑上随便哪个文件）
fn file_for(app: &Shared, id: &str, path: &str) -> Result<Value, String> {
    const TEXT: [&str; 22] = ["html", "htm", "md", "markdown", "txt", "log", "json", "jsonl", "csv", "tsv", "yaml", "yml", "toml", "xml", "rs", "kt", "js", "ts", "py", "sh", "sql", "diff"];
    let full = match path.strip_prefix("~/") {
        Some(rest) => yade_core::home().join(rest),
        None => std::path::PathBuf::from(path),
    };
    let ext = full.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if !full.is_absolute() || !TEXT.contains(&ext.as_str()) {
        return Err("这种文件手机上打不开".into());
    }
    let real = full.canonicalize().map_err(|_| "文件已经不在电脑上了")?;
    let reports = yade_core::store::workspace_root().join("reports").canonicalize().ok();
    let in_reports = reports.as_ref().is_some_and(|r| real.starts_with(r));
    let in_chat = || app.scanner.detail_n(&app.store, id, 600).is_some_and(|d| d.messages.iter().any(|m| m.text.contains(path)));
    if !in_reports && !in_chat() {
        return Err("这个文件不在这个任务的对话里".into());
    }
    let meta = std::fs::metadata(&real).map_err(err)?;
    if meta.len() > 4 << 20 {
        return Err("文件太大（超过 4MB），在电脑上看".into());
    }
    let text = String::from_utf8_lossy(&std::fs::read(&real).map_err(err)?).to_string();
    let kind = match ext.as_str() { "html" | "htm" => "html", "md" | "markdown" => "md", _ => "text" };
    Ok(json!({"kind": kind, "name": real.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), "text": text}))
}

fn mutate(
    handle: &tauri::AppHandle,
    app: &Shared,
    action: &str,
    id: &str,
    req: &Value,
) -> Result<Value, String> {
    if action.starts_with("schedule_") {
        let out = crate::schedules::phone_do(app, action, req)?;
        let _ = handle.emit("schedules-changed", ());
        return Ok(out);
    }
    if action == "stop_job" {
        crate::stop_job(app, id, req["text"].as_str().and_then(|t| t.parse().ok()).ok_or("缺少命令编号")?)?;
        return Ok(json!({"id": id}));
    }
    if action == "interrupt" {
        interrupt_of(app, id)?;
        return Ok(json!({"id": id}));
    }
    // 接待：回某条消息 / 定一件事 / 给某人发消息 / 开始、停止
    if action == "reception_say" {
        let mut v = crate::rcsay::say(app, handle, id, &req["chat"], req["text"].as_str().unwrap_or(""), req["force"].as_str())?;
        v["id"] = id.into();
        return Ok(v);
    }
    if action.starts_with("reception_") {
        let text = req["text"].as_str().unwrap_or("").trim();
        let target = req["target"].as_str().unwrap_or("");
        let said = match action {
            "reception_reply" => crate::reception::reply(app, id, target, text).map(|_| "回过去了".to_string())?,
            "reception_move" => crate::reception::move_to(app, id, target, text)?,
            "reception_answer" => crate::reception::answer(app, id, target, text)?,
            "reception_read" => { crate::reception::read(id, target); String::new() }
            "reception_push" => crate::reception::push(handle, app, id, target)?,
            "reception_send" => {
                if text.is_empty() || target.is_empty() {
                    return Err("要写发给谁、说什么".into());
                }
                // 任务在你另一台电脑上、这台只管发：就用默认的机器人
                match app.store.tasks().into_iter().find(|t| t.id == id) {
                    Some(t) => crate::reception::send(app, &t, target, text)?,
                    None => crate::reception::send_as(app, id, target, text)?,
                }
            }
            "reception_model" => {
                let v = |k: &str| req["spec"][k].as_str().map(str::to_string);
                crate::reception::set_model(app, id, v("model"), v("effort")).map(|_| if req["spec"].is_null() { "改回跟主任务了" } else { "下一条消息就用新的" }.to_string())?
            }
            _ if req["on"].as_bool().unwrap_or(true) => crate::reception::open(app, id)?,
            _ => crate::reception::stop(app, id).map(|_| "停了".to_string())?,
        };
        return Ok(json!({"id": id, "text": said}));
    }
    // 项目顺序：ids 是全部项目的新顺序
    if action == "set_order" {
        let ids: Vec<String> = req["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        set_rail_order(app, &ids)?;
        let _ = handle.emit("rail-changed", ());
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"ok": true}));
    }
    // 置顶 / 取消置顶：text 里写 task 或 project，on 是 true / false
    if action == "pin" {
        let kind = req["text"].as_str().unwrap_or("task");
        crate::set_pin_of(app, kind, id, req["on"].as_bool().unwrap_or(true))?;
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"id": id}));
    }
    // 改名 / 归档 / 删掉：跟电脑上任务菜单里的一样
    if action == "rename" {
        let t = req["text"].as_str().unwrap_or("").trim().to_string();
        if t.is_empty() {
            return Err("名字不能空着".into());
        }
        let _ = app.store.set_setting(&format!("named:{id}"), "1");
        app.store.rename_task(id, &t).map_err(err)?;
        return Ok(json!({"id": id}));
    }
    if action == "move" {
        crate::move_task_of(app, id, req["project"].as_str().unwrap_or(""))?;
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"id": id}));
    }
    if action == "trash_restore" {
        app.store.restore_task(id).map_err(err)?;
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"id": id}));
    }
    if action == "archive" {
        app.store.set_task_archived(id, true).map_err(err)?;
        return Ok(json!({"id": id}));
    }
    if action == "remove" {
        for t in app.store.tasks().into_iter().filter(|t| t.id == id || t.parent.as_deref() == Some(id)) {
            app.terminals.kill(&t.id);
        }
        app.store.remove_task(id).map_err(err)?;
        return Ok(json!({"id": id}));
    }
    // 远程交接：暂停那边（交出去 / 收回来是让任务里的 agent 去做，手机直接发话就行）
    if action == "handoff_stop" {
        let project = task_dir(app, id).ok_or("找不到这个任务的目录")?;
        let host = req["host"].as_str().unwrap_or("");
        let out = crate::handoff_of(app, &project, host, "stop")?;
        return Ok(json!({"id": id, "text": out}));
    }
    // 加项目：只给名字就在 ADE 的工作区里建一个；给了电脑上的目录，要是已经有的目录（手机上打错了不会凭空建出文件夹）
    if action == "add_project" {
        let name = req["name"].as_str().unwrap_or("").trim().to_string();
        let dir = req["text"].as_str().map(str::trim).filter(|d| !d.is_empty()).map(|d| match d.strip_prefix("~/") {
            Some(rest) => yade_core::home().join(rest).to_string_lossy().to_string(),
            None => d.to_string(),
        });
        if let Some(d) = &dir {
            if !std::path::Path::new(d).is_dir() {
                return Err(format!("电脑上没有这个目录：{d}"));
            }
        }
        if name.is_empty() && dir.is_none() {
            return Err("写个项目名，或者电脑上的目录".into());
        }
        let name = if name.is_empty() { dir.as_deref().and_then(|d| d.rsplit('/').next()).unwrap_or("未命名").to_string() } else { name };
        let pid = app.store.create_project(&name, dir.as_deref()).map_err(err)?;
        return Ok(json!({"id": pid}));
    }
    if action == "rename_project" {
        let name = req["text"].as_str().unwrap_or("").trim().to_string();
        if name.is_empty() {
            return Err("名字不能空着".into());
        }
        app.store.rename_project(id, &name).map_err(err)?;
        return Ok(json!({"id": id}));
    }
    // Codex 免费重置：手机上点了、再确认一次才发（跟电脑上一样只有一次机会）
    if action == "codex_reset" {
        let credit = req["text"].as_str().unwrap_or("").to_string();
        if credit.is_empty() {
            return Err("没有可用的免费重置".into());
        }
        let out = tauri::async_runtime::block_on(crate::codex_account::codex_reset_use(credit))?;
        return Ok(json!({"id": id, "text": out}));
    }
    if action == "update_cli" {
        let cli = req["text"].as_str().map(str::to_string).filter(|c| !c.is_empty());
        crate::updater::update_now(handle.clone(), app.clone(), None, cli);
        return Ok(json!({"id": id}));
    }
    // 中途换一家接着做（比如 Codex 额度用完了换 Claude）：跟电脑上的「换成 … 接着做」一样，返回新任务
    if action == "switch_vendor" {
        let spec: ModelSpec = serde_json::from_value(req["spec"].clone()).map_err(|_| "模型写得不对")?;
        let new_id = crate::switch_vendor_of(handle, app, id.to_string(), spec)?;
        return Ok(json!({"id": new_id}));
    }
    // 手机传的图：存进 ADE 的上传目录（跟电脑上粘贴的一样），返回路径，手机发话时写成「[图1：路径]」
    if action == "upload" {
        let name = req["name"].as_str().unwrap_or("手机的图片.jpg").to_string();
        let data = req["data"].as_str().ok_or("没有图")?.to_string();
        let path = crate::save_paste(Some(id.to_string()), name, data)?;
        return Ok(json!({"id": id, "path": path}));
    }
    // 大文件（视频）分段传：每段写到临时目录，最后一段到了按顺序拼起来，存进 uploads
    if action == "upload_part" {
        use base64::Engine;
        let up = req["upload"].as_str().filter(|u| !u.is_empty() && u.len() <= 64 && u.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).ok_or("分段编号不对")?;
        let index = req["index"].as_u64().ok_or("缺少第几段")? as usize;
        let total = req["total"].as_u64().filter(|t| *t >= 1 && *t <= 200).ok_or("段数不对")? as usize;
        let data = base64::engine::general_purpose::STANDARD.decode(req["data"].as_str().unwrap_or("").as_bytes()).map_err(|_| "这一段读不出来".to_string())?;
        let dir = yade_core::store::workspace_root().join("run/upload-parts").join(up);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(format!("{index:04}")), &data).map_err(|e| e.to_string())?;
        if index + 1 < total {
            return Ok(json!({"id": id, "got": index}));
        }
        let mut all = Vec::new();
        for i in 0..total {
            let part = std::fs::read(dir.join(format!("{i:04}"))).map_err(|_| format!("第 {} 段没收到，重新发一次", i + 1))?;
            all.extend_from_slice(&part);
            if all.len() > 300 << 20 {
                let _ = std::fs::remove_dir_all(&dir);
                return Err("文件太大（超过 300MB）".into());
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        let name = req["name"].as_str().unwrap_or("手机的视频.mp4").to_string();
        let path = crate::save_paste_bytes(id, name, all)?;
        return Ok(json!({"id": id, "path": path}));
    }
    if action == "recall" {
        let sent = req["text"].as_str().unwrap_or("");
        crate::recall::take(app, id, sent)?;
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"id": id, "text": crate::translate::said(id, sent)}));
    }
    // 「还没送到 · 取回」：不再重试，把那句话还给手机放回输入框
    if action == "take_back" {
        let text = crate::take_relaunch(app, id).unwrap_or_default();
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"id": id, "text": text}));
    }
    // 要输密码的命令：输的东西直接交过去，不进回执、不进日志
    if action == "secret_answer" {
        crate::secret::answer(req["job"].as_str().unwrap_or(""), req["text"].as_str().unwrap_or("").to_string())?;
        return Ok(json!({"id": id}));
    }
    if action == "ade_sent" {
        crate::uiblocks::sent(handle, id, req["key"].as_str().unwrap_or(""), req["text"].as_str().unwrap_or(""))?;
        return Ok(json!({}));
    }
    if action == "secret_cancel" {
        crate::secret::cancel(req["job"].as_str().unwrap_or(""))?;
        return Ok(json!({"id": id}));
    }
    if action == "perm" {
        let perm = req["text"].as_str().unwrap_or("").trim();
        set_perm_of(app, id, perm)?;
        return Ok(json!({"id": id}));
    }
    if action == "ultra" {
        let note = crate::set_ultra_of(app, id, req["on"].as_bool().unwrap_or(false))?;
        return Ok(json!({"id": id, "note": note}));
    }
    if action == "translate" {
        // 用哪个模型翻沿用电脑上选的
        let mut c = crate::translate::conf(app, id);
        c.input = req["in"].as_bool().unwrap_or(c.input);
        c.output = req["out"].as_bool().unwrap_or(c.output);
        let c = crate::translate::set(app, id, c)?;
        let _ = handle.emit("tasks-changed", ());
        return Ok(json!({"id": id, "translate": c}));
    }
    if action == "choose_menu" {
        let key = req["key"].as_str().unwrap_or("");
        let question = req["question"].as_str();
        choose_menu_of(app, id, key, question)?;
        return Ok(json!({"id": id}));
    }
    if action == "term_key" {
        let key = req["key"].as_str().unwrap_or("");
        term_key_of(app, id, key)?;
        return Ok(json!({"id": id}));
    }
    if action == "answer_question" {
        let tool = req["tool"].as_str().ok_or("缺少问题编号")?;
        let answers: Vec<Answer> =
            serde_json::from_value(req["answers"].clone()).map_err(|_| "回答格式无效")?;
        answer_question_of(app, id, tool, answers)?;
        return Ok(json!({"id": id}));
    }
    if action == "set_task_model" {
        let model = req["model"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let effort = req["effort"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let note = set_task_model_of(handle, app.clone(), id.to_owned(), model, effort)?;
        return Ok(json!({"id": id, "note": note}));
    }
    if action == "model_swap_back" {
        return Ok(json!({"id": id, "note": crate::prefs::swap_back(handle, app, id)?}));
    }
    if action == "set_kid_spec" {
        let spec: Option<ModelSpec> = if req["spec"].is_null() {
            None
        } else {
            Some(serde_json::from_value(req["spec"].clone()).map_err(|_| "模型写得不对")?)
        };
        match spec {
            Some(s) if !valid_spec(&s) => return Err("模型写得不对".into()),
            Some(s) => app.store.set_setting(&format!("kid-spec:{id}"), &serde_json::to_string(&s).map_err(err)?).map_err(err)?,
            None => app.store.set_setting(&format!("kid-spec:{id}"), "").map_err(err)?,
        }
        return Ok(json!({"id": id}));
    }
    if action == "set_review_spec" {
        let spec: Option<ModelSpec> = if req["spec"].is_null() {
            None
        } else {
            Some(serde_json::from_value(req["spec"].clone()).map_err(|_| "模型写得不对")?)
        };
        match spec {
            Some(s) if !valid_spec(&s) => return Err("模型写得不对".into()),
            Some(s) => app.store.set_setting(&format!("review-spec:{id}"), &serde_json::to_string(&s).map_err(err)?).map_err(err)?,
            None => app.store.set_setting(&format!("review-spec:{id}"), "").map_err(err)?,
        }
        return Ok(json!({"id": id}));
    }
    if action == "set_review_off" {
        let off = req["off"].as_bool().unwrap_or(false);
        app.store.set_setting(&format!("review-off:{id}"), if off { "1" } else { "0" }).map_err(err)?;
        return Ok(json!({"id": id}));
    }
    if action == "cross_review" {
        let spec: Option<ModelSpec> = if req["spec"].is_null() {
            None
        } else {
            Some(serde_json::from_value(req["spec"].clone()).map_err(|_| "模型写得不对")?)
        };
        let focus = req["focus"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let kid = start_review(handle, app, id, spec, focus, crate::ReviewBy::User)?;
        return Ok(json!({"id": kid}));
    }
    if action == "set_compact_at" {
        let pct = req["pct"].as_u64().map(|n| n as u8);
        set_compact_at_of(app, pct)?;
        return Ok(json!({"id": id}));
    }
    let text = req["text"].as_str().unwrap_or("").trim();
    if action == "tags" {
        if !app.store.tasks().iter().any(|t| t.id == id) {
            return Err("任务不存在".into());
        }
        let tags: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
        if tags.len() > 16 || tags.iter().any(|tag| tag.chars().count() > 32) {
            return Err("最多 16 个标签，每个不超过 32 字".into());
        }
        app.store.set_tags(id, &tags).map_err(err)?;
        return Ok(json!({"id":id}));
    }
    if text.is_empty()
        || text.len() > 20000
        || text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("消息为空、过长或有控制字符".into());
    }
    // 手机上 @ 了别的任务：mentions 是 {标题: 任务 id}，跟电脑上一样在末尾附上它们最近的结论
    let expanded = with_mentions(app, text, &req["mentions"]);
    let text = expanded.as_str();
    if action == "create" {
        let cli = req["cli"]
            .as_str()
            .filter(|v| matches!(*v, "claude" | "codex" | "agy"))
            .map(str::to_owned);
        let started = start_task(
            handle,
            app,
            StartReq {
                project: id.into(),
                prompt: text.into(),
                coordinate: true,
                cli,
                perm: Some("manual".into()),
                ..Default::default()
            },
        )?;
        return Ok(json!({"id":started.id}));
    }
    let task = app
        .store
        .tasks()
        .into_iter()
        .find(|t| t.id == id && !t.archived)
        .ok_or("该任务已移除或归档")?;
    if app.terminals.has_draft(id) {
        return Err("电脑终端正在输入，请等电脑提交后再试".into());
    }
    if in_menu(app, id) || asking_now(app, id).is_some() {
        return Err("请在电脑端处理当前终端确认，再发送消息".into());
    }
    // 开着「我说的转英文」：翻好再发。手机等 12 秒就当断了，这里别拖过去
    let english = crate::translate::outgoing(app, id, text, std::time::Duration::from_secs(9))?;
    let text = english.as_str();
    if req["direct"].as_bool() == Some(true) && task.parent.is_some() {
        if !app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
            return Err("它的终端已经关了，没发出去".into());
        }
        send_from_phone(handle, app, id, text)?;
        return Ok(json!({"id":task.id}));
    }
    let detail = app.scanner.detail(&app.store, id).ok_or("任务已关闭")?;
    let last = detail.messages.last().map_or(0, |m| m.at);
    if req["lastAt"].as_i64() != Some(last) {
        return Err("电脑会话有更新，请核对后重新发送".into());
    }
    if app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
        send_from_phone(handle, app, id, text)?;
    } else {
        resume_tracked(
            handle,
            app,
            id,
            detail.conversation.cwd,
            Some(text.into()),
            false,
        )?;
    }
    Ok(json!({"id":task.id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dividers_sit_above_the_next_unpinned_project() {
        let rail = vec![json!({"p":"a"}), json!({"d":"1","label":"公司"}), json!({"p":"b"}), json!({"p":"c"}), json!({"d":"2"}), json!({"p":"e"}), json!({"d":"3"})];
        let all = dividers(&rail, &|_| false);
        assert_eq!((all.get("b").map(String::as_str), all.get("e").map(String::as_str), all.len()), (Some("公司"), Some(""), 2));
        // b 置顶了：线留给 c
        let moved = dividers(&rail, &|p| p == "b");
        assert_eq!((moved.get("b"), moved.get("c").map(String::as_str)), (None, Some("公司")));
        assert_eq!(look_of(&json!({"look":"paper"})), ("light", "paper"));
        assert_eq!(look_of(&json!({"look":"\"><script>"})), ("dark", "dark"));
    }

    #[test]
    fn stream_replaces_the_partial_reply_and_resets_after_reconnect() {
        let old = json!({"tasks":["a"],"detail":{"messages":["问题","短"]}});
        let next = json!({"tasks":["a"],"detail":{"messages":["问题","短回复","下一条"]}});
        assert_eq!(
            changes_since(&old, &next),
            json!({"detail":{"keep":1,"messages":["短回复","下一条"]}})
        );
        assert_eq!(changes_since(&Value::Null, &next), next);
        assert_eq!(
            changes_since(&next, &json!({"tasks":[]})),
            json!({"tasks":[],"detail":null})
        );
    }

    #[test]
    fn a_phone_with_saved_content_only_gets_what_changed() {
        let m = |t: &str| json!({"role":"user","text":t,"at":1});
        let old = json!({"projects":["p"],"tasks":["a"],"detail":{"perm":"x","messages":[m("1"),m("2"),m("3")]}});
        let (all, have) = changes_from(&json!({}), &old);
        assert_eq!(all["detail"]["messages"].as_array().unwrap().len(), 3);
        assert_eq!((&all["projects"], &all["detail"]["keep"]), (&json!(["p"]), &json!(0)));
        // 没变：列表不重发，对话一条不发
        let (none, _) = changes_from(&have, &old);
        assert!(none.get("projects").is_none() && none.get("tasks").is_none());
        assert_eq!((&none["detail"]["keep"], &none["detail"]["messages"]), (&json!(3), &json!([])));
        // 只留最近几条：开头滑走一条、末尾多一条，只发新的那条
        let next = json!({"projects":["p"],"tasks":["b"],"detail":{"perm":"x","messages":[m("2"),m("3"),m("4")]}});
        let (some, now) = changes_from(&have, &next);
        assert!(some.get("projects").is_none());
        assert_eq!(some["tasks"], json!(["b"]));
        assert_eq!((&some["detail"]["skip"], &some["detail"]["keep"]), (&json!(1), &json!(2)));
        assert_eq!(some["detail"]["messages"][0]["text"], "4");
        assert_eq!(some["detail"]["messages"][0]["h"], now["msgs"][2]);
        // 换了别的任务：全发；任务没了：detail 是 null
        let (other, _) = changes_from(&have, &json!({"detail":{"messages":[m("9")]}}));
        assert_eq!((&other["detail"]["skip"], &other["detail"]["keep"]), (&json!(0), &json!(0)));
        assert!(changes_from(&have, &json!({})).0["detail"].is_null());
    }

    #[test]
    fn unchanged_rows_and_fields_are_not_sent_again() {
        let old = json!({"tasks":[{"id":"a","t":1},{"id":"b","t":1}],"detail":{"perm":"x","slash":["s"],"messages":["1"]}});
        let next = json!({"tasks":[{"id":"b","t":1},{"id":"c","t":1},{"id":"a","t":2}],"detail":{"perm":"y","slash":["s"],"messages":["1","2"]}});
        let mut up = changes_since(&old, &next);
        slim(&mut up, &old, &next);
        assert_eq!(up, json!({"tasks":[1,{"id":"c","t":1},{"id":"a","t":2}],"detail":{"perm":"y","same":["slash"],"keep":1,"messages":["2"]}}));
        // 刚连上：没有上一次，全发
        let mut up = changes_since(&Value::Null, &next);
        slim(&mut up, &Value::Null, &next);
        assert_eq!(up, next);
        let big = json!({"a": "很长的一段话。".repeat(200)});
        let line = packed(&big);
        let mut t = String::new();
        flate2::read::ZlibDecoder::new(&base64::engine::general_purpose::STANDARD.decode(line.strip_prefix("dataz: ").unwrap()).unwrap()[..]).read_to_string(&mut t).unwrap();
        assert!(t == big.to_string() && line.len() * 5 < t.len());
        assert_eq!(packed(&json!({"a":1})), "data: {\"a\":1}");
    }

    /// 算内容卡住几秒，手机那头也一直有动静；算好了马上发
    #[test]
    fn a_slow_snapshot_still_pings() {
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        let slow = std::thread::spawn(move || {
            tx.send(Ok(json!({"tasks":["a"]}))).unwrap();
            std::thread::sleep(Duration::from_millis(4600));
            tx.send(Ok(json!({"tasks":["b"]}))).unwrap();
        });
        let mut out = Vec::new();
        push(&mut out, rx, None, false, || Ok(true)).unwrap();
        slow.join().unwrap();
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(lines, [r#"data: {"tasks":["a"]}"#, ": ping", ": ping", r#"data: {"tasks":["b"]}"#]);
    }

    /// 手机换网留下的旧订阅会被清掉，别的手机不受影响；总数也不会占满名额
    #[test]
    fn stale_watches_of_a_phone_give_way_to_new_ones() {
        let other = Watching::begin("test-other");
        let mut mine: Vec<_> = (1..MAX_WATCHES).map(|_| Watching::begin("test-me")).collect();
        assert!(mine.iter().all(Watching::current));
        // 正常结束的不占名额
        mine.pop();
        mine.push(Watching::begin("test-me"));
        assert!(mine.iter().all(Watching::current));
        mine.push(Watching::begin("test-me"));
        assert_eq!(mine.iter().map(Watching::current).collect::<Vec<_>>(), [&[false][..], &[true; MAX_WATCHES - 1]].concat());
        assert!(WATCHES.lock().unwrap().len() <= MAX_WATCHES && MAX_WATCHES + 2 < MAX_CLIENTS);
        assert!(other.current());
    }

    #[test]
    fn slow_parts_never_hold_up_the_first_screen() {
        static C: Mutex<Option<(Instant, u8)>> = Mutex::new(None);
        static B: AtomicBool = AtomicBool::new(false);
        let slow = |n: u8| move || { std::thread::sleep(Duration::from_millis(300)); n };
        let t = Instant::now();
        assert_eq!(behind(&C, &B, 0, slow(1)), None);
        assert_eq!(behind(&C, &B, 0, slow(9)), None);
        assert!(t.elapsed() < Duration::from_millis(150));
        std::thread::sleep(Duration::from_millis(500));
        // 过期了：先给上次的
        assert_eq!(behind(&C, &B, 0, slow(2)), Some(1));
    }

    #[test]
    fn list_shows_the_actual_question_instead_of_a_count() {
        assert_eq!(
            decision_preview("已完成。\n**要你做的**\n\n1. 请确认发布范围。").as_deref(),
            Some("1. 请确认发布范围。")
        );
        assert_eq!(
            decision_preview("**要你做的**：请核对截图").as_deref(),
            Some("请核对截图")
        );
    }

    /// 量手机打开一个任务时电脑这边每一步要多久：cargo test phone_open_time -- --ignored --nocapture
    #[test]
    #[ignore]
    fn phone_open_time() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = Arc::new(App { store, scanner: Default::default(), terminals: Default::default() });
        fn t<T>(n: &str, f: impl FnOnce() -> T) -> T { let a = Instant::now(); let r = f(); println!("{n:>16} {:?}", a.elapsed()); r }
        for round in 0..2 {
            println!("-- {round}");
            let ov = t("overview", || app.scanner.overview(&app.store));
            t("usage", || usage_soon(&app));
            t("prompts", quick_prompts_soon);
            let mut v: Vec<_> = ov.conversations.iter().filter(|c| c.host.is_none() && c.cli == "claude").filter_map(|c| Some((app.scanner.record_of(&app.store, &c.id)?.metadata().ok()?.len(), c.clone()))).collect();
            v.sort_by_key(|x| std::cmp::Reverse(x.0));
            let c = &v[0].1;
            t("detail", || app.scanner.detail_n(&app.store, &c.id, 60));
            t("prompt", || active_prompt_for(&app, &c.id, true));
            let s = t("slash", || cached_slash_commands(&c.cli, &c.cwd));
            println!("slash {} B, list tasks {} B", serde_json::to_string(&s).unwrap().len(), serde_json::to_string(&ov.conversations).unwrap().len());
            t("perm", || perm_of(&app, &c.id));
            t("review_off", || review_off(&app, &c.id));
        }
    }
}

#[cfg(test)]
mod phone_tls_tests {
    use super::*;

    fn id() -> (Vec<u8>, Vec<u8>) {
        let id = rcgen::generate_simple_self_signed(vec!["desktop.local".to_owned()]).unwrap();
        (id.cert.der().to_vec(), id.key_pair.serialize_der())
    }
    #[derive(Debug)]
    struct Me(Arc<rustls::sign::CertifiedKey>);
    impl rustls::client::ResolvesClientCert for Me {
        fn resolve(&self, _: &[&[u8]], _: &[rustls::SignatureScheme]) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(self.0.clone())
        }
        fn has_certs(&self) -> bool {
            true
        }
    }
    /// 真握一次手：me 是手机的证书和私钥；回来的是电脑看到的指纹
    fn shake(me: Option<(Vec<u8>, Vec<u8>)>) -> Result<Option<String>, String> {
        let (c, k) = id();
        let conf = server_config(c.clone(), k).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut roots = RootCertStore::empty();
            roots.add(CertificateDer::from(c)).unwrap();
            let b = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots);
            let cfg = match me {
                Some((c, k)) => {
                    // 不检查证书和私钥配不配：要能装成「拿着别人的证书」
                    let k = rustls::crypto::ring::sign::any_supported_type(&PrivatePkcs8KeyDer::from(k).into()).unwrap();
                    b.with_client_cert_resolver(Arc::new(Me(Arc::new(rustls::sign::CertifiedKey::new(vec![CertificateDer::from(c)], k)))))
                }
                None => b.with_no_client_auth(),
            };
            let mut s = StreamOwned::new(ClientConnection::new(Arc::new(cfg), "desktop.local".try_into().unwrap()).unwrap(), TcpStream::connect(addr).unwrap());
            s.write_all(b"hi\n").map_err(err)?;
            let mut line = String::new();
            BufReader::new(&mut s).read_line(&mut line).map_err(err)?;
            Ok::<_, String>(())
        });
        let mut s = StreamOwned::new(ServerConnection::new(conf).unwrap(), l.accept().unwrap().0);
        let mut line = String::new();
        let r = BufReader::new(&mut s).read_line(&mut line).map_err(err).map(|_| s.conn.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c)));
        let _ = s.write_all(b"ok\n");
        drop(s);
        let _ = t.join();
        r
    }

    #[test]
    fn a_phone_proves_who_it_is() {
        let me = id();
        let fp = fingerprint(&me.0);
        assert_eq!(shake(Some(me.clone())), Ok(Some(fp)));
        assert_eq!(shake(None), Ok(None));
        // 拿着别人的证书、没有它的私钥：握手就过不去
        assert!(shake(Some((me.0, id().1))).is_err());
    }

    /// 给真手机连的：cargo test real_phone -- --ignored --nocapture；证书写到 $YADE_T/cert.b64
    #[test]
    #[ignore]
    fn real_phone() {
        use base64::Engine;
        let (c, k) = id();
        std::fs::write(std::env::var("YADE_T").unwrap() + "/cert.b64", base64::engine::general_purpose::STANDARD.encode(&c)).unwrap();
        let conf = server_config(c, k).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:8931").unwrap();
        for _ in 0..std::env::var("YADE_N").unwrap().parse().unwrap() {
            let mut s = StreamOwned::new(ServerConnection::new(conf.clone()).unwrap(), l.accept().unwrap().0);
            let mut line = String::new();
            let r = BufReader::new(&mut s).read_line(&mut line);
            println!("得到 {:?} {:?} {:?} {:?}", r, line, s.conn.protocol_version(), s.conn.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c)));
            let _ = s.write_all(b"ok\n");
            s.conn.send_close_notify();
            let _ = s.flush();
        }
    }
}
