//! 子任务的进展推给派活的主 agent（照 Relay 的「主 agent 提醒」）：子任务交回、提问、停下、关掉、等确认时，
//! 攒几秒合成一条「[ADE · 子任务进展] …」，等主 agent 的终端闲下来打进它的输入框。主 agent 派完活就结束这一轮，不用轮询干等。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use yade_core::now_ms;

use crate::Shared;

const TICK_MS: u64 = 1500;
/// 第一条进展等这么久再发：几个子任务前后脚交回时合成一条
const BATCH_MS: i64 = 4000;
/// 主 agent 的终端这么久没输出、用户这么久没在里面打字，才算闲着
const QUIET_MS: i64 = 4000;
const TYPING_MS: i64 = 8000;
/// 子任务这么久没输出、又没交回，算停下来了
const IDLE_MS: i64 = 45_000;
/// 主 agent 一直没闲下来（或终端关了），进展留这么久
const KEEP_MS: i64 = 30 * 60_000;
const MAX_CHARS: usize = 1500;

/// (主 agent 的任务 id, 什么时候, 一句进展, 哪个子任务交回 / 提问的——送到了要记下来)
static QUEUE: Mutex<Vec<(String, i64, String, Option<String>)>> = Mutex::new(Vec::new());

/// 记一条要告诉主 agent 的进展
/// 交给负责人的新活：原话，不加「子任务进展」的头，等它闲下来再打进去
static HAND: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
pub fn hand(target: &str, text: String) {
    HAND.lock().unwrap().push((target.to_string(), text));
}

pub fn tell(parent: &str, report_of: Option<&str>, note: impl AsRef<str>) {
    QUEUE.lock().unwrap().push((parent.to_string(), now_ms(), one_line(note.as_ref()), report_of.map(str::to_string)));
}

/// 打进终端只能是一行：换行会提前提交
fn one_line(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(MAX_CHARS) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// 子任务上次自己报进展（ade progress）或 ADE 替它转进展的时间：10 分钟内不再替它转
static FORWARDED: Mutex<Option<HashMap<String, (i64, String)>>> = Mutex::new(None);
const FORWARD_EVERY: i64 = 10 * 60_000;

/// 子任务自己 ade progress 报过了
pub fn progressed(id: &str) {
    FORWARDED.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), (now_ms(), String::new()));
}

/// 子任务在干活、但很久没 ade progress（Gemini 之类常常只在回复里说「已修复 X，正在跑 Y」）：
/// 每 10 分钟把它最近说的一句转给主 agent，主 agent 不用回
fn forward_said(app: &Shared, t: &yade_core::store::Task, parent: &str, name: &str) {
    let now = now_ms();
    let last = FORWARDED.lock().unwrap().get_or_insert_with(HashMap::new).get(&t.id).cloned();
    if last.as_ref().is_some_and(|(at, _)| now - at < FORWARD_EVERY) {
        return;
    }
    let Some(d) = app.scanner.detail(&app.store, &t.id) else { return };
    let Some(m) = d.messages.iter().rev().find(|m| m.role == "assistant") else { return };
    let since = last.as_ref().map_or(0, |(at, _)| *at);
    let text = one_line(&m.text);
    if m.at <= since || last.as_ref().is_some_and(|(_, prev)| *prev == text) || text.chars().count() < 8 {
        return;
    }
    let cut: String = text.chars().take(240).collect();
    let more = if cut.chars().count() < text.chars().count() { "…" } else { "" };
    FORWARDED.lock().unwrap().get_or_insert_with(HashMap::new).insert(t.id.clone(), (now, text.clone()));
    tell(parent, None, format!("{name} 阶段进展（ADE 从它最近的回复里摘的，不用回）：{cut}{more}"));
}

