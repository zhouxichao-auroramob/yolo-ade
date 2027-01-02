//! 任务在干活时的实时进展，主动推给页面（不让页面轮询）：最后一句话之后做过的步骤（从对话记录读），
//! 和终端里那行「✻ Thinking… (26s · ↓ 1.2k tokens)」。对话记录一变也推一下，页面马上刷新消息。

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use tauri::{Emitter, Manager};

use crate::{neterr, Shared};

const TICK_MS: u64 = 400;

/// 读不到记录的 CLI（agy、kimi…）：屏幕从什么时候起没变过。屏幕定住几分钟，多半是在等人确认
static STILL: std::sync::Mutex<Option<HashMap<String, i64>>> = std::sync::Mutex::new(None);

/// 读不到记录的任务，屏幕已经定住几分钟了（有记录的任务不算：它们看记录）
pub(crate) fn still_mins(id: &str) -> Option<i64> {
    let at = *STILL.lock().unwrap().as_ref()?.get(id)?;
    Some((yade_core::now_ms() - at) / 60_000)
}

static LATEST: std::sync::Mutex<Option<HashMap<String, Live>>> = std::sync::Mutex::new(None);

pub(crate) fn snapshot(id: &str) -> Option<Live> {
    LATEST.lock().ok()?.as_ref()?.get(id).cloned()
}

/// 卡住了：说是在干活，其实好一会儿没动静。一条命令跑得久的不算（可能本来就要跑那么久，页面上另有一句）
fn stuck(l: &Live) -> bool {
    l.ended.is_none() && l.problem_kind == Some("stall") && !l.problem.as_deref().is_some_and(|p| p.starts_with("命令"))
}
pub(crate) fn is_stuck(id: &str) -> bool {
    snapshot(id).is_some_and(|l| stuck(&l))
}

#[derive(serde::Serialize, Clone, PartialEq, Default)]
pub(crate) struct Live {
    id: String,
    /// 终端里正在转的那一行，去掉「esc to interrupt」
    status: Option<String>,
    /// 这一轮做过的最近 8 步（每步带开始时间，页面算每步多久）
    steps: Vec<yade_core::model::Step>,
    /// 这一轮几点开始的、一共多少步
    started: Option<i64>,
    /// 这一轮做完的时间：做完了就不再算「在转」「卡住」
    ended: Option<i64>,
    count: usize,
    /// 这一轮是你点「打断」停的（页面写「打断了」，别写「做完了」）
    interrupted: bool,
    /// 对话记录有新内容：页面去刷新消息
    grew: bool,
    /// 出问题了：终端里的报错原话，或者「多久没动静了、屏幕停在哪」
    problem: Option<String>,
    /// problem 是哪种："error" 报错、"stall" 没动静、"retry" 连不上正在自己重试
    problem_kind: Option<&'static str>,
    /// 重试时 CLI 的英文原话
    #[serde(skip_serializing_if = "Option::is_none")]
    raw: Option<String>,
}

