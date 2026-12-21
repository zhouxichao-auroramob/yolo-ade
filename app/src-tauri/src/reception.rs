//! 接待子任务（飞书分身）：一个主任务下面挂一个「接待」子任务，名字自己起。
//! ADE 替它开监听（`uno-relay consume --spool`，会话编号 = 子任务编号，Uno 里显示「项目 / 子任务名」），
//! 每批消息由 relay 自己起独立的处理进程（bot-listener）处理、以分身回复；权限、审批、重投都在 relay 和它的 hook 里，ADE 不碰。
//! ADE 管：开 / 停 / 异常断开自动接上、给处理进程的可公开上下文（白名单）、把每批经过读出来给页面看。

use crate::Shared;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use yade_core::store::Task;

pub const ROLE: &str = "接待";

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Conf {
    pub sub: String,
    pub main: String,
    pub name: String,
    pub bot: String,
    /// 负责什么（稳定）
    pub duty: String,
    /// 现在在做什么（阶段变了才改）
    pub now: String,
    /// 可以对同事说的进展
    pub notes: String,
    /// 要主人拍板的（被问到就答「需要主人处理」）
    pub pending: String,
    /// 要不要在接待（你点停了就是 false，异常断开不改它）
    pub on: bool,
    /// 没在接待的原因 / 最近一次断开
    pub err: Option<String>,
    pub restarts: u32,
}

fn key(sub: &str) -> String {
    format!("reception:{sub}")
}

pub fn get(app: &Shared, sub: &str) -> Option<Conf> {
    app.store.setting(&key(sub)).and_then(|v| serde_json::from_str(&v).ok())
}

pub fn all(app: &Shared) -> Vec<Conf> {
    app.store.settings_with_prefix("reception:").into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect()
}

fn save(app: &Shared, c: &Conf) {
    let _ = app.store.set_setting(&key(&c.sub), &serde_json::to_string(c).unwrap_or_default());
}

pub fn of_main(app: &Shared, main: &str) -> Option<Conf> {
    all(app).into_iter().find(|c| c.main == main && app.store.tasks().iter().any(|t| t.id == c.sub && !t.archived))
}

static PROCS: Mutex<Option<HashMap<String, Child>>> = Mutex::new(None);

fn spool(sub: &str) -> PathBuf {
    yade_core::home().join(".config/uno-relay/spool").join(sub)
}

fn project_dir(app: &Shared, main: &str) -> Option<String> {
    let t = app.store.tasks().into_iter().find(|t| t.id == main)?;
    let p = app.store.project(&t.project)?;
    Some(app.store.project_dirs(&p.id).into_iter().next().unwrap_or(p.path))
}

/// Uno 里这个会话的名字：「项目 / 接待子任务名」
fn uno_name(app: &Shared, c: &Conf) -> String {
    let proj = app.store.tasks().into_iter().find(|t| t.id == c.main).and_then(|t| app.store.project(&t.project)).map(|p| p.name).unwrap_or_default();
    if proj.is_empty() { c.name.clone() } else { format!("{proj} / {}", c.name) }
}

fn focus(c: &Conf) -> String {
    match (c.duty.trim(), c.now.trim()) {
        (d, "") => d.to_string(),
        ("", n) => n.to_string(),
        (d, n) => format!("{d}；现在：{n}"),
    }
}

fn zsh(script: &str) -> Command {
    let mut c = Command::new("/bin/zsh");
    c.args(["-l", "-c", script]);
    c
}

/// 给处理进程的上下文：只从白名单来（标题、两段 focus、你写的进展 / 待拍板、仓库和最近提交），不读主任务的对话
pub fn context_text(app: &Shared, c: &Conf) -> String {
    let main_title = app.store.tasks().into_iter().find(|t| t.id == c.main).map(|t| t.title).unwrap_or_default();
    let dir = project_dir(app, &c.main).unwrap_or_default();
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let branch = if dir.is_empty() { String::new() } else { git(&["rev-parse", "--abbrev-ref", "HEAD"]) };
    let log = if dir.is_empty() { String::new() } else { git(&["log", "-5", "--format=- %h %s（%cr）"]) };
    let or_none = |s: &str| if s.trim().is_empty() { "无".to_string() } else { s.trim().to_string() };
    format!(
        "# 本 session 上下文（{} ADE 写）\n## 在做什么\n{}\n负责：{}\n现在：{}\n## 进展（可对外说）\n{}\n## 待主人拍板（被问到就答「需要主人处理」，不替主人定）\n{}\n## 关键位置\n- 目录：{}{}\n{}\n",
        chrono_now(),
        main_title,
        or_none(&c.duty),
        or_none(&c.now),
        or_none(&c.notes),
        or_none(&c.pending),
        if dir.is_empty() { "无" } else { &dir },
        if branch.is_empty() { String::new() } else { format!("（分支 {branch}）") },
        if log.is_empty() { String::new() } else { format!("- 最近提交：\n{log}") },
    )
}