/// 每个子任务上次看到的样子
struct Seen {
    alive: bool,
    /// 这个时间之前的输出已经说过「停下来了」
    told: i64,
    asking: bool,
    /// 上次说「停下来了」时，它最后一次收到输入是什么时候：之后没人再给它新话，就不再说第二遍
    told_input: Option<i64>,
    /// 上次看它有没有新进展的时间
    checked: i64,
}

pub fn start(app: Shared) {
    std::thread::spawn(move || {
        let mut seen: HashMap<String, Seen> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_millis(TICK_MS));
            watch(&app, &mut seen);
            deliver(&app);
        }
    });
}

/// 看子任务有没有停下、关掉、在等确认
fn watch(app: &Shared, seen: &mut HashMap<String, Seen>) {
    let now = now_ms();
    for t in app.store.tasks().iter().filter(|t| t.parent.is_some()) {
        let Some((alive, last)) = app.terminals.activity(&t.id) else { continue };
        let parent = t.parent.as_deref().unwrap_or_default();
        let name = crate::child_name(t);
        let s = seen.entry(t.id.clone()).or_insert(Seen { alive, told: last, asking: false, told_input: None, checked: now });
        if s.alive && !alive && !crate::reaped(&t.id) {
            tell(parent, None, format!("{name} 的终端关了"));
        }
        s.alive = alive;
        if !alive {
            continue;
        }
        // 在干活：隔一阵把它最近说的转给主 agent（它自己 ade progress 报过就不转）
        if now - last < IDLE_MS && now - s.checked >= 60_000 {
            s.checked = now;
            forward_said(app, t, parent, &name);
        }
        let asking = crate::in_menu(app, &t.id);
        // 已经交回了的停在确认提示上：不用告诉主 agent（ADE 过一会儿会把它关掉），免得主 agent 让用户去点
        if asking && !s.asking && !crate::report(app, &t.id).is_some_and(|r| r.kind == "done") {
            tell(parent, None, format!("{name} 在等用户确认（权限或选项）：用户会在 ADE 里点，不要替用户回答"));
        }
        // 用户回了（在主任务页、它自己的页面、还是终端里回的都一样）：告诉主 agent 它接着干了，主 agent 不用再等、也不用再让用户去点
        if s.asking && !asking && app.terminals.activity(&t.id).is_some_and(|(alive, _)| alive) {
            tell(parent, None, format!("{name} 等的确认用户已经处理了，它接着干（不用回）"));
        }
        s.asking = asking;
        if !asking && last > s.told && now - last >= IDLE_MS {
            // 这一段干活里交回过、问过的，那条已经说了
            // 交回 / 问过以后没再给它派新话（派了会清掉），就不算「停下来了」：重启 ADE 后接回的做完了的子任务不该刷一屏
            let reported = crate::report(app, &t.id).is_some();
            let input = app.terminals.last_input(&t.id);
            let again = s.told_input.is_some() && s.told_input == Some(input.unwrap_or(0));
            // 它让跑的命令还在后台跑：不是停了，等命令跑完再说
            let jobs = crate::terminal_jobs(app).get(&t.id).is_some_and(|j| !j.is_empty());
            if !reported && !again && !jobs {
                s.told_input = Some(input.unwrap_or(0));
                // 评审停了没交回：等它的那几份交回不能一直压着，一起告诉主 agent
                let held = if crate::is_reviewer(app, t) { crate::release_held(app, &t.id) } else { String::new() };
                tell(parent, None, format!("{name} 停下来了：{}（ade read {} 看看）{held}", crate::stop_reason(app, t), crate::short(&t.id)));
            }
            s.told = last;
        }
    }
}

/// 主 agent 闲着就把攒下的进展打进去
fn log_wait(parent: &str, why: &str) {
    use std::io::Write;
    static LAST: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let m = last.get_or_insert_with(HashMap::new);
    // 原因一样（不看毫秒数）就不重复记
    let key: String = why.chars().filter(|c| !c.is_ascii_digit()).collect();
    if m.get(parent) == Some(&key) {
        return;
    }
    m.insert(parent.to_string(), key);
    let path = yade_core::store::workspace_root().join("run/progress.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {} 等着：{why}", now_ms(), crate::short(parent));
    }
}

