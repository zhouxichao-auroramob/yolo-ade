//! 执行端适配：CLI（本机子进程）与 HTTP（OpenAI 兼容，单次调用）。
//! 统一约定：每次 run 一个目录，里面有 prompt.md、out.log、exit_code。
//! CLI 子进程脱离 daemon（setsid），输出直接写文件；daemon 重启后只看文件和 pid，不需要重新接管管道。
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const CODEX_PRE: &str = r#"[ -x "$HOME/.codex/proxy-tunnel.sh" ] && "$HOME/.codex/proxy-tunnel.sh" >&2
[ -f "$HOME/.codex/proxy.env" ] && { set -a; . "$HOME/.codex/proxy.env"; set +a; }"#;

/// 内置预设。命令从 stdin 读 prompt，工作目录是 $YADE_CWD。用户可在「执行端」里改。
pub fn presets() -> Vec<Value> {
    vec![
        json!({"id":"claude","kind":"cli","bin":"claude","data_flow":"external",
            "author_cmd":"claude -p --permission-mode acceptEdits",
            "review_cmd":"claude -p",
            "pre":"", "caps":["code","text","review"]}),
        json!({"id":"codex","kind":"cli","bin":"codex","data_flow":"external",
            "author_cmd":"codex exec -s workspace-write --skip-git-repo-check -c approval_policy=never -C \"$YADE_CWD\" -",
            "review_cmd":"codex exec -s read-only --skip-git-repo-check --ephemeral -c approval_policy=never -C \"$YADE_CWD\" -",
            "pre": CODEX_PRE, "caps":["code","text","review","image_out"]}),
        json!({"id":"kimi","kind":"cli","bin":"kimi","data_flow":"external",
            "author_cmd":"kimi --print", "review_cmd":"kimi --print", "pre":"",
            "caps":["code","text","review"], "note":"命令参数待按本机 kimi 版本确认"}),
        json!({"id":"cursor-agent","kind":"cli","bin":"cursor-agent","data_flow":"external",
            "author_cmd":"cursor-agent -p --force", "review_cmd":"cursor-agent -p", "pre":"",
            "caps":["code","text","review"], "note":"命令参数待按本机版本确认"}),
    ]
}

pub fn cfg_str(cfg: &Value, k: &str) -> String { cfg.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string() }

/// 能力探测：CLI 看能否找到、--version 能否在 15 秒内返回；HTTP 看 /models 是否可达。
pub fn probe(cfg: &Value) -> Value {
    let kind = cfg_str(cfg, "kind");
    if kind == "http" {
        let base = cfg_str(cfg, "base_url");
        let key = resolve_key(&cfg_str(cfg, "key")).unwrap_or_default();
        let mut req = ureq::get(&format!("{}/models", base.trim_end_matches('/'))).timeout(std::time::Duration::from_secs(10));
        if !key.is_empty() { req = req.set("Authorization", &format!("Bearer {key}")); }
        return match req.call() {
            Ok(_) => json!({"ok":true,"detail":"接口可达","can_write":false}),
            Err(ureq::Error::Status(code, _)) => json!({"ok": code != 401 && code != 403, "detail": format!("HTTP {code}"), "can_write":false}),
            Err(e) => json!({"ok":false,"detail":format!("不可达：{e}"),"can_write":false}),
        };
    }
    let bin = cfg_str(cfg, "bin");
    let Some(path) = crate::util::which(&bin) else {
        return json!({"ok":false,"detail":format!("没找到 {bin}"),"can_write":false});
    };
    let mut c = Command::new(&path);
    c.arg("--version").env("PATH", crate::util::rich_path()).stdin(Stdio::null());
    let ver = run_with_timeout(c, 15).unwrap_or_else(|e| format!("--version 失败：{e}"));
    json!({"ok":true,"path":path,"version":ver.lines().next().unwrap_or("").trim(),"can_write":true})
}

