//! ADE 自己的更新：定时看官网上的版本说明，有新的就在左栏提示，点了下载、校验、换掉、重开。
//!
//! - 版本说明带签名（私钥只在发布的人手里）：网站或中间线路被改了也装不进别的东西；包再按说明里的 sha256 核对。
//! - 自己签名装的也能更新：换上官网的包时沿用原来的标识和签名，麦克风、钥匙串这些授权不用重点。
//! - 手机连不上下载地址时，由这台电脑代下，一段一段传过去。

use base64::Engine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::Emitter;

const PUBKEY: &str = "PpsJ25DZMO/76rejfHbcLRxHemnT02nOh1zd0AL3wBo=";
const FEEDS: [&str; 2] = [
    "https://zhouxichao-auroramob.github.io/yolo-ade/latest.json",
    "https://github.com/zhouxichao-auroramob/yolo-ade/releases/latest/download/latest.json",
];
const PUBLIC_ID: &str = "dev.yoloade.app";

#[derive(Default)]
struct State {
    /// 核对过签名的版本说明
    feed: Option<Value>,
    /// 空 = 没在更新 | downloading | installing | failed
    phase: &'static str,
    pct: u32,
    error: String,
}
static STATE: Mutex<State> = Mutex::new(State { feed: None, phase: "", pct: 0, error: String::new() });

fn dir() -> PathBuf {
    let d = yade_core::store::workspace_root().join("update");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn nums(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split('.').map(|x| x.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect()
}

fn newer(a: &str, than: &str) -> bool {
    nums(a) > nums(than)
}

fn open_feed(raw: &str, pubkey: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let payload = v["payload"].as_str()?;
    let sig = base64::engine::general_purpose::STANDARD.decode(v["sig"].as_str()?).ok()?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, pubkey).verify(payload.as_bytes(), &sig).ok()?;
    serde_json::from_str(payload).ok()
}

/// 系统代理、直连、终端里的代理，挨个试（国内直连 GitHub 经常不通）
pub(crate) fn routes() -> Vec<(&'static str, Option<String>)> {
    let sys = Command::new("/usr/sbin/scutil").arg("--proxy").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let mut proxies: Vec<String> = system_proxy(&sys).into_iter().collect();
    proxies.extend(pac_url(&sys).and_then(|u| Command::new("/usr/bin/curl").args(["-fsSL", "--noproxy", "*", "--max-time", "3", u]).output().ok()).map(|o| pac_proxies(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default());
    let mut out: Vec<_> = proxies.into_iter().map(|p| ("proxy", Some(p))).collect();
    out.push(("direct", None));
    out.push(("shell", None));
    out
}

fn setting<'a>(scutil: &'a str, key: &str) -> Option<&'a str> {
    scutil.lines().find_map(|l| l.trim().strip_prefix(key)?.trim().strip_prefix(':').map(str::trim))
}

/// 系统设置里手动填的代理
fn system_proxy(scutil: &str) -> Option<String> {
    let of = |kind: &str, scheme: &str| (setting(scutil, &format!("{kind}Enable"))? == "1").then(|| Some(format!("{scheme}://{}:{}", setting(scutil, &format!("{kind}Proxy"))?, setting(scutil, &format!("{kind}Port"))?)))?;
    of("HTTPS", "http").or_else(|| of("SOCKS", "socks5h"))
}

/// 系统设置里的「自动代理配置」
fn pac_url(scutil: &str) -> Option<&str> {
    (setting(scutil, "ProxyAutoConfigEnable")? == "1").then(|| setting(scutil, "ProxyAutoConfigURLString"))?
}

/// 自动配置脚本里写到的代理，按出现的顺序，最多 3 个。不执行脚本：哪个能用，下载时自然试得出来
fn pac_proxies(script: &str) -> Vec<String> {
    let words: Vec<&str> = script.split(|c: char| c.is_whitespace() || "\"';,()".contains(c)).filter(|w| !w.is_empty()).collect();
    let mut out = vec![];
    for w in words.windows(2) {
        let scheme = match w[0] {
            "PROXY" | "HTTP" => "http",
            "HTTPS" => "https",
            "SOCKS" | "SOCKS5" => "socks5h",
            _ => continue,
        };
        let p = format!("{scheme}://{}", w[1]);
        let port = w[1].rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok());
        if port && !out.contains(&p) && out.len() < 3 {
            out.push(p);
        }
    }
    out
}