fn deliver(app: &Shared) {
    let now = now_ms();
    // 新活：对方闲着（不在输出、没在打字、没在确认菜单）就整段粘进去回车
    let hands: Vec<(String, String)> = {
        let mut h = HAND.lock().unwrap();
        let (go, wait): (Vec<_>, Vec<_>) = h.drain(..).partition(|(p, _)| {
            app.terminals.activity(p).is_some_and(|(alive, last)| alive && now - last >= QUIET_MS)
                && !app.terminals.last_input(p).is_some_and(|t| now - t < TYPING_MS)
                && !crate::in_menu(app, p)
        });
        *h = wait;
        go
    };
    for (p, text) in hands {
        if app.terminals.write(&p, &format!("\x1b[200~{text}\x1b[201~")).is_ok() {
            std::thread::sleep(Duration::from_millis(400));
            let _ = app.terminals.write(&p, "\r");
        }
    }
    let mut ready: Vec<(String, Vec<String>, Vec<String>)> = vec![];
    {
        let mut q = QUEUE.lock().unwrap();
        q.retain(|(_, at, _, _)| now - at < KEEP_MS);
        let mut parents: Vec<String> = q.iter().filter(|(_, at, _, _)| now - at >= BATCH_MS).map(|(p, _, _, _)| p.clone()).collect();
        parents.dedup();
        for p in parents {
            let act = app.terminals.activity(&p);
            let quiet = act.is_some_and(|(alive, last)| alive && now - last >= QUIET_MS);
            let typing = app.terminals.last_input(&p).is_some_and(|t| now - t < TYPING_MS);
            let menu = crate::in_menu(app, &p);
            let idle = quiet && !typing && !menu;
            if !idle {
                // 送不进去的原因记一笔（~/.yolo/ade/run/progress.log），排查用
                let why = match act {
                    None => "终端没开".to_string(),
                    Some((false, _)) => "终端关了".to_string(),
                    Some((_, last)) if now - last < QUIET_MS => format!("它还在输出（{} 毫秒前）", now - last),
                    _ if typing => "用户在打字".to_string(),
                    _ => format!("屏幕上像是确认菜单：{}", app.terminals.tail(&p, 6).unwrap_or_default().replace('\n', " ⏎ ")),
                };
                log_wait(&p, &why);
            }
            if idle && !ready.iter().any(|(r, _, _)| *r == p) {
                let notes = q.iter().filter(|(x, _, _, _)| *x == p).map(|(_, _, n, _)| n.clone()).collect();
                let reports = q.iter().filter(|(x, _, _, _)| *x == p).filter_map(|(_, _, _, c)| c.clone()).collect();
                q.retain(|(x, _, _, _)| *x != p);
                ready.push((p, notes, reports));
            }
        }
    }
    for (p, notes, reports) in ready {
        let text = one_line(&format!("[ADE · 子任务进展，ADE 自动发的，不是用户的话] {}", notes.join("；")));
        // 整段粘贴进去再回车（Claude、Codex 都认括号粘贴，不会被当成一个个按键）
        if app.terminals.write(&p, &format!("\x1b[200~{text}\x1b[201~")).is_ok() {
            std::thread::sleep(Duration::from_millis(400));
            if app.terminals.write(&p, "\r").is_ok() {
                for c in reports {
                    crate::mark_delivered(app, &c);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_notes_on_one_line() {
        assert_eq!(one_line("做完了\n改了 a.rs\n\n测试 3 个都过"), "做完了 改了 a.rs 测试 3 个都过");
        assert_eq!(one_line(&"字".repeat(MAX_CHARS + 5)).chars().count(), MAX_CHARS + 1);
    }
}