/// 页面要一份全量的：下一轮把每个任务的进展都重推一遍
pub static RESYNC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn start(handle: tauri::AppHandle, app: Shared) {
    std::thread::spawn(move || {
        let mut last: HashMap<String, Live> = HashMap::new();
        // 第三项：0 Claude、1 Codex、2 Gemini（agy，SQLite，看修改时间而不是大小）
        let mut files: HashMap<String, (PathBuf, u64, u8)> = HashMap::new();
        // 记录最后一次变大的时间：在干活却很久没进展，就提醒
        let mut grown_at: HashMap<String, i64> = HashMap::new();
        let mut screens: HashMap<String, (String, i64)> = HashMap::new();
        // 屏幕去掉计时（「37s」「1m 2s」）后从什么时候起没变：断网时只有秒数在跳，不算有动静；token 数在涨算
        let mut calm: HashMap<String, (String, i64)> = HashMap::new();
        // 上次核对 Codex 记录对应关系的时间（10 秒核对一次）
        let mut rebind_at: HashMap<String, i64> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_millis(TICK_MS));
            // 页面重新加载了：忘掉推过什么，这一轮全部重推
            let resync = RESYNC.swap(false, std::sync::atomic::Ordering::Relaxed);
            if resync {
                last.clear();
            }
            // 后台命令一轮只查一次，而且只在有任务记录停了一分钟以上时才查（查要跑 ps）
            let mut jobs: Option<HashMap<String, Vec<yade_core::model::Job>>> = None;
            for t in app.terminals.list().into_iter().filter(|t| t.alive && !t.id.starts_with("shell:")) {
                let tail = app.terminals.tail(&t.id, 14).unwrap_or_default();
                // 对话记录：找到一次就记住路径，只在变大时重新读
                // Claude 的对话记录，或者 Codex 的会话记录（第三项：是不是 Codex）
                if !files.contains_key(&t.id) {
                    if let Some(p) = crate::transcript_of(&t.id) {
                        files.insert(t.id.clone(), (p, 0, 0));
                    } else if let Some(task) = app.store.tasks().into_iter().find(|x| x.id == t.id && (x.cli == "codex" || x.cli == "agy")) {
                        let cwd = app.store.dir_of(&task);
                        let found = if task.cli == "agy" {
                            yade_core::agy_log::find(&t.id, &cwd, task.created_at, &task.title).map(|p| (p, 2))
                        } else {
                            yade_core::codex_log::find(&t.id, &cwd, task.created_at, &task.title).map(|p| (p, 1))
                        };
                        if let Some((p, kind)) = found {
                            files.insert(t.id.clone(), (p, 0, kind));
                        }
                    }
                }
                let mut grew = false;
                let (mut steps, mut started, mut ended, mut count) = last.get(&t.id).map(|l| (l.steps.clone(), l.started, l.ended, l.count)).unwrap_or_default();
                // 记录文件被挪走 / 删了：忘掉这个路径，下一轮重新找（不然一直读旧路径，对话空白、状态卡住）
                if files.get(&t.id).is_some_and(|(p, _, _)| !p.exists()) {
                    files.remove(&t.id);
                }
                // Codex 刚开时可能先认错（同目录同时开了两个），之后按交给它的话认准了：跟着换
                let due = rebind_at.get(&t.id).is_none_or(|at| yade_core::now_ms() - at > 10_000);
                if let Some((p, size, 1)) = files.get_mut(&t.id).filter(|_| due) {
                    rebind_at.insert(t.id.clone(), yade_core::now_ms());
                    if let Some(task) = app.store.tasks().into_iter().find(|x| x.id == t.id) {
                        let cwd = app.store.dir_of(&task);
                        if let Some(np) = yade_core::codex_log::find(&t.id, &cwd, task.created_at, &task.title).filter(|np| np != p) {
                            *p = np;
                            *size = 0;
                        }
                    }
                }
                if let Some((p, size, kind)) = files.get_mut(&t.id) {
                    let now = if *kind == 2 { yade_core::agy_log::modified_ms(p) as u64 } else { std::fs::metadata(&*p).map(|m| m.len()).unwrap_or(0) };
                    // Gemini 写完最后一句的头几秒不算结束（它可能还要写），之后文件不再变也要再算一遍，不然一直像在干活
                    let settle = *kind == 2 && ended.is_none() && (yade_core::now_ms() - now as i64) < 30_000;
                    if now != *size || settle || resync {
                        grew = now != *size && (*size > 0 || now > 0);
                        *size = now;
                        let turn = match kind {
                            1 => yade_core::codex_log::steps_since_prompt(p),
                            2 => yade_core::agy_log::steps_since_prompt(p),
                            _ => yade_core::transcript::steps_since_prompt(p),
                        };
                        (started, ended, count) = (turn.started, turn.ended, turn.steps.len());
                        if *kind == 2 && ended.is_none() {
                            ended = crate::interrupted_turn(&t.id, &turn);
                        }
                        steps = turn.steps;
                        steps.drain(..count.saturating_sub(20));
                    }
                }
                let now = yade_core::now_ms();
                // Gemini 点了「打断」、之后会话没再动：这一轮停了（不会再写结束的那一步）
                if ended.is_none() && files.get(&t.id).is_some_and(|(_, _, k)| *k == 2) {
                    ended = crate::interrupted_turn(&t.id, &yade_core::model::Turn { started, ended: None, steps: steps.clone() });
                }
                // 没记录可读：屏幕变了就算有进展
                let no_log = !files.contains_key(&t.id);
                if !no_log {
                    // 后来找到了记录：按记录算进展，屏幕定住的计时作废（不然一直报「屏幕几分钟没动、可能在等你确认」）
                    if let Some(m) = STILL.lock().unwrap().as_mut() {
                        m.remove(&t.id);
                    }
                }
                if no_log {
                    let e = screens.entry(t.id.clone()).or_insert((tail.clone(), now));
                    if e.0 != tail {
                        *e = (tail.clone(), now);
                        grew = true;
                    }
                    STILL.lock().unwrap().get_or_insert_with(HashMap::new).insert(t.id.clone(), e.1);
                }
                let since = *grown_at.entry(t.id.clone()).or_insert(now);
                if grew {
                    grown_at.insert(t.id.clone(), now);
                }
                // 这一轮做完了：终端里留着的最后那行转圈（「Transfiguring… (10m 1s)」）不算在干活，也不算卡住、报错
                // 有记录的：ADE 自己写「已经跑了多久」，状态行里每秒变的计时、token 数去掉（不然那一行每秒变宽变窄、按钮跟着跳）；
                // 没记录的（远程）只有 CLI 自己的计时，留着
                let status = if ended.is_some() { None } else { status_line(&tail).map(|x| if no_log { x } else { drop_ticking(&x) }) };
                // 读不到记录又没有转圈那行：把屏幕最后一句当成它在做什么，别一直「在想…」
                let status = status.or_else(|| no_log.then(|| screen_line(&tail)).flatten());
                // 报错优先；没报错但一直「在干活」、记录 5 分钟没动，也提醒
                // 记录一分钟内还在长：报错那行是之前的（比如模型繁忙、它自己重连上了），不算出错
                let moving = now - since < 60_000;
                let c = calm.entry(t.id.clone()).or_insert((untimed(&tail), now));
                let shown = untimed(&tail);
                if c.0 != shown {
                    *c = (shown, now);
                }
                let calm_mins = (now - c.1) / 60_000;
                // 真在转圈的终端一秒刷新好几次；一分钟一个字都没输出，屏幕上写着什么都不是在想
                let spinning = thinking_on_screen(&tail) && app.terminals.activity(&t.id).is_some_and(|(_, at)| now - at < 60_000);
                // 屏幕上在问人（选项、确认）：那是「要你处理」，页面另有提示和按钮，这里不再说出错、没动静
                // 这一轮是出错停下的（Gemini 的出错记在会话里、屏幕上不一定有）：直接说出错了
                let failed = ended.is_some() && steps.last().is_some_and(|s| s.text.starts_with("出错："));
                let retry = ended.is_none().then(|| neterr::on_screen(&tail).or_else(|| steps.last().and_then(|s| neterr::in_log(s.text.strip_prefix("出错：")?)))).flatten();
                let (problem, problem_kind) = if let Some(r) = &retry {
                    (Some(r.text()), Some("retry"))
                } else if failed {
                    (steps.last().map(|s| {
                        let e = s.text.trim_start_matches("出错：");
                        format!("{e}{}", retry_note(e, true))
                    }), Some("error"))
                } else if ended.is_some() || moving || crate::menu_on_screen(&tail) {
                    (None, None)
                } else if let Some(e) = error_line(&tail) {
                    // 跟 ADE 自动重试的规则一致：登录、额度类的不重试，要人处理
                    (Some(format!("{e}{}", retry_note(&e, false))), Some("error"))
                // 记录里这一轮开始了、还没结束也算在干活（屏幕上认不出转圈那行时，以前就永远不提「没动静」）
                } else if (status.is_some() || (!no_log && started.is_some() && ended.is_none())) && (now - since) / 60_000 >= STALL_MIN {
                    // 它让跑的命令还在跑（循环生成图片、跑长测试）：记录不动是正常的，下面那条「后台在跑」写着在跑什么。
                    // 一条命令跑过半小时才提一句
                    let js = jobs.get_or_insert_with(|| crate::terminal_jobs(&app));
                    let longest = js.get(&t.id).and_then(|j| j.iter().filter(|x| !x.service && !x.orphan).max_by_key(|x| x.secs).cloned());
                    match longest {
                        Some(j) if j.secs >= 1800 => (Some(format!("命令「{}」跑了 {} 分钟还没完，可能卡住了", yade_core::transcript::shorten(&j.cmd, 60), j.secs / 60)), Some("stall")),
                        Some(_) => (None, None),
                        // 屏幕还在变（token 数在涨、在输出）：在干活
                        None if calm_mins < STALL_MIN => (None, None),
                        // 它自己的「在干活」提示还在（Working… esc to interrupt）：模型在想，长的一步想几分钟很正常；想过 20 分钟才提
                        None if spinning && calm_mins < THINK_MIN => (None, None),
                        None if spinning => (Some(format!("已经想了 {calm_mins} 分钟还没有新步骤，可能卡住了")), Some("stall")),
                        None => {
                            let at = screen_line(&tail).map(|l| format!("，屏幕停在「{l}」")).unwrap_or_default();
                            (Some(format!("已经 {calm_mins} 分钟没动静了{at}")), Some("stall"))
                        }
                    }
                } else {
                    (None, None)
                };
                let interrupted = ended.is_some() && crate::interrupted_at(&t.id).is_some_and(|at| started.is_none_or(|s| at >= s));
                let live = Live { id: t.id.clone(), status, steps, started, ended, count, interrupted, grew, problem, problem_kind, raw: retry.map(|r| r.raw) };
                // 刚发现卡住了，你又没在看 ADE：程序坞图标跳一下（列表上的「要你处理」、手机通知看 attention_of）
                if stuck(&live) && !last.get(&t.id).is_some_and(stuck) {
                    if let Some(w) = handle.get_webview_window("main").filter(|w| !w.is_focused().unwrap_or(true)) {
                        let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
                    }
                }
                let same = last.get(&t.id).is_some_and(|l| l.status == live.status && l.steps == live.steps && l.problem == live.problem && l.started == live.started && l.ended == live.ended && l.interrupted == live.interrupted);
                if grew || !same {
                    let _ = handle.emit("task-live", &live);
                    if let Ok(mut map) = LATEST.lock() {
                        map.get_or_insert_with(Default::default).insert(t.id.clone(), live.clone());
                    }
                    crate::mobile::changed();
                    last.insert(t.id.clone(), live);
                }
            }
        }
    });
}