fn chrono_now() -> String {
    Command::new("date").arg("+%Y-%m-%d %H:%M").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn write_context(app: &Shared, c: &Conf) {
    let dir = std::env::temp_dir().join("uno-relay-context");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{}.md", c.sub)), context_text(app, c));
}

/// 新建接待子任务（挂在主任务下面），并开始接待
pub fn create(app: &Shared, main: &str, name: &str, bot: &str, duty: &str) -> Result<Conf, String> {
    if let Some(c) = of_main(app, main) {
        return Err(format!("这个任务已经有接待「{}」了", c.name));
    }
    let m = app.store.tasks().into_iter().find(|t| t.id == main).ok_or("找不到这个任务")?;
    if m.host.is_some() {
        return Err("远程机器上的任务暂时不能接待".into());
    }
    let name = if name.trim().is_empty() { "飞书接待".to_string() } else { name.trim().to_string() };
    let sub = uuid::Uuid::new_v4().to_string();
    app.store
        .add_task(&Task {
            id: sub.clone(),
            project: m.project.clone(),
            cli: "claude".into(),
            title: name.clone(),
            created_at: yade_core::now_ms(),
            host: None,
            cwd: None,
            parent: Some(main.to_string()),
            role: Some(ROLE.into()),
            model: None,
            effort: None,
            archived: false,
        })
        .map_err(|e| e.to_string())?;
    let c = Conf { sub, main: main.into(), name, bot: bot.trim().into(), duty: if duty.trim().is_empty() { m.title.clone() } else { duty.trim().into() }, on: true, ..Default::default() };
    save(app, &c);
    start(app, &c.sub)?;
    Ok(get(app, &c.sub).unwrap_or(c))
}

/// 开始 / 接着接待
pub fn start(app: &Shared, sub: &str) -> Result<(), String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    if c.bot.is_empty() {
        return Err("还没选分身".into());
    }
    let dir = project_dir(app, &c.main).ok_or("找不到项目目录")?;
    let mut procs = PROCS.lock().unwrap();
    let map = procs.get_or_insert_with(HashMap::new);
    if let Some(ch) = map.get_mut(sub) {
        if matches!(ch.try_wait(), Ok(None)) {
            return Ok(());
        }
    }
    write_context(app, &c);
    let log_dir = yade_core::store::workspace_root().join("run/reception");
    let _ = std::fs::create_dir_all(&log_dir);
    let log = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join(format!("{sub}.log"))).map_err(|e| e.to_string())?;
    let child = zsh(r#"exec uno-relay consume --bot "$R_BOT" --spool --name "$R_NAME" --focus "$R_FOCUS""#)
        .env("UNO_RELAY_SESSION", sub)
        .env("R_BOT", &c.bot)
        .env("R_NAME", uno_name(app, &c))
        .env("R_FOCUS", focus(&c))
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| format!("起不来：{e}"))?;
    map.insert(sub.to_string(), child);
    c.on = true;
    c.err = None;
    save(app, &c);
    Ok(())
}

/// 停止：立刻撤监听（relay 会结束后台、吊销没决定的审批）；返回 relay 列出的还没回完的消息
pub fn stop(app: &Shared, sub: &str) -> Result<String, String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    c.on = false;
    c.err = Some("你停了".into());
    save(app, &c);
    let out = zsh("uno-relay unlisten 2>&1").env("UNO_RELAY_SESSION", sub).stdin(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if let Some(mut ch) = PROCS.lock().unwrap().get_or_insert_with(HashMap::new).remove(sub) {
        let _ = ch.kill();
        let _ = ch.wait();
    }
    Ok(out)
}

