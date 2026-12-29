//! 子任务的进展推给派活的主 agent（照 Relay 的「主 agent 提醒」）：子任务交回、提问、停下、关掉、等确认时，
//! 攒几秒合成一条「[ADE · 子任务进展] …」，打进主 agent 的输入框。交回、提问、用户定的事：它在忙也马上送
//! （Claude、Codex 干活时收得到，手上这步做完就看见）；停下、关掉这类只是知会的，等它闲下来再送。主 agent 派完活就结束这一轮，不用轮询干等。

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

/// (主 agent 的任务 id, 什么时候, 一句进展, 哪个子任务交回 / 提问的——送到了要记下来, 要紧：它在忙也送、不过期)
static QUEUE: Mutex<Vec<(String, i64, String, Option<String>, bool)>> = Mutex::new(Vec::new());
/// 正往这些主 agent 里送（贴进去了、还没回车）：先不送下一条
static SENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 记一条要告诉主 agent 的进展
/// 交给负责人的新活：原话，不加「子任务进展」的头，等它闲下来再打进去
static HAND: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
pub fn hand(target: &str, text: String) {
    HAND.lock().unwrap().push((target.to_string(), text));
}

pub fn tell(parent: &str, report_of: Option<&str>, note: impl AsRef<str>) {
    QUEUE.lock().unwrap().push((parent.to_string(), now_ms(), one_line(note.as_ref()), report_of.map(str::to_string), report_of.is_some()));
}

/// 不是交回、但也要马上知道的（用户定了一件事）
pub fn tell_now(parent: &str, note: impl AsRef<str>) {
    QUEUE.lock().unwrap().push((parent.to_string(), now_ms(), one_line(note.as_ref()), None, true));
}

/// 主 agent 正在干活时能不能送：屏幕上有它自己的「在干活」提示、没停在确认框上，而且这家 CLI 干活时收得到新的话
fn takes_while_busy(cli: &str, screen: &str) -> bool {
    matches!(cli, "claude" | "codex") && crate::live::working_on_screen(screen) && !crate::menu_on_screen(screen)
}

/// 攒多久再送：交回的等一等，前后脚的合成一条；用户刚定的事不等
fn wait_ms(report: bool, urgent: bool) -> i64 {
    if urgent && !report { 0 } else { BATCH_MS }
}

