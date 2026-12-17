//! daemon：唯一写数据库的进程。unix socket 按行收发 JSON：{"method":..,"params":..} → {"ok":true,"result":..} / {"ok":false,"error":..}
use crate::{db, engine, paths, rpc};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};

pub fn log(msg: &str) {
    let line = format!("[{}] {msg}\n", crate::util::now());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(paths::log_path()) {
        let _ = f.write_all(line.as_bytes());
    }
}

pub fn run() -> Result<()> {
    paths::ensure()?;
    let sock = paths::sock_path();
    if UnixStream::connect(&sock).is_ok() {
        anyhow::bail!("daemon 已经在运行（{}）", sock.display());
    }
    let _ = std::fs::remove_file(&sock);
    let conn = db::open(&paths::db_path())?;
    rpc::ensure_presets(&conn)?;
    let conn = Arc::new(Mutex::new(conn));
    let listener = UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;
    log(&format!("daemon 启动 pid={}", std::process::id()));

    // 调度线程：每秒推进一次。重启后靠数据库里的状态接着跑。
    let c2 = conn.clone();
    std::thread::spawn(move || loop {
        {
            let c = c2.lock().unwrap();
            if let Err(e) = engine::tick(&c) { log(&format!("tick 出错：{e}")); }
        }
        std::thread::sleep(std::time::Duration::from_millis(1000));
    });

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let c = conn.clone();
        std::thread::spawn(move || { let _ = serve(stream, c); });
    }
    Ok(())
}

fn serve(stream: UnixStream, conn: Arc<Mutex<Connection>>) -> Result<()> {
    // 只接受同一用户的连接
    let uid = unsafe { libc::getuid() };
    let mut peer_uid: libc::uid_t = 0;
    let mut peer_gid: libc::gid_t = 0;
    let rc = unsafe { libc::getpeereid(std::os::unix::io::AsRawFd::as_raw_fd(&stream), &mut peer_uid, &mut peer_gid) };
    if rc != 0 || peer_uid != uid { return Ok(()); }
    let mut w = stream.try_clone()?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() { continue; }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(req) => {
                let method = req.get("method").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let r = { let c = conn.lock().unwrap(); rpc::handle(&c, &method, &params) };
                match r {
                    Ok(v) => {
                        if method.starts_with("task.") || method.starts_with("decision.") || method == "feishu.ingest" {
                            let c = conn.lock().unwrap();
                            let _ = engine::tick(&c);
                        }
                        json!({"ok": true, "result": v})
                    }
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            Err(e) => json!({"ok": false, "error": format!("请求不是 JSON：{e}")}),
        };
        w.write_all(format!("{resp}\n").as_bytes())?;
    }
    Ok(())
}