/// 改设置（名字、两段 focus、进展、待拍板）：在接待的就把新的 focus / 名字报给 Uno、上下文重写
pub fn update(app: &Shared, sub: &str, patch: &serde_json::Value) -> Result<Conf, String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    let s = |k: &str| patch.get(k).and_then(|v| v.as_str()).map(|v| v.to_string());
    if let Some(v) = s("name") {
        if !v.trim().is_empty() {
            c.name = v.trim().into();
            let _ = app.store.rename_task(sub, &c.name);
        }
    }
    if let Some(v) = s("duty") { c.duty = v; }
    if let Some(v) = s("now") { c.now = v; }
    if let Some(v) = s("notes") { c.notes = v; }
    if let Some(v) = s("pending") { c.pending = v; }
    if let Some(v) = s("bot") { c.bot = v.trim().into(); }
    save(app, &c);
    write_context(app, &c);
    if c.on {
        let _ = zsh(r#"uno-relay report --focus "$R_FOCUS" >/dev/null 2>&1; uno-relay rename "$R_NAME" >/dev/null 2>&1"#)
            .env("UNO_RELAY_SESSION", sub)
            .env("R_FOCUS", focus(&c))
            .env("R_NAME", uno_name(app, &c))
            .stdin(Stdio::null())
            .status();
    }
    Ok(c)
}

/// ADE 起来时把该接待的接上；之后每 15 秒看一眼：进程没了就按退出码处理（你在 Uno 上取消 / Key 失效 / 没权限：不再起，标原因；
/// 别的算异常断开：自动接上，越断越久才重试）
pub fn supervise(app: Shared) {
    std::thread::spawn(move || loop {
        for c in all(&app).into_iter().filter(|c| c.on) {
            if !app.store.tasks().iter().any(|t| t.id == c.sub && !t.archived) {
                continue;
            }
            let exit = {
                let mut procs = PROCS.lock().unwrap();
                let map = procs.get_or_insert_with(HashMap::new);
                match map.get_mut(&c.sub) {
                    Some(ch) => match ch.try_wait() {
                        Ok(None) => continue,
                        Ok(Some(st)) => { map.remove(&c.sub); st.code() }
                        Err(_) => { map.remove(&c.sub); None }
                    },
                    None => None,
                }
            };
            let mut c = c;
            let reason = match exit {
                Some(0) => Some("在 Uno 上取消了接待"),
                Some(2) => Some("Uno 的 Key 失效了：在终端运行 uno-relay login 后再开"),
                Some(3) => Some("没有这个分身的权限，或者分身不存在"),
                _ => None,
            };
            // 4 = 这个会话已经在监听（上一个 ADE 留下的还在跑）：不重复起，也不算断开
            if exit == Some(4) {
                c.err = None;
                save(&app, &c);
                continue;
            }
            if let Some(r) = reason {
                c.on = false;
                c.err = Some(r.into());
                save(&app, &c);
                continue;
            }
            // 第一次（ADE 刚起来）直接接上；断过的按 1、2、4… 分钟退避，最长 30 分钟
            if exit.is_some() || exit.is_none() && c.restarts > 0 {
                c.restarts += 1;
                c.err = Some(format!("断开了，第 {} 次自动接上", c.restarts));
                save(&app, &c);
            }
            let _ = start(&app, &c.sub);
        }
        std::thread::sleep(std::time::Duration::from_secs(15));
    });
}

/// ADE 退出：把自己起的监听都收掉（Uno 会把这些会话报下线、没取走的消息改派），下次起来再接上
pub fn shutdown() {
    if let Some(map) = PROCS.lock().unwrap().as_mut() {
        for (_, mut ch) in map.drain() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
    }
}

/// 正在不在接待（进程活着）
pub fn running(sub: &str) -> bool {
    PROCS.lock().unwrap().get_or_insert_with(HashMap::new).get_mut(sub).is_some_and(|c| matches!(c.try_wait(), Ok(None)))
}

#[derive(Serialize)]
pub struct Batch {
    pub id: String,
    pub at: i64,
    pub done_at: Option<i64>,
    pub state: String,
    pub from_owner: bool,
    pub sender: String,
    pub chat_type: String,
    pub texts: Vec<String>,
    pub replies: Vec<Reply>,
    pub approvals: Vec<String>,
    pub handler: Option<String>,
}

#[derive(Serialize)]
pub struct Reply {
    pub text: String,
    pub pending: bool,
}

