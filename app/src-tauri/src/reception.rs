//! 消息桥：把 ADE 的任务接到外部的消息渠道（某个聊天工具里的机器人等）。ADE 本身不认识任何具体渠道，
//! 只认一个本机可执行文件 ~/.yolo/ade/bridge；没有它，这里的入口都不显示。
//!
//! 两样东西：
//! - 接待子任务：主任务下面挂一个「接待」子任务，名字自己起。ADE 替它跑 `bridge listen`（会话编号 = 子任务编号），
//!   渠道那边每批消息怎么处理、权限和审批怎么走，都是桥自己的事，ADE 不碰；ADE 管开 / 停 / 异常断开接上、
//!   给处理方的可公开上下文（白名单），以及把每批经过（`bridge feed`）给页面看。
//! - 找人：任务里 `ade msg <人> "<话>"`，替你发一条过去（只发，不等回复、不转回任务）。
//!
//! feed 里每条消息、每条引用可以带 files：图片、视频下到本机后的路径，页面就地显示。
//! 桥的协议：info | update（把渠道那边的工具更新到最新，ADE 每次更新后跑一次）| bots | listen <sid> <bot> <name> <focus>（常驻；退出码 0 取消 / 2 凭证失效 / 3 没权限 / 4 已在监听）
//! | stop <sid> | report <sid> <name> <focus> | context <sid>（标准输入）| feed <sid> <cwd> | send <bot> <to> <text> | people <关键字>（[{name}]）
//! | owner <sid> <bot> <text> <选项，| 分隔，可空> <原消息，可空>（在渠道里请用户定，输出 {id}）| can-sync <sid>（{sync}：渠道里的卡片能不能跟着这边变成已答）| close-card <sid> <id> <决定>（{answer, changed}）| answer <sid> <原消息> <决定>（把用户的决定回给提问的人）

use tauri::Emitter;
use crate::Shared;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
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
    /// 消息渠道的登录失效了：还算要接待，登录好了自己接上
    #[serde(default)]
    pub relogin: bool,
    /// 单独给它选的型号、档位；没选过就是空的，跟主任务
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

/// 主任务不是 Claude 时用的：处理消息的那个只能是 Claude
const PLAIN: (&str, &str) = ("opus", "medium");

/// 处理消息用什么：单独选过的 > 主任务是 Claude 就跟它一样 > 默认的那个
pub fn model_of(app: &crate::App, c: &Conf) -> (Option<String>, Option<String>) {
    let main = app.store.tasks().into_iter().find(|t| t.id == c.main);
    pick_model((&c.model, &c.effort), main.as_ref().map(|t| (t.cli.as_str(), &t.model, &t.effort)))
}

type Pick = (Option<String>, Option<String>);
fn pick_model(own: (&Option<String>, &Option<String>), main: Option<(&str, &Option<String>, &Option<String>)>) -> Pick {
    if own.0.is_some() || own.1.is_some() {
        return (own.0.clone(), own.1.clone());
    }
    match main {
        Some(("claude", m, e)) => (m.clone(), e.clone()),
        _ => (Some(PLAIN.0.into()), Some(PLAIN.1.into())),
    }
}

/// 换型号：选的存下来，下一条消息就用；空的是改回跟主任务
pub fn set_model(app: &Shared, sub: &str, model: Option<String>, effort: Option<String>) -> Result<Conf, String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    let ok = |v: Option<String>| v.filter(|x| !x.is_empty());
    let (model, effort) = (ok(model), ok(effort));
    if model.iter().chain(&effort).any(|v| !yade_core::models::safe_arg(v)) {
        return Err("模型写得不对".into());
    }
    (c.model, c.effort) = (model, effort);
    save(app, &c);
    keep_model(app, &c)?;
    Ok(c)
}

/// 已经告诉桥的型号、档位
static MODELS: Mutex<Option<HashMap<String, Pick>>> = Mutex::new(None);

/// 主任务换了型号、这边单独换了：告诉桥，下次起处理进程就用新的
fn keep_model(app: &Shared, c: &Conf) -> Result<(), String> {
    let p = model_of(app, c);
    if MODELS.lock().unwrap().get_or_insert_with(HashMap::new).get(&c.sub) == Some(&p) {
        return Ok(());
    }
    call(&["model", &c.sub, p.0.as_deref().unwrap_or(""), p.1.as_deref().unwrap_or("")])?;
    MODELS.lock().unwrap().get_or_insert_with(HashMap::new).insert(c.sub.clone(), p);
    Ok(())
}

pub fn bridge() -> Option<PathBuf> {
    let p = yade_core::store::workspace_root().join("bridge");
    std::fs::metadata(&p).ok().filter(|m| m.is_file()).map(|_| p)
}

