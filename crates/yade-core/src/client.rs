//! 连 daemon 的客户端（CLI 和 App 共用）。
use crate::paths;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub fn call(method: &str, params: Value) -> Result<Value> {
    let mut s = UnixStream::connect(paths::sock_path()).map_err(|_| anyhow!("daemon 没在运行"))?;
    s.set_read_timeout(Some(Duration::from_secs(120)))?;
    s.write_all(format!("{}\n", json!({"method": method, "params": params})).as_bytes())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    let v: Value = serde_json::from_str(&line)?;
    if v["ok"].as_bool() == Some(true) { Ok(v["result"].clone()) } else { bail!("{}", v["error"].as_str().unwrap_or("未知错误")) }
}

pub fn alive() -> bool { call("ping", json!({})).is_ok() }

/// 确保 daemon 在跑：没跑就以独立会话拉起 `<exe> daemon run`，最多等 5 秒。
pub fn ensure_daemon(exe: &std::path::Path) -> Result<()> {
    if alive() { return Ok(()); }
    use std::os::unix::process::CommandExt;
    paths::ensure()?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(paths::log_path())?;
    let mut c = std::process::Command::new(exe);
    c.args(["daemon", "run"]).stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log);
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }); }
    c.spawn()?;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if alive() { return Ok(()); }
    }
    bail!("daemon 没能启动，看 {}", paths::log_path().display())
}