/// 接着已有的部分下
const RESUME: [&str; 2] = ["-C", "-"];
/// 连续 6 秒低于 200KB/s 就换下一条线路
const PICKY: [&str; 4] = ["--speed-limit", "200000", "--speed-time", "6"];

fn curl(route: &(&str, Option<String>), url: &str, to: &Path, secs: u32, more: &[&str]) -> Option<std::process::Child> {
    // 太慢的线路（30 秒里平均不到 20KB/s）就换下一条
    let args = ["-fsSL", "--proto", "=https", "--connect-timeout", "10", "--speed-limit", "20000", "--speed-time", "30", "--max-time"];
    let mut c = if route.0 == "shell" {
        let mut c = Command::new("/bin/zsh");
        c.args(["-l", "-i", "-c", r#"exec /usr/bin/curl "$@""#, "curl"]);
        c
    } else {
        let mut c = Command::new("/usr/bin/curl");
        for k in ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"] {
            c.env_remove(k);
        }
        if let Some(p) = &route.1 {
            c.args(["-x", p]);
        }
        c
    };
    use std::process::Stdio;
    c.args(args).arg(secs.to_string()).args(more).arg("-o").arg(to).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

/// 下一个小文件：几条线路挨个试
pub(crate) fn small_file(url: &str, to: &Path, secs: u32) -> bool {
    routes().iter().any(|r| curl(r, url, to, secs, &[]).and_then(|mut c| c.wait().ok()).is_some_and(|s| s.success()))
}

fn check() -> Result<(), String> {
    let key = base64::engine::general_purpose::STANDARD.decode(PUBKEY).map_err(|e| e.to_string())?;
    let tmp = dir().join("latest.json.part");
    for r in routes() {
        for url in FEEDS {
            let _ = std::fs::remove_file(&tmp);
            let ok = curl(&r, url, &tmp, 25, &[]).and_then(|mut c| c.wait().ok()).is_some_and(|s| s.success());
            if let Some(v) = ok.then(|| std::fs::read_to_string(&tmp).ok()).flatten().and_then(|t| open_feed(&t, &key)) {
                STATE.lock().unwrap().feed = Some(v);
                return Ok(());
            }
        }
    }
    Err("没连上更新地址，稍后会再试".into())
}

fn sha256(p: &Path) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut c = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        c.update(&buf[..n]);
    }
    Some(c.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// 下好、核对过的文件。已经下过的直接用
fn fetch(part: &Value, name: &str, progress: impl Fn(u32)) -> Result<PathBuf, String> {
    // url 在官网上，mirror 在 GitHub Releases：国内直连 GitHub 经常下不动，哪个通用哪个
    let urls: Vec<&str> = [&part["url"], &part["mirror"]].iter().filter_map(|u| u.as_str()).filter(|u| u.starts_with("https://")).collect();
    let (sum, size) = (part["sha256"].as_str().unwrap_or(""), part["size"].as_u64().unwrap_or(0));
    if urls.is_empty() || sum.len() != 64 {
        return Err("更新说明不完整".into());
    }
    let out = dir().join(name);
    if sha256(&out).as_deref() == Some(sum) {
        return Ok(out);
    }
    // 上次没下完的留着接着下；别的版本没下完的删掉
    let tmp = dir().join(format!("{name}.{}.part", &sum[..12]));
    for p in std::fs::read_dir(dir()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| *p != tmp) {
        if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{name}.")) && n.to_string_lossy().ends_with("part")) {
            let _ = std::fs::remove_file(p);
        }
    }
    let len = || tmp.metadata().map_or(0, |m| m.len());
    let routes = routes();
    let mut ways: Vec<_> = urls.iter().flat_map(|u| routes.iter().map(move |r| (*u, r, 0))).collect();
    // 第一轮挑快的；都不快，第二轮从刚才最快的开始，能下动就行
    for picky in [true, false] {
        for (url, r, speed) in &mut ways {
            let more = [&RESUME[..], if picky { &PICKY } else { &[] }].concat();
            let (from, began) = (len(), Instant::now());
            let Some(mut c) = curl(r, url, &tmp, 1200, &more) else { continue };
            while let Ok(None) = c.try_wait() {
                progress((len() * 100 / size.max(1)).min(99) as u32);
                std::thread::sleep(Duration::from_millis(400));
            }
            let _ = c.kill();
            let whole = c.wait().is_ok_and(|s| s.success());
            *speed = len().saturating_sub(from) * 1000 / (began.elapsed().as_millis() as u64).max(1);
            if !whole && len() < size {
                continue;
            }
            if sha256(&tmp).as_deref() == Some(sum) {
                std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
                return Ok(out);
            }
            // 下完了却对不上：这个地址放的是别的文件，别接着它往下拼
            let _ = std::fs::remove_file(&tmp);
        }
        ways.sort_by_key(|w| std::cmp::Reverse(w.2));
    }
    Err("没下载下来：网络不通，或者文件不完整".into())
}

/// 正在跑的这个 .app
fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let b = exe.parent()?.parent()?.parent()?.to_path_buf();
    b.extension().is_some_and(|e| e == "app").then_some(b)
}

