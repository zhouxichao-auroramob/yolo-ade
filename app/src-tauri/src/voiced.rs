//! 哪些话是语音说的：发出去时记一笔，看对话时在那条上标个小麦克风。对话记录是各家 CLI 写的，没地方放这个，只能记在自己这边。
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Clone, Serialize, Deserialize)]
struct Said {
    id: String,
    key: String,
    at: i64,
}

static LIST: Mutex<Option<Vec<Said>>> = Mutex::new(None);
const KEEP: usize = 2000;
/// 排着队等它做完手上的，也可能过好一会儿才进对话
const LATE: i64 = 2 * 3600_000;

fn path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/voiced.json")
}

/// 只看字：CLI 会改空格、换行；后面可能还接着附件、提到的任务，比开头一段就够
fn key(t: &str) -> String {
    let t = t.split("\n\n[ADE · ").next().unwrap_or(t);
    t.chars().filter(|c| c.is_alphanumeric()).take(120).collect::<String>().to_lowercase()
}

pub fn add(id: &str, text: &str) {
    let k = key(text);
    if k.is_empty() {
        return;
    }
    let mut g = LIST.lock().unwrap();
    let l = g.get_or_insert_with(load);
    l.push(Said { id: id.into(), key: k, at: yade_core::now_ms() });
    let cut = l.len().saturating_sub(KEEP);
    l.drain(..cut);
    let tmp = path().with_extension("tmp");
    if serde_json::to_string(l).ok().and_then(|t| std::fs::write(&tmp, t).ok()).is_some() {
        let _ = std::fs::rename(&tmp, path());
    }
}

fn load() -> Vec<Said> {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn attach(id: &str, msgs: &mut [yade_core::model::Message]) {
    let mut g = LIST.lock().unwrap();
    let mine: Vec<Said> = g.get_or_insert_with(load).iter().filter(|s| s.id == id).cloned().collect();
    drop(g);
    mark(&mine, msgs);
}

/// 每一笔认领它之后最早的那条同样的话：之后你又打字发了一句一样的，不会跟着标
fn mark(said: &[Said], msgs: &mut [yade_core::model::Message]) {
    for s in said {
        if let Some(m) = msgs.iter_mut().find(|m| m.role == "user" && !m.voice && m.at >= s.at - 5_000 && m.at < s.at + LATE && key(&m.text) == s.key) {
            m.voice = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_spoken_one_is_marked() {
        let m = |at, t: &str| yade_core::model::Message { role: "user".into(), text: t.into(), at, ..Default::default() };
        let mut l = vec![m(1_000, "好的"), m(20_000, "好的 "), m(30_000, "好的"), m(40_000, "看下留存\n\n[ADE · 提到的任务] xx")];
        mark(&[Said { id: "a".into(), key: key("好的"), at: 19_000 }, Said { id: "a".into(), key: key("看下留存"), at: 39_000 }], &mut l);
        assert_eq!(l.iter().map(|m| m.voice).collect::<Vec<_>>(), [false, true, false, true]);
    }
}