const STALL_MIN: i64 = 5;

/// 屏幕去掉计时词（「37s」「1m」「2h」，可带括号、逗号），只剩秒数在跳就算没变
fn untimed(tail: &str) -> String {
    tail.split_whitespace()
        .filter(|w| {
            // 转圈的那个小图形每一下都不一样：不去掉就永远「屏幕还在变」，真卡住了也不提醒
            if w.chars().count() == 1 && w.chars().all(|c| "·✢✳✶✻✽*•◦".contains(c) || ('\u{2800}'..='\u{28ff}').contains(&c)) {
                return false;
            }
            let w = w.trim_matches(|c: char| "()（）,·•".contains(c));
            let d = w.trim_end_matches(['s', 'm', 'h']);
            !(d.len() < w.len() && !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 有没有这个状态码：前后不能连着别的字，不然「/s/401678645126/」「task-403a」这种路径、编号也算
pub(crate) fn has_code(text: &str, code: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '/' | '-' | '_');
    text.match_indices(code).any(|(i, _)| !text[..i].chars().next_back().is_some_and(part) && !text[i + code.len()..].chars().next().is_some_and(part))
}

/// 终端最后几行里 CLI 自己报的错（API 出错、断流、鉴权、限流、连不上…）；模型回复里顺带提到的 error 不算
pub(crate) fn error_line(tail: &str) -> Option<String> {
    const MARKS: [&str; 19] = [
        "api error", "stream error", "stream disconnected", "unauthorized", "forbidden", "rate limit", "econnreset",
        "etimedout", "econnrefused", "connection error", "request timed out", "reconnecting", "exceeded retry", "unexpected status",
        "invalid api key", "api key not valid", "please log in", "not logged in", "authentication",
    ];
    tail.lines().rev().filter(|l| l.trim().chars().count() <= 300).find_map(|raw| {
        let l = raw.trim();
        let indent = raw.chars().take_while(|c| c.is_whitespace()).count();
        // 只认 CLI 自己的报错行：开头是它们的报错记号（Claude「⎿ API Error」、Codex「■ / ⚠」、Gemini「✕」），
        // 或者一行就以 Error / API Error 开头。模型回复里说到 API Error（「已经修好 API Error: 500」）不算
        let marked = l.starts_with(['⚠', '■', '✗', '×', '✕']);
        let body = l.trim_start_matches(['⚠', '■', '✗', '×', '✕', '!', '⎿', ' ', '[']);
        let low = body.to_lowercase();
        // Claude Code 开机时的提示「⚠ 1 MCP server needs authentication · run /mcp」：只是告诉你某个 MCP 没登录，不挡活，不算要你处理
        if low.contains("mcp server") && (low.contains("authentication") || low.contains("run /mcp")) {
            return None;
        }
        // 「⎿」后面多半是它正在跑的命令、命令的输出（curl 拿到 403、路径里带 401 都有），「!」后面是你跑的命令：
        // 这两种只认 Claude 自己的报错开头。缩进多的「Error: …」是命令输出的后几行，也不算
        let own = ["api error", "invalid api key", "please run /login", "not logged in", "oauth token", "login required"].iter().any(|h| low.starts_with(h));
        let head = own || (low.starts_with("error") && indent <= 2 && !l.starts_with(['⎿', '!']));
        ((marked || head) && (own || MARKS.iter().any(|m| low.contains(m)) || ["401", "403", "429"].iter().any(|c| has_code(&low, c)))).then(|| yade_core::transcript::shorten(body.trim_end_matches(']'), 200))
    })
}

/// 屏幕上最后一句像话的（跳过输入框、边框、快捷键提示）
fn screen_line(tail: &str) -> Option<String> {
    tail.lines()
        .rev()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || "│╭╮╰╯─━┃>❯›".contains(c)))
        .find(|l| {
            let low = l.to_lowercase();
            // 底栏（「Gemini 4 Neon (High) | Ctx剩余: 88% | 用量剩余…」）不算
            l.chars().count() >= 4 && l.matches(" | ").count() < 2 && !low.contains("ctx") && !low.contains("shortcuts") && !low.contains("esc to") && !low.contains("ctrl+") && !low.contains("shift+tab") && !low.starts_with("? for") && !low.contains("type your message")
        })
        .map(|l| yade_core::transcript::shorten(l, 80))
}

/// 这一行是不是 CLI 自己「在干活」的那行：要有计时（「12s」「1m 2s」）或者「esc to interrupt / (esc to cancel」，
/// 回复里的项目符号「• Running migration… (optional)」不算；Codex 排队提示「Messages to be submitted…(press esc to interrupt…)」也不算
pub(crate) fn is_working_line(l: &str) -> bool {
    let low = l.to_lowercase();
    if low.contains("to be submitted") || low.contains("press esc") {
        return false;
    }
    // 计时要在「…」后面紧跟的括号里（「Pondering… (12s · ↓ 340 tokens)」），或者 Codex 的「Working (12s」。
    // 底栏的用量「Usage 2% (4h 40m / 5h)」「gemini-5h: 87% (30m)」也有时间和括号：以前当成在干活，丢了的话一直不补送
    let inside = ["… (", "... ("].iter().find_map(|k| low.split_once(k)).map(|(_, r)| r).or_else(|| low.trim_start_matches(['•', '·', '◦', ' ']).strip_prefix("working ("));
    let timed = inside.is_some_and(|r| {
        r.split(|c: char| " ·•,()（）".contains(c)).any(|w| {
            let d = w.trim_end_matches(['s', 'm', 'h']);
            d.len() < w.len() && !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())
        })
    });
    // Gemini 1.6 起：「⣽ Running command... 2s」，转圈的点阵开头，不再写 esc to cancel
    let low = low.trim_start();
    let spinning = low.starts_with(|c: char| ('\u{2801}'..='\u{28ff}').contains(&c)) && (low.contains("...") || low.contains('…'));
    low.contains("esc to interrupt") || low.contains("(esc to cancel") || timed || spinning
}

