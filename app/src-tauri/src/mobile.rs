//! Mac 主动连接杭州中转，公网只传输手机到 Mac 的 TLS 流量。
use super::*;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

static SERVICE: Mutex<Option<Arc<Service>>> = Mutex::new(None);

struct Access {
    password: String,
    token: String,
    attempts: u8,
    reset: Instant,
}

impl Access {
    fn login(&mut self, password: &str) -> Result<Value, String> {
        let now = Instant::now();
        if now >= self.reset {
            self.attempts = 0;
            self.reset = now + Duration::from_secs(60);
        }
        if self.attempts >= 8 {
            return Err("登录尝试过多，请稍后再试".into());
        }
        if password != self.password {
            self.attempts += 1;
            return Err("登录密码不正确".into());
        }
        self.attempts = 0;
        Ok(json!({"token":self.token}))
    }

    fn authorized(&self, header: &str) -> bool {
        header.strip_prefix("Bearer ") == Some(self.token.as_str())
    }
}

struct Service {
    access: Mutex<Access>,
    stopped: AtomicBool,
    clients: AtomicUsize,
    connected: AtomicBool,
}

// SSH 子进程通过管道感知桌面进程退出。电脑意外结束后不会留下长期占用转发端口的连接。
fn relay(service: Arc<Service>, port: u16) {
    let directory = yade_core::store::workspace_root().join("mobile");
    let known_hosts = format!(
        "UserKnownHostsFile={}",
        directory.join("relay_known_hosts").display()
    );
    while !service.stopped.load(Ordering::Acquire) {
        let forward = format!("127.0.0.1:47891:127.0.0.1:{port}");
        let child = Command::new("/usr/bin/ssh")
            .arg("-i")
            .arg(directory.join("relay_ed25519"))
            .args([
                "-T",
                "-J",
                "bastion-115",
                "-oIdentitiesOnly=yes",
                "-o",
                &known_hosts,
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                "-oExitOnForwardFailure=yes",
                "-oConnectTimeout=8",
                "-oServerAliveInterval=15",
                "-oServerAliveCountMax=3",
                "-oControlMaster=no",
                "-oControlPath=none",
                "-oForwardAgent=no",
                "-R",
                &forward,
                "ade-relay@172.31.221.185",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            let mut ready = [0; 5];
            if child.stdout.take().unwrap().read_exact(&mut ready).is_ok() && &ready == b"ready" {
                service.connected.store(true, Ordering::Release);
                while !service.stopped.load(Ordering::Acquire)
                    && matches!(child.try_wait(), Ok(None))
                {
                    std::thread::sleep(Duration::from_millis(350));
                }
            }
            service.connected.store(false, Ordering::Release);
            let _ = child.kill();
            let _ = child.wait();
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn tls_config() -> Result<Arc<ServerConfig>, String> {
    let root = yade_core::store::workspace_root().join("mobile");
    let cert = std::fs::read(root.join("host.der")).map_err(|_| "请先准备本机移动端证书")?;
    let key = std::fs::read(root.join("host.key")).map_err(err)?;
    let builder =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(err)?;
    let config = builder
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert)],
            PrivatePkcs8KeyDer::from(key).into(),
        )
        .map_err(err)?;
    Ok(Arc::new(config))
}

fn start(handle: tauri::AppHandle, app: Shared) -> Result<Arc<Service>, String> {
    let tls = tls_config()?;
    let root = yade_core::store::workspace_root().join("mobile");
    let read = |name: &str| -> Result<String, String> {
        let text = std::fs::read_to_string(root.join(name)).map_err(err)?;
        if text.trim().len() < 20 {
            return Err("缺少有效的移动端登录配置".into());
        }
        Ok(text.trim().to_owned())
    };
    let access = Access {
        password: read("login.txt")?,
        token: read("session")?,
        attempts: 0,
        reset: Instant::now(),
    };
    let service = Arc::new(Service {
        access: Mutex::new(access),
        stopped: AtomicBool::new(false),
        clients: AtomicUsize::new(0),
        connected: AtomicBool::new(false),
    });
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(err)?;
    listener.set_nonblocking(true).map_err(err)?;
    let port = listener.local_addr().map_err(err)?.port();
    let link = service.clone();
    std::thread::spawn(move || relay(link, port));
    let svc = service.clone();
    std::thread::spawn(move || {
        while !svc.stopped.load(Ordering::Acquire) {
            if let Ok((socket, _)) = listener.accept() {
                if svc.clients.load(Ordering::Relaxed) >= 6 {
                    continue;
                }
                svc.clients.fetch_add(1, Ordering::Relaxed);
                let (svc, tls, app, handle) =
                    (svc.clone(), tls.clone(), app.clone(), handle.clone());
                std::thread::spawn(move || {
                    let _ = respond(socket, tls, &svc, &handle, &app);
                    svc.clients.fetch_sub(1, Ordering::Relaxed);
                });
            } else {
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    });
    Ok(service)
}

#[tauri::command]
pub(super) fn mobile_access(
    handle: tauri::AppHandle,
    app: State<'_, Shared>,
    action: String,
) -> Result<Value, String> {
    let mut slot = SERVICE.lock().map_err(err)?;
    if action == "stop" {
        app.store.set_setting("mobile-disabled", "1").map_err(err)?;
        if let Some(old) = slot.take() {
            old.stopped.store(true, Ordering::Release);
        }
    } else if action == "start"
        || (action == "boot" && app.store.setting("mobile-disabled").as_deref() != Some("1"))
    {
        if slot.is_none() {
            *slot = Some(start(handle, app.inner().clone())?);
            if action == "start" {
                app.store.set_setting("mobile-disabled", "0").map_err(err)?;
            }
        }
    }
    Ok(
        json!({"enabled":slot.is_some(),"online":slot.as_ref().is_some_and(|s|s.connected.load(Ordering::Acquire))}),
    )
}

fn respond(
    socket: TcpStream,
    tls: Arc<ServerConfig>,
    svc: &Service,
    handle: &tauri::AppHandle,
    app: &App,
) -> anyhow::Result<()> {
    // macOS 会把监听器的非阻塞标志传给已接受的连接。TLS 握手需要等待下一帧。
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(6)))?;
    socket.set_write_timeout(Some(Duration::from_secs(6)))?;
    let mut stream = StreamOwned::new(ServerConnection::new(tls)?, socket);
    let mut buf = [0u8; 32 * 1024];
    let mut used = 0;
    let (offset, length, auth) = loop {
        let n = stream.read(&mut buf[used..])?;
        if n == 0 {
            return Ok(());
        }
        used += n;
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut headers);
        if let httparse::Status::Complete(offset) = req.parse(&buf[..used])? {
            anyhow::ensure!(req.method == Some("POST") && req.path == Some("/mobile"));
            let header = |name: &str| {
                req.headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case(name))
                    .and_then(|h| std::str::from_utf8(h.value).ok())
                    .unwrap_or("")
            };
            anyhow::ensure!(
                header("Content-Type").starts_with("application/json")
                    && header("Origin").is_empty()
            );
            let length = header("Content-Length").parse::<usize>()?;
            anyhow::ensure!(length <= buf.len() - offset);
            break (offset, length, header("Authorization").to_owned());
        }
    };
    if used < offset + length {
        stream.read_exact(&mut buf[used..offset + length])?;
    }
    let req: Value = serde_json::from_slice(&buf[offset..offset + length])?;
    anyhow::ensure!(!svc.stopped.load(Ordering::Acquire));
    let result = {
        let mut access = svc.access.lock().unwrap();
        if req["action"] == "login" {
            access.login(req["password"].as_str().unwrap_or(""))
        } else if !access.authorized(&auth) {
            Err("请重新登录".to_owned())
        } else {
            drop(access);
            dispatch(handle, app, &req)
        }
    };
    let body = result.unwrap_or_else(|e| json!({"error":e})).to_string();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body)?;
    stream.flush()?;
    Ok(())
}