fn ok(c: &mut Command) -> bool {
    c.output().is_ok_and(|o| o.status.success())
}

fn plist(app: &Path, key: &str) -> String {
    Command::new("/usr/bin/plutil").args(["-extract", key, "raw", "-o", "-"]).arg(app.join("Contents/Info.plist")).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// 从安装包里取出新的 App，核对是同一个 App、版本对、没坏，放到旧的旁边等着换
fn unpack(dmg: &Path, app: &Path, version: &str) -> Result<PathBuf, String> {
    let mnt = dir().join("mnt");
    let _ = ok(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mnt));
    std::fs::create_dir_all(&mnt).map_err(|e| e.to_string())?;
    if !ok(Command::new("/usr/bin/hdiutil").args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"]).arg(&mnt).arg(dmg)) {
        return Err("安装包打不开".into());
    }
    let from = mnt.join("YOLO ADE.app");
    let next = app.with_file_name(".YOLO ADE.next.app");
    let _ = std::fs::remove_dir_all(&next);
    let copied = ok(Command::new("/usr/bin/ditto").arg(&from).arg(&next));
    let _ = ok(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mnt));
    let good = copied && plist(&next, "CFBundleIdentifier") == PUBLIC_ID && plist(&next, "CFBundleShortVersionString") == version && ok(Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep"]).arg(&next));
    if !good {
        let _ = std::fs::remove_dir_all(&next);
        return Err(if copied { "安装包核对不过，没有装".into() } else { "没有权限换掉「应用程序」里的 ADE，请到官网下载后自己拖进去".into() });
    }
    keep_identity(app, &next);
    Ok(next)
}

