//! 消息桥：把 ADE 的任务接到外部的消息渠道（某个聊天工具里的机器人等）。ADE 本身不认识任何具体渠道，
//! 只认一个本机可执行文件 ~/.yolo/ade/bridge；没有它，这里的入口都不显示。
//!
//! 两样东西：
//! - 接待子任务：主任务下面挂一个「接待」子任务，名字自己起。ADE 替它跑 `bridge listen`（会话编号 = 子任务编号），
//!   渠道那边每批消息怎么处理、权限和审批怎么走，都是桥自己的事，ADE 不碰；ADE 管开 / 停 / 异常断开接上、
//!   给处理方的可公开上下文（白名单），以及把每批经过（`bridge feed`）给页面看。
//! - 找人：任务里 `ade msg <人> "<话>"`，替你发一条过去（只发，不等回复、不转回任务）。
//!
//! 桥的协议：info | bots | listen <sid> <bot> <name> <focus>（常驻；退出码 0 取消 / 2 凭证失效 / 3 没权限 / 4 已在监听）
//! | stop <sid> | report <sid> <name> <focus> | context <sid>（标准输入）| feed <sid> <cwd> | send <bot> <to> <text> | people <关键字>（[{name}]）

use crate::Shared;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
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
    /// 可以对外说的进展
    pub notes: String,
    /// 要你拍板的
    pub pending: String,
    /// 要不要在接待（你点停了就是 false，异常断开不改它）
    pub on: bool,
    pub err: Option<String>,
    pub restarts: u32,
}

pub fn bridge() -> Option<PathBuf> {
    let p = yade_core::store::workspace_root().join("bridge");
    std::fs::metadata(&p).ok().filter(|m| m.is_file()).map(|_| p)
}

