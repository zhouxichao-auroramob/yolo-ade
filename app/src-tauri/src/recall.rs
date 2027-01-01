//! 撤回排着队的话：它在干活时发的话先在 CLI 里排着，还没收到之前能拿回来。
//! 三家都只能一次全取出来（放回它的输入框），所以取出来、清空，再把别的按原来的顺序送回去排。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use yade_core::model::Message;

use crate::{live, App};

/// 送进终端的一句
#[derive(Debug, Clone, PartialEq)]
struct Sent {
    text: String,
    at: i64,
    /// 进了对话：对上的那条记录是几点的
    landed: Option<i64>,
}

/// 一小时内送进终端的话：任务 → 按先后
static LEDGER: Mutex<Option<HashMap<String, Vec<Sent>>>> = Mutex::new(None);
const KEEP_MS: i64 = 3_600_000;
const GOT_IT: &str = "它已经收到这句了，撤不回来";

/// 话送进终端时记一笔
pub(crate) fn note(id: &str, text: &str) {
    let now = yade_core::now_ms();
    let mut g = LEDGER.lock().unwrap();
    let l = g.get_or_insert_with(Default::default).entry(id.to_string()).or_default();
    l.retain(|s| now - s.at < KEEP_MS);
    l.push(Sent { text: text.trim().to_string(), at: now, landed: None });
}

/// 送进去的话里你自己写的那段：去掉 ADE 在前面带的说明更新、后面附的任务背景
fn typed(t: &str) -> String {
    yade_core::transcript::own_words(t.split(crate::mobile::MENTION_BLOCK).next().unwrap_or(t))
}

/// ADE 在你的话前面带的那段（说明更新、另一台电脑上聊过什么）；没带是空
fn lead(t: &str) -> &str {
    t.rfind(&typed(t)).map_or("", |i| &t[..i])
}

/// 你发的、还排着的，按先后（只要你写的那段）：屏幕上没有排队的提示就是都收下了
pub(crate) fn waiting(app: &App, id: &str, messages: &[Message]) -> Vec<String> {
    if !app.terminals.tail(id, 40).is_some_and(|t| live::queued_on_screen(&t)) {
        return vec![];
    }
    // 斜杠命令不进对话，分不清还在不在排
    still_in_ledger(id, messages).iter().filter(|t| !t.starts_with('/') && !crate::reception::from_ade(t)).map(|t| typed(t)).collect()
}

/// 账上还没进对话的，按先后
fn still_in_ledger(id: &str, messages: &[Message]) -> Vec<String> {
    let mut g = LEDGER.lock().unwrap();
    let Some(l) = g.as_mut().and_then(|m| m.get_mut(id)) else { return vec![] };
    match_landed(l, messages);
    l.iter().filter(|s| s.landed.is_none()).map(|s| s.text.clone()).collect()
}

/// 对上已经进了对话的。同样的话发了两遍，一条记录只抵一遍（上次对上的也算着）；几条并成一条送的，都算到了
fn match_landed(list: &mut [Sent], messages: &[Message]) {
    // 有的记录只到秒
    let after = |at: i64, sent: i64| at >= sent || (at % 1000 == 0 && at / 1000 == sent / 1000);
    let mut said: Vec<(String, i64)> = messages.iter().filter(|m| m.is_input()).map(|m| (flat(&m.text), m.at)).collect();
    for s in list {
        let t = flat(&s.text);
        let hit = said.iter_mut().find(|(m, at)| s.landed.map_or_else(|| after(*at, s.at), |l| l == *at) && m.contains(&t));
        if let Some((m, at)) = hit {
            *m = m.replacen(&t, "", 1);
            s.landed = Some(*at);
        }
    }
}

/// 只比字：空白、终端自己包的标记都不算
fn flat(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some((a, b)) = rest.split_once('<') {
        out.push_str(a);
        match b.strip_prefix('/').unwrap_or(b).strip_prefix("pasted_content").and_then(|r| r.split_once('>')) {
            Some((_, after)) => rest = after,
            None => {
                out.push('<');
                rest = b;
            }
        }
    }
    out.push_str(rest);
    out.retain(|c| !c.is_whitespace());
    out
}