/// 正在用的是自己签名的：新的也换成同一个标识、同一张证书，macOS 才认它是原来那个 App。
/// 证书不在这台电脑上就用官网包原样的
fn keep_identity(app: &Path, next: &Path) {
    let tmp = dir().join("sign");
    let _ = std::fs::remove_dir_all(&tmp);
    if std::fs::create_dir_all(&tmp).is_err() || !ok(Command::new("/usr/bin/codesign").current_dir(&tmp).args(["-d", "--extract-certificates"]).arg(app)) {
        return;
    }
    // 官网包是临时签名，没有证书
    let Ok(cert) = std::fs::read(tmp.join("codesign0")) else { return };
    let sha: String = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &cert).as_ref().iter().map(|b| format!("{b:02X}")).collect();
    let (mine, id) = (tmp.join("YOLO ADE.app"), plist(app, "CFBundleIdentifier"));
    if id.is_empty() || !ok(Command::new("/usr/bin/ditto").arg(next).arg(&mine)) {
        return;
    }
    let sign = |what: &Path, bin: &Path| {
        let ent = tmp.join("ent.plist");
        let _ = std::fs::remove_file(&ent);
        let _ = ok(Command::new("/usr/bin/codesign").args(["-d", "--xml", "--entitlements"]).arg(&ent).arg(bin));
        let mut c = Command::new("/usr/bin/codesign");
        c.args(["--force", "--options", "runtime", "-s", &sha]);
        if ent.metadata().is_ok_and(|m| m.len() > 0) {
            c.arg("--entitlements").arg(&ent);
        }
        ok(c.arg(what))
    };
    // 里面带的小工具先签，再签外面
    let bins = mine.join("Contents/MacOS");
    let main = plist(&mine, "CFBundleExecutable");
    let inner = std::fs::read_dir(&bins).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| !p.ends_with(&main)).all(|p| sign(&p, &p));
    let done = inner
        && ok(Command::new("/usr/bin/plutil").args(["-replace", "CFBundleIdentifier", "-string", &id]).arg(mine.join("Contents/Info.plist")))
        && sign(&mine, &bins.join(&main))
        && ok(Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep"]).arg(&mine));
    if done && std::fs::remove_dir_all(next).is_ok() {
        let _ = ok(Command::new("/usr/bin/ditto").arg(&mine).arg(next));
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 等 ADE 退干净再换；换不成就把旧的放回去。最后都重新打开
const SWAP: &str = r#"
i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 120 ]; do sleep 0.5; i=$((i+1)); done
kill -0 "$1" 2>/dev/null && exit 1
old="$(dirname "$2")/.YOLO ADE.old.app"; rm -rf "$old"
if mv "$2" "$old"; then
  if mv "$3" "$2"; then rm -rf "$old"; else mv "$old" "$2"; fi
fi
exec /usr/bin/open "$2"
"#;

fn install(h: &tauri::AppHandle) -> Result<(), String> {
    let app = bundle().ok_or("找不到 ADE 自己在哪")?;
    if app.starts_with("/Volumes") || app.to_string_lossy().contains("/AppTranslocation/") {
        return Err("先把 ADE 拖进「应用程序」再更新".into());
    }
    let feed = STATE.lock().unwrap().feed.clone().ok_or("还没有新版")?;
    let version = feed["version"].as_str().unwrap_or("").to_string();
    let step = |phase: &'static str, pct: u32| {
        {
            let mut s = STATE.lock().unwrap();
            (s.phase, s.pct) = (phase, pct);
        }
        let _ = h.emit("ade-update", ());
    };
    let dmg = fetch(&feed["mac"], "YOLO-ADE.dmg", |p| step("downloading", p))?;
    step("installing", 100);
    let next = unpack(&dmg, &app, &version)?;
    let _ = std::fs::remove_file(&dmg);
    let mut c = Command::new("/bin/sh");
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    c.env_clear().env("HOME", env("HOME")).env("USER", env("USER")).env("LOGNAME", env("LOGNAME")).env("LANG", "zh_CN.UTF-8").env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    use std::os::unix::process::CommandExt;
    c.args(["-c", SWAP, "ade-update"]).arg(std::process::id().to_string()).arg(&app).arg(&next).process_group(0).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c.spawn().map_err(|e| e.to_string())?;
    // 正常退出：会记下在跑的任务，重开后接上
    h.exit(0);
    Ok(())
}

fn offered() -> bool {
    // 开发时直接跑的没有 .app，不提示
    bundle().is_some()
}

pub fn start(h: tauri::AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(if option_env!("YADE_TEST_UPDATE").is_some() { 3 } else { 40 }));
        loop {
            let got = check().is_ok();
            let _ = h.emit("ade-update", ());
            // 只在验证「旧版能不能自己换成新版」时编进去
            if option_env!("YADE_TEST_UPDATE").is_some() {
                eprintln!("更新自测：{got} {:?}", install(&h));
            }
            // 说明只有几 KB：查得勤一点，发了新版很快就能看到
            std::thread::sleep(Duration::from_secs(600));
        }
    });
}

/// 现在用的和最新版之间跳过的那几版，各改了什么（本机自带的说明里没有）
fn between(feed: &Value, now: &str) -> Vec<Value> {
    feed["history"].as_array().into_iter().flatten().filter(|x| x["v"].as_str().is_some_and(|v| newer(v, now))).cloned().collect()
}

#[tauri::command]
pub fn ade_update(app: tauri::AppHandle) -> Value {
    let s = STATE.lock().unwrap();
    let now = app.package_info().version.to_string();
    let next = s.feed.as_ref().and_then(|f| f["version"].as_str()).filter(|v| offered() && newer(v, &now));
    json!({"now": now, "next": next, "notes": s.feed.as_ref().filter(|_| next.is_some()).map(|f| json!({"zh": f["notes"], "en": f["notes_en"]})), "phase": s.phase, "pct": s.pct, "error": s.error,
        "history": s.feed.as_ref().filter(|_| next.is_some()).map(|f| between(f, &now)).unwrap_or_default()})
}