fn cmd(args: &[&str]) -> Option<Command> {
    let b = bridge()?;
    let mut c = Command::new("/bin/zsh");
    c.args(["-l", "-c", r#"exec "$YADE_BRIDGE" "$@""#, "bridge"]).args(args).env("YADE_BRIDGE", b).stdin(Stdio::null());
    Some(c)
}

fn call(args: &[&str]) -> Result<String, String> {
    let o = cmd(args).ok_or("没有装消息桥")?.output().map_err(|e| e.to_string())?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
    }
    let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
    Err(if e.is_empty() { "消息桥出错了".into() } else { e })
}

fn call_json(args: &[&str]) -> Option<serde_json::Value> {
    call(args).ok().and_then(|s| serde_json::from_str(&s).ok())
}

/// 桥的名字和默认接待名；没装桥就是 None（页面上不显示相关入口）
pub fn info() -> Option<serde_json::Value> {
    static CACHE: Mutex<Option<(i64, Option<serde_json::Value>)>> = Mutex::new(None);
    let now = yade_core::now_ms();
    let mut c = CACHE.lock().unwrap();
    if let Some((at, v)) = c.as_ref() {
        if now - at < 60_000 {
            return v.clone();
        }
    }
    let v = bridge().and_then(|_| call_json(&["info"]));
    *c = Some((now, v.clone()));
    v
}

fn key(sub: &str) -> String {
    format!("reception:{sub}")
}

pub fn get(app: &crate::App, sub: &str) -> Option<Conf> {
    app.store.setting(&key(sub)).and_then(|v| serde_json::from_str(&v).ok())
}

pub fn all(app: &crate::App) -> Vec<Conf> {
    app.store.settings_with_prefix("reception:").into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect()
}

fn save(app: &Shared, c: &Conf) {
    let _ = app.store.set_setting(&key(&c.sub), &serde_json::to_string(c).unwrap_or_default());
}

pub fn of_main(app: &crate::App, main: &str) -> Option<Conf> {
    let tasks = app.store.tasks();
    all(app).into_iter().find(|c| c.main == main && tasks.iter().any(|t| t.id == c.sub && !t.archived))
}

/// 给主 agent 的说明：这个任务的消息已经有接待在收、在回。不说的话它会自己再去起一个监听，还来问用户用哪个机器人
pub fn brief_for(app: &crate::App, main: &str) -> Option<String> {
    let c = of_main(app, main).filter(|c| c.on)?;
    Some(format!(
        "这个任务已经由 ADE 开好了接待「{}」（机器人 {}）：外面发来的消息由它收、由它回，每处理完一批会告诉你。\
        你不用、也不要再自己启动监听或运行监听类的技能，不要问用户用哪个机器人；等它转告，需要改代码、出方案的你来做。",
        c.name, c.bot
    ))
}

static PROCS: Mutex<Option<HashMap<String, Child>>> = Mutex::new(None);

fn project_dir(app: &crate::App, main: &str) -> Option<String> {
    let t = app.store.tasks().into_iter().find(|t| t.id == main)?;
    let p = app.store.project(&t.project)?;
    Some(app.store.project_dirs(&p.id).into_iter().next().unwrap_or(p.path))
}

/// 渠道里这个会话的名字：「项目 / 接待子任务名」
/// 对外（分派、对方看到的 session 名）：「项目 / 名字」。名字没改过（还是默认的）就用主任务的标题，
/// 不然同一个项目开两个接待，名字一模一样，分不清、也容易分错
fn shown_name(app: &Shared, c: &Conf) -> String {
    let main = app.store.tasks().into_iter().find(|t| t.id == c.main);
    let proj = main.as_ref().and_then(|t| app.store.project(&t.project)).map(|p| p.name).unwrap_or_default();
    let default = c.name == ROLE || info().and_then(|i| i["reception"].as_str().map(|n| n == c.name)).unwrap_or(false);
    let name = match main.as_ref().map(|t| short_title(&t.title)).filter(|t| default && !t.is_empty()) {
        Some(t) => format!("{t} {ROLE}"),
        None => c.name.clone(),
    };
    if proj.is_empty() { name } else { format!("{proj} / {name}") }
}

/// 任务标题取前面一截（去掉「角色：」这种前缀），最多 16 个字
fn short_title(t: &str) -> String {
    let t = t.trim();
    let t = match t.split_once('：') {
        Some((head, rest)) if head.chars().count() <= 6 && !rest.trim().is_empty() => rest.trim(),
        _ => t,
    };
    let s: String = t.chars().take(16).collect();
    if t.chars().count() > 16 { format!("{s}…") } else { s }
}

fn focus(c: &Conf) -> String {
    match (c.duty.trim(), c.now.trim()) {
        (d, "") => d.to_string(),
        ("", n) => n.to_string(),
        (d, n) => format!("{d}；现在：{n}"),
    }
}

/// 给处理方的上下文：只从白名单来（标题、两段 focus、你写的进展 / 待拍板、仓库和最近提交），不读主任务的对话
pub fn context_text(app: &Shared, c: &Conf) -> String {
    let main_title = app.store.tasks().into_iter().find(|t| t.id == c.main).map(|t| t.title).unwrap_or_default();
    let dir = project_dir(app, &c.main).unwrap_or_default();
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let branch = if dir.is_empty() { String::new() } else { git(&["rev-parse", "--abbrev-ref", "HEAD"]) };
    let log = if dir.is_empty() { String::new() } else { git(&["log", "-5", "--format=- %h %s（%cr）"]) };
    let or_none = |s: &str| if s.trim().is_empty() { "无".to_string() } else { s.trim().to_string() };
    format!(
        "# 本 session 上下文（ADE 写）\n## 在做什么\n{}\n负责：{}\n现在：{}\n## 进展（可对外说）\n{}\n## 待主人拍板（被问到就答「需要主人处理」，不替主人定）\n{}\n## 关键位置\n- 目录：{}{}\n{}\n",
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

fn write_context(app: &Shared, c: &Conf) {
    let Some(mut ch) = cmd(&["context", &c.sub]).and_then(|mut x| x.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()) else { return };
    if let Some(mut si) = ch.stdin.take() {
        let _ = si.write_all(context_text(app, c).as_bytes());
    }
    let _ = ch.wait();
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
    let bot = if bot.trim().is_empty() { bots().into_iter().next().ok_or("没有能用的机器人")? } else { bot.trim().to_string() };
    let name = if name.trim().is_empty() { info().and_then(|i| i["reception"].as_str().map(str::to_string)).unwrap_or_else(|| ROLE.into()) } else { name.trim().to_string() };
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
    let c = Conf { sub, main: main.into(), name, bot, duty: if duty.trim().is_empty() { m.title.clone() } else { duty.trim().into() }, on: true, ..Default::default() };
    save(app, &c);
    start(app, &c.sub)?;
    if let Some(b) = brief_for(app, main) {
        crate::progress::tell(main, None, format!("{b}（知道就行，不用回复）"));
    }
    Ok(get(app, &c.sub).unwrap_or(c))
}

/// 开始 / 接着接待
pub fn start(app: &Shared, sub: &str) -> Result<(), String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    if c.bot.is_empty() {
        return Err("还没选机器人".into());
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
    let (name, f) = (shown_name(app, &c), focus(&c));
    let child = cmd(&["listen", sub, &c.bot, &name, &f])
        .ok_or("没有装消息桥")?
        .current_dir(&dir)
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

/// 停止：立刻撤监听；返回桥列出的还没回完的消息
pub fn stop(app: &Shared, sub: &str) -> Result<String, String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    c.on = false;
    c.err = Some("你停了".into());
    save(app, &c);
    let out = call(&["stop", sub]).unwrap_or_else(|e| e);
    if let Some(mut ch) = PROCS.lock().unwrap().get_or_insert_with(HashMap::new).remove(sub) {
        let _ = ch.kill();
        let _ = ch.wait();
    }
    Ok(out)
}

/// 改设置：在接待的就把新的 focus / 名字报过去、上下文重写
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
    save(app, &c);
    write_context(app, &c);
    if c.on {
        let _ = call(&["report", sub, &shown_name(app, &c), &focus(&c)]);
    }
    Ok(c)
}

/// 任务里找人：用这个任务接待的机器人（没有就用默认的）替你发一条过去。只发，不等回复、不转回任务
pub fn send(app: &Shared, task: &Task, to: &str, text: &str) -> Result<String, String> {
    info().ok_or("没有装消息桥")?;
    let main = task.parent.clone().unwrap_or_else(|| task.id.clone());
    let bot = match of_main(app, &main) {
        Some(c) => c.bot,
        None => bots().into_iter().next().ok_or("没有能用的机器人")?,
    };
    call(&["send", &bot, to, text])?;
    Ok(format!("已发给 {to}"))
}

/// 你在接待页亲自回一条消息（以机器人身份）
pub fn reply(app: &Shared, sub: &str, message_id: &str, text: &str) -> Result<(), String> {
    get(app, sub).ok_or("找不到这个接待")?;
    if !message_id.starts_with("om_") || text.trim().is_empty() {
        return Err("要回哪条、回什么".into());
    }
    call(&["reply", sub, message_id, text.trim()]).map(|_| ())
}

/// 接待处理完一批消息：告诉主 agent 一声（谁问了什么、回了什么），主 agent 知道外面发生了什么、要不要跟进。
/// 第一次看（刚开这个功能、ADE 重启后头一回）只记下已有的，不补发旧的
fn tell_main(app: &Shared, c: &Conf) {
    let key = format!("reception-told:{}", c.sub);
    let first = app.store.setting(&key).is_none();
    let mut told: Vec<String> = app.store.setting(&key).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let feed = feed(app, &c.sub);
    let Some(list) = feed.as_array() else { return };
    let mut notes = vec![];
    for b in list {
        let id = b["id"].as_str().unwrap_or_default().to_string();
        let replies: Vec<&str> = b["replies"].as_array().map(|r| r.iter().filter(|x| !x["pending"].as_bool().unwrap_or(false)).filter_map(|x| x["text"].as_str()).collect()).unwrap_or_default();
        let waiting = b["approvals"].as_array().is_some_and(|a| !a.is_empty());
        if id.is_empty() || told.contains(&id) || b["from_owner"].as_bool().unwrap_or(false) || (b["state"] != "done" && !waiting) {
            continue;
        }
        told.push(id);
        if first {
            continue;
        }
        let cut = |t: &str, n: usize| { let t: String = t.split_whitespace().collect::<Vec<_>>().join(" "); if t.chars().count() > n { format!("{}…", t.chars().take(n).collect::<String>()) } else { t } };
        let q = b["texts"].as_array().map(|t| t.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
        let who = b["sender"].as_str().filter(|s| !s.is_empty()).unwrap_or("同事");
        let place = if b["chat_type"] == "group" { "在群里" } else { "私聊" };
        let did = match replies.last() {
            Some(r) => format!("已回复「{}」", cut(r, 220)),
            None => "在等用户批一步操作，批了才继续".into(),
        };
        notes.push(format!("{}「{ROLE}」处理了消息：{who}{place}问「{}」；{did}", c.sub.chars().take(8).collect::<String>(), cut(&q, 160)));
    }
    let n = told.len();
    let told = &told[n.saturating_sub(300)..];
    let _ = app.store.set_setting(&key, &serde_json::to_string(told).unwrap_or_default());
    if !notes.is_empty() {
        let main = c.main.clone();
        crate::progress::tell(&main, None, format!("{}（只是让你知道外面来了什么、接待怎么回的；需要你这边改代码或要用户定的，跟用户说，别自己去回对方）", notes.join("；")));
    }
}

/// ADE 起来时把该接待的接上；之后每 15 秒看一眼：进程没了就按退出码处理（取消 / 凭证失效 / 没权限：不再起，标原因；
/// 别的算异常断开，自动接上，越断越久才重试）
pub fn supervise(app: Shared) {
    std::thread::spawn(move || {
        let mut wait: HashMap<String, (i64, u32)> = HashMap::new();
        loop {
            if bridge().is_some() {
                for mut c in all(&app).into_iter().filter(|c| c.on) {
                    if !app.store.tasks().iter().any(|t| t.id == c.sub && !t.archived) {
                        // 删了 / 归档了：还在听就停掉（不改「要接待」，从回收站拿回来会接着听）
                        if running(&c.sub) {
                            let _ = call(&["stop", &c.sub]);
                            if let Some(mut ch) = PROCS.lock().unwrap().get_or_insert_with(HashMap::new).remove(&c.sub) {
                                let _ = ch.kill();
                                let _ = ch.wait();
                            }
                        }
                        continue;
                    }
                    let exit = {
                        let mut procs = PROCS.lock().unwrap();
                        let map = procs.get_or_insert_with(HashMap::new);
                        match map.get_mut(&c.sub).map(|ch| ch.try_wait()) {
                            Some(Ok(None)) => None,
                            Some(Ok(Some(st))) => {
                                map.remove(&c.sub);
                                Some(st.code())
                            }
                            Some(Err(_)) => {
                                map.remove(&c.sub);
                                Some(None)
                            }
                            None => Some(Some(-1)),
                        }
                    };
                    let Some(code) = exit else {
                        tell_main(&app, &c);
                        continue;
                    };
                    let reason = match code {
                        Some(0) => Some("在消息渠道那边取消了接待"),
                        Some(2) => Some("凭证失效了：重新登录后再开"),
                        Some(3) => Some("没有这个机器人的权限，或者它不存在"),
                        _ => None,
                    };
                    if let Some(r) = reason {
                        c.on = false;
                        c.err = Some(r.into());
                        save(&app, &c);
                        continue;
                    }
                    // 4 = 这个会话已经在监听（上次 ADE 留下的还在跑）：不算断开
                    if code == Some(4) {
                        continue;
                    }
                    let now = yade_core::now_ms();
                    let (at, n) = wait.get(&c.sub).copied().unwrap_or((0, 0));
                    if now < at {
                        continue;
                    }
                    // -1 = ADE 刚起来还没起过：直接接上；别的算断开，按 1、2、4… 分钟退避，最长 30 分钟
                    if code != Some(-1) {
                        c.restarts += 1;
                        c.err = Some(format!("断开了，第 {} 次自动接上", c.restarts));
                        save(&app, &c);
                        let mins = (1i64 << n.min(5)).min(30);
                        wait.insert(c.sub.clone(), (now + mins * 60_000, n + 1));
                    }
                    let _ = start(&app, &c.sub);
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(15));
        }
    });
}

/// ADE 退出：把自己起的监听都收掉，下次起来再接上
pub fn shutdown() {
    if let Some(map) = PROCS.lock().unwrap().as_mut() {
        for (_, mut ch) in map.drain() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
    }
}

pub fn running(sub: &str) -> bool {
    PROCS.lock().unwrap().get_or_insert_with(HashMap::new).get_mut(sub).is_some_and(|c| matches!(c.try_wait(), Ok(None)))
}

/// 每批的经过（桥给出：谁、哪、原话、回复、等批的操作、状态）
pub fn feed(app: &crate::App, sub: &str) -> serde_json::Value {
    let cwd = get(app, sub).and_then(|c| project_dir(app, &c.main)).unwrap_or_default();
    call_json(&["feed", sub, &cwd]).unwrap_or(serde_json::json!([]))
}

/// 接待眼下在做什么：(状态, 那句话, 要你批的)。在听着没事是 listen，处理着消息是 busy
static NOW: Mutex<Option<HashMap<String, (String, String, bool)>>> = Mutex::new(None);

pub fn now_of(app: &crate::App, sub: &str) -> (String, String, bool) {
    let c = get(app, sub).unwrap_or_default();
    if !c.on {
        return ("ended".into(), match c.err.as_deref() { Some(e) if e != "你停了" => format!("没在接待：{e}"), _ => "没在接待".into() }, false);
    }
    if !running(sub) {
        return ("ended".into(), "正在接上…".into(), false);
    }
    NOW.lock().unwrap().as_ref().and_then(|m| m.get(sub).cloned()).unwrap_or(("listen".into(), "在等消息".into(), false))
}

/// 从每批的经过看眼下：太久没动静的不算（处理它的进程可能中途没了，不能一直转圈）
fn state_of(feed: &serde_json::Value, now: i64) -> (String, String, bool) {
    let list = feed.as_array().cloned().unwrap_or_default();
    let age = |b: &serde_json::Value| now - b["at"].as_i64().unwrap_or(0);
    let who = |b: &serde_json::Value| b["sender"].as_str().filter(|s| !s.is_empty()).unwrap_or("同事").to_string();
    if let Some(b) = list.iter().rev().find(|b| b["state"] != "done" && age(b) < 24 * 3_600_000 && b["approvals"].as_array().is_some_and(|a| !a.is_empty())) {
        return ("listen".into(), format!("{}的消息等你批一步操作", who(b)), true);
    }
    if let Some(b) = list.iter().rev().find(|b| b["state"] != "done" && age(b) < 30 * 60_000) {
        return ("busy".into(), format!("正在处理{}的消息", who(b)), false);
    }
    ("listen".into(), "在等消息".into(), false)
}

/// 每 4 秒看一眼各个接待在忙什么，变了就让页面刷新
pub fn watch_now(app: Shared, changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || loop {
        if bridge().is_some() {
            let next: HashMap<_, _> = all(&app).into_iter().filter(|c| c.on && running(&c.sub)).map(|c| { let s = state_of(&feed(&app, &c.sub), yade_core::now_ms()); (c.sub, s) }).collect();
            let mut g = NOW.lock().unwrap();
            if g.as_ref() != Some(&next) {
                *g = Some(next);
                drop(g);
                changed();
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(4));
    });
}

/// 是不是监听进程（桥在 info 的 listen 里给出命令里的特征）：它一直开着是常态，不算任务的「后台命令」
pub fn is_listener(cmd: &str) -> bool {
    info().and_then(|i| i["listen"].as_str().map(|p| !p.is_empty() && cmd.contains(p))).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::state_of;
    use serde_json::json;

    #[test]
    fn says_what_reception_is_doing() {
        let now = 100_000_000;
        assert_eq!(state_of(&json!([{"state": "done", "at": now, "approvals": []}]), now).0, "listen");
        let s = state_of(&json!([{"state": "handling", "at": now - 5000, "sender": "小王", "approvals": []}]), now);
        assert_eq!((s.0.as_str(), s.1.as_str()), ("busy", "正在处理小王的消息"));
        assert!(state_of(&json!([{"state": "handling", "at": now - 5000, "approvals": ["推分支"]}]), now).2);
        // 处理到一半进程没了：半小时后不再算在忙
        assert_eq!(state_of(&json!([{"state": "handling", "at": now - 3_600_000, "approvals": []}]), now).0, "listen");
    }
}

/// 能用的机器人（默认的排第一）
pub fn bots() -> Vec<String> {
    call_json(&["bots"]).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// 按名字找人（桥不支持就是空的）
pub fn people(q: &str) -> Vec<serde_json::Value> {
    if q.trim().is_empty() {
        return vec![];
    }
    call_json(&["people", q.trim()]).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}