/// 话已经收下、在终端里排着，等手上这一步做完就送（Gemini、Codex、Claude 各自的提示）
pub(crate) fn queued_on_screen(tail: &str) -> bool {
    tail.lines().any(|l| {
        let l = l.to_lowercase();
        l.contains("(alt+m to send") || l.contains("⎿  sending to agent") || l.contains("to be submitted after") || l.contains("edit queued message")
    })
}

/// 终端里 Claude「✻ Pondering… (12s · ↓ 340 tokens · esc to interrupt)」、Codex「• Working (12s • esc to interrupt)」这一行
fn status_line(tail: &str) -> Option<String> {
    let spin = ['·', '✢', '✳', '✶', '✻', '✽', '*', '•', '◦'];
    tail.lines().rev().map(str::trim).find_map(|l| {
        let low = l.to_lowercase();
        let rest = l.strip_prefix(spin)?.trim_start();
        // 真的状态行很短；Codex 重画屏幕时会把好多行挤成一长行，那种不算
        if rest.chars().count() > 120 {
            return None;
        }
        // Codex 排队的提示「Messages to be submitted after next tool call (press esc to interrupt and send immediately)」不是在干活的那行
        if low.contains("to be submitted") || low.contains("press esc") {
            return None;
        }
        let looks = is_working_line(rest) && (low.contains("esc to interrupt") || rest.contains('…') || low.contains("working"));
        if !looks || rest.is_empty() {
            return None;
        }
        let cut = rest
            .replace(" · esc to interrupt", "")
            .replace(" • esc to interrupt", "")
            .replace("esc to interrupt", "")
            .replace("()", "");
        Some(cut.trim().trim_end_matches(['·', '•', ' ']).to_string())
    })
}