fn cmd(args: &[&str]) -> Option<Command> {
    let b = bridge()?;
    let mut c = Command::new("/bin/zsh");
    c.args(["-l", "-c", r#"export PATH="$HOME/.yolo/ade/bin:$PATH"; exec "$YADE_BRIDGE" "$@""#, "bridge"]).args(args).env("YADE_BRIDGE", b).stdin(Stdio::null());
    Some(c)
}

pub(crate) fn call(args: &[&str]) -> Result<String, String> {
    let o = cmd(args).ok_or("没有装消息桥")?.output().map_err(|e| e.to_string())?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
    }
    let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
    Err(if e.is_empty() { "消息桥出错了".into() } else { e })
}

pub(crate) fn call_json(args: &[&str]) -> Option<serde_json::Value> {
    call(args).ok().and_then(|s| serde_json::from_str(&s).ok())
}

/// 桥的名字和默认接待名；没装桥就是 None（页面上不显示相关入口）
pub fn info() -> Option<serde_json::Value> {
    static CACHE: Mutex<Option<(i64, Option<serde_json::Value>)>> = Mutex::new(None);
    let now = yade_core::now_ms();
    let mut c = CACHE.lock().unwrap();
    if let Some((at, v)) = c.as_ref() {
        // 没有桥时隔几秒就再看一眼：刚装好，切回来就能用
        if now - at < if v.is_some() { 60_000 } else { 5_000 } {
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

/// 给主 agent 的说明：替用户给人发消息走哪。不说的话它会自己找一个能发消息的工具，从别的机器人发出去，
/// 用户看不到发了什么，对方的回复也回不到这个任务
pub fn send_brief(app: &crate::App, main: &str) -> Option<String> {
    let name = info()?["name"].as_str().unwrap_or("消息机器人").to_string();
    Some(send_words(&name, of_main(app, main).filter(|c| c.on).map(|c| c.bot).as_deref()))
}

fn send_words(name: &str, bot: Option<&str>) -> String {
    let after = match bot {
        Some(b) => format!("It goes out from the user's bot \"{b}\", shows up in this task's reception, and the person's reply comes back to this task."),
        None => "It goes out from the user's bot. No reception is on for this task, so replies don't come back here by themselves; say so if you need the reply.".into(),
    };
    format!(
        "Messaging people: when the user asks you to tell, ask or send something to someone (including \"用{name}发\", \"用机器人发\"), run `ade msg \"<person's name>\" \"<text>\"`, or `ade msg --group \"<group name>\" \"<text>\"` for a group. {after} \
         Don't ask which account to use, and don't send through any other messaging CLI, skill or bot: the user wouldn't see it and the reply would be lost. Use another channel only when the user names it. If `ade msg` fails, say why instead of switching."
    )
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

/// 分派消息看的那句话：负责什么、任务现在叫什么、手上在办什么。
/// 「负责什么」多半是建接待时填的，任务做着做着就变了，只报它会分错，所以标题和最新进展每次都带上
fn focus(app: &Shared, c: &Conf) -> String {
    let title = app.store.tasks().into_iter().find(|t| t.id == c.main).map(|t| t.title).unwrap_or_default();
    let doing = crate::doing::of(&c.main, false).unwrap_or_default();
    focus_text(&title, &c.duty, &c.now, &doing)
}

fn focus_text(title: &str, duty: &str, now: &str, doing: &str) -> String {
    let mut l: Vec<(&str, &str)> = vec![];
    for (k, v) in [("", title.trim()), ("负责：", duty.trim()), ("现在：", now.trim()), ("最新进展：", doing.trim())] {
        if !v.is_empty() && !l.iter().any(|x| x.1 == v) {
            l.push((k, v));
        }
    }
    l.iter().map(|(k, v)| format!("{k}{v}")).collect::<Vec<_>>().join("；")
}

/// 上次报给渠道的名字和那句话：(名字, 那句话, 什么时候报的)
static TOLD: Mutex<Option<HashMap<String, (String, String, i64)>>> = Mutex::new(None);
/// 最快多久报一次（进展一两分钟就变一回，不用次次都报）
const TELL_EVERY: i64 = 2 * 60_000;

/// 任务改名了、有新进展了：报过去，后面的消息按新的分
fn keep_told(app: &Shared, c: &Conf) {
    let (name, f, now) = (shown_name(app, c), focus(app, c), yade_core::now_ms());
    {
        let mut t = TOLD.lock().unwrap();
        let m = t.get_or_insert_with(HashMap::new);
        if m.get(&c.sub).is_some_and(|(n, x, at)| (*n == name && *x == f) || now - at < TELL_EVERY) {
            return;
        }
        m.insert(c.sub.clone(), (name.clone(), f.clone(), now));
    }
    if call(&["report", &c.sub, &name, &f]).is_err() {
        // 没报成：过两分钟再报
        if let Some(x) = TOLD.lock().unwrap().as_mut().and_then(|m| m.get_mut(&c.sub)) {
            x.1.clear();
        }
    }
}

/// 主任务一路的进展（那句小结每变一次记一条）：(什么时候, 那句话)，旧的在前
fn trail(app: &crate::App, sub: &str) -> Vec<(i64, String)> {
    app.store.setting(&format!("reception-trail:{sub}")).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

const TRAIL: usize = 12;
/// 有新的一句就接上；没变返回 None
fn add_step(mut l: Vec<(i64, String)>, now: i64, text: &str) -> Option<Vec<(i64, String)>> {
    let t = text.trim();
    if t.is_empty() || l.last().is_some_and(|x| x.1 == t) {
        return None;
    }
    l.push((now, t.to_string()));
    l.drain(..l.len().saturating_sub(TRAIL));
    Some(l)
}

fn steps_text(steps: &[(i64, String)]) -> String {
    let at = |ms: i64| {
        let tm = crate::local(ms);
        format!("{:02}-{:02} {:02}:{:02}", tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
    };
    steps.iter().map(|(t, x)| format!("- {} {x}", at(*t))).collect::<Vec<_>>().join("\n")
}

/// 写给处理方的上下文：(写的什么, 什么时候看的)
static CONTEXTS: Mutex<Option<HashMap<String, (String, i64)>>> = Mutex::new(None);

/// 把档案报给渠道（桥太旧不认识就算没报成，过会儿再试）
fn tell_profile(sub: &str, text: &str) -> bool {
    let Some(mut ch) = cmd(&["profile", sub]).and_then(|mut x| x.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()) else { return false };
    if let Some(mut si) = ch.stdin.take() {
        let _ = si.write_all(text.as_bytes());
    }
    ch.wait().is_ok_and(|s| s.success())
}

/// 主任务有进展、改名、有新提交：一分钟内重写上下文，下一条消息来时处理方看到的就是新的
fn keep_context(app: &Shared, c: &Conf) {
    let now = yade_core::now_ms();
    if CONTEXTS.lock().unwrap().get_or_insert_with(HashMap::new).get(&c.sub).is_some_and(|x| now - x.1 < 60_000) {
        return;
    }
    if let Some(l) = add_step(trail(app, &c.sub), now, &crate::doing::of(&c.main, false).unwrap_or_default()) {
        let _ = app.store.set_setting(&format!("reception-trail:{}", c.sub), &serde_json::to_string(&l).unwrap_or_default());
    }
    let text = context_text(app, c);
    let same = CONTEXTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(c.sub.clone(), (text.clone(), now)).is_some_and(|x| x.0 == text);
    if !same {
        write_context(app, c);
    }
}

/// 给处理方的上下文：只从白名单来（标题、两段 focus、那句进展小结、你写的进展 / 待拍板、仓库和最近提交），不读主任务的对话
pub fn context_text(app: &Shared, c: &Conf) -> String {
    let main_title = app.store.tasks().into_iter().find(|t| t.id == c.main).map(|t| t.title).unwrap_or_default();
    let dir = project_dir(app, &c.main).unwrap_or_default();
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let branch = if dir.is_empty() { String::new() } else { git(&["rev-parse", "--abbrev-ref", "HEAD"]) };
    let log = if dir.is_empty() { String::new() } else { git(&["log", "-5", "--format=- %h %s（%cr）"]) };
    let or_none = |s: &str| if s.trim().is_empty() { "无".to_string() } else { s.trim().to_string() };
    format!(
        "# 本 session 上下文（ADE 写）\n## 在做什么\n{}\n负责：{}\n现在：{}\n## 进展（可对外说）\n{}\n## 待主人拍板（被问到就答「这个我还没定，定了告诉你」，不替主人定）\n{}\n## 内部进展（自动记的，只帮你看懂问题、判断该查哪里；没核实、可能没定，不要转述给对方。对方问进度，去代码和线上查实了再答）\n{}\n## 关键位置\n- 目录：{}{}\n{}\n{ASK_RULE}",
        main_title,
        or_none(&c.duty),
        or_none(&c.now),
        or_none(&c.notes),
        or_none(&c.pending),
        or_none(&steps_text(&trail(app, &c.sub))),
        if dir.is_empty() { "无" } else { &dir },
        if branch.is_empty() { String::new() } else { format!("（分支 {branch}）") },
        if log.is_empty() { String::new() } else { format!("- 最近提交：\n{log}") },
    )
}

/// 要用户定的事先递到 ADE（写在给处理方的上下文里；递不到它就走原来的渠道，不会丢）
const ASK_RULE: &str = "\n## 对外说话\n你就是主人在说话：发给别人的每句话都用第一人称「我」，不写主人的名字，也不写「主人」「某某让我转告」。要 @ 群里的人就写 @姓名。\n\
回复要短，像同事在聊天软件里随手打的字：第一句就是结论，问什么答什么，一两句能说清就一两句；对方逐条问的才逐条答，每条一两句。用大陆同事平时说话的词，不要书面腔、翻译腔、客服腔：不写「逐条回你」「综上」「需要注意的是」「希望对你有帮助」，不复述对方的话，不讲自己怎么查的，不用表情和加粗。长清单、字段表不往消息里贴，给文件位置再说一句关键的，对方点名要全文才发。发之前删掉多余的句子，但对方要的结论、数字、要他做的事不能漏。写给主人看的问题、背景和 --reply 也照这个来。\n\n## 要主人定的事、要告诉主人的事：用 ade owner\n\
主人在用 ADE 看这个接待，凡是要「私聊主人 / 发卡片给主人」的，一律改用这条命令，不要再用你说明里那条直接发给主人的命令（两边都发会让主人看到重复的）：\n\
`ade owner \"<一个问题>\" --options \"<推荐的>=<选了会怎样>|<另一个>=<选了会怎样>\" --why \"<背景>\" --from <提问人那条的 message_id> --who <提问人真名> --reply \"<已经查清、要一起回给对方的内容>\"`\n\
例：`ade owner \"没有展示时间时，用收到回调的时间代替吗？\" --options \"先不代替=这两路收入暂不参与调额，等上游补齐。回对方：先不代替，等上游把展示时间补齐再说|代替=马上能调额，回调延迟时可能算错时段。回对方：可以，先用收到回调的时间代替\" --why \"对方复验时提的；设计文档写明不能代替，上游的展示时间已在测试环境\" …`\n\
- 主人没看过原消息，只看这一条就要能定。一次只问一件事，问题是一句话（40 字以内）、能直接选；几件事就分几次问。\n\
- 必须给 2–4 个选项，每项 12 字以内，第一个放你推荐的，= 后面写选了会怎样，最后写「回对方：<选了这个，发给对方的原话>」。这句 ADE 会原样发出去，主人在选项里能先看到：第一人称、像随手打的字，直接说结果和对方接下来要做什么，不要带问题、选项名和内部操作步骤。选完还得动手才算数的，写「要办」，不写这句（见下面）。例：`先不代替=这两路暂不参与调额。回对方：先不代替，等上游把展示时间补齐再说`。\n\
- 要排期、要先后顺序的，你先拟出具体方案当选项，不要让主人从零写。\n\
- 背景两三句：谁提的、你查到的关键事实、为什么推荐第一个。少用缩写和内部代号，不写消息编号、命令。\n\
- 不需要主人拿主意、也不需要主人动手的，做完直接回，不要问；能自己查清、照已定的结论就能答的，也直接答。已经给对方回了结论的，不要再来问主人；主人不定你就没法往下答的才问。知道提问人真名才写 --who，不写「同事」这类。\n\
- 只是说一声、不用主人答的加 --fyi；没有新信息就不要发。\n\
- 选完还得有人动手才算数的（跑任务、上线、开机器、加白名单、查一份数据），主人点了选项不等于做完。这个选项的说明末尾写「要办：<具体做什么、办到什么算完>」，不写「回对方」：主人选了它，ADE 交给主 agent 去办，办完拿真实结果回给对方。例：`--options \"先开2台=够做对比。要办：开 2 台测试机，拿到连接方式|先不开=这部分测试顺延。回对方：机器这周先不开，这部分往后放\"`。「回对方」里不能把还没做的事说成做完了；问之前就做完、查清的，写进 --reply。没办完之前，谁都不要去回「已定、开好后发你」这种话。\n\
- 收到主人在消息渠道里的「选择」时，那一项的说明里有「要办：」，或者同一条消息还有没办完的：只结案，不回对方，ADE 会等办完再回。其他的由你回：已经查清的部分加上那一项「回对方：」后面的话，不带问题和选项名。\n\
- 有要主人定的，先等主人定完再给对方回结论：「收到」一共只说一次：前面没回过话的，回一句「收到，我看一下，稍后回你」结案；已经回过「在查」的，不要再发，直接结案。不把没定的事列给对方，也不先发一半。已经查清的部分写进 --reply（第一人称，写给对方看的）；同一条消息问了几件事，都定完 ADE 才会合成一条回给提问人，你不用等、也不用再转告。主人没及时看，ADE 会自动转到原来的渠道。\n\
- 这条命令报错（退出码不是 0）时，才用原来的办法。\n";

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
            cwd: m.cwd.clone(),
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

const EXPIRED: &str = "登录失效了，收不到新消息";
/// 刚重新登录过：别等下一轮，马上看看能不能接上
static PROBE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 消息渠道现在登录着没有：能列出机器人就是登录着
fn signed_in() -> bool {
    call_json(&["bots"]).is_some_and(|v| v.as_array().is_some_and(|l| !l.is_empty()))
}

/// 重新登录用的命令：桥在 info 的 login 里给；没给就是监听那个工具的 login
fn login_cmd(info: &serde_json::Value) -> Option<String> {
    let own = info["login"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    own.or_else(|| info["listen"].as_str()?.split_whitespace().next().map(|t| format!("{t} login")))
}

/// 用户点「开始接待」「重新登录」：登录失效了就出一张卡片让用户贴新凭证，没失效直接接上
pub fn open(app: &Shared, sub: &str) -> Result<String, String> {
    if get(app, sub).is_some_and(|c| c.relogin) && !signed_in() {
        let i = info().ok_or("没有装消息桥")?;
        let cmd = login_cmd(&i).ok_or("不知道怎么重新登录")?;
        let why = i["login_tip"].as_str().unwrap_or("登录过期了：去机器人平台换一个新的个人 Key，贴在这里");
        let path = Command::new("/bin/zsh").args(["-l", "-c", r#"print -r -- "$HOME/.yolo/ade/bin:$PATH""#]).stdin(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        crate::secret::start(sub, why, &cmd, "", &path)?;
        return Ok("把新的凭证贴到输入框上面那张卡片里".into());
    }
    PROBE.store(true, std::sync::atomic::Ordering::Relaxed);
    start(app, sub).map(|_| "开始接待了".into())
}

/// 重新登录的命令跑完了：成了就都接上，没成把原因写出来
pub fn login_done(app: &Shared, sub: &str, code: Option<i32>, text: &str) {
    if code == Some(0) {
        PROBE.store(true, std::sync::atomic::Ordering::Relaxed);
    } else if let (Some(mut c), Some(_)) = (get(app, sub).filter(|c| c.relogin), code) {
        let last = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("没登录上");
        c.err = Some(format!("{EXPIRED}（{}）", last.chars().take(120).collect::<String>()));
        save(app, &c);
    }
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
    let _ = keep_model(app, &c);
    let log_dir = yade_core::store::workspace_root().join("run/reception");
    let _ = std::fs::create_dir_all(&log_dir);
    let log = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join(format!("{sub}.log"))).map_err(|e| e.to_string())?;
    let (name, f) = (shown_name(app, &c), focus(app, &c));
    let child = cmd(&["listen", sub, &c.bot, &name, &f, &c.main])
        .ok_or("没有装消息桥")?
        .current_dir(&dir)
        .env("YADE_RECEPTION", sub)
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| format!("起不来：{e}"))?;
    map.insert(sub.to_string(), child);
    TOLD.lock().unwrap().get_or_insert_with(HashMap::new).insert(sub.to_string(), (name, f, yade_core::now_ms()));
    (c.on, c.relogin, c.err) = (true, false, None);
    save(app, &c);
    Ok(())
}

/// 停止：立刻撤监听；返回桥列出的还没回完的消息
pub fn stop(app: &Shared, sub: &str) -> Result<String, String> {
    let mut c = get(app, sub).ok_or("找不到这个接待")?;
    (c.on, c.relogin) = (false, false);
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
        let _ = call(&["report", sub, &shown_name(app, &c), &focus(app, &c)]);
    }
    Ok(c)
}

/// 任务里找人：用这个任务接待的机器人（没有就用默认的）替你发一条过去。只发，不等回复、不转回任务
pub fn send(app: &Shared, task: &Task, to: &str, text: &str) -> Result<String, String> {
    send_as(app, &task.parent.clone().unwrap_or_else(|| task.id.clone()), to, text)
}

/// 同上，但话是 agent 自己要发的：桥据此决定哪些对象不能替你说（如给机器人的话算你本人说的）。
/// 要你同意才能发的会等很久：先让 agent 回去，有了结果再告诉它
pub fn agent_send(app: &Shared, task: &Task, to: &str, text: &str) -> Result<String, String> {
    let main = task.parent.clone().unwrap_or_else(|| task.id.clone());
    let name = to.strip_prefix("group:").unwrap_or(to).to_string();
    // (发的结果, agent 已经先回去了)
    let sent = Arc::new(Mutex::new((None::<Result<String, String>>, false)));
    {
        let (app, main, me, to, text, name, sent) = (app.clone(), main.clone(), task.id.clone(), to.to_string(), text.to_string(), name.clone(), sent.clone());
        std::thread::spawn(move || {
            let r = post(&app, &main, &to, &text, "agent");
            let mut s = sent.lock().unwrap();
            if s.1 {
                crate::progress::tell_now(&me, match r {
                    Ok(_) => format!("刚才给「{name}」的消息已经发出去了"),
                    Err(e) => format!("刚才给「{name}」的消息没发出去：{e}"),
                });
            } else {
                s.0 = Some(r);
            }
        });
    }
    let sub = of_main(app, &main).map(|c| c.sub).unwrap_or_default();
    let began = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut s = sent.lock().unwrap();
        if let Some(r) = s.0.take() {
            return r;
        }
        let held = waits_of(&sub).iter().any(|a| a["send_to"] == name.as_str());
        if held || began.elapsed().as_secs() >= 60 {
            s.1 = true;
            let why = if held { "消息里有要用户确认的内容，ADE 已经在这个任务页上给出「同意 / 不发」，用户点了同意就自动发出" } else { "渠道那边还没有回应" };
            return Ok(format!("还没发出去：{why}。发出去或没发成，ADE 都会告诉你；不用等、不用盯，别重发，也不用让用户回一句「已同意」。"));
        }
    }
}

/// main 是主任务的 id：它接了机器人就用那个，没有就用默认的
pub fn send_as(app: &Shared, main: &str, to: &str, text: &str) -> Result<String, String> {
    post(app, main, to, text, "")
}

fn post(app: &Shared, main: &str, to: &str, text: &str, by: &str) -> Result<String, String> {
    info().ok_or("没有装消息桥")?;
    let bot = match of_main(app, main) {
        Some(c) => c.bot,
        None => bots().into_iter().next().ok_or("没有能用的机器人")?,
    };
    let sub = of_main(app, main).map(|c| c.sub).unwrap_or_default();
    call(&["send", &bot, to, text, &sub, by])?;
    Ok(format!("已发给 {to}"))
}

/// 你在接待页亲自回一条消息（以机器人身份）
pub fn reply(app: &Shared, sub: &str, message_id: &str, text: &str) -> Result<(), String> {
    get(app, sub).ok_or("找不到这个接待")?;
    if !message_id.starts_with("om_") || text.trim().is_empty() {
        return Err("要回哪条、回什么".into());
    }
    // 任务自己收的那几条：用任务那边的身份回，那批才算回完
    let c = get(app, sub).unwrap_or_default();
    let its = main_feed(app, &c).iter().any(|b| b["id"] == message_id);
    call(&["reply", if its { &c.main } else { sub }, message_id, text.trim()]).map(|_| ())
}

/// 能转交给哪几个接待：同一个机器人、正在接待的（编号, 名字）
pub fn targets(app: &Shared, sub: &str) -> Vec<serde_json::Value> {
    let Some(me) = get(app, sub) else { return vec![] };
    let tasks = app.store.tasks();
    let live = |c: &Conf| c.sub != sub && c.bot == me.bot && running(&c.sub) && tasks.iter().any(|t| t.id == c.sub && !t.archived);
    all(app).iter().filter(|c| live(c)).map(|c| serde_json::json!({"id": c.sub, "name": shown_name(app, c)})).collect()
}

/// 分错了：这条（连着发的几条一起）转给另一个接待，这边停手、不再回
pub fn move_to(app: &Shared, sub: &str, message_id: &str, target: &str) -> Result<String, String> {
    let c = get(app, sub).ok_or("找不到这个接待")?;
    let to = targets(app, sub).into_iter().find(|t| t["id"] == target).ok_or("那边没在接待，转不过去")?;
    if !message_id.starts_with("om_") {
        return Err("这条不是别人发来的消息，转不了".into());
    }
    let its = main_feed(app, &c).iter().any(|b| b["id"] == message_id);
    call(&["move", if its { &c.main } else { sub }, message_id, target])?;
    Ok(format!("已转给「{}」", to["name"].as_str().unwrap_or("")))
}

/// 接待请用户定的一件事。渠道支持同步时两边都能答，一边答了另一边跟着变成已答；
/// 不支持时同一时间只在一处能答：先在 ADE（open），放久了没答转到消息渠道（sent），那边答了这边跟着收起
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Ask {
    pub id: String,
    pub at: i64,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    /// 和选项一一对应：选了会怎样
    #[serde(default)]
    pub effects: Vec<String>,
    /// 背景
    #[serde(default)]
    pub why: String,
    /// 提问人那条消息；空 = 没有可回的
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub who: String,
    /// open 在 ADE 等你 | sent 转到消息渠道等你 | done 定了 | fyi 只是说一声
    pub state: String,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub done_at: i64,
    /// 消息渠道里那张卡片的编号；空 = 没发，或那边的卡片同步不了
    #[serde(default)]
    pub card: String,
    /// 那张卡片上选了什么，由 ADE 去办、去回；不是的（旧的桥）由处理方去回
    #[serde(default)]
    pub own: bool,
    /// 已经查清、等定完一起回给对方的内容
    #[serde(default)]
    pub reply: String,
    /// 这个决定已经回给对方了（或由处理方去回）
    #[serde(default = "before")]
    pub told: bool,
    /// 去办的是哪个主任务：只在给页面看时填上，不存
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub main: String,
    /// 不是选择，是你定完之后要办的事：交给主 agent，办完拿真实结果回给对方
    #[serde(default)]
    pub todo: bool,
    /// 主 agent 说的：这件事暂时在等什么（给用户看的一句话）。空 = 没在等
    #[serde(default)]
    pub wait: String,
    #[serde(default)]
    pub wait_at: i64,
    /// 你在 ADE 里点了、还没发出去的：选的是什么、什么时候点的（0 = 没有）。点了先记在这里，联网的几步在后台做
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pick: String,
    #[serde(default)]
    pub picked: i64,
    /// 点过、一直没发出去的原因：按钮放开，让你再点
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub err: String,
    /// 用户当初定的是哪件事（text 是写给 agent 的办事说明）：只在给页面看时填上，不存
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub topic: String,
}

const SAY: &str = "回对方";

/// 选项说明里「回对方：……」：选了这个，原样发给对方的话。返回（前面的说明，要发的话）
fn split_say(effect: &str) -> (&str, Option<&str>) {
    for mark in ["回对方：", "回对方:"] {
        if let Some((a, b)) = effect.split_once(mark) {
            let b = b.trim();
            return (a.trim(), (!b.is_empty()).then_some(b));
        }
    }
    (effect, None)
}

/// 你的这个决定，对方该看到的话；还要去办的、「不用管」的没有话要说
fn say(a: &Ask) -> Option<String> {
    let Some(i) = a.options.iter().position(|o| *o == a.answer) else {
        return (!a.answer.is_empty()).then(|| a.answer.clone()); // 自己写的、办完的结果，原样发
    };
    let effect = a.effects.get(i).map(String::as_str).unwrap_or_default();
    if step_of(effect).is_some() {
        return None; // 由办完的那件来说
    }
    Some(split_say(effect).1.unwrap_or(&a.answer).to_string())
}

/// 选项说明里「要办：……」后面的那件事（以前写的是「要你去：」）
fn step_of(effect: &str) -> Option<String> {
    let e = split_say(effect).0;
    let s = ["要办：", "要办:", "要你去：", "要你去:"].iter().find_map(|m| e.split_once(m))?.1.trim().trim_end_matches(['。', '；']);
    (!s.is_empty()).then(|| s.to_string())
}

/// 选中的那项里要办的事
fn chosen_step(a: &Ask) -> Option<String> {
    let i = a.options.iter().position(|o| *o == a.answer)?;
    step_of(a.effects.get(i)?)
}

/// 刚定的那项还要动手：列成一件在办的事。没办完，whole_reply 就不会去回对方
fn follow_up(a: &Ask, now: i64) -> Option<Ask> {
    Some(Ask {
        id: uuid::Uuid::new_v4().to_string(),
        at: now,
        text: chosen_step(a)?,
        why: format!("你选了「{}」", a.answer),
        from: a.from.clone(),
        who: a.who.clone(),
        state: "open".into(),
        todo: true,
        ..Default::default()
    })
}

/// 要办的这件，是用户定哪件事时定下来的
fn topic_of<'a>(list: &'a [Ask], job: &Ask) -> Option<&'a str> {
    if !job.todo {
        return None;
    }
    list.iter().find(|a| !a.todo && a.from == job.from && chosen_step(a).as_deref() == Some(&job.text)).map(|a| a.text.as_str())
}

/// 说了要动手，却没写成「要办」：退回去补上，不然你一点选项就当办完回出去了
fn hidden_step(why: &str, effects: &[String]) -> bool {
    !effects.iter().any(|e| step_of(e).is_some())
        && std::iter::once(why).chain(effects.iter().map(|e| split_say(e).0)).any(|t| {
            ["你在", "你去", "你先", "你来", "你亲自", "你下单", "你开", "你建", "你授权", "你提供", "你买", "主人去", "主人在", "主人先", "主人下单"].iter().any(|w| ["需要", "要", "得", "请"].iter().any(|p| t.contains(&format!("{p}{w}"))))
        })
}

/// 选项还没选，要发的话却说已经做完了：返回那句
fn done_already(effects: &[String]) -> Option<&str> {
    effects.iter().filter(|e| step_of(e).is_none()).filter_map(|e| split_say(e).1).find(|s| {
        ["上线了", "发布了", "发了", "弄好了", "改好了", "开好了", "修好了", "做好了", "加好了", "配好了", "跑完了", "处理了", "续上了", "出来了", "加上了", "开通了"].iter().any(|w| s.contains(w))
    })
}

/// 交给主 agent 去办的那句话
fn job_note(a: &Ask) -> String {
    let id: String = a.id.chars().take(8).collect();
    let who = if a.who.is_empty() { "对方" } else { &a.who };
    format!(
        "{ROLE}里用户已经拿了主意（{}），现在由你去办：{}。能做的直接做，不要再问用户做不做；只有用户本人才做得了的那一步（登录、付款、你没有权限的），在你这里跟用户说清楚要点什么。\
         办完、确认真的生效了，运行 `ade decided {id} \"<发给{who}的原话：第一人称，一两句，只说真实结果>\"`，ADE 马上回给{who}；没办成也这样交，照实说。没结果之前不要交，也不要另外去回{who}。\
         要等别人、等时间，现在办不下去的，停下之前运行 `ade decided {id} --wait \"<在等谁做什么，等到后你接着做什么>\"`：这句直接显示给用户看，一句大白话，不写编号和内部名词",
        a.why, a.text
    )
}

/// 交出去的事：编号 → （说过几次，上次什么时候）。只记在内存里：ADE 重启后没办完的会再说一次
static GIVEN: Mutex<Option<HashMap<String, (u8, i64)>>> = Mutex::new(None);

/// 该不该（再）跟主 agent 说：没说过的马上说；一小时没结果的再提一次，最多四次。
/// 它停下来了却没交结果，多半是忘了：第一次提醒提前到十分钟
fn due(seen: Option<(u8, i64)>, now: i64, stopped: bool) -> bool {
    seen.is_none_or(|(n, at)| n < 4 && now - at > if stopped && n == 1 { STOPPED } else { 3_600_000 })
}

const STOPPED: i64 = 10 * 60_000;
/// 说了在等别人的：不按「没交结果」去催，隔这么久才问一次等到了没有
const WAITING: i64 = 24 * 3_600_000;

/// 主 agent 这么久没动静了（后台也没有命令在跑；一直开着的本地服务不算）
fn stopped(app: &crate::App, main: &str, now: i64) -> bool {
    app.terminals.activity(main).is_some_and(|(alive, last)| alive && now - last > STOPPED) && crate::terminal_jobs(app).get(main).is_none_or(|j| j.iter().all(|x| x.service))
}

/// 该说就记下这一次，返回以前说过几次。看和记一起做：几处同时来问，只有一处会去说
fn claim(id: &str, now: i64, stopped: bool) -> Option<u8> {
    let mut g = GIVEN.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let seen = m.get(id).copied();
    let n = due(seen, now, stopped).then(|| seen.map_or(0, |s| s.0))?;
    m.insert(id.to_string(), (n + 1, now));
    Some(n)
}

/// 定了要办的事交给主 agent
fn hand_jobs(app: &crate::App, c: &Conf) {
    let now = yade_core::now_ms();
    let list = asks(app, &c.sub);
    let mut left = list.iter().filter(|a| a.todo && a.state != "done").peekable();
    let stopped = left.peek().is_some() && stopped(app, &c.main, now);
    for a in left {
        if !a.wait.is_empty() {
            if now - a.wait_at > WAITING && set_wait(app, &c.sub, &a.id, &a.wait).is_ok() {
                crate::progress::tell_now(&c.main, format!("你一天前说这件在等：「{}」。等到了就接着办，还在等就不用管：{}", a.wait, job_note(a)));
            }
        } else if let Some(n) = claim(&a.id, now, stopped) {
            let again = if n > 0 { "这件还没交结果，办完了就交，还在等的不用管：" } else { "" };
            crate::progress::tell_now(&c.main, format!("{again}{}", job_note(a)));
        }
    }
}

/// 记下这件事在等什么；空 = 不等了
fn set_wait(app: &crate::App, sub: &str, id: &str, text: &str) -> Result<(), String> {
    let _g = ASKS.lock().unwrap();
    let mut list = asks(app, sub);
    let a = list.iter_mut().find(|a| a.id == id && a.todo && a.state != "done").ok_or("这件事已经有结果了")?;
    a.wait = text.into();
    a.wait_at = yade_core::now_ms();
    save_asks(app, sub, &list)
}

/// 你在页面上看过这条消息所在的会话：消息渠道那边的未读数跟着减。桥不支持、没标成都不要紧
pub fn read(sub: &str, id: &str) {
    let _ = call(&["read", sub, id]);
}

/// 你在页面上点了「让它接着办」：马上再交代一次；它的终端关了就先接回来
pub fn push(handle: &tauri::AppHandle, app: &Shared, sub: &str, id: &str) -> Result<String, String> {
    let sub = holder(app, sub, id);
    let c = all(app).into_iter().find(|c| c.sub == sub).ok_or("找不到这个接待")?;
    let list = asks(app, &sub);
    let a = list.iter().find(|a| a.id == id && a.todo && a.state != "done").ok_or("这件事已经有结果了")?;
    set_wait(app, &sub, id, "")?; // 先清再叫它：它一醒来就可能写上新的
    let note = format!("用户在问这件事办得怎么样，没办完就接着办：{}", job_note(a));
    if app.terminals.activity(&c.main).is_some_and(|(alive, _)| alive) {
        crate::progress::tell_now(&c.main, note);
    } else {
        let t = app.store.tasks().into_iter().find(|t| t.id == c.main).ok_or("主任务已经删了")?;
        let cwd = t.cwd.clone().or_else(|| app.store.project(&t.project).map(|p| p.path)).ok_or("找不到它的目录")?;
        crate::resume_task(handle, app, &t.id, cwd, Some(note), false)?;
        let _ = handle.emit("tasks-changed", ());
    }
    GIVEN.lock().unwrap().get_or_insert_with(HashMap::new).entry(id.to_string()).or_insert((1, 0)).1 = yade_core::now_ms();
    Ok("已经让主任务接着办".into())
}

/// 接待页上看的：自己问的，加上改派过来的消息在原来那个接待里问的。
/// 不带上的话，这边看不到你定了什么、回了什么，像是没人理
pub fn asks_shown(app: &crate::App, sub: &str) -> Vec<Ask> {
    let of = |c: &Conf| {
        let list = asks(app, &c.sub);
        list.iter().filter_map(|a| Some(Ask { main: c.main.clone(), topic: topic_of(&list, a).unwrap_or_default().into(), ..as_shown(a)? })).collect::<Vec<_>>()
    };
    let confs = all(app);
    let others: Vec<Ask> = confs.iter().filter(|c| c.sub != sub).flat_map(of).filter(|a| !a.from.is_empty()).collect();
    let own = confs.iter().find(|c| c.sub == sub).map(of).unwrap_or_else(|| asks(app, sub).iter().filter_map(as_shown).collect());
    if others.is_empty() {
        return own;
    }
    let known = LAST_FEED.lock().unwrap().as_ref().and_then(|m| m.get(sub).cloned());
    with_moved(own, others, &known.unwrap_or_else(|| ids_of(&feed(app, sub))))
}

/// 点过、正在发的：页面上不再让你点（going）；点的是「不用管」就直接收起
fn as_shown(a: &Ask) -> Option<Ask> {
    match (a.picked > 0 && a.state != "done", a.pick.is_empty()) {
        (true, true) => None,
        (true, false) => Some(Ask { state: "going".into(), ..a.clone() }),
        _ => Some(a.clone()),
    }
}

fn with_moved(mut own: Vec<Ask>, others: Vec<Ask>, here: &[String]) -> Vec<Ask> {
    own.extend(others.into_iter().filter(|a| here.contains(&a.from)));
    own.sort_by_key(|a| a.at);
    own
}

/// 每个接待里有哪些消息（最近一次看到的）
static LAST_FEED: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

fn ids_of(feed: &serde_json::Value) -> Vec<String> {
    feed.as_array().map(|l| l.iter().filter_map(|b| b["id"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// 这件事记在哪个接待里：改派过来的记在原来那个里
fn holder(app: &crate::App, sub: &str, id: &str) -> String {
    let has = |s: &str| asks(app, s).iter().any(|a| a.id == id);
    if has(sub) { sub.to_string() } else { all(app).into_iter().map(|c| c.sub).find(|s| has(s)).unwrap_or_else(|| sub.to_string()) }
}

/// 旧版本存下来的没有这一项：那时定一件回一件，已经定了的都回过了
fn before() -> bool {
    true
}

/// 同一条消息问了你几件事：都定完了才回，和已经查清的内容合成一条。还有没定的返回 None
fn whole_reply(list: &[Ask], from: &str) -> Option<String> {
    let same: Vec<&Ask> = list.iter().filter(|a| a.from == from && a.state != "fyi").collect();
    if same.iter().any(|a| matches!(a.state.as_str(), "open" | "sent")) {
        return None;
    }
    let new: Vec<&&Ask> = same.iter().filter(|a| !a.told && !a.answer.is_empty()).collect();
    let mut known: Vec<&str> = vec![];
    for a in &new {
        if !a.reply.is_empty() && !known.contains(&a.reply.as_str()) {
            known.push(&a.reply);
        }
    }
    let said = new.iter().filter_map(|a| say(a)).collect::<Vec<_>>().join("\n");
    if said.is_empty() {
        return None;
    }
    Some(if known.is_empty() { said } else { format!("{}\n\n{said}", known.join("\n")) })
}

/// 在 ADE 里放多久没人答就转到消息渠道
const ASK_WAIT: i64 = 10 * 60_000;
/// 读 → 改 → 写要一口气做完。只在读写存档的一瞬间占着，联网时不占：不然点一下要等别的接待收发完
static ASKS: Mutex<()> = Mutex::new(());

/// 一个接待的问题同一时间只由一处去联网（收卡片、转走、回给对方）：你点答案和「到点转走」撞上时，不能两边都发
fn turn(sub: &str) -> Arc<Mutex<()>> {
    static TURNS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
    TURNS.lock().unwrap().get_or_insert_with(HashMap::new).entry(sub.to_string()).or_default().clone()
}

/// 联网的几步做完，把这一趟改动过的写回去：期间你点了别的、又来了新的事，都还在
fn merge_asks(app: &crate::App, sub: &str, before: &[Ask], after: &[Ask]) -> Result<(), String> {
    let _g = ASKS.lock().unwrap();
    save_asks(app, sub, &merged(asks(app, sub), before, after))
}

fn merged(mut now: Vec<Ask>, before: &[Ask], after: &[Ask]) -> Vec<Ask> {
    for a in after {
        let old = before.iter().find(|b| b.id == a.id);
        if old == Some(a) {
            continue;
        }
        match now.iter_mut().find(|x| x.id == a.id) {
            Some(x) => {
                let mine = Ask { pick: x.pick.clone(), picked: x.picked, err: x.err.clone(), ..a.clone() };
                *x = if a.state == "done" { Ask { picked: 0, err: String::new(), ..mine } } else { mine };
            }
            None if old.is_none() => now.push(a.clone()),
            None => {}
        }
    }
    now
}

/// 「同事」「提问人」这类不是名字
fn no_name(who: &str) -> bool {
    ["同事", "有人", "对方", "提问人"].iter().any(|g| who.contains(g))
}

pub fn asks(app: &crate::App, sub: &str) -> Vec<Ask> {
    let mut l: Vec<Ask> = app.store.setting(&format!("reception-asks:{sub}")).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    l.retain(|a| !a.text.starts_with("--")); // 敲错命令变成的「请示」
    for a in l.iter_mut() {
        if no_name(&a.who) {
            a.who.clear();
        }
        if a.todo && a.state != "done" {
            // 旧版本存的带「办好了 / 先不办」和提前写好的回话
            a.state = "open".into();
            a.options.clear();
            a.effects.clear();
        }
    }
    l
}

fn save_asks(app: &crate::App, sub: &str, list: &[Ask]) -> Result<(), String> {
    let keep = &list[list.len().saturating_sub(100)..];
    app.store.set_setting(&format!("reception-asks:{sub}"), &serde_json::to_string(keep).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// 「选项=选了会怎样|…」拆开；让人看了没法定的退回去重写：没选项、问题太长、一次问几件事
fn parse_ask(text: &str, options: &str, fyi: bool) -> Result<(Vec<String>, Vec<String>), String> {
    if text.trim().is_empty() || text.trim_start().starts_with('-') {
        return Err("要写一句话：想让主人定什么".into());
    }
    if fyi {
        return Ok((vec![], vec![]));
    }
    let (labels, effects): (Vec<String>, Vec<String>) = options.split('|').map(str::trim).filter(|o| !o.is_empty()).map(|o| {
        let (l, e) = o.split_once(['=', '＝']).unwrap_or((o, ""));
        (l.trim().to_string(), e.trim().to_string())
    }).unzip();
    if !(2..=4).contains(&labels.len()) {
        return Err("要给 2–4 个选项（用 | 分隔，第一个放你推荐的）；要排期、排先后的，先拟出具体方案当选项。几件事就分几次问".into());
    }
    if let Some(l) = labels.iter().find(|l| l.is_empty() || l.chars().count() > 12) {
        return Err(format!("选项「{l}」要 1–12 个字，说明写在 = 后面"));
    }
    if effects.iter().any(|e| e.is_empty()) {
        return Err("每个选项都要写 =<选了会怎样>".into());
    }
    if text.trim().contains('\n') || text.chars().count() > 60 {
        return Err("问题写成一句话（40 字以内），背景放到 --why".into());
    }
    Ok((labels, effects))
}

#[allow(clippy::too_many_arguments)]
pub fn ask(app: &Shared, sub: &str, text: &str, options: &str, why: &str, from: &str, who: &str, reply: &str, fyi: bool) -> Result<String, String> {
    get(app, sub).ok_or("这不是接待")?;
    let text = text.replace("\\n", "\n");
    let (options, effects) = parse_ask(&text, options, fyi)?;
    let why = why.replace("\\n", "\n");
    if !fyi && !from.is_empty() && effects.iter().any(|e| split_say(e).1.is_none() && step_of(e).is_none()) {
        return Err("每个选项的说明末尾都要写「回对方：<选了这个，发给对方的原话>」：第一人称，直接说结果，不带问题和内部步骤；选完还要动手的，改写「要办：<具体做什么>」".into());
    }
    if !fyi {
        if let Some(s) = done_already(&effects) {
            return Err(format!("「回对方：{s}」说成已经做完了，可主人还没选。选完才去做的：去掉这句，写「要办：<具体做什么、办到什么算完>」，办完再拿真实结果回；问之前就做完、查清的：写进 --reply，「回对方」只说这次的决定"));
        }
    }
    // 要办的那项，办之前写好的回话不作数
    let effects: Vec<String> = effects.iter().map(|e| match split_say(e) { (a, Some(_)) if step_of(e).is_some() => a.to_string(), (a, Some(b)) => format!("{a}\n{SAY}：{b}").trim().to_string(), _ => e.clone() }).collect();
    if !fyi && hidden_step(&why, &effects) {
        return Err("里面有选完还要动手的事：在对应选项的说明末尾写「要办：<具体做什么、办到什么算完>」，办完才回给对方。都不用动手的，换个说法别写「需要你……」".into());
    }
    let who = if no_name(who) { "" } else { who };
    // 同一件事重试了一遍：不重复显示
    let new = {
        let _g = ASKS.lock().unwrap();
        let mut list = asks(app, sub);
        if list.iter().any(|a| a.text == text && a.from == from && a.state != "done") {
            return Ok("已交给主人（在 ADE 里显示），不用再发到别处".into());
        }
        list.push(Ask { id: uuid::Uuid::new_v4().to_string(), at: yade_core::now_ms(), text, options, effects, why, from: from.into(), who: who.into(), reply: reply.replace("\\n", "\n").trim().into(), state: if fyi { "fyi" } else { "open" }.into(), ..Default::default() });
        save_asks(app, sub, &list)?;
        list.pop().ok_or("没记下来")?
    };
    let t = turn(sub);
    let _t = t.lock().unwrap();
    // 排队这会儿你可能已经点了：不用再往那边发
    let list = asks(app, sub);
    if let Some(a) = list.iter().find(|a| a.id == new.id && a.state == "open" && a.card.is_empty() && a.picked == 0 && !a.options.is_empty()).filter(|_| can_sync(sub)) {
        // 发不出去也没关系：ADE 里照样能答，过一会儿还会再转
        if let Ok((card, own)) = send_card(&get(app, sub).unwrap_or_default(), a) {
            merge_asks(app, sub, &list, &[Ask { card, own, ..a.clone() }])?;
        }
    }
    Ok("已交给主人（在 ADE 里显示），不用再发到别处".into())
}

fn can_sync(sub: &str) -> bool {
    call_json(&["can-sync", sub]).is_some_and(|v| v["sync"] == true)
}

/// 返回（卡片编号，选完由不由 ADE 接着办）
fn send_card(c: &Conf, a: &Ask) -> Result<(String, bool), String> {
    let mut text = a.text.clone();
    if !a.why.is_empty() {
        text += &format!("\n{}", a.why);
    }
    for (o, e) in a.options.iter().zip(&a.effects) {
        text += &format!("\n· {o}：{e}");
    }
    let r = call(&["owner", &c.sub, &c.bot, &text, &a.options.join("|"), &a.from, "own"])?;
    let v: serde_json::Value = serde_json::from_str(&r).unwrap_or_default();
    Ok((v["id"].as_str().unwrap_or_default().to_string(), v["own"] == true))
}

/// 你在 ADE 里定了：把决定回给提问的人，再告诉主 agent（要接着做事的由它做）。返回给你看的一句话
/// 点了马上记下就返回：收卡片、回给对方都要联网，慢了、没成都由后台接着办，不让你等、也不用你再点
pub fn answer(app: &Shared, sub: &str, id: &str, text: &str) -> Result<String, String> {
    let sub = holder(app, sub, id);
    get(app, &sub).ok_or("找不到这个接待")?;
    let has_from = {
        let _g = ASKS.lock().unwrap();
        let mut list = asks(app, &sub);
        let a = list.iter_mut().find(|a| a.id == id).ok_or("找不到这件事")?;
        can_pick(a, text.trim())?;
        (a.pick, a.picked, a.err) = (text.trim().into(), yade_core::now_ms(), String::new());
        let has_from = !a.from.is_empty();
        save_asks(app, &sub, &list)?;
        has_from
    };
    finish(app, &sub, id);
    Ok(match (text.trim().is_empty(), has_from) { (true, _) => "好", (_, true) => "选好了，正在回给对方", _ => "记下了" }.into())
}

fn can_pick(a: &Ask, text: &str) -> Result<(), String> {
    if a.state == "done" || a.picked > 0 {
        return Err("这件事已经定过了".into());
    }
    // 没有选项的转过去只是一句话，那边没有按钮可点：在这边照样能答；「不用管」也随时能收起
    if a.state == "sent" && !text.is_empty() && !a.options.is_empty() {
        return Err("已经转到消息渠道了，在那边答".into());
    }
    Ok(())
}

/// 隔多久再试（秒）：渠道按分钟限流，最后几次要跨过一分钟
const AGAIN: [u64; 5] = [0, 3, 10, 30, 60];

/// 后台把你点的发出去；一直不成才放开按钮，写上原因
fn finish(app: &Shared, sub: &str, id: &str) {
    let (app, sub, id) = (app.clone(), sub.to_string(), id.to_string());
    std::thread::spawn(move || {
        let mut why = String::new();
        for wait in AGAIN {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            // 上一次发成了，或者期间在渠道那边定了
            let Some(a) = asks(&app, &sub).into_iter().find(|a| a.id == id && a.state != "done" && a.picked > 0) else { return };
            match settle(&app, &sub, &id, &a.pick, true) {
                // 没报错但还没定：那边先选了，等那边的选择传过来，下一次循环会看到
                Ok(e) | Err(e) => why = e,
            }
        }
        let _g = ASKS.lock().unwrap();
        let mut list = asks(&app, &sub);
        if let Some(a) = list.iter_mut().find(|a| a.id == id && a.state != "done") {
            (a.picked, a.err) = (0, why);
            let _ = save_asks(&app, &sub, &list);
        }
    });
}

/// 上次退出时还没发完的：接着发
fn resume_picks(app: &Shared) {
    for c in all(app) {
        for a in asks(app, &c.sub).iter().filter(|a| a.picked > 0 && a.state != "done") {
            finish(app, &c.sub, &a.id);
        }
    }
}

/// 主任务里问了同一件事、你在那边答了：主 agent 把你的决定交回来，这边的框、渠道里的卡片一起收，对方也收到回复。
/// 要你动手的事它已经替你做完了：直接回，不用你再点。要你拿主意的：你在问了之后说过话，或者它引得出你以前定这件事的原话
pub fn decided(app: &Shared, main: &str, id: &str, text: &str, quote: &str) -> Result<String, String> {
    let (sub, a) = by_id(app, main, id)?;
    if a.state == "done" {
        return Ok(format!("这件事已经定了：「{}」，不用再交", a.answer));
    }
    if a.picked > 0 {
        return Ok(format!("这件事用户刚定了：「{}」，不用再交", a.pick));
    }
    let text = pick(&a.options, text)?.replace("\\n", "\n");
    if a.todo {
        if text.chars().count() < 6 {
            return Err("要写发给对方的原话：办成了什么、对方接下来看哪里，一两句".into());
        }
    } else {
        let said = app.scanner.detail(&app.store, main).is_some_and(|d| d.messages.iter().any(|m| m.role == "user" && !from_ade(&m.text) && (m.at > a.at || quoted(&m.text, quote))));
        if !said {
            return Err("用户还没答。用户以前在这里定过这件事的，加上 --said \"<用户当时的原话>\" 再交；没定过就等用户答".into());
        }
    }
    settle(app, &sub, &a.id, &text, false)
}

/// 主 agent 手上的一件，按编号开头找。返回它记在哪个接待里
fn by_id(app: &crate::App, main: &str, id: &str) -> Result<(String, Ask), String> {
    let id = id.trim();
    let c = all(app).into_iter().filter(|c| c.main == main);
    c.flat_map(|c| asks(app, &c.sub).into_iter().map(move |a| (c.sub.clone(), a))).find(|(_, a)| id.len() >= 6 && a.id.starts_with(id)).ok_or("没有这个编号的问题".into())
}

/// 主 agent 说这件事在等什么：页面上照这句写，不当成没人办
pub fn waiting(app: &crate::App, main: &str, id: &str, text: &str) -> Result<String, String> {
    let (sub, a) = by_id(app, main, id)?;
    if !a.todo {
        return Err("--wait 只用在交给你办的事上；这件是在等用户定".into());
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !(4..=80).contains(&text.chars().count()) {
        return Err("写一句话，80 字以内：在等谁做什么，等到后你接着做什么".into());
    }
    set_wait(app, &sub, &a.id, &text)?;
    Ok("记下了，用户看得到在等什么。等到了接着办，办完照常交结果".into())
}

/// 引的确实是这句话里的（空白不同不算不同；太短的说明不了什么）
fn quoted(said: &str, quote: &str) -> bool {
    let flat = |t: &str| t.split_whitespace().collect::<String>();
    let q = flat(quote);
    q.chars().count() >= 4 && flat(said).contains(&q)
}

/// ADE 自己打进去的话，不是用户说的
pub fn from_ade(t: &str) -> bool {
    let t = t.trim_start();
    t.starts_with("（ADE") || (t.starts_with("[ADE · ") && !t.starts_with("[ADE · Updated instructions"))
}

/// 交回来的得是那件事的选项（多写了说明也认，比如「现在就开，改完收回」）；对不上就让它照选项重写
fn pick(options: &[String], text: &str) -> Result<String, String> {
    let t = text.trim().trim_matches(['「', '」', '"']).trim();
    if t.is_empty() {
        return Err("要写用户选了哪个".into());
    }
    if options.is_empty() {
        return Ok(t.into());
    }
    let hit: Vec<&String> = options.iter().filter(|o| t == o.as_str()).collect();
    let hit = if hit.is_empty() { options.iter().filter(|o| t.starts_with(o.as_str())).collect() } else { hit };
    match hit.as_slice() {
        [o] => Ok(o.to_string()),
        _ => Err(format!("要写成选项之一：{}。用户的意思哪个都对不上，就请用户在接待里答", options.join(" | "))),
    }
}

/// 告诉主 agent 接待已经在问用户什么：不要再问一遍；用户在它那边答了就交回来。每件事说一次
fn open_note(app: &Shared, c: &Conf, now: i64, urgent: bool) -> Option<String> {
    let key = format!("reception-asks-told:{}", c.sub);
    let mut told: Vec<String> = app.store.setting(&key).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    // 刚问的等一分钟，和「处理了消息」那条并成一次说，免得主 agent 被叫起来两回
    let new: Vec<Ask> = asks(app, &c.sub).into_iter().filter(|a| a.state == "open" && a.picked == 0 && !a.todo && !told.contains(&a.id) && (urgent || now - a.at > 60_000)).collect();
    if new.is_empty() {
        return None;
    }
    told.extend(new.iter().map(|a| a.id.clone()));
    let n = told.len();
    let _ = app.store.set_setting(&key, &serde_json::to_string(&told[n.saturating_sub(100)..]).unwrap_or_default());
    let list: Vec<String> = new.iter().map(|a| {
        let who = if a.who.is_empty() { String::new() } else { format!("{}的事：", a.who) };
        let id: String = a.id.chars().take(8).collect();
        format!("{who}「{}」选项：{}，用 `ade decided {id} \"<选项原文>\"`", a.text, a.options.iter().map(|o| format!("「{o}」")).collect::<Vec<_>>().join(""))
    }).collect();
    Some(format!(
        "{ROLE}已经在问用户这件事，用户那边有按钮能直接答：{}。不要再拿同一件事问用户，也不要列进「要你做的」。用户在你这里定了（包括已经定过的），马上运行上面那条命令：\
         ADE 会把决定回给对方、把两边的卡片收掉，你不用再通知对方，也不要让用户再去点一次。用户以前在这里定过这件事的，不用再等用户点，加上 `--said \"<用户当时的原话>\"` 直接交。没定过的不要替用户选",
        list.join("；")
    ))
}

fn settle(app: &Shared, sub: &str, id: &str, text: &str, tell: bool) -> Result<String, String> {
    let c = get(app, sub).ok_or("找不到这个接待")?;
    let text = text.trim();
    let t = turn(sub);
    let _t = t.lock().unwrap();
    let mut before = asks(app, sub);
    let mut list = before.clone();
    let i = list.iter().position(|a| a.id == id).ok_or("找不到这件事")?;
    if list[i].todo && !list[i].card.is_empty() {
        let _ = call(&["close-card", sub, &list[i].card, if text.is_empty() { "不用管" } else { text }]);
    } else if !text.is_empty() && !list[i].card.is_empty() && list[i].state == "open" {
        // 先记下自己的答案再去收卡片：收完了、回复没发出去时，再点一次知道是自己收的，接着回
        let mine = list[i].answer == text;
        list[i].answer = text.into();
        merge_asks(app, sub, &before, &list)?;
        before = list.clone();
        let r: serde_json::Value = serde_json::from_str(&call(&["close-card", sub, &list[i].card, text])?).unwrap_or_default();
        if r["changed"] != true && !(mine && r["answer"] == text) {
            // 消息渠道那边先答了：以那边的为准，处理方会照它办
            let theirs = r["answer"].as_str().unwrap_or_default().to_string();
            if list[i].own {
                return Ok(format!("那边已经选过「{theirs}」，按那个办")); // 几秒内 settle_asks 会看到那边的选择，照它办
            }
            let a = &mut list[i];
            a.state = "done".into();
            a.answer = theirs.clone();
            a.done_at = yade_core::now_ms();
            a.told = true;
            merge_asks(app, sub, &before, &list)?;
            return Ok(format!("那边已经选过「{theirs}」，按那个办"));
        }
    }
    let a = &mut list[i];
    can_pick(&Ask { picked: 0, ..a.clone() }, text)?;
    a.state = "done".into();
    a.answer = text.into();
    a.done_at = yade_core::now_ms();
    a.told = false;
    let a = a.clone();
    let next = follow_up(&a, yade_core::now_ms());
    let job = next.as_ref().map(|n| (n.id.clone(), job_note(n)));
    list.extend(next);
    let mut left = 0;
    if !a.from.is_empty() {
        if let Some(all) = whole_reply(&list, &a.from) {
            call(&["answer", sub, &a.from, &all])?; // 没发出去就不算定了，还能再点
            list.iter_mut().filter(|x| x.from == a.from && x.state == "done").for_each(|x| x.told = true);
        }
        left = list.iter().filter(|x| x.from == a.from && matches!(x.state.as_str(), "open" | "sent")).count();
    }
    // 主 agent 自己交回来的决定，下面直接把活告诉它：先记上，看着的那个循环就不会再说一遍
    if let Some((id, _)) = job.as_ref().filter(|_| !tell) {
        claim(id, yade_core::now_ms(), false);
    }
    merge_asks(app, sub, &before, &list)?;
    if let Some((_, note)) = job {
        if tell {
            hand_jobs(app, &c);
            return Ok("定了，它去办，办完自动回给对方".into());
        }
        return Ok(format!("定了。{note}"));
    }
    if tell && a.todo {
        let what = if text.is_empty() { "用户说不用办了，停下，也不用回对方".to_string() } else { format!("用户自己写了结果「{text}」，不用再办、不用再交") };
        crate::progress::tell_now(&c.main, format!("{ROLE}交给你办的「{}」：{what}", a.text));
    } else if !text.is_empty() && tell {
        let told = if a.from.is_empty() { "" } else if left > 0 { "，同一条消息还有别的事没定完，都好了再一起回给对方" } else { "，这个决定已经回给对方了" };
        crate::progress::tell_now(&c.main, format!("用户在接待里定了一件事：「{}」→「{text}」{told}（需要接着做什么就由你来做；只是知会的不用回复）", a.text));
    }
    if left > 0 {
        return Ok(format!("记下了，还有 {left} 件，都好了一起回给对方"));
    }
    Ok(match (text.is_empty(), a.from.is_empty()) { (true, _) => "好", (_, true) => "记下了", _ => "已经回给对方了" }.into())
}

/// 你在消息渠道那边定了这件事。ours = 选的是 ADE 自己的卡片：由 ADE 去回；直接回了一句话的，由处理方去回。
/// 还要动手的返回要办的那件，办好了由 ADE 一起回
fn decide_there(a: &mut Ask, answer: String, ours: bool, now: i64) -> Option<Ask> {
    a.state = "done".into();
    a.answer = answer;
    a.done_at = now;
    let next = follow_up(a, now);
    a.told = !ours && next.is_none();
    next
}

/// 这一轮该回哪几条消息：刚定下来的，和上次没发出去的
fn to_reply(list: &[Ask], before: &[Ask]) -> std::collections::BTreeSet<String> {
    let was_open = |i: usize| before.get(i).is_some_and(|b| b.state != "done");
    list.iter().enumerate().filter(|(i, a)| a.state == "done" && !a.from.is_empty() && (was_open(*i) || a.own && !a.told)).map(|(_, a)| a.from.clone()).collect()
}

/// 放久了没答的转到消息渠道；已经转过去、在那边答了的，这边收起
fn settle_asks(app: &crate::App, c: &Conf, feed: &serde_json::Value, now: i64) {
    let t = turn(&c.sub);
    // 正在发你点的那件：这一轮先不管，几秒后再看
    let Ok(_t) = t.try_lock() else { return };
    let mut list = asks(app, &c.sub);
    let before = list.clone();
    // 卡片上没点按钮、直接回复了一句话：也是答了
    let waiting = list.iter().any(|a| !a.card.is_empty() && matches!(a.state.as_str(), "open" | "sent"));
    let said = if waiting { call_json(&["inbox", &c.sub, "0"]).map(|v| v["items"].clone()).unwrap_or_default() } else { serde_json::Value::Null };
    let mut steps: Vec<Ask> = vec![];
    let mut tell = vec![];
    for a in list.iter_mut().filter(|a| !a.todo) {
        let there = a.state == "sent" || (a.state == "open" && !a.card.is_empty());
        if there {
            let picked = choice_for(feed, a);
            let ours = a.own && picked.is_some();
            let v = picked.or_else(|| {
                let t = reply_for(&said, a)?;
                // 那边的卡片也收成已答；要是按钮已经先点了，以按钮为准。没收成也不耽误这边
                let r: serde_json::Value = call(&["close-card", &c.sub, &a.card, &t]).ok().and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
                let theirs = r["answer"].as_str().filter(|v| r["changed"] == false && !v.is_empty()).map(str::to_string);
                Some(theirs.unwrap_or(t))
            });
            if let Some(v) = v {
                if let Some(n) = decide_there(a, v, ours, now) {
                    steps.push(n);
                } else if ours {
                    tell.push(format!("用户在接待里定了一件事：「{}」→「{}」，会回给对方（需要接着做什么就由你来做；只是知会的不用回复）", a.text, a.answer));
                }
            }
        } else if a.state == "open" && a.picked == 0 && now - a.at > ASK_WAIT {
            if let Ok((id, own)) = send_card(c, a) {
                a.own = own;
                if !id.is_empty() && can_sync(&c.sub) {
                    a.card = id;
                } else {
                    a.state = "sent".into();
                }
            }
        }
    }
    // 同一条消息还有事没办完：处理方不会去回，都由 ADE 回
    list.extend(steps);
    let held: Vec<String> = list.iter().filter(|a| a.todo && !a.from.is_empty() && (a.state != "done" || a.done_at == now)).map(|a| a.from.clone()).collect();
    for (i, a) in list.iter_mut().enumerate() {
        if a.state == "done" && a.done_at == now && held.contains(&a.from) && before.get(i).is_some_and(|b| b.state != "done") {
            a.told = false;
        }
    }
    // 同一条消息的几件事，有的在 ADE 里定、最后一件在那边答的：ADE 里定的那几件这时补回
    for from in to_reply(&list, &before) {
        let Some(t) = whole_reply(&list, &from) else { continue };
        if call(&["answer", &c.sub, &from, &t]).is_err() {
            // 过几秒再试（内容一样，对方那边不会收到两遍）；十分钟还不行才让你看一眼
            if list.iter().any(|x| x.from == from && x.own && !x.told && now - x.done_at < 10 * 60_000) {
                continue;
            }
            let who = list.iter().find(|x| x.from == from).map(|x| x.who.clone()).unwrap_or_default();
            list.push(Ask { id: uuid::Uuid::new_v4().to_string(), at: now, text: format!("你定的结果没发给对方，请在下面回一句：{t}"), from: from.clone(), who, state: "fyi".into(), ..Default::default() });
        }
        list.iter_mut().filter(|x| x.from == from && x.state == "done").for_each(|x| x.told = true);
    }
    if list != before {
        let _ = merge_asks(app, &c.sub, &before, &list);
    }
    for t in tell {
        crate::progress::tell_now(&c.main, t);
    }
}

/// 你「回复」那张卡片写的话。写的是选项就算选了它，别的话原样算你的决定；反问、说等会儿的不算定，卡片留着
fn reply_for(said: &serde_json::Value, a: &Ask) -> Option<String> {
    if a.card.is_empty() {
        return None;
    }
    let mine = said.as_array()?.iter().rev().filter(|m| m["from_owner"] == true && m["reply_to"] == a.card.as_str());
    let t = mine.filter_map(|m| m["content"].as_str()).map(str::trim).find(|t| !t.is_empty() && !undecided(t))?;
    Some(if a.options.is_empty() { t.to_string() } else { pick(&a.options, t).unwrap_or_else(|_| t.to_string()) })
}

/// 反问，或者说回头再看
fn undecided(t: &str) -> bool {
    let t = t.trim().trim_end_matches(['。', '.', '!', '！', '~', ' ']);
    let asks = t.ends_with(['?', '？', '吗', '呢', '么']) || ["为什么", "为啥", "什么意思", "啥意思"].iter().any(|w| t.starts_with(w));
    asks || (t.chars().count() <= 10 && ["等下", "等一下", "稍等", "等会", "我看看", "我想想", "晚点", "回头"].iter().any(|w| t.contains(w)))
}

/// 渠道那边对这件事的选择
fn choice_for(feed: &serde_json::Value, a: &Ask) -> Option<String> {
    // 同一条消息可能问了你几件事：没有卡片编号时，答案得是这件事自己的选项才算
    let mine = |b: &serde_json::Value| b["choice"]["answer"].as_str().is_some_and(|v| a.options.iter().any(|o| o == v));
    let hit = |b: &serde_json::Value| if a.card.is_empty() { !a.from.is_empty() && b["choice"]["from"] == a.from.as_str() && mine(b) } else { b["choice"]["ask"] == a.card.as_str() };
    feed.as_array()?.iter().find(|b| hit(b) && b["at"].as_i64().unwrap_or(0) > a.at).and_then(|b| b["choice"]["answer"].as_str().map(str::to_string))
}

/// 接待处理完一批消息：告诉主 agent 一声（谁问了什么、回了什么），主 agent 知道外面发生了什么、要不要跟进。
/// 还在等用户批的不说：页面上有「要你处理」，批完几秒就没了；说了主 agent 会自己再列一张卡让用户去批，批完也收不掉。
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
        if id.is_empty() || told.contains(&id) || b["from_owner"].as_bool().unwrap_or(false) || b["state"] != "done" {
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
            None => "没有另外回对方".into(),
        };
        notes.push(format!("{}「{ROLE}」处理了消息：{who}{place}问「{}」；{did}", c.sub.chars().take(8).collect::<String>(), cut(&q, 160)));
    }
    let n = told.len();
    let told = &told[n.saturating_sub(300)..];
    let _ = app.store.set_setting(&key, &serde_json::to_string(told).unwrap_or_default());
    let open = open_note(app, c, yade_core::now_ms(), !notes.is_empty());
    if !notes.is_empty() {
        let main = c.main.clone();
        crate::progress::tell(&main, None, format!("{}（只是让你知道外面来了什么、接待怎么回的；需要你这边改代码或要用户定的，跟用户说，别自己去回对方）", notes.join("；")));
    }
    if let Some(t) = open {
        crate::progress::tell(&c.main, None, t);
    }
}

/// ADE 更新后第一次打开：让桥把自己那边的工具也更新一下（bridge update，桥不支持就算了）。
/// 先更新再接上接待，接待一起来就是新的；最多等半分钟，慢了就让它在后台装完。没成功的下次打开再来
fn renew_bridge(app: &Shared) {
    const KEY: &str = "bridge-renewed";
    let ver = env!("CARGO_PKG_VERSION");
    if bridge().is_none() || app.store.setting(KEY).as_deref() == Some(ver) {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let app = app.clone();
    std::thread::spawn(move || {
        match call(&["update"]) {
            Ok(_) => {
                let _ = app.store.set_setting(KEY, ver);
            }
            Err(e) => eprintln!("消息桥没更新成：{e}"),
        }
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(std::time::Duration::from_secs(30));
}

/// ADE 起来时把该接待的接上；之后每 15 秒看一眼：进程没了就按退出码处理（取消 / 凭证失效 / 没权限：不再起，标原因；
/// 别的算异常断开，自动接上，越断越久才重试）
pub fn supervise(app: Shared) {
    std::thread::spawn(move || {
        renew_bridge(&app);
        // 老版本碰上登录失效就关掉接待，换了凭证也不接：改回「要接待」
        for mut c in all(&app).into_iter().filter(|c| !c.on && c.err.as_deref().is_some_and(|e| e.starts_with("凭证失效了"))) {
            (c.on, c.relogin, c.err) = (true, true, Some(EXPIRED.into()));
            save(&app, &c);
        }
        let mut probed = 0i64;
        let mut wait: HashMap<String, (i64, u32)> = HashMap::new();
        loop {
            crate::profile::close_idle();
            if bridge().is_some() {
                // 登录失效的一起看一次就行：每分钟一次，刚重新登录过的马上看
                let now = yade_core::now_ms();
                let poke = PROBE.swap(false, std::sync::atomic::Ordering::Relaxed);
                let back = all(&app).iter().any(|c| c.on && c.relogin) && (poke || now - probed > 60_000) && {
                    probed = now;
                    signed_in()
                };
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
                    if c.relogin {
                        if back {
                            let _ = start(&app, &c.sub);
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
                        keep_told(&app, &c);
                        keep_context(&app, &c);
                        let sub = c.sub.clone();
                        crate::profile::keep(&app, &c.sub, &c.main, move |t| tell_profile(&sub, t));
                        let _ = keep_model(&app, &c);
                        continue;
                    };
                    if code == Some(2) {
                        (c.relogin, c.err) = (true, Some(EXPIRED.into()));
                        save(&app, &c);
                        continue;
                    }
                    let reason = match code {
                        Some(0) => Some("在消息渠道那边取消了接待"),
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
            for _ in 0..15 {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if PROBE.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
            }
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
    let f = call_json(&["feed", sub, &cwd]).unwrap_or(serde_json::json!([]));
    LAST_FEED.lock().unwrap().get_or_insert_with(HashMap::new).insert(sub.to_string(), ids_of(&f));
    f
}

/// 任务自己也在收消息的（没经过 ADE、在它的会话里直接开的监听）：那边收到的几条。
/// 大多数任务没有：上次是空的，一分钟内不再问
fn main_feed(app: &crate::App, c: &Conf) -> Vec<serde_json::Value> {
    static NONE: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);
    let now = yade_core::now_ms();
    if c.main.is_empty() || NONE.lock().unwrap().get_or_insert_with(HashMap::new).get(&c.main).is_some_and(|t| now - t < 60_000) {
        return vec![];
    }
    let cwd = project_dir(app, &c.main).unwrap_or_default();
    let list = call_json(&["feed", &c.main, &cwd]).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    if list.is_empty() {
        NONE.lock().unwrap().get_or_insert_with(HashMap::new).insert(c.main.clone(), now);
    }
    list
}

/// 接待页看的：接待收到的，加上任务自己收到的，按时间排
pub fn feed_all(app: &crate::App, sub: &str) -> serde_json::Value {
    let own = feed(app, sub);
    let mut more = get(app, sub).map(|c| main_feed(app, &c)).unwrap_or_default();
    more.extend(said(app, sub));
    joined(own, more)
}

/// 你在接待页让它去办的话（交给了主任务）：留着，在那个会话里看得到。最多 60 条
fn said(app: &crate::App, sub: &str) -> Vec<serde_json::Value> {
    app.store.setting(&format!("reception-said:{sub}")).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

pub fn keep_said(app: &crate::App, sub: &str, chat: &serde_json::Value, text: &str) {
    let (mut l, now) = (said(app, sub), yade_core::now_ms());
    l.push(serde_json::json!({"id": format!("said-{now}"), "at": now, "done_at": now, "state": "done", "from_owner": true, "to": "", "sender": "", "sender_id": "", "chat_type": "p2p",
        "texts": [text], "replies": [], "approvals": [], "decided": [], "handler": null, "choice": null, "passed": true, "chat": chat["key"], "chat_name": chat["name"]}));
    let n = l.len();
    let _ = app.store.set_setting(&format!("reception-said:{sub}"), &serde_json::to_string(&l[n.saturating_sub(60)..]).unwrap_or_default());
}

fn joined(own: serde_json::Value, more: Vec<serde_json::Value>) -> serde_json::Value {
    if more.is_empty() {
        return own;
    }
    let mut list = own.as_array().cloned().unwrap_or_default();
    // 同一条两边都有（改派过）：以接待这边的为准
    let have: std::collections::HashSet<String> = list.iter().filter_map(|b| b["id"].as_str().map(str::to_string)).collect();
    list.extend(more.into_iter().filter(|b| b["id"].as_str().is_some_and(|i| !have.contains(i))));
    list.sort_by_key(|b| b["at"].as_i64().unwrap_or(0));
    list.into()
}

/// 接待眼下在做什么：(状态, 那句话, 要你批的)。在听着没事是 listen，处理着消息是 busy
static NOW: Mutex<Option<HashMap<String, (String, String, bool)>>> = Mutex::new(None);

pub fn now_of(app: &crate::App, sub: &str) -> (String, String, bool) {
    let c = get(app, sub).unwrap_or_default();
    if !c.on {
        return ("ended".into(), match c.err.as_deref() { Some(e) if e != "你停了" => format!("没在接待：{e}"), _ => "没在接待".into() }, false);
    }
    if c.relogin {
        // 几个接待一起失效是同一件事：只有一个标「要你处理」，免得一下弹好几条
        let first = all(app).into_iter().filter(|x| x.on && x.relogin).map(|x| x.sub).min();
        return ("ended".into(), "登录失效了，收不到新消息：点开重新登录".into(), first.as_deref() == Some(sub));
    }
    if !running(sub) {
        return ("ended".into(), "正在接上…".into(), false);
    }
    NOW.lock().unwrap().as_ref().and_then(|m| m.get(sub).cloned()).unwrap_or(("listen".into(), "在等消息".into(), false))
}

/// 从每批的经过看眼下：太久没动静的不算（处理它的进程可能中途没了，不能一直转圈）
fn state_of(feed: &serde_json::Value, asks: &[Ask], now: i64) -> (String, String, bool) {
    if let Some(a) = asks.iter().rev().find(|a| a.state == "open" && a.picked == 0 && !a.todo) {
        let q: String = a.text.lines().next().unwrap_or_default().chars().take(40).collect();
        return ("listen".into(), if a.who.is_empty() { format!("要你定：{q}") } else { format!("{}的事要你定：{q}", a.who) }, true);
    }
    let list = feed.as_array().cloned().unwrap_or_default();
    let age = |b: &serde_json::Value| now - b["at"].as_i64().unwrap_or(0);
    let mine = |b: &serde_json::Value| b["from_owner"].as_bool().unwrap_or(false);
    let who = |b: &serde_json::Value| if mine(b) { "你".into() } else { b["sender"].as_str().filter(|s| !s.is_empty()).unwrap_or("同事").to_string() };
    if let Some(b) = list.iter().rev().find(|b| age(b) < 24 * 3_600_000 && b["approvals"].as_array().is_some_and(|a| a.iter().any(|x| x["stale"] != true))) {
        let to = b["to"].as_str().unwrap_or_default();
        return ("listen".into(), if !to.is_empty() { format!("发给{to}的消息等你同意") } else if mine(b) { "有一步操作等你批".into() } else { format!("处理{}的消息，有一步等你批", who(b)) }, true);
    }
    if let Some(b) = list.iter().rev().find(|b| b["state"] != "done" && age(b) < 30 * 60_000) {
        return ("busy".into(), match b["choice"]["answer"].as_str() { Some(t) => format!("正在按你选的「{t}」接着办"), None => format!("正在处理{}的消息", who(b)) }, false);
    }
    if let Some(a) = asks.iter().rev().find(|a| a.state == "open" && a.todo) {
        let (tag, t) = if a.wait.is_empty() { ("在办", topic_of(asks, a).unwrap_or(&a.text)) } else { ("在等", a.wait.as_str()) };
        return ("listen".into(), format!("{tag}：{}", t.chars().take(40).collect::<String>()), false);
    }
    ("listen".into(), "在等消息".into(), false)
}

/// 各个接待最近的一条：(什么时候, 「谁：说了什么」)。它不开终端、没有自己的对话记录，不这样算就一直显示创建那天
static NEWEST: Mutex<Option<HashMap<String, (i64, String)>>> = Mutex::new(None);

pub fn newest_of(sub: &str) -> Option<(i64, String)> {
    NEWEST.lock().unwrap().as_ref()?.get(sub).cloned().filter(|n| n.0 > 0)
}

/// 记下最近一条，返回变没变
fn keep_newest(sub: &str, feed: &serde_json::Value) -> bool {
    let n = newest(feed).unwrap_or_default();
    NEWEST.lock().unwrap().get_or_insert_with(HashMap::new).insert(sub.to_string(), n.clone()) != Some(n)
}

/// 各个接待眼前等你同意的几步
static WAITS: Mutex<Option<HashMap<String, Vec<serde_json::Value>>>> = Mutex::new(None);

/// 这个任务的接待在等你同意的：任务页上直接给出来，不用先点进接待
pub fn approvals(app: &crate::App, main: &str) -> Vec<serde_json::Value> {
    of_main(app, main).map(|c| waits_of(&c.sub)).unwrap_or_default()
}

fn waits_of(sub: &str) -> Vec<serde_json::Value> {
    WAITS.lock().unwrap().as_ref().and_then(|m| m.get(sub).cloned()).unwrap_or_default()
}

fn waits_in(feed: &serde_json::Value) -> Vec<serde_json::Value> {
    feed.as_array().into_iter().flatten().flat_map(|b| {
        let who = if b["from_owner"] == true { "" } else { b["sender"].as_str().unwrap_or_default() };
        b["approvals"].as_array().into_iter().flatten().filter(|a| a.is_object() && a["stale"] != true).map(move |a| {
            let mut a = a.clone();
            a["who"] = who.into();
            a
        })
    }).collect()
}

/// 对方的 AI 代发的消息，开头都是同一句声明：列表里跳过它，露出正文，不然几条看着一模一样
fn past_notice(t: &str) -> &str {
    let mut rest = t.trim_start();
    while let Some((line, more)) = rest.split_once('\n') {
        if more.trim().is_empty() || !(line.starts_with("【AI") || line.trim().ends_with("建议人工复核。")) {
            break;
        }
        rest = more.trim_start();
    }
    rest
}

/// 最近的一条，收到的、回的、发出去的都算。名字和时间取自同一条，免得一个人的话配上另一个人的时间
fn newest(feed: &serde_json::Value) -> Option<(i64, String)> {
    let list = feed.as_array()?;
    let flat = |t: &str| past_notice(t).split_whitespace().collect::<Vec<_>>().join(" ");
    let named = |b: &serde_json::Value| b["sender"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    // 这条没带名字：同一个人别的消息里有就用
    let who = |b: &serde_json::Value| named(b).or_else(|| list.iter().filter(|x| x["sender_id"].is_string() && x["sender_id"] == b["sender_id"]).find_map(named)).unwrap_or("同事".into());
    let all = list.iter().flat_map(|b| {
        let (at, own) = (b["at"].as_i64().unwrap_or(0), b["from_owner"] == true);
        let said = b["texts"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).map(flat).collect::<Vec<_>>().join(" ");
        let first = match (b["choice"]["answer"].as_str(), b["to"].as_str().filter(|t| !t.is_empty())) {
            (Some(a), _) => (at, "你定了".to_string(), a.to_string()),
            (_, Some(to)) => (at, format!("发给{to}"), said),
            _ => (at, if own { "你".into() } else { who(b) }, said),
        };
        let replies = b["replies"].as_array().into_iter().flatten().map(move |r| {
            (r["at"].as_i64().filter(|t| *t > 0).unwrap_or(at), if own { "回你".into() } else { format!("回{}", who(b)) }, flat(r["text"].as_str().unwrap_or_default()))
        });
        std::iter::once(first).chain(replies).collect::<Vec<_>>()
    });
    let (at, who, text) = all.filter(|x| !x.2.trim().is_empty()).max_by_key(|x| x.0)?;
    Some((at, format!("{who}：{}", yade_core::transcript::shorten(&text, 80))))
}

/// 每 4 秒看一眼各个接待在忙什么，变了就让页面刷新
pub fn watch_now(app: Shared, changed: impl Fn() + Send + 'static) {
    resume_picks(&app);
    std::thread::spawn(move || loop {
        if bridge().is_some() {
            // 停着的接待不会再有新动静：读一次就够
            for c in all(&app).into_iter().filter(|c| !(c.on && running(&c.sub))) {
                if !NEWEST.lock().unwrap().get_or_insert_with(HashMap::new).contains_key(&c.sub) {
                    keep_newest(&c.sub, &feed_all(&app, &c.sub));
                }
            }
            let mut moved = false;
            let mut waits = HashMap::new();
            let next: HashMap<_, _> = all(&app).into_iter().filter(|c| c.on && running(&c.sub)).map(|c| {
                let (f, now) = (feed(&app, &c.sub), yade_core::now_ms());
                settle_asks(&app, &c, &f, now);
                hand_jobs(&app, &c); // 在消息渠道那边定的：看到了马上交给主 agent 去办
                let f = joined(f, main_feed(&app, &c));
                moved |= keep_newest(&c.sub, &f);
                waits.insert(c.sub.clone(), waits_in(&f));
                let s = state_of(&f, &asks(&app, &c.sub), now);
                (c.sub, s)
            }).collect();
            moved |= WAITS.lock().unwrap().replace(waits.clone()) != Some(waits);
            let mut g = NOW.lock().unwrap();
            if moved || g.as_ref() != Some(&next) {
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
    use super::{as_shown, can_pick, merged, decide_there, to_reply, add_step, focus_text, steps_text, pick_model, with_moved, joined, newest, waits_in, quoted, choice_for, from_ade, parse_ask, pick, reply_for, send_words, state_of, whole_reply, Ask};
    use serde_json::json;

    #[test]
    fn messages_the_task_took_itself_show_up_too() {
        let j = serde_json::json!([{"id": "a", "at": 1}, {"id": "c", "at": 3, "state": "done"}]);
        let l = joined(j, vec![serde_json::json!({"id": "b", "at": 2}), serde_json::json!({"id": "c", "at": 3, "state": ""})]);
        assert_eq!(l.as_array().unwrap().iter().map(|b| b["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(l[2]["state"], "done");
    }

    #[test]
    fn signing_in_again_uses_the_channels_own_tool() {
        assert_eq!(super::login_cmd(&serde_json::json!({"listen": "my-relay consume"})).as_deref(), Some("my-relay login"));
        assert_eq!(super::login_cmd(&serde_json::json!({"listen": "my-relay consume", "login": "my-relay auth"})).as_deref(), Some("my-relay auth"));
        assert_eq!(super::login_cmd(&serde_json::json!({})), None);
        // 老版本存的设置里没有这一项，也要读得出来
        let c: super::Conf = serde_json::from_str(r#"{"sub":"a","main":"b","name":"","bot":"","duty":"","now":"","notes":"","pending":"","on":true,"err":null,"restarts":0}"#).unwrap();
        assert!(!c.relogin);
    }
    #[test]
    fn routing_sees_what_the_task_is_about_now() {
        assert_eq!(focus_text("登录改版", "先看下登录的方案", "", "测试机已开好，等小王试连"), "登录改版；负责：先看下登录的方案；最新进展：测试机已开好，等小王试连");
        assert_eq!(focus_text("登录改版", "登录改版", "", ""), "登录改版");
        assert_eq!(focus_text("", "支付", "对账", ""), "负责：支付；现在：对账");
    }

    #[test]
    fn main_agent_knows_how_to_message_people() {
        // 用户说「用机器人发」却没人告诉它走哪：它拿别的机器人发了，页面上看不到，回复也收不到
        let on = send_words("示例消息", Some("demo.bot"));
        assert!(on.contains("ade msg ") && on.contains("用示例消息发") && on.contains("demo.bot") && on.contains("comes back to this task"));
        let off = send_words("示例消息", None);
        assert!(off.contains("ade msg ") && !off.contains("comes back to this task"));
        // 接待开了、关了、换了机器人，说明就不一样，会再补一次
        assert_ne!(on, send_words("示例消息", Some("other.bot")));
    }

    #[test]
    fn context_carries_the_progress_so_far() {
        let l = add_step(vec![], 1000, "改完导出了").unwrap();
        assert!(add_step(l.clone(), 2000, " 改完导出了 ").is_none());
        assert!(add_step(l.clone(), 2000, "").is_none());
        let l = add_step(l, 2000, "等小王验收").unwrap();
        let t = steps_text(&l);
        assert!(t.starts_with("- ") && t.ends_with("等小王验收") && t.lines().count() == 2, "{t}");
        let many = (0..30).fold(vec![], |l, i| add_step(l, i, &format!("第 {i} 步")).unwrap());
        assert_eq!((many.len(), many.last().unwrap().1.as_str()), (super::TRAIL, "第 29 步"));
        assert_eq!(steps_text(&[]), "");
    }

    #[test]
    fn answers_with_the_main_tasks_model_unless_told_otherwise() {
        let s = |v: &str| Some(v.to_string());
        let (big, high) = (s("claude-opus-5-6"), s("high"));
        // 没单独选：主任务是 Claude 就一样，主任务没指定型号的这边也不指定
        assert_eq!(pick_model((&None, &None), Some(("claude", &big, &high))), (big.clone(), high.clone()));
        assert_eq!(pick_model((&None, &None), Some(("claude", &None, &None))), (None, None));
        // 主任务是别家、主任务没了：用默认的 Claude
        assert_eq!(pick_model((&None, &None), Some(("codex", &s("gpt"), &high))), (s("opus"), s("medium")));
        assert_eq!(pick_model((&None, &None), None), (s("opus"), s("medium")));
        // 单独选过：主任务是什么都不管
        assert_eq!(pick_model((&s("haiku"), &None), Some(("claude", &big, &high))), (s("haiku"), None));
    }

    #[test]
    fn a_moved_message_brings_its_questions_along() {
        let a = |id: &str, at: i64, from: &str| Ask { id: id.into(), at, from: from.into(), ..Default::default() };
        let l = with_moved(vec![a("mine", 5, "m2")], vec![a("moved", 3, "m1"), a("elsewhere", 4, "m9")], &["m1".into(), "m2".into()]);
        assert_eq!(l.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["moved", "mine"]);
    }

    #[test]
    fn a_choice_on_our_card_is_carried_out_and_answered_once() {
        let ask = |id: &str, effect: &str| Ask { id: id.into(), at: 1, from: "m1".into(), card: format!("card-{id}"), own: true, state: "open".into(), told: false, options: vec!["开".into()], effects: vec![effect.into()], ..Default::default() };
        // 不用动手的：这一轮就回；没发出去下一轮接着回，发出去了就不再回
        let before = vec![ask("a", "回对方：可以开")];
        let mut list = before.clone();
        assert!(decide_there(&mut list[0], "开".into(), true, 9).is_none());
        for was in [&before, &list.clone()] {
            assert_eq!(to_reply(&list, was).into_iter().collect::<Vec<_>>(), ["m1"]);
            assert_eq!(whole_reply(&list, "m1").as_deref(), Some("可以开"));
        }
        list[0].told = true;
        assert!(to_reply(&list, &list.clone()).is_empty());
        // 要动手的：只多出一件要办的，办完之前不回
        let mut list = vec![ask("b", "要办：加上只读权限")];
        let todo = decide_there(&mut list[0], "开".into(), true, 9).unwrap();
        assert!(todo.todo && todo.text.contains("只读权限"));
        list.push(todo);
        assert_eq!(whole_reply(&list, "m1"), None);
        // 直接回了一句话的：由处理方去回，这边不再回
        let mut a = ask("c", "回对方：可以开");
        assert!(decide_there(&mut a, "开".into(), false, 9).is_none() && a.told);
    }

    #[test]
    fn says_what_reception_is_doing() {
        let now = 100_000_000;
        assert_eq!(state_of(&json!([{"state": "done", "at": now, "approvals": []}]), &[], now).0, "listen");
        // 最近一条是谁说的什么：没带名字的用同一个人别的消息里的名字
        let f = json!([{"at": 1, "sender": "小王", "sender_id": "a", "texts": ["早"]}, {"at": 5, "sender": "", "sender_id": "a", "texts": ["导出\n 又失败了", "看下"]}]);
        assert_eq!(newest(&f), Some((5, "小王：导出 又失败了 看下".into())));
        assert_eq!(newest(&json!([{"at": 9, "from_owner": true, "texts": ["好"]}])), Some((9, "你：好".into())));
        assert_eq!(newest(&json!([{"at": 9, "texts": [""]}])), None);
        assert_eq!(newest(&json!([{"at": 9, "sender": "小王", "texts": ["【AI 代发】本条由助手整理。\n关键数字建议人工复核。\n\n导出改好了\n请再看"]}])).unwrap().1, "小王：导出改好了 请再看");
        // 名字和时间是同一条的：小王早上问的、后来回的他，刚刚又给小高发了一条
        let old = json!({"at": 10, "done_at": 40, "sender": "小王", "texts": ["导出好了吗"], "replies": [{"at": 30, "text": "好了"}]});
        assert_eq!(newest(&json!([old])), Some((30, "回小王：好了".into())));
        assert_eq!(newest(&json!([old, {"at": 50, "from_owner": true, "to": "小高", "texts": ["地址换了"]}])), Some((50, "发给小高：地址换了".into())));
        assert_eq!(newest(&json!([old, {"at": 60, "from_owner": true, "texts": ["选择：同意（回答你的请示…"], "choice": {"answer": "同意"}}])), Some((60, "你定了：同意".into())));
        // 发出去之前等你同意的
        let held = json!([{"state": "done", "at": now, "from_owner": true, "to": "小高", "texts": [], "approvals": [{"id": "a", "send_to": "小高"}, {"id": "b", "stale": true}]}]);
        assert_eq!(state_of(&held, &[], now), ("listen".into(), "发给小高的消息等你同意".into(), true));
        assert_eq!(waits_in(&held).iter().map(|a| a["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a"]);
        let s = state_of(&json!([{"state": "handling", "at": now - 5000, "sender": "小王", "approvals": []}]), &[], now);
        assert_eq!((s.0.as_str(), s.1.as_str()), ("busy", "正在处理小王的消息"));
        // 你自己说的、你在卡片上选的：不写你的名字，免得看着像别人发来的
        let own = |x: serde_json::Value| state_of(&json!([{"state": "handling", "at": now - 5000, "from_owner": true, "sender": "小陈", "choice": x, "approvals": []}]), &[], now).1;
        assert_eq!(own(json!(null)), "正在处理你的消息");
        assert_eq!(own(json!({"answer": "开"})), "正在按你选的「开」接着办");
        assert!(state_of(&json!([{"state": "handling", "at": now - 5000, "approvals": ["推分支"]}]), &[], now).2);
        // 处理到一半进程没了：半小时后不再算在忙
        assert_eq!(state_of(&json!([{"state": "handling", "at": now - 3_600_000, "approvals": []}]), &[], now).0, "listen");
    }

    #[test]
    fn an_ask_must_be_answerable_at_a_glance() {
        let (l, e) = parse_ask("用回调时间代替吗？", "先不代替=等上游补齐|代替＝可能算错时段", false).unwrap();
        assert_eq!((l[0].as_str(), e[1].as_str()), ("先不代替", "可能算错时段"));
        assert!(parse_ask("--help", "", false).is_err());
        assert!(parse_ask("请给排期，另外请定先后", "", false).is_err());
        assert!(parse_ask("行吗？", "行|不行", false).is_err());
        assert!(parse_ask("第一件\n第二件", "行=做|不行=不做", false).is_err());
        assert!(parse_ask("方案已经发给他了", "", true).is_ok());
    }

    #[test]
    fn a_decision_made_in_the_main_task_maps_to_an_option() {
        let o: Vec<String> = ["先看改动再开", "现在就开", "只开只读", "不开"].map(String::from).to_vec();
        assert_eq!(pick(&o, "现在就开").unwrap(), "现在就开");
        assert_eq!(pick(&o, "现在就开，改完收回写权限").unwrap(), "现在就开");
        assert!(pick(&o, "1B").is_err());
        assert!(pick(&o, " ").is_err());
        assert_eq!(pick(&[], "下周二").unwrap(), "下周二");
        // ADE 自己发的不算用户说过话；带着说明更新的那句是用户的
        assert!(from_ade("[ADE · 子任务进展，ADE 自动发的，不是用户的话] x"));
        assert!(!from_ade("[ADE · Updated instructions. x]\n\n---\n1B"));
        assert!(!from_ade("1B"));
        assert!(quoted("这台先给小王用，\n公钥你来加", "给小王用， 公钥你来加"));
        assert!(!quoted("这台先给小王用", "给小李用") && !quoted("开吧", "") && !quoted("开吧", "开"));
    }

    #[test]
    fn a_written_reply_to_the_card_settles_it() {
        let a = Ask { card: "c1".into(), options: vec!["先试一周".into(), "明天就开".into()], ..Default::default() };
        let say = |t: &str| json!({"reply_to": "c1", "from_owner": true, "content": t});
        let get = |l: Vec<serde_json::Value>| reply_for(&json!(l), &a);
        assert_eq!(get(vec![say("先把顾虑告诉小王，他都接受就照做")]).as_deref(), Some("先把顾虑告诉小王，他都接受就照做"));
        assert_eq!(get(vec![say("先试一周，别拖")]).as_deref(), Some("先试一周"));
        // 反问、等会儿：还没定；反问之后又定了的算定
        for t in ["你能自己弄吗?", "可以换个办法吗？", "为啥要试", "我看看", "等下说", " "] {
            assert_eq!(get(vec![say(t)]), None, "{t}");
        }
        assert_eq!(get(vec![say("你能自己弄吗?"), say("明天就开")]).as_deref(), Some("明天就开"));
        // 别人说的、回的是别的消息、没有卡片编号的都不算
        assert_eq!(get(vec![json!({"reply_to": "c1", "from_owner": false, "content": "好"}), json!({"reply_to": "c2", "from_owner": true, "content": "好"}), json!({"reply_to": null, "from_owner": true, "content": "好"})]), None);
        assert_eq!(reply_for(&json!([{"reply_to": "", "from_owner": true, "content": "好"}]), &Ask::default()), None);
    }

    #[test]
    fn decisions_saved_by_older_versions_are_not_sent_again() {
        let old: Ask = serde_json::from_str(r#"{"id":"a","at":1,"text":"开吗？","from":"m1","state":"done","answer":"明天开"}"#).unwrap();
        let new = Ask { from: "m1".into(), text: "几点？".into(), state: "done".into(), answer: "十点".into(), ..Default::default() };
        assert_eq!(whole_reply(&[old, new], "m1").unwrap(), "十点");
    }

    #[test]
    fn the_asker_gets_one_reply_after_everything_is_decided() {
        let ask = |text: &str, state: &str, answer: &str, reply: &str| Ask { from: "m1".into(), text: text.into(), state: state.into(), answer: answer.into(), reply: reply.into(), ..Default::default() };
        let mut l = vec![ask("先上哪个？", "done", "先上甲", "接口已经查过，没有问题。"), ask("哪天上？", "open", "", "")];
        assert_eq!(whole_reply(&l, "m1"), None);
        l[1] = ask("哪天上？", "done", "周三", "接口已经查过，没有问题。");
        assert_eq!(whole_reply(&l, "m1").unwrap(), "接口已经查过，没有问题。\n\n先上甲\n周三");
        // 另一件点了「不用管」：定了的照样回
        l[1] = ask("哪天上？", "done", "", "");
        assert_eq!(whole_reply(&l, "m1").unwrap(), "接口已经查过，没有问题。\n\n先上甲");
        // 已经回过的不再回；只有一件、没有别的内容，就回那个决定
        l[0].told = true;
        assert_eq!(whole_reply(&l, "m1"), None);
        assert_eq!(whole_reply(&[ask("开吗？", "done", "明天开", "")], "m1").unwrap(), "明天开");
        // 选了还要动手的：办完之前不回，办完拿真实结果一起回；提前写好的那句不发
        let mut a = ask("开几台？", "done", "先开2台", "接口已经查过。");
        a.options = vec!["先开2台".into(), "先不开".into()];
        a.effects = vec!["够做对比。要你去：下单 2 台测试机，拿到连接方式。\n回对方：开好了 2 台，请你先连上试试".into(), "测试顺延。回对方：机器先不开".into()];
        let mut n = super::follow_up(&a, 5).unwrap();
        assert_eq!((n.text.as_str(), n.options.len()), ("下单 2 台测试机，拿到连接方式", 0));
        assert!(!state_of(&json!([]), &[n.clone()], 200).2); // 不算要你处理
        assert!(super::job_note(&n).contains(&format!("ade decided {}", &n.id[..8])));
        // 页面上写用户当初定的那件事，不写给 agent 的办事说明；说了在等什么就写在等什么
        let now_on = |n: &Ask| state_of(&json!([]), &[a.clone(), n.clone()], 200).1;
        assert_eq!(now_on(&n), "在办：开几台？");
        assert_eq!(now_on(&Ask { wait: "等小王选好机型，选好就下单".into(), ..n.clone() }), "在等：等小王选好机型，选好就下单");
        assert_eq!(super::topic_of(&[a.clone()], &Ask { text: "别的事".into(), ..n.clone() }), None);
        assert_eq!(whole_reply(&[a.clone(), n.clone()], "m1"), None);
        n.state = "done".into();
        n.answer = "只开出来 1 台，10.0.0.1:5555，另一台没库存".into();
        assert_eq!(whole_reply(&[a.clone(), n.clone()], "m1").unwrap(), "接口已经查过。\n\n只开出来 1 台，10.0.0.1:5555，另一台没库存");
        n.answer = "".into();
        assert_eq!(whole_reply(&[a.clone(), n], "m1"), None); // 点了「不用管」：不发
        assert!(!super::hidden_step("对方提的", &["够用。回对方：需要你先重连".into()]));
        a.answer = "先不开".into();
        assert_eq!(whole_reply(&[a.clone()], "m1").unwrap(), "接口已经查过。\n\n机器先不开");
        assert!(super::follow_up(&a, 5).is_none());
        // 只在背景里提了一句要动手：退回去写清楚
        assert!(super::hidden_step("需要你在后台下单，价格没查到", &["够用".into()]));
        assert!(!super::hidden_step("需要你在后台下单", &a.effects));
        assert!(!super::hidden_step("对方复验时提的", &["马上能用".into()]));
    }

    #[test]
    fn nothing_is_called_done_before_it_is_picked() {
        let e = |s: &str| vec![s.to_string()];
        assert_eq!(super::step_of("够用。要办：重跑一次同步，看到新时间。").as_deref(), Some("重跑一次同步，看到新时间"));
        assert_eq!(super::done_already(&e("马上生效。回对方：已经上线了，你看下")), Some("已经上线了，你看下"));
        assert_eq!(super::done_already(&e("要办：上线。回对方：已经上线了")), None);
        assert_eq!(super::done_already(&e("已经查过。回对方：先不开，下周再说")), None);
        assert!(super::due(None, 9, false) && !super::due(Some((1, 0)), 9, true) && super::due(Some((1, 0)), 3_600_001, false) && !super::due(Some((4, 0)), i64::MAX, true));
        // 停下来没交结果：十分钟就提醒，还在干的不打扰；提醒过一次就回到一小时一次
        assert!(super::due(Some((1, 0)), 600_001, true) && !super::due(Some((1, 0)), 600_001, false) && !super::due(Some((2, 0)), 600_001, true));
        assert_eq!((super::claim("job-x", 9, false), super::claim("job-x", 9, false), super::claim("job-x", 3_600_010, false)), (Some(0), None, Some(1)), "同时来问只说一次");
    }

    #[test]
    fn a_click_is_kept_while_the_network_is_busy() {
        let ask = |id: &str| Ask { id: id.into(), state: "open".into(), options: vec!["改".into()], ..Default::default() };
        let before = vec![ask("a"), ask("b")];
        // 联网期间：你点了 a，又来了一件 c
        let mut now = before.clone();
        (now[0].pick, now[0].picked) = ("改".into(), 5);
        now.push(ask("c"));
        // 联网做完：b 定了，a 拿到了卡片编号，多出一件 d
        let mut after = before.clone();
        after[0].card = "card".into();
        after[1].state = "done".into();
        after.push(ask("d"));
        let l = merged(now, &before, &after);
        assert_eq!(l.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        assert_eq!((l[0].picked, l[0].pick.as_str(), l[0].card.as_str(), l[1].state.as_str()), (5, "改", "card", "done"));
        // 点过的：页面上不能再点，也不算等你；再点一次说已经定了
        assert_eq!(as_shown(&l[0]).unwrap().state, "going");
        assert!(can_pick(&l[0], "改").is_err());
        assert!(as_shown(&Ask { pick: String::new(), ..l[0].clone() }).is_none());
        assert!(!state_of(&json!([]), &l[..1], 9).2);
        // 定了就不再算「正在发」；没发出去的放开，能再点
        let done = merged(l.clone(), &l, &[Ask { state: "done".into(), ..l[0].clone() }]);
        assert_eq!((done[0].picked, as_shown(&done[0]).unwrap().state.as_str()), (0, "done"));
        assert!(can_pick(&Ask { picked: 0, err: "连不上".into(), ..l[0].clone() }, "改").is_ok());
    }

    #[test]
    fn an_ask_waits_in_one_place() {
        let mut a = Ask { from: "m1".into(), who: "小王".into(), at: 100, text: "开吗？".into(), state: "open".into(), ..Default::default() };
        let s = state_of(&json!([]), &[a.clone()], 200);
        assert_eq!((s.1.as_str(), s.2), ("小王的事要你定：开吗？", true));
        // 转到消息渠道以后：这边不再催；那边答的认得出来，问之前的旧选择、别的消息的选择不算
        a.state = "sent".into();
        a.options = vec!["同意".into(), "不同意".into()];
        assert!(!state_of(&json!([]), &[a.clone()], 200).2);
        let f = json!([{"at": 50, "choice": {"from": "m1", "answer": "旧的"}}, {"at": 300, "choice": {"from": "m2", "answer": "别的"}}, {"at": 300, "choice": {"from": "m1", "answer": "同意"}}]);
        assert_eq!(choice_for(&f, &a).as_deref(), Some("同意"));
        // 同一条消息里问的另一件事，不能拿这件的答案当它的
        assert_eq!(choice_for(&f, &Ask { options: vec!["这周".into(), "下周".into()], ..a.clone() }), None);
        assert_eq!(choice_for(&f, &Ask { options: vec![], ..a.clone() }), None);
        // 知道是哪张卡片时只认那张
        a.card = "c1".into();
        assert_eq!(choice_for(&f, &a), None);
        assert_eq!(choice_for(&json!([{"at": 300, "choice": {"from": "", "ask": "c1", "answer": "不同意"}}]), &a).as_deref(), Some("不同意"));
    }
}

/// 能用的机器人（默认的排第一）
const GUIDE_URL: &str = "https://uno.iauroramob.com/bot-relay/ade-bridge-setup.html";

pub fn guide() -> Result<String, String> {
    let root = yade_core::store::workspace_root();
    let ours = root.join("bridge-setup.html"); // 接入工具装的，跟着它一起更新
    if ours.is_file() {
        return Ok(ours.to_string_lossy().into_owned());
    }
    let (page, part) = (root.join("run/bridge-guide.html"), root.join("run/bridge-guide.part"));
    let _ = std::fs::create_dir_all(root.join("run"));
    // 断在一半的、被登录页顶替的都不要
    let whole = |t: String| t.contains("bot-relay/install.sh") && t.trim_end().ends_with("</html>");
    if crate::selfup::small_file(GUIDE_URL, &part, 10) && std::fs::read_to_string(&part).is_ok_and(whole) {
        std::fs::rename(&part, &page).map_err(|e| e.to_string())?;
    }
    if page.is_file() { Ok(page.to_string_lossy().into_owned()) } else { Err("没取到说明，检查网络后重试".into()) }
}

pub fn bots() -> Vec<String> {
    call_json(&["bots"]).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// 按名字找人；没写名字就是常联系的（桥不支持就是空的）
/// 查不了（没登录、连不上）要说原因，不能当成没找到
pub fn people(q: &str) -> Result<Vec<serde_json::Value>, String> {
    let s = call(&["people", q.trim()])?;
    serde_json::from_str(&s).map_err(|_| "消息桥返回的内容看不懂".into())
}