fn is_rule(l: &str) -> bool {
    let l = l.trim();
    l.chars().count() >= 20 && l.chars().all(|c| c == '─')
}

/// 最下面那个输入框里的字：最后两条横线中间，去掉开头的提示符。字太多把上面那条顶出屏幕了，就从屏幕顶上算起
fn input_box(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let end = lines.iter().rposition(|l| is_rule(l))?;
    let start = lines[..end].iter().rposition(|l| is_rule(l)).map_or(0, |i| i + 1);
    // 放不下时 Codex 在行尾画滚动箭头
    let bare = |l: &&str| l.trim_end_matches(['↑', '↓']).trim_end().to_string();
    let text = lines[start..end].iter().map(bare).collect::<Vec<_>>().join("\n");
    Some(text.trim_start().trim_start_matches(['❯', '›', '>']).trim().to_string())
}

/// 输入框里看得见的字是不是正好这几句：长的只露最后几行，大段粘贴只写「[Pasted text #1 +29 lines]」
fn holds(shown: &str, texts: &[String]) -> bool {
    let want = flat(&texts.join("\n"));
    // Gemini 框里放不下时，第一行写「↑ 19 more lines」
    let (shown, cut) = match shown.split_once('\n') {
        Some((top, rest)) if top.starts_with('↑') && top.contains("more line") => (rest, true),
        _ => (shown, shown.lines().count() >= 5),
    };
    let mut pieces = vec![];
    let mut rest = shown;
    while let Some((a, b)) = rest.split_once("[Pasted ") {
        pieces.push(flat(a));
        rest = b.split_once(']').map_or("", |(_, r)| r);
    }
    pieces.push(flat(rest));
    let whole = pieces.len() == 1;
    let last = pieces.pop().unwrap_or_default();
    let Some(mut left) = want.strip_suffix(last.as_str()) else { return false };
    if whole {
        // 没有占位的：要么一字不差，要么框太高、上面的滚出去了
        return left.is_empty() || cut;
    }
    for p in pieces.drain(1..).rev() {
        let Some(at) = left.rfind(p.as_str()) else { return false };
        left = &left[..at];
    }
    left.starts_with(pieces[0].as_str())
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn messages_of(app: &App, id: &str) -> Vec<Message> {
    app.scanner.detail(&app.store, id).map(|d| d.messages).unwrap_or_default()
}

/// 等输入框里出现取回来的话，认出是哪几句；里面还有别处打进去的话就认不出（None）
fn pulled(app: &App, id: &str) -> Option<Vec<String>> {
    for turn in 1..=15 {
        pause(200);
        // 边吐字边改屏幕，有时会画花（Gemini）：隔一秒还没认出来就让它重画
        if turn % 5 == 0 {
            app.terminals.redraw(id);
            pause(200);
        }
        let now = app.terminals.tail(id, 40).unwrap_or_default();
        let Some(shown) = input_box(&now).filter(|s| !s.is_empty() && !live::queued_on_screen(&now)) else { continue };
        // 记录可能晚一点才写上，每次都按最新的算还有哪几句
        let list = still_in_ledger(id, &messages_of(app, id));
        let plain: Vec<String> = list.iter().filter(|t| !t.starts_with('/')).cloned().collect();
        let fits = |l: &Vec<String>| !l.is_empty() && holds(&shown, l);
        if let Some(l) = [list, plain].into_iter().find(fits) {
            return Some(l);
        }
    }
    None
}

/// 把输入框里取回来的话删干净
fn cleared(app: &App, id: &str, queue: &[String]) -> anyhow::Result<bool> {
    let all = flat(&queue.join("\n"));
    // 空框里也可能有一句灰色的提示语：不是这几句话里的就算空了
    let left = || app.terminals.tail(id, 40).and_then(|t| input_box(&t)).map(|s| flat(&s)).is_some_and(|s| !s.is_empty() && (all.contains(&s) || s.contains("[Pasted")));
    for _ in 0..4 {
        // 光标在最后：一次删一行，多行的先删掉换行再接着删
        for _ in 0..queue.iter().map(|t| t.lines().count() + 1).sum::<usize>() * 2 {
            app.terminals.write(id, "\x15")?;
            pause(15);
        }
        pause(200);
        if !left() {
            return Ok(true);
        }
        app.terminals.redraw(id);
        pause(300);
        if !left() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 撤回一句。成了的话它就不会再收到；别的接着排
pub(crate) fn take(app: &App, id: &str, text: &str) -> Result<(), String> {
    let gone = |_| "它已经没在跑了".to_string();
    let screen = || app.terminals.tail(id, 40).unwrap_or_default();
    let target = flat(&typed(text));
    let codex = app.store.tasks().iter().any(|t| t.id == id && t.cli == "codex");
    let lock = crate::submit_lock(id);
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    let before = screen();
    if crate::menu_on_screen(&before) {
        return Err("屏幕上有个确认框，先在那里选一下".into());
    }
    let is_it = |t: &String| flat(&typed(t)) == target;
    // 先按最新的记录看它收到没有：已经收到就不动它，别白白打断、把别的重排一遍
    let noted = still_in_ledger(id, &messages_of(app, id)).iter().any(is_it);
    if !noted || !live::queued_on_screen(&before) {
        return Err(GOT_IT.into());
    }
    if app.terminals.has_draft(id) {
        return Err("它的终端输入框里有没发的字，先发掉或删掉再撤回".into());
    }
    // Claude、Gemini 按 ↑ 取出来；Codex 只有停下手上这一步才会放回来
    if codex {
        crate::mark_interrupted(id);
        app.terminals.write(id, "\x03").map_err(gone)?;
    } else {
        app.terminals.write(id, "\x1b[A").map_err(gone)?;
    }
    let queue = pulled(app, id);
    let Some(mut queue) = queue else {
        // 里面还有别处打进去的话，拆不开：原样送回去排着，一句都不丢
        if input_box(&screen()).is_some_and(|s| !s.is_empty()) {
            let _ = app.terminals.write(id, "\r");
        }
        return Err("没撤成，话还在它那边排着，可以打开终端自己改".into());
    };
    if !cleared(app, id, &queue).map_err(gone)? {
        return Err("话取回到它的终端输入框里了，没清干净，到终端里看一下".into());
    }
    // 取出来的重新记；已经进了对话的留着，同样的话再发一遍才分得清
    if let Some(l) = LEDGER.lock().unwrap().as_mut().and_then(|m| m.get_mut(id)) {
        l.retain(|s| s.landed.is_some());
    }
    crate::forget_sent(app, id);
    let at = queue.iter().rposition(is_it);
    if let Some(i) = at {
        let t = queue.remove(i);
        // ADE 搭着这句带的说明还没到它手里：留着，下一句带上
        if !lead(&t).is_empty() {
            let _ = app.store.set_setting(&format!("lead-kept:{id}"), lead(&t));
        }
    }
    // 锁一直占着：放回去的途中别的话插不进来，先后不乱
    for (i, t) in queue.iter().enumerate() {
        if !crate::submit_locked(app, id, t) {
            return Err(format!("它的终端关了，下面这些没排回去：\n{}", queue[i..].iter().map(|t| typed(t)).collect::<Vec<_>>().join("\n")));
        }
        pause(150);
    }
    at.map(|_| ()).ok_or_else(|| GOT_IT.into())
}

/// 页面上点「撤回」
#[tauri::command]
pub async fn recall_queued(app: tauri::State<'_, crate::Shared>, id: String, text: String) -> Result<(), String> {
    let app = app.inner().clone();
    crate::blocking(move || take(&app, &id, &text)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str, at: i64) -> Message {
        Message { role: "user".into(), text: text.into(), at, ..Default::default() }
    }

    #[test]
    fn what_is_still_queued() {
        let left = |list: &[(&str, i64)], rounds: &[&[Message]]| {
            let mut l: Vec<Sent> = list.iter().map(|(t, at)| Sent { text: t.to_string(), at: *at, landed: None }).collect();
            rounds.iter().for_each(|m| match_landed(&mut l, m));
            l.iter().filter(|s| s.landed.is_none()).map(|s| s.at).collect::<Vec<_>>()
        };
        // 同样的话发了两遍，只到了一遍；再看几次也还是一遍
        let one = [said("继续", 21_000)];
        assert_eq!(left(&[("继续", 20_000), ("继续", 20_500)], &[&one, &one]), [20_500]);
        assert!(left(&[("继续", 20_000), ("继续", 20_500)], &[&one, &[said("继续", 21_000), said("继续", 30_000)]]).is_empty());
        // 一秒内刚说过同样的：那条不算这次的；只记到秒的记录照样对得上
        assert_eq!(left(&[("好", 20_900)], &[&[said("好", 20_400)]]), [20_900]);
        assert!(left(&[("好", 20_900)], &[&[said("好", 20_000)]]).is_empty());
        // 以前说过的不算；几条并成一条送的都算到了
        assert_eq!(left(&[("继续", 90_000)], &[&one]), [90_000]);
        assert!(left(&[("甲", 10_000), ("乙\n两行", 10_500)], &[&[said("甲\n乙\n  两行", 12_000)]]).is_empty());
    }

    #[test]
    fn finds_it_by_what_you_wrote() {
        let sent = "[ADE · Updated instructions v3]\n新的说明\n---\n看下留存\n\n[ADE · 提到的任务]\n背景";
        assert_eq!(typed(sent), "看下留存");
        assert_eq!(lead(sent), "[ADE · Updated instructions v3]\n新的说明\n---\n");
        assert_eq!((typed("看下留存").as_str(), lead("看下留存")), ("看下留存", ""));
    }

    #[test]
    fn reads_the_input_box() {
        let bar = "─".repeat(40);
        assert_eq!(input_box(&format!("❯ 前面\n{bar}\n❯ 第一句\n  第二句\n{bar}\n  [Haiku] │ c")).as_deref(), Some("第一句\n  第二句"));
        assert_eq!(input_box(&format!("{bar}\n>\n{bar}\nGemini")).as_deref(), Some(""));
        assert_eq!(input_box(&format!("第8行\n第9行\n{bar}\nGemini")).as_deref(), Some("第8行\n第9行"));
        assert_eq!(input_box(&format!("{bar}\n› 第8行            ↑\n  第9行\n{bar}")).as_deref(), Some("第8行\n  第9行"));
        assert_eq!(input_box("没有横线"), None);
    }

    #[test]
    fn only_takes_what_ade_sent() {
        let l = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(holds("第一句\n  第二句", &l(&["第一句", "第二句"])));
        // 终端里自己又排了一句：对不上
        assert!(!holds("第一句\n  自己打的\n  第二句", &l(&["第一句", "第二句"])));
        assert!(!holds("自己打的\n  第二句", &l(&["第二句"])));
        // 大段粘贴只露个占位
        let big = (0..30).map(|i| format!("第{i}行")).collect::<Vec<_>>().join("\n");
        assert!(holds("[Pasted text #1 +29 lines]\n  后一句", &l(&[&big, "后一句"])));
        assert!(holds("前一句\n[Pasted text #1 +29 lines]", &l(&["前一句", &big])));
        assert!(!holds("别的\n[Pasted text #1 +29 lines]\n  后一句", &l(&[&big, "后一句"])));
        // 框太高，只看得到最后几行
        assert!(holds("↑ 28 more lines\n  第28行\n  第29行", &l(&[&big])));
        assert!(!holds("↑ 28 more lines\n  第28行\n  自己打的", &l(&[&big])));
        assert!(holds("第25行\n第26行\n第27行\n第28行\n第29行", &l(&[&big])));
    }

    #[test]
    fn pasted_tags_do_not_count() {
        assert_eq!(flat("<pasted_content id=\"a1\">\n一 二\n</pasted_content>"), "一二");
        assert_eq!(flat("a < b <div>"), "a<b<div>");
    }
}