/// 打进终端只能是一行：换行会提前提交
fn one_line(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(MAX_CHARS) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// 每个子任务上次看到的样子
struct Seen {
    alive: bool,
    /// 这个时间之前的输出已经说过「停下来了」
    told: i64,
    asking: bool,
    /// 上次说「停下来了」时，它最后一次收到输入是什么时候：之后没人再给它新话，就不再说第二遍
    told_input: Option<i64>,
    /// 上次去记录里核对「是不是真停了」的时间（终端没输出不等于停了：可能在等模型）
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
        let s = seen.entry(t.id.clone()).or_insert(Seen { alive, told: last, asking: false, told_input: None, checked: 0 });
        if s.alive && !alive && !crate::reaped(&t.id) {
            tell(parent, None, format!("{name} 的终端关了"));
        }
        s.alive = alive;
        if !alive {
            continue;
        }
        // 在干活时不再把它说的转给主 agent：页面上看得到，转过去只会让主 agent 白跑一轮
        let asking = crate::in_menu(app, &t.id);
        // 已经交回了的停在确认提示上：不用告诉主 agent（ADE 过一会儿会把它关掉），免得主 agent 让用户去点
        if asking && !s.asking && !crate::report(app, &t.id).is_some_and(|r| r.kind == "done") {
            tell(parent, None, format!("{name} 在等用户确认（权限或选项）：用户会在 ADE 里点，不要替用户回答"));
        }
        // 用户回了（在主任务页、它自己的页面、还是终端里回的都一样）：告诉主 agent 它接着干了，主 agent 不用再等、也不用再让用户去点
        if s.asking && !asking && app.terminals.activity(&t.id).is_some_and(|(alive, _)| alive) {
            tell(parent, None, format!("{name} 等的确认用户已经处理了（不用回）"));
        }
        s.asking = asking;
        // 终端 45 秒没输出只是「可能停了」：按各家记录算出来还在这一轮里（在等模型、网络慢），就不说停了，过 30 秒再看
        let quiet = !asking && last > s.told && now - last >= IDLE_MS;
        let still_busy = quiet && {
            if now - s.checked < 30_000 {
                true
            } else {
                s.checked = now;
                crate::merged_overview(app).conversations.iter().any(|c| c.id == t.id && c.status == "busy")
            }
        };
        if quiet && !still_busy {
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
                // 拼进来的交回跟着这条送到才算送到（mark_delivered 认评审的 id）
                let of = (!held.is_empty()).then_some(t.id.as_str());
                tell(parent, of, format!("{name} 停下来了：{}（ade read {} 看看）{held}", crate::stop_reason(app, t), crate::short(&t.id)));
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
                && !app.terminals.has_draft(p)
                && !crate::in_menu(app, p)
        });
        *h = wait;
        go
    };
    for (p, text) in hands {
        crate::submit(app, &p, &text);
    }
    let mut ready: Vec<(String, Vec<String>, Vec<String>, bool)> = vec![];
    if QUEUE.lock().unwrap().is_empty() {
        return;
    }
    let tasks = app.store.tasks();
    {
        let mut q = QUEUE.lock().unwrap();
        // 要紧的不过期：以前主 agent 连着干半小时，交回就从这里丢了，重启 ADE 才会再送
        q.retain(|(_, at, _, _, urgent)| *urgent || now - at < KEEP_MS);
        let mut parents: Vec<String> = q.iter().filter(|(_, at, _, of, urgent)| now - at >= wait_ms(of.is_some(), *urgent)).map(|(p, ..)| p.clone()).collect();
        parents.dedup();
        for p in parents {
            if SENDING.lock().unwrap().contains(&p) {
                continue;
            }
            let act = app.terminals.activity(&p);
            let quiet = act.is_some_and(|(alive, last)| alive && now - last >= QUIET_MS);
            let typing = app.terminals.last_input(&p).is_some_and(|t| now - t < TYPING_MS) || app.terminals.has_draft(&p);
            let menu = crate::in_menu(app, &p);
            let idle = quiet && !typing && !menu;
            // 在忙：要紧的照送
            let busy = !idle
                && !typing
                && !menu
                && act.is_some_and(|(alive, _)| alive)
                && q.iter().any(|(x, _, _, _, urgent)| *x == p && *urgent)
                && tasks.iter().find(|t| t.id == p).is_some_and(|t| takes_while_busy(&t.cli, &app.terminals.tail(&p, 14).unwrap_or_default()));
            if !idle && !busy {
                // 送不进去的原因记一笔（~/.yolo/ade/run/progress.log），排查用
                let why = match act {
                    None => "终端没开".to_string(),
                    Some((false, _)) => "终端关了".to_string(),
                    Some((_, last)) if now - last < QUIET_MS => format!("它还在输出（{} 毫秒前）", now - last),
                    _ if typing => "用户在打字（或输入框里有没回车的半句话）".to_string(),
                    _ => format!("屏幕上像是确认菜单：{}", app.terminals.tail(&p, 6).unwrap_or_default().replace('\n', " ⏎ ")),
                };
                log_wait(&p, &why);
            }
            if (idle || busy) && !ready.iter().any(|(r, ..)| *r == p) {
                // 一次最多 MAX_CHARS 个字：装得下的这次送，装不下的留到下一次（不截断，不然后面几个交回的话主 agent 看不到却记成送到了）
                let mut notes: Vec<String> = vec![];
                let mut reports: Vec<String> = vec![];
                let mut len = 0;
                q.retain(|(x, _, n, c, urgent)| {
                    if *x != p || (busy && !urgent) {
                        return true;
                    }
                    let n_len = n.chars().count() + 1;
                    if !notes.is_empty() && len + n_len > MAX_CHARS {
                        return true;
                    }
                    len += n_len;
                    notes.push(n.clone());
                    reports.extend(c.clone());
                    false
                });
                ready.push((p, notes, reports, busy));
            }
        }
    }
    for (p, notes, reports, busy) in ready {
        let text = format!("[ADE · 子任务进展，ADE 自动发的，不是用户的话] {}", notes.join("；"));
        if busy {
            SENDING.lock().unwrap().push(p.clone());
            let app = app.clone();
            std::thread::spawn(move || {
                if crate::submit_clear_of_menu(&app, &p, &text) {
                    for c in reports {
                        crate::mark_delivered(&app, &c);
                    }
                }
                SENDING.lock().unwrap().retain(|x| *x != p);
            });
            continue;
        }
        // 整段粘贴进去再回车（Claude、Codex 都认括号粘贴，不会被当成一个个按键）
        if crate::submit(app, &p, &text) {
            for c in reports {
                crate::mark_delivered(app, &c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_backs_reach_a_busy_main_agent() {
        let busy = "✻ Pondering… (3m · ↓ 1.2k tokens · esc to interrupt)\n\n❯ \n";
        assert!(takes_while_busy("claude", busy) && takes_while_busy("codex", "• Working (3s • esc to interrupt)\n"));
        assert!(!takes_while_busy("agy", busy));
        assert!(!takes_while_busy("claude", "✻ Running… (3s · esc to interrupt)\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n\nEsc to cancel · Tab to amend\n"));
        assert!(!takes_while_busy("claude", "zsh $ \n"));
    }

    #[test]
    fn what_the_user_decided_goes_out_at_once() {
        assert_eq!((wait_ms(false, true), wait_ms(true, true), wait_ms(false, false)), (0, BATCH_MS, BATCH_MS));
    }

    #[test]
    fn keeps_notes_on_one_line() {
        assert_eq!(one_line("做完了\n改了 a.rs\n\n测试 3 个都过"), "做完了 改了 a.rs 测试 3 个都过");
        assert_eq!(one_line(&"字".repeat(MAX_CHARS + 5)).chars().count(), MAX_CHARS + 1);
    }
}