/// 去掉状态行括号里每秒都在变的计时和 token 数（「Elucidating… (15m 34s · ↓ 23.0k tokens)」→「Elucidating…」）：
/// ADE 自己写了「已经跑了」，这些每秒变一次，页面上那一行跟着变宽变窄、按钮来回跳
fn drop_ticking(s: &str) -> String {
    let Some(open) = s.rfind(['(', '（']) else { return s.to_string() };
    let (head, inner) = s.split_at(open);
    let inner = inner.trim_start_matches(['(', '（']).trim_end_matches([')', '）']);
    let ticking = |p: &str| {
        let p = p.trim().to_lowercase();
        let timer = !p.is_empty() && p.split_whitespace().all(|w| w.trim_end_matches(['h', 'm', 's']).chars().all(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_digit()));
        timer || p.contains("token") || p.starts_with(['↓', '↑']) || p.starts_with("thought for") || p.starts_with("thinking")
    };
    let keep: Vec<&str> = inner.split(['·', '•']).map(str::trim).filter(|p| !p.is_empty() && !ticking(p)).collect();
    if keep.is_empty() {
        head.trim_end().to_string()
    } else {
        format!("{}({})", head, keep.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn untimed_ignores_ticking_seconds() {
        let a = super::untimed("✻ Boondoggling… (37s · ↓ 1.7k tokens · thought for 11s)");
        let b = super::untimed("✻ Boondoggling… (1m 2s · ↓ 1.7k tokens · thought for 11s)");
        let c = super::untimed("✻ Boondoggling… (1m 3s · ↓ 2.4k tokens · thought for 11s)");
        assert_eq!(a, b);
        assert_ne!(b, c);
    }

    use super::*;

    #[test]
    fn reads_spinner_line() {
        assert_eq!(status_line("> 两个项目\n\n✻ Pondering… (12s · ↓ 340 tokens · esc to interrupt)\n\n❯ ").as_deref(), Some("Pondering… (12s · ↓ 340 tokens)"));
        assert_eq!(status_line("• Working (3s • esc to interrupt)").as_deref(), Some("Working (3s)"));
        assert_eq!(super::drop_ticking("Elucidating… (15m 34s · ↓ 23.0k tokens · thought for 11s)"), "Elucidating…");
        assert_eq!(super::drop_ticking("Working (3s)"), "Working");
        assert_eq!(super::drop_ticking("Thundering… (running SessionStart hooks… 3/4 · 2s)"), "Thundering… (running SessionStart hooks… 3/4)");
        assert_eq!(status_line("• Working (2m • esc to interrupt)\n• Messages to be submitted after next tool call (press esc to interrupt and send immediately)").as_deref(), Some("Working (2m)"));
        assert_eq!(status_line("✻ Thundering… (running SessionStart hooks… 3/4 · 2s)").as_deref(), Some("Thundering… (running SessionStart hooks… 3/4 · 2s)"));
        // 回复里的项目符号不是状态行；Codex 排队提示也不是在干活
        assert_eq!(status_line("• Running migration… (optional)\n* TODO… (see issue #18)"), None);
        assert!(!super::working_on_screen("• Messages to be submitted after next tool call\n  (press esc to interrupt and send immediately)"));
        assert_eq!(status_line("* Churned for 26s · done 12:12 AM\n❯ "), None);
        assert_eq!(status_line("• 两个仓库都已经是最新的"), None);
        // 重画时挤成一长行的乱码不算状态
        assert_eq!(status_line(&format!("• 我会先核对（{}）Adding actual proof (14m 38s…", "x".repeat(200))), None);
    }

    #[test]
    fn spots_cli_errors() {
        assert_eq!(error_line("● 好的\n  ⎿  API Error: 401 {\"type\":\"error\"}\n❯ ").as_deref(), Some("API Error: 401 {\"type\":\"error\"}"));
        assert_eq!(error_line("■ stream error: stream disconnected before completion; retrying 3/5").as_deref(), Some("stream error: stream disconnected before completion; retrying 3/5"));
        // 回复正文里提到 error 不算
        assert_eq!(error_line("修好了 error handling 的问题\n❯ "), None);
        // 回复里说到 API Error 不是报错
        assert_eq!(error_line("● 已经修复 API Error: 500 的处理逻辑，测试全部通过。\n❯ "), None);
        assert_eq!(error_line("  历史上的 API Error: 401 已经解决，现在返回 200。"), None);
        // CLI 自己的报错
        assert_eq!(error_line("■ unexpected status 401 Unauthorized: token expired").as_deref(), Some("unexpected status 401 Unauthorized: token expired"));
        assert_eq!(error_line("✕ [API Error: invalid api key]").as_deref(), Some("API Error: invalid api key"));
        assert_eq!(error_line("Error: Please log in").as_deref(), Some("Error: Please log in"));
        assert!(error_line("  ⎿  Invalid API key · Please run /login").is_some());
        assert!(error_line("  ⎿  Please run /login · API Error: 403 forbidden").is_some());
        // 正在跑的命令、命令的输出不是它自己的报错；目录名、编号里的 401 也不是状态码
        for l in ["  ⎿  $ cd /private/tmp/s/401678645126/work; ./run.sh", "  ⎿  curl: (22) The requested URL returned error: 403", "  ⎿  Error: 403 Forbidden", "     Error: request failed: 401 Unauthorized", "! curl -I https://example.com/403", "⚠ see /tmp/401678645126/log"] {
            assert_eq!(error_line(l), None, "{l}");
        }
        assert!(has_code("status 401 unauthorized", "401") && has_code("(403)", "403") && !has_code("id 4011", "401"));
    }
}

/// 出错后 ADE 会怎么做（跟 retry_model_errors 的规则一致）
fn retry_note(e: &str, stopped: bool) -> &'static str {
    if crate::needs_human(e) {
        "（登录或授权的问题，ADE 不会自动重试，要你处理）"
    } else if crate::slow_error(e) {
        "（额度或限流，ADE 会隔几分钟再试，越隔越久，一直试到恢复）"
    } else if stopped {
        "（停下来了，ADE 过一会儿会自动让它接着做，没好就越隔越久接着试）"
    } else {
        "（停下来后 ADE 会自动重试，没好就越隔越久接着试）"
    }
}

/// 想得久不算卡住：过了这么多分钟还没新步骤才提醒
const THINK_MIN: i64 = 10;

/// 屏幕最后几行里有 CLI 自己的「在干活」提示：Codex「Working (… esc to interrupt)」、Claude Code「esc to interrupt」、Gemini「esc to cancel」
fn thinking_on_screen(tail: &str) -> bool {
    tail.lines().rev().filter(|l| !l.trim().is_empty()).take(12).any(|l| {
        let l = l.to_lowercase();
        is_working_line(&l) || l.trim_start_matches(['•', '·', '◦', ' ']).starts_with("working (")
    })
}

/// 屏幕上还有「正在干活、按 Esc 停」的那一行（不算菜单底下的「Esc to cancel」）：打断没生效时再按一次 Esc 用
pub(crate) fn working_on_screen(tail: &str) -> bool {
    tail.lines().rev().filter(|l| !l.trim().is_empty()).take(12).any(|l| {
        let l = l.to_lowercase();
        is_working_line(&l) && !l.contains("esc to cancel ·")
    })
}

#[cfg(test)]
mod think_tests {
    #[test]
    fn gemini_queue_is_not_a_lost_message() {
        let busy = "● Running (sleep 25; echo DONE1) (ctrl+o to expand)\n⣽ Running command... 2s\n└ Tip: Press ctrl+o to expand or collapse tool details.\n▸ 再看下 b (alt+m to send immediately)\n────\n>\n────\nGemini Neon (Low) | gemini-5h: 85.9% (3h26m)";
        assert!(super::working_on_screen(busy) && super::queued_on_screen(busy));
        assert!(super::queued_on_screen("▸ 再看下 b\n  ⎿  Sending to agent..."));
        assert!(super::working_on_screen("⣟ Mapping logic translates external region responses into codes using a c... 28s"));
        // 停下来了、打断了：都不算在干活，也没有排着的
        let idle = "● Ran (sleep 25) (ctrl+o to expand)\n  ⎿  Interrupted · What should Antigravity CLI do instead?\n────\n> 再看下 b\n────\nGemini Neon (Low) | gemini-5h: 85.9% (3h26m)";
        assert!(!super::working_on_screen(idle) && !super::queued_on_screen(idle));
    }

    #[test]
    fn working_indicator_means_thinking() {
        assert!(super::thinking_on_screen("> 看一下\n\n• Working (5m 12s • esc to interrupt)\n\n  Context 66% left · 475K window\n"));
        assert!(super::thinking_on_screen("✻ Pondering… (3m · ↓ 1.2k tokens · esc to interrupt)\n"));
        assert!(!super::thinking_on_screen("› 接着说\n\n  Context 66% left\n"));
    }

    #[test]
    fn status_bar_is_not_working() {
        // 停在空输入框上，底栏写着用量和多久后重置
        let claude = "❯ \n────\n  [Opus 5.6] │ nx-riskcontrol git:(feat/ia…\n  Context █░░ 14% │ Usage ░░░ 2% (4h 40m / 5h) │ Weekly ██░ 22% (4d 20h / 7d)\n  ⏵⏵ auto mode on (shift+tab to cycle)\n";
        let agy = ">\n────\nGemini Neon (High) | Ctx剩余: 5% | 用量剩余: 3p-5h: 100% | gemini-5h: 87.4% (30m) |\n";
        for s in [claude, agy] {
            assert!(!super::working_on_screen(s) && !super::thinking_on_screen(s));
            assert!(crate::status_idle_prompt(s));
        }
        assert!(super::working_on_screen("✻ Pondering… (12s · ↓ 340 tokens)\n") && super::working_on_screen("✻ Thundering… (running SessionStart hooks… 3/4 · 2s)\n"));
        // 只有小图形和秒数在变：算没变；token 在涨：算在动
        assert_eq!(super::untimed("✻ Pondering… (3m 2s · ↓ 1.2k tokens)"), super::untimed("✽ Pondering… (9m 40s · ↓ 1.2k tokens)"));
        assert_ne!(super::untimed("✻ Pondering… (3m 2s · ↓ 1.2k tokens)"), super::untimed("✽ Pondering… (3m 4s · ↓ 1.3k tokens)"));
    }

    #[test]
    fn working_line_not_menu() {
        assert!(super::working_on_screen("⠋ Thinking… (esc to cancel, 5s)\n"));
        assert!(super::working_on_screen("• Working (3s • esc to interrupt)\n"));
        assert!(!super::working_on_screen("Do you want to proceed?\n❯ 1. Yes\n  2. No\n\nEsc to cancel · Tab to amend\n"));
    }

    #[test]
    fn interrupt_ends_turn_until_new_step() {
        use yade_core::model::{Step, Turn};
        let now = yade_core::now_ms();
        crate::INTERRUPTED.lock().unwrap().get_or_insert_with(Default::default).insert("t-int".into(), now);
        // 打断前开始的这一轮：停了（会话库之后还在落盘也一样）
        let before = Turn { started: Some(now - 60_000), ended: None, steps: vec![Step { text: "x".into(), at: now - 5_000, ..Default::default() }] };
        assert_eq!(crate::interrupted_turn("t-int", &before), Some(now));
        // 打断后又开始了新的一步：在干活
        let after = Turn { started: Some(now - 60_000), ended: None, steps: vec![Step { text: "y".into(), at: now + 10_000, ..Default::default() }] };
        assert_eq!(crate::interrupted_turn("t-int", &after), None);
        // 又发了话：打断作废
        crate::clear_interrupt("t-int");
        assert_eq!(crate::interrupted_turn("t-int", &before), None);
    }
}

#[cfg(test)]
mod mcp_notice_tests {
    #[test]
    fn mcp_auth_notice_is_not_an_error() {
        assert_eq!(super::error_line("⚠ 1 MCP server needs authentication · run /mcp\n❯ "), None);
        assert_eq!(super::error_line("⚠ 2 MCP servers need authentication · run /mcp"), None);
        assert!(super::error_line("⎿ API Error: 401 authentication failed").is_some());
    }
}