fn run_with_timeout(mut c: Command, secs: u64) -> Result<String> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn()?;
    let start = std::time::Instant::now();
    loop {
        if let Some(_) = child.try_wait()? { break; }
        if start.elapsed().as_secs() > secs { let _ = child.kill(); bail!("超时"); }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let o = child.wait_with_output()?;
    Ok(format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

pub fn resolve_key(spec: &str) -> Result<String> {
    if spec.is_empty() { return Ok(String::new()); }
    if let Some(name) = spec.strip_prefix("env:") {
        return std::env::var(name).map_err(|_| anyhow!("环境变量 {name} 未设置"));
    }
    if let Some(svc) = spec.strip_prefix("keychain:") {
        bail!("keychain:{svc} 暂不支持（凭证存取待确认），请先用 env:变量名");
    }
    bail!("密钥只能写引用（keychain:… 或 env:…），不要写明文")
}

pub struct Spawned { pub pid: i64, pub dir: PathBuf }

pub fn run_dir(run_id: i64) -> PathBuf { crate::paths::runs_dir().join(run_id.to_string()) }

/// 启动 CLI run。role = author / reviewer / validate。validate 时 cmd 就是脚本内容。
pub fn spawn_cli(run_id: i64, cwd: &Path, pre: &str, cmd: &str, prompt: &str) -> Result<Spawned> {
    let dir = run_dir(run_id);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("prompt.md"), prompt)?;
    let script = format!(
        "#!/bin/sh\ncd \"$YADE_CWD\" || {{ echo 97 > \"$YADE_RUN_DIR/exit_code\"; exit 97; }}\n(\n{pre}\n{cmd}\n) < \"$YADE_RUN_DIR/prompt.md\" > \"$YADE_RUN_DIR/out.log\" 2>&1\ncode=$?\necho $code > \"$YADE_RUN_DIR/exit_code.tmp\" && mv \"$YADE_RUN_DIR/exit_code.tmp\" \"$YADE_RUN_DIR/exit_code\"\n"
    );
    std::fs::write(dir.join("run.sh"), script)?;
    let mut c = Command::new("/bin/sh");
    c.arg(dir.join("run.sh"))
        .env("YADE_CWD", cwd).env("YADE_RUN_DIR", &dir).env("PATH", crate::util::rich_path())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }); }
    let mut child = c.spawn()?;
    let pid = child.id() as i64;
    std::thread::spawn(move || { let _ = child.wait(); });
    std::fs::write(dir.join("pid"), pid.to_string())?;
    Ok(Spawned { pid, dir })
}

/// HTTP 单次调用：在 daemon 线程里跑，结果同样写进 out.log / exit_code。
pub fn spawn_http(run_id: i64, cfg: &Value, system: &str, prompt: &str) -> Result<Spawned> {
    let dir = run_dir(run_id);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("prompt.md"), prompt)?;
    let base = cfg_str(cfg, "base_url");
    let model = cfg_str(cfg, "model");
    let key = resolve_key(&cfg_str(cfg, "key"))?;
    let (system, prompt, d) = (system.to_string(), prompt.to_string(), dir.clone());
    std::thread::spawn(move || {
        let body = json!({"model": model, "messages": [
            {"role":"system","content": system}, {"role":"user","content": prompt}], "temperature": 0.2});
        let mut req = ureq::post(&format!("{}/chat/completions", base.trim_end_matches('/')))
            .timeout(std::time::Duration::from_secs(900));
        if !key.is_empty() { req = req.set("Authorization", &format!("Bearer {key}")); }
        let (code, text) = match req.send_json(body) {
            Ok(r) => match r.into_json::<Value>() {
                Ok(v) => {
                    let t = v.pointer("/choices/0/message/content").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    if t.is_empty() { (1, format!("响应里没有内容：{v}")) } else { (0, t) }
                }
                Err(e) => (1, format!("解析响应失败：{e}")),
            },
            Err(ureq::Error::Status(c, r)) => (1, format!("HTTP {c}：{}", r.into_string().unwrap_or_default())),
            Err(e) => (1, format!("请求失败：{e}")),
        };
        let _ = std::fs::write(d.join("out.log"), text);
        let _ = std::fs::write(d.join("exit_code"), code.to_string());
    });
    // HTTP 调用跑在 daemon 线程里：记 daemon 自己的 pid。daemon 重启后旧 pid 不在 → 判为中断（只读，可安全重跑）
    Ok(Spawned { pid: std::process::id() as i64, dir })
}

pub enum RunState { Running, Exited(i32), Lost }

pub fn inspect(dir: &Path, pid: i64) -> RunState {
    if let Ok(s) = std::fs::read_to_string(dir.join("exit_code")) {
        return RunState::Exited(s.trim().parse().unwrap_or(-1));
    }
    if pid > 0 && crate::util::pid_alive(pid) { return RunState::Running; }
    RunState::Lost
}

pub fn output(dir: &Path) -> String { std::fs::read_to_string(dir.join("out.log")).unwrap_or_default() }

/// 停止整棵进程树：先 SIGTERM，5 秒后 SIGKILL。
pub fn kill_tree(pid: i64) {
    // HTTP run 记的是 daemon 自己的 pid，不能对它发信号
    if pid <= 0 || pid == std::process::id() as i64 { return; }
    unsafe { libc::killpg(pid as i32, libc::SIGTERM); }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        unsafe { libc::killpg(pid as i32, libc::SIGKILL); }
    });
}