#[tauri::command]
pub async fn ade_update_check(app: tauri::AppHandle) -> Result<Value, String> {
    crate::blocking(check).await??;
    let _ = app.emit("ade-update", ());
    Ok(ade_update(app))
}

#[tauri::command]
pub fn ade_update_install(app: tauri::AppHandle) -> Result<(), String> {
    if !offered() {
        return Err("现在不是从「应用程序」里打开的，更新不了".into());
    }
    {
        let mut s = STATE.lock().unwrap();
        if matches!(s.phase, "downloading" | "installing") {
            return Ok(());
        }
        (s.phase, s.pct, s.error) = ("downloading", 0, String::new());
    }
    let _ = app.emit("ade-update", ());
    std::thread::spawn(move || {
        if let Err(e) = install(&app) {
            let mut s = STATE.lock().unwrap();
            (s.phase, s.error) = ("failed", e);
            drop(s);
            let _ = app.emit("ade-update", ());
        }
    });
    Ok(())
}

/// 手机问：现在最新的安卓包是哪个
pub fn phone_info() -> Value {
    STATE.lock().unwrap().feed.as_ref().map(|f| f["android"].clone()).unwrap_or(Value::Null)
}

/// 手机直连下不动：这台电脑代下，一段一段给。还没下好时回 wait
pub fn phone_part(offset: u64) -> Result<Value, String> {
    use std::io::{Read, Seek, SeekFrom};
    static BUSY: Mutex<Option<Result<PathBuf, String>>> = Mutex::new(None);
    static RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::SeqCst;
    let part = phone_info();
    if part.is_null() {
        return Err("电脑也没连上更新地址".into());
    }
    let done = BUSY.lock().unwrap().clone();
    // 换过新版、上次没下成：从头来（只在手机从头要的时候）
    let file = match done {
        Some(Ok(p)) if offset > 0 || sha256(&p).as_deref() == part["sha256"].as_str() => p,
        Some(Err(e)) if !RUN.load(SeqCst) => {
            *BUSY.lock().unwrap() = None;
            return Err(e);
        }
        _ => {
            if !RUN.swap(true, SeqCst) {
                std::thread::spawn(move || {
                    let r = fetch(&part, "YOLO-ADE.apk", |_| {});
                    *BUSY.lock().unwrap() = Some(r);
                    RUN.store(false, SeqCst);
                });
            }
            return Ok(json!({"wait": true}));
        }
    };
    let mut f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut buf = vec![];
    f.take(1 << 20).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(json!({"data": base64::engine::general_purpose::STANDARD.encode(buf)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn skipped_versions_are_listed_too() {
        let f = json!({"version": "0.2.67", "history": [{"v": "0.2.66"}, {"v": "0.2.65"}, {"v": "0.2.9"}]});
        assert_eq!(between(&f, "0.2.65"), vec![json!({"v": "0.2.66"})]);
        assert!(between(&json!({}), "0.2.65").is_empty());
    }

    #[test]
    fn only_a_signed_feed_with_a_higher_version_counts() {
        assert!(newer("0.2.1", "0.2.0") && newer("0.10.0", "0.9.9") && newer("1.0.0", "0.99.0"));
        assert!(!newer("0.2.0", "0.2.0") && !newer("0.1.9", "0.2.0"));
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let p = r#"{"version":"9.0.0"}"#;
        let sig = base64::engine::general_purpose::STANDARD.encode(k.sign(p.as_bytes()));
        let key = k.public_key().as_ref();
        assert_eq!(open_feed(&json!({"payload": p, "sig": sig}).to_string(), key).unwrap()["version"], "9.0.0");
        // 内容被改过、换了别人的钥匙：不认
        assert!(open_feed(&json!({"payload": p.replace('9', "8"), "sig": sig}).to_string(), key).is_none());
        assert!(open_feed(&json!({"payload": p, "sig": sig}).to_string(), &[1; 32]).is_none());
    }

    #[test]
    fn reads_the_system_proxy() {
        let t = "<dictionary> {\n  HTTPSEnable : 1\n  HTTPSPort : 7890\n  HTTPSProxy : 127.0.0.1\n}";
        assert_eq!(system_proxy(t).as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(system_proxy(&t.replace("Enable : 1", "Enable : 0")), None);
        assert_eq!(system_proxy(""), None);
        assert_eq!(system_proxy("SOCKSEnable : 1\nSOCKSPort : 1080\nSOCKSProxy : 127.0.0.1").as_deref(), Some("socks5h://127.0.0.1:1080"));
    }

    #[test]
    fn reads_the_automatic_proxy_setting() {
        let t = "  ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://127.0.0.1:8070/proxy.pac\n";
        assert_eq!(pac_url(t), Some("http://127.0.0.1:8070/proxy.pac"));
        assert_eq!(pac_url(&t.replace("Enable : 1", "Enable : 0")), None);
        let js = r#"function FindProxyForURL(url, host) { // PROXY goes here
            var proxy = "SOCKS5 127.0.0.1:1080; PROXY 127.0.0.1:8001"; if (x) return 'PROXY 127.0.0.1:8001'; return "DIRECT"; }"#;
        assert_eq!(pac_proxies(js), ["socks5h://127.0.0.1:1080", "http://127.0.0.1:8001"]);
        assert!(pac_proxies("<html>404</html>").is_empty());
    }

    #[test]
    fn swap_puts_the_new_app_in_place_and_keeps_the_old_one_on_failure() {
        let d = std::env::temp_dir().join(format!("ade-swap-{}", uuid::Uuid::new_v4()));
        let sh = SWAP.replace("exec /usr/bin/open", "exec /usr/bin/true");
        let (app, next) = (d.join("YOLO ADE.app"), d.join(".YOLO ADE.next.app"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&next).unwrap();
        std::fs::write(app.join("v"), "old").unwrap();
        std::fs::write(next.join("v"), "new").unwrap();
        let run = || ok(Command::new("/bin/sh").args(["-c", &sh, "t", "999999"]).arg(&app).arg(&next));
        assert!(run());
        assert_eq!(std::fs::read_to_string(app.join("v")).unwrap(), "new");
        // 新的不见了：旧的放回去
        assert!(run());
        assert_eq!(std::fs::read_to_string(app.join("v")).unwrap(), "new");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 要联网，平时不跑：第一个地址给的是别的文件，换到第二个仍然下得对
    #[test]
    #[ignore]
    fn fetches_from_the_next_address() {
        let name = format!("test-{}", uuid::Uuid::new_v4());
        let page = dir().join(format!("{name}-page"));
        let site = FEEDS[0].replace("latest.json", "index.html");
        assert!(small_file(&site, &page, 60));
        let want = std::fs::read(&page).unwrap();
        let sum = sha256(&page).unwrap();
        // 上次下到一半的接着下，别的版本的清掉
        let (half, old) = (dir().join(format!("{name}.{}.part", &sum[..12])), dir().join(format!("{name}.000000000000.part")));
        for url in [FEEDS[0], &site] {
            std::fs::write(&half, &want[..want.len() / 2]).unwrap();
            std::fs::write(&old, "x").unwrap();
            let out = fetch(&json!({"url": url, "mirror": site, "sha256": sum, "size": want.len()}), &name, |_| {}).unwrap();
            assert_eq!(std::fs::read(&out).unwrap(), want);
            assert!(!half.exists() && !old.exists());
            std::fs::remove_file(out).unwrap();
        }
        std::fs::remove_file(page).unwrap();
    }

    /// 要有真装着的自签版和一份官网包，平时不跑：YADE_OLD=…app YADE_NEXT=…app cargo test -- --ignored keeps_identity
    #[test]
    #[ignore]
    fn keeps_identity_of_a_self_signed_install() {
        let (old, next) = (PathBuf::from(std::env::var("YADE_OLD").unwrap()), PathBuf::from(std::env::var("YADE_NEXT").unwrap()));
        let req = |a: &Path| String::from_utf8_lossy(&Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(a).output().unwrap().stdout).to_string();
        let version = plist(&next, "CFBundleShortVersionString");
        assert_ne!(req(&old), req(&next));
        keep_identity(&old, &next);
        assert_eq!(req(&old), req(&next));
        assert_eq!(plist(&next, "CFBundleShortVersionString"), version);
        assert!(ok(Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep"]).arg(&next)));
    }
}
