//! 回复里的组件（解析在 yade_core::blocks）：挂到消息上、记住哪块已经发过（电脑、手机看到的一样）、内嵌网页落成文件。
use std::collections::HashMap;
use std::sync::Mutex;

use tauri::{Emitter, State};
use yade_core::blocks::{self, Sent};
use yade_core::model::Message;

use crate::Shared;

type Book = HashMap<String, Sent>;
static SENT: Mutex<Option<Book>> = Mutex::new(None);
const KEEP: usize = 1000;

fn path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/ade-sent.json")
}

fn load() -> Book {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// 用户自己说的话（ADE 自动发的通知不算）
pub fn mine(m: &Message) -> bool {
    m.role == "user" && !crate::reception::from_ade(&m.text)
}

/// 要在翻译之前挂：按它真正写的原文解析
pub fn attach(id: &str, msgs: &mut [Message]) {
    if !msgs.iter().any(|m| m.role == "assistant" && m.text.contains("```")) {
        return;
    }
    let last = msgs.iter().rposition(mine);
    let mut g = SENT.lock().unwrap();
    let book = g.get_or_insert_with(load);
    for (i, m) in msgs.iter_mut().enumerate().filter(|(_, m)| m.role == "assistant") {
        m.ade = blocks::of(&m.text, m.at);
        for b in &mut m.ade {
            b.sent = book.get(&format!("{id}|{}", b.key)).cloned();
            b.done = last.is_some_and(|l| l > i);
        }
    }
    drop(g);
    // 从后往前：后面问过的事，前面那块还没发就收起来
    let mut asked = std::collections::BTreeSet::new();
    for b in msgs.iter_mut().rev().flat_map(|m| m.ade.iter_mut().rev()).filter(|b| blocks::asks(b)) {
        let q = blocks::questions(&b.parts);
        b.newer = b.sent.is_none() && !b.done && !q.is_disjoint(&asked);
        asked.extend(q);
    }
}

/// 这条回复里有没有还没发的选择：给它的标题（没标题就给空的）
pub fn waiting(id: &str, m: &Message) -> Option<String> {
    let mut one = [m.clone()];
    attach(id, &mut one);
    one[0].ade.iter().find(|b| blocks::asks(b) && b.sent.is_none()).map(|b| blocks::titles(&b.parts).into_iter().next().unwrap_or_default())
}

pub fn sent(handle: &tauri::AppHandle, id: &str, key: &str, text: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > 80 {
        return Err("不认识这一块".into());
    }
    let mut g = SENT.lock().unwrap();
    let book = g.get_or_insert_with(load);
    book.insert(format!("{id}|{key}"), Sent { text: text.chars().take(4000).collect(), at: yade_core::now_ms() });
    if book.len() > KEEP {
        let mut at: Vec<i64> = book.values().map(|s| s.at).collect();
        at.sort_unstable();
        let cut = at[book.len() - KEEP];
        book.retain(|_, s| s.at >= cut);
    }
    let tmp = path().with_extension("tmp");
    let t = serde_json::to_string(book).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, t).and_then(|_| std::fs::rename(&tmp, path())).map_err(|e| e.to_string())?;
    drop(g);
    let _ = handle.emit("step-notes", id);
    Ok(())
}

#[tauri::command]
pub fn ade_sent(handle: tauri::AppHandle, id: String, key: String, text: String) -> Result<(), String> {
    sent(&handle, &id, &key, &text)
}

/// 内嵌网页不能联网、不能提交表单、不能跳走；脚本和样式只能写在页面里
const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; form-action 'none'; base-uri 'none'";

pub fn page(html: &str, css: &str) -> String {
    format!(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><style>{}</style>\n{html}",
        css.replace('<', "")
    )
}

/// 写成本机文件给 iframe 打开（页面自己的安全设置不让直接塞脚本进去）
#[tauri::command]
pub fn ade_page(_app: State<'_, Shared>, key: String, html: String, css: String) -> Result<String, String> {
    if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || key.is_empty() || html.len() > 200_000 {
        return Err("这个网页打不开".into());
    }
    let dir = yade_core::store::workspace_root().join("run/ade-html");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // 两天没再打开的清掉
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() > 2 * 86_400) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let p = dir.join(format!("{key}.html"));
    std::fs::write(&p, page(&html, &css)).map_err(|e| e.to_string())?;
    Ok(p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_waits_until_the_user_says_something() {
        let m = |role: &str, text: &str, at| Message { role: role.into(), text: text.into(), at, ..Default::default() };
        let ask = "看看：\n```ade\n@pick 修哪些\n- 甲\n```";
        let mut l = vec![m("assistant", ask, 1), m("user", "[ADE · 通知] x", 2)];
        attach("no-such-task", &mut l);
        assert!(!l[0].ade[0].done);
        assert_eq!(waiting("no-such-task", &l[0]).as_deref(), Some("修哪些"));
        l.push(m("user", "甲", 3));
        attach("no-such-task", &mut l);
        assert!(l[0].ade[0].done);
        assert_eq!(waiting("no-such-task", &m("assistant", "```ade\n@stats\n- 数: 3\n```", 1)), None);
    }

    #[test]
    fn asking_the_same_again_folds_the_earlier_one() {
        let m = |role: &str, text: &str, at| Message { role: role.into(), text: text.into(), at, ..Default::default() };
        let form = |rows: &str| format!("看看：\n```ade\n@form 请你定\n{rows}\n```");
        let (one, two, other) = (form("- 发布: 发 | 发 / 不发"), form("- 发布: 发 | 发 / 不发\n- 提示: 改 | 改 / 不改"), form("- 颜色: 蓝 | 蓝 / 绿"));
        let newer = |l: &mut Vec<Message>| { attach("no-such-task", l); l.iter().filter(|m| m.role == "assistant").map(|m| m.ade[0].newer).collect::<Vec<_>>() };
        // 中间只隔着 ADE 自动发的进展
        assert_eq!(newer(&mut vec![m("assistant", &one, 1), m("user", "[ADE · 通知] x", 2), m("assistant", &two, 3)]), [true, false]);
        assert_eq!(newer(&mut vec![m("assistant", &one, 1), m("assistant", &other, 3)]), [false, false], "问的不是一件事：两块都要能答");
        assert_eq!(newer(&mut vec![m("assistant", &one, 1), m("user", "发", 2), m("assistant", &two, 3)]), [false, false], "答过了再问：旧的已经是过去的");
        let keys = |l: &str| format!("```ade\n@buttons\n{l}\n```");
        assert_eq!(newer(&mut vec![m("assistant", &keys("- 发\n- 不发"), 1), m("assistant", &keys("- 不发\n- 发"), 3)]), [true, false], "按钮换了顺序");
        assert_eq!(newer(&mut vec![m("assistant", &keys("- 发\n- 不发"), 1), m("assistant", &keys("- 改\n- 不改"), 3)]), [false, false]);
    }

    #[test]
    fn embedded_page_cannot_reach_out() {
        let p = page("<script>1</script>", "body{}</style><script>");
        assert!(p.find("Content-Security-Policy").unwrap() < p.find("<script>1").unwrap());
        assert!(!p.contains("</style><script>") && !CSP.contains("http"));
    }
}