/// 每批的经过：relay 记下的批次（谁、哪、原话、状态）+ 处理进程在它的记录里发出的回复 + 还在等主人批的操作；最新的在后面
pub fn feed(app: &Shared, sub: &str) -> Vec<Batch> {
    let dir = spool(sub).join("inflight");
    let cwd = get(app, sub).and_then(|c| project_dir(app, &c.main)).unwrap_or_default();
    let ops = approvals(sub);
    let mut out: Vec<Batch> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(e.path()).ok()?).ok())
        .map(|v| {
            let id = v["batch_id"].as_str().unwrap_or("").to_string();
            let handler = v["handler"].as_str().map(str::to_string);
            let texts = v["lines"].as_array().map(|ls| ls.iter().filter_map(|l| l["content"].as_str().map(str::to_string)).collect()).unwrap_or_default();
            let replies = handler.as_deref().map(|h| replies_of(&cwd, h, &v)).unwrap_or_default();
            Batch {
                at: (v["delivered_at"].as_f64().unwrap_or(0.0) * 1000.0) as i64,
                done_at: v["acked_at"].as_f64().map(|x| (x * 1000.0) as i64),
                state: v["state"].as_str().unwrap_or("").to_string(),
                from_owner: v["from_owner"].as_bool().unwrap_or(false),
                sender: v["sender_name"].as_str().unwrap_or("").to_string(),
                chat_type: v["chat_type"].as_str().unwrap_or("").to_string(),
                texts,
                replies,
                approvals: ops.iter().filter(|(b, _)| *b == id).map(|(_, d)| d.clone()).collect(),
                handler,
                id,
            }
        })
        .collect();
    out.sort_by_key(|b| b.at);
    let n = out.len();
    out.into_iter().skip(n.saturating_sub(80)).collect()
}

/// 还在等主人批的操作：(批次, 说明)
fn approvals(sub: &str) -> Vec<(String, String)> {
    let dir = yade_core::home().join(".config/uno-relay/ops").join(sub);
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(e.path()).ok()?).ok())
        .filter(|v| v["state"].as_str() == Some("awaiting"))
        .map(|v| (v["batch_id"].as_str().unwrap_or("").to_string(), v["description"].as_str().unwrap_or("").chars().take(200).collect()))
        .collect()
}

/// 处理进程（claude -p）的记录里，回给这批消息的 `uno-relay reply <id> --text "…"`
fn replies_of(cwd: &str, handler: &str, batch: &serde_json::Value) -> Vec<Reply> {
    let enc: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let path = yade_core::home().join(".claude/projects").join(enc).join(format!("{handler}.jsonl"));
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    let ids: Vec<String> = batch["message_ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let mut out = vec![];
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(parts) = v["message"]["content"].as_array() else { continue };
        for p in parts {
            let cmd = p["input"]["command"].as_str().unwrap_or("");
            if p["type"] != "tool_use" || !cmd.contains("uno-relay reply") || !ids.iter().any(|i| cmd.contains(i.as_str())) {
                continue;
            }
            if let Some(t) = arg_text(cmd) {
                // 记录里同一个调用会出现两次（流式写入）：同样的话只留一条
                let text = t.replace("\\n", "\n");
                if !out.iter().any(|r: &Reply| r.text == text) {
                    out.push(Reply { text, pending: cmd.contains("--pending") });
                }
            }
        }
    }
    out
}

/// 从一条 shell 命令里取 --text 后面那个参数（单引号 / 双引号都认）
fn arg_text(cmd: &str) -> Option<String> {
    let i = cmd.find("--text")? + 6;
    let rest = cmd[i..].trim_start_matches([' ', '=']);
    let q = rest.chars().next()?;
    if q != '"' && q != '\'' {
        return Some(rest.split_whitespace().next()?.to_string());
    }
    let mut out = String::new();
    let mut esc = false;
    for ch in rest[1..].chars() {
        if esc { out.push(ch); esc = false; continue; }
        if ch == '\\' && q == '"' { esc = true; continue; }
        if ch == q { return Some(out); }
        out.push(ch);
    }
    Some(out)
}

/// 能监听的分身（uno-relay bots）
pub fn bots() -> Vec<String> {
    zsh("uno-relay bots 2>/dev/null")
        .stdin(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains(char::is_whitespace)).map(str::to_string).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_reply_text() {
        assert_eq!(super::arg_text(r#"uno-relay reply om_1 --text "好的，\"明天\"给" --pending"#).as_deref(), Some(r#"好的，"明天"给"#));
        assert_eq!(super::arg_text("uno-relay reply om_1 --text '收到'").as_deref(), Some("收到"));
    }
}
