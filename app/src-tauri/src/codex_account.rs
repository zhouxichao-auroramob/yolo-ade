//! Codex 账号上的免费重置次数（官方偶尔送的「Full reset」）：用 codex app-server 读、用。
//! 本机 codex 是 .zshrc 里的函数（先连代理），所以在登录交互 shell 里起；连上要几十秒，结果缓存一会儿。

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const TIMEOUT: Duration = Duration::from_secs(150);
/// 服务端额度多久重读一次（打开用量窗口、开着时每 2 分钟）
const FRESH_MS: i64 = 2 * 60_000;

static CACHE: Mutex<Option<(i64, Value)>> = Mutex::new(None);
/// 服务端此刻的额度（读的时间、各窗口）：比本地记录新就用它
static LIVE: Mutex<Option<(i64, Vec<yade_core::usage::Window>)>> = Mutex::new(None);

pub fn live() -> Option<(i64, Vec<yade_core::usage::Window>)> {
    LIVE.lock().unwrap().clone()
}

/// 读一次服务端额度：顺手记下此刻的用量和免费重置
fn read_limits() -> Result<Value, String> {
    let r = call("account/rateLimits/read", Value::Null)?;
    if let Some(rl) = r.get("rateLimits") {
        let w = yade_core::usage::parse_codex_live(rl);
        if !w.is_empty() {
            *LIVE.lock().unwrap() = Some((yade_core::now_ms(), w));
        }
    }
    let v = r.get("rateLimitResetCredits").cloned().unwrap_or(json!({"availableCount": 0, "credits": []}));
    *CACHE.lock().unwrap() = Some((yade_core::now_ms(), v.clone()));
    Ok(v)
}

/// 起一个 app-server，发一个请求，拿到回复就关掉
fn call(method: &str, params: Value) -> Result<Value, String> {
    let mut child = Command::new("/bin/zsh")
        .args(["-l", "-i", "-c", "codex app-server"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("起不来 codex：{e}"))?;
    let mut stdin = child.stdin.take().ok_or("codex 没有输入")?;
    let stdout = child.stdout.take().ok_or("codex 没有输出")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&l) {
                if v.get("id") == Some(&json!(2)) && tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let mut req = json!({"id": 2, "method": method});
    if !params.is_null() {
        req["params"] = params;
    }
    for m in [json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "yolo-ade", "version": env!("CARGO_PKG_VERSION")}}}), json!({"method": "initialized", "params": {}}), req] {
        writeln!(stdin, "{m}").map_err(|e| e.to_string())?;
    }
    let _ = stdin.flush();
    let started = Instant::now();
    let got = rx.recv_timeout(TIMEOUT.saturating_sub(started.elapsed()));
    let _ = child.kill();
    let _ = child.wait();
    let v = got.map_err(|_| "codex 没回（连不上？）".to_string())?;
    if let Some(e) = v.get("error") {
        return Err(e.get("message").and_then(Value::as_str).unwrap_or("codex 报错").to_string());
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

/// 还有几次免费重置：{availableCount, credits: [{id, title, expiresAt, ...}]}
#[tauri::command]
pub async fn codex_resets(force: bool) -> Result<Value, String> {
    if !force {
        if let Some((at, v)) = CACHE.lock().unwrap().clone() {
            if yade_core::now_ms() - at < FRESH_MS {
                return Ok(v);
            }
        }
    }
    tauri::async_runtime::spawn_blocking(read_limits).await.map_err(|e| e.to_string())?
}

/// 用掉一次：周额度清零。返回 reset（成功）/ nothingToReset / noCredit / alreadyRedeemed
#[tauri::command]
pub async fn codex_reset_use(credit_id: String) -> Result<String, String> {
    let key = uuid::Uuid::new_v4().to_string();
    let r = tauri::async_runtime::spawn_blocking(move || call("account/rateLimitResetCredit/consume", json!({"creditId": credit_id, "idempotencyKey": key})))
        .await
        .map_err(|e| e.to_string())??;
    *CACHE.lock().unwrap() = None;
    // 用完马上再读一次：用量条立刻变成重置后的样子（本地记录要等 Codex 下一次请求才更新）
    let _ = tauri::async_runtime::spawn_blocking(read_limits).await;
    // 没写结果：不能当成重置成功，页面上写「没确认」，让你看一眼用量
    Ok(r.get("outcome").and_then(Value::as_str).unwrap_or("unknown").to_string())
}

/// 页面上点「重新登录 Codex」：跑 codex login，它自己开浏览器；在浏览器里登录完它就退出。最多等 5 分钟
#[tauri::command]
pub async fn codex_login() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut child = Command::new("/bin/zsh")
            .args(["-l", "-i", "-c", "codex login"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("起不来 codex：{e}"))?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) if st.success() => break,
                Ok(Some(_)) => return Err("没登录成功，再点一次试试".to_string()),
                Ok(None) if started.elapsed() > Duration::from_secs(300) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("等了 5 分钟没登录完，再点一次试试".to_string());
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(500)),
                Err(e) => return Err(e.to_string()),
            }
        }
        *CACHE.lock().unwrap() = None;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