fn decision_preview(text: &str) -> Option<String> {
    let lines: Vec<_> = text.lines().collect();
    let header = lines.iter().rposition(|line| {
        let line = line.trim_start_matches([' ', '*', '#']).to_lowercase();
        [
            "要你做的",
            "需要你的",
            "需要你做的",
            "需要你定的",
            "要你定的",
            "for you",
            "your turn",
            "what i need from you",
        ]
        .iter()
        .any(|heading| line.starts_with(heading))
    })?;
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

fn dispatch(handle: &tauri::AppHandle, app: &App, req: &Value) -> Result<Value, String> {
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
                    d.messages
                        .last()
                        .filter(|m| m.role == "assistant")
                        .and_then(|m| decision_preview(&m.text))
                }) {
                    c.attention = Some(line);
                }
            }
        }
        let moved = app.store.settings_with_prefix("moved-to:");
        let tasks: Vec<_> = ov.conversations.iter().filter(|c| !c.archived && !moved.iter().any(|(k,_)| k == &c.id))
            .map(|c| json!({"id":c.id,"project":c.project,"title":c.title,"status":c.status,"attention":c.attention,
                "lastAt":c.last_at,"tags":c.tags,"parent":c.parent,"role":c.role,"cli":c.cli,"model":c.model,
                "terminal":c.terminal,"jobs":c.jobs.len()})).collect();
        let projects: Vec<_> = ov
            .projects
            .iter()
            .map(|p| json!({"id":p.id,"name":p.name}))
            .collect();
        return Ok(json!({"projects":projects,"tasks":tasks}));
    }
    if action == "detail" {
        let d = app.scanner.detail(&app.store, id).ok_or("没有找到任务")?;
        return Ok(
            json!({"messages":d.messages,"menu":in_menu(app,id) || asking_now(app,id).is_some()}),
        );
    }
    if !matches!(action, "send" | "create" | "tags") {
        return Err("不支持的操作".into());
    }
    let request =
        Uuid::parse_str(req["requestId"].as_str().unwrap_or("")).map_err(|_| "缺少请求编号")?;
    // 在写终端前落盘。若进程中断导致结果未知，重试只返回状态，不冒险再打一次。
    static WRITE: Mutex<()> = Mutex::new(());
    let _guard = WRITE.lock().map_err(err)?;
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
    Ok(result)
}

fn mutate(
    handle: &tauri::AppHandle,
    app: &App,
    action: &str,
    id: &str,
    req: &Value,
) -> Result<Value, String> {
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
    let detail = app.scanner.detail(&app.store, id).ok_or("任务已关闭")?;
    let last = detail.messages.last().map_or(0, |m| m.at);
    if req["lastAt"].as_i64() != Some(last) {
        return Err("电脑会话有更新，请核对后重新发送".into());
    }
    if app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
        send_to_live_task(app, id.to_string(), text.to_owned())?;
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

    #[test]
    fn password_and_token_are_not_interchangeable() {
        let mut a = Access {
            password: Uuid::new_v4().to_string(),
            token: Uuid::new_v4().to_string(),
            attempts: 0,
            reset: Instant::now(),
        };
        assert!(!a.authorized(&format!("Bearer {}", a.password)));
        let token = a.login(&a.password.clone()).unwrap();
        assert!(a.authorized(&format!("Bearer {}", token["token"].as_str().unwrap())));
        for _ in 0..8 {
            assert!(a.login("invalid").is_err());
        }
        assert!(a.login(&a.password.clone()).is_err());
        a.reset = Instant::now();
        assert!(a.login(&a.password.clone()).is_ok());
    }
}
