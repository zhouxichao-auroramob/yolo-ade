//! 输入框里的「常用的话」：从用户自己最近 30 天发给 Claude / Codex 的短消息里数出最常说的几句。
//! 意思一样的说法并成一句（「现在如何了 / 好了吗 / 进度如何」都是问进度），带 prod、上线、发布的不放（一点就发，误点代价太大）。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::grow::Mark;

const DAY: i64 = 86_400_000;

const DAYS: u64 = 30;
/// 数据不够时补上的
const DEFAULTS: [&str; 5] = ["继续", "现在进度怎么样了？", "好的", "还需要我做什么？", "先停一下，说说你的打算"];

/// 一个记录文件里数到的：哪天 → 哪句 → 几次
#[derive(Default, Clone, Serialize, Deserialize)]
struct Said {
    mark: Mark,
    days: BTreeMap<i64, HashMap<String, usize>>,
}

/// 数过的存盘：记录加起来十几 GB，每次打开都从头数会把硬盘占满，别的都跟着慢
#[derive(Default, Serialize, Deserialize)]
struct Counted {
    at: i64,
    list: Vec<String>,
    files: HashMap<PathBuf, Said>,
}

const FILE: &str = "prompts.json";
static LIST: Mutex<Option<(i64, Vec<String>)>> = Mutex::new(None);

/// 最常说的 n 句：马上给上次数好的；过了一小时就在后台接着数新的
pub fn top(n: usize) -> Vec<String> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let (at, list) = LIST.lock().unwrap().get_or_insert_with(|| {
        let c: Counted = crate::grow::load(FILE);
        (c.at, c.list)
    }).clone();
    if crate::now_ms() - at >= 3_600_000 && !BUSY.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            // 刚打开时让别的先来
            std::thread::sleep(Duration::from_secs(60));
            let c = count(crate::grow::load(FILE), Duration::from_millis(4));
            *LIST.lock().unwrap() = Some((c.at, c.list));
            BUSY.store(false, Ordering::Relaxed);
        });
    }
    let own = list.iter().map(String::as_str);
    own.chain(DEFAULTS.into_iter().filter(|d| !list.iter().any(|x| x == d))).take(n).map(str::to_string).collect()
}

fn count(mut c: Counted, pause: Duration) -> Counted {
    let home = crate::home();
    let (claude, codex) = (recent(&home.join(".claude/projects"), 2), recent(&home.join(".codex/sessions"), 4));
    let keep: HashSet<&PathBuf> = claude.iter().chain(&codex).collect();
    c.files.retain(|p, _| keep.contains(p));
    let mut saved = Instant::now();
    for (f, codex) in claude.iter().map(|f| (f, false)).chain(codex.iter().map(|f| (f, true))) {
        let s = c.files.entry(f.clone()).or_default();
        crate::grow::read(&mut s.mark, f, &mut s.days, pause, |d| d.clear(), |d, l| {
            if let Some((day, t)) = said(l, codex) {
                *d.entry(day).or_default().entry(t).or_default() += 1;
            }
        });
        // 第一次要数几分钟，中途退出不白数
        if saved.elapsed() > Duration::from_secs(15) {
            crate::grow::save(FILE, &c);
            saved = Instant::now();
        }
    }
    let from = crate::now_ms() / DAY - DAYS as i64;
    let mut count: HashMap<&String, usize> = HashMap::new();
    for s in c.files.values_mut() {
        s.days.retain(|d, _| *d >= from);
    }
    for (t, n) in c.files.values().flat_map(|s| s.days.values().flatten()) {
        *count.entry(t).or_default() += n;
    }
    let mut list: Vec<(&String, usize)> = count.into_iter().filter(|(_, n)| *n >= 3).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    c.list = list.into_iter().map(|(t, _)| t.clone()).take(10).collect();
    c.at = crate::now_ms();
    crate::grow::save(FILE, &c);
    c
}

/// 一句话归到它的「说法」：短的、人说的才算；意思一样的并成一句
pub fn canonical(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > 30 || t.contains('\n') {
        return None;
    }
    if t.starts_with(['<', '[', '/', '（', '(']) || t.starts_with("Caveat") || t.starts_with("This session") {
        return None;
    }
    let low = t.to_lowercase();
    // 动线上的不放
    if ["prod", "上线", "发布", "生产", "线上", "release", "deploy"].iter().any(|k| low.contains(k)) {
        return None;
    }
    let has = |ks: &[&str]| ks.iter().any(|k| low.contains(k));
    // 「不要继续」「先别接着改」「don't continue」：意思正相反，不并进「继续」，原样算一句
    let neg = has(&["不要", "别", "不用", "停", "暂停", "don't", "do not", "stop", "no "]);
    if neg {
        return Some(t.trim_end_matches(['。', '.']).to_string());
    }
    if has(&["进度", "如何了", "怎么样了", "好了吗", "现在呢", "到哪了", "how is it going", "status"]) {
        return Some("现在进度怎么样了？".into());
    }
    if has(&["继续", "continue", "go on", "keep going", "接着"]) {
        return Some("继续".into());
    }
    if matches!(low.trim_end_matches(['。', '.', '!', '！']), "ok" | "okay" | "好" | "好的" | "可以" | "行" | "嗯" | "yes" | "是") {
        return Some("好的".into());
    }
    if has(&["还需要", "还要做", "还有啥", "还有什么"]) {
        return Some("还需要我做什么？".into());
    }
    // 单个字母 / 数字（选项回答）不算常用的话
    if t.chars().count() <= 2 && t.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(t.trim_end_matches(['。', '.']).to_string())
}

/// 最近 30 天改过的会话记录（depth：目录往下几层是文件）
fn recent(root: &Path, depth: usize) -> Vec<PathBuf> {
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(DAYS * 86_400);
    let mut out = vec![];
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((d, lv)) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && lv + 1 < depth {
                dirs.push((p, lv + 1));
            } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") && e.metadata().and_then(|m| m.modified()).is_ok_and(|m| m >= cutoff) {
                out.push(p);
            }
        }
    }
    out
}

/// 这一行是人打的话的话：(哪天, 归到哪句)。Claude 不算工具结果、隐藏消息、子 agent；Codex 只看 user_message
fn said(raw: &[u8], codex: bool) -> Option<(i64, String)> {
    let has = |k: &str| memchr::memmem::find(raw, k.as_bytes()).is_some();
    if raw.len() >= 20_000 || !has(if codex { "\"user_message\"" } else { "\"type\":\"user\"" }) {
        return None;
    }
    if !codex && ["\"isMeta\":true", "\"isSidechain\":true", "tool_result"].iter().any(|k| has(k)) {
        return None;
    }
    let v = serde_json::from_slice::<Value>(raw).ok()?;
    let at = v.get("timestamp").and_then(Value::as_str).and_then(crate::transcript::parse_rfc3339_ms).unwrap_or_else(crate::now_ms);
    let t = if codex {
        (v.pointer("/payload/type")?.as_str()? == "user_message").then(|| v.pointer("/payload/message")?.as_str().map(str::to_string)).flatten()?
    } else {
        match v.pointer("/message/content")? {
            Value::String(s) => s.clone(),
            Value::Array(a) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
            _ => return None,
        }
    };
    Some((at / DAY, canonical(&t)?))
}

#[cfg(test)]
mod tests {
    use super::canonical;

    #[test]
    fn merges_same_intent_and_skips_prod() {
        assert_eq!(canonical("现在如何了").as_deref(), Some("现在进度怎么样了？"));
        assert_eq!(canonical("好了吗").as_deref(), Some("现在进度怎么样了？"));
        assert_eq!(canonical("please continue").as_deref(), Some("继续"));
        assert_eq!(canonical("ok").as_deref(), Some("好的"));
        assert_eq!(canonical("推 prod"), None);
        assert_eq!(canonical("发完prod告诉我"), None);
        assert_eq!(canonical("A"), None);
        assert_eq!(canonical("推").as_deref(), Some("推"));
        assert_eq!(canonical("[ADE · 子任务进展] x"), None);
        assert_eq!(canonical("不要继续").as_deref(), Some("不要继续"));
        assert_eq!(canonical("先别接着改了").as_deref(), Some("先别接着改了"));
        assert_eq!(canonical("Don't continue").as_deref(), Some("Don't continue"));
        assert_eq!(canonical("继续").as_deref(), Some("继续"));
    }

    /// 拿本机真实记录数一遍（会存盘）：cargo test --release -p yade-core counts_real -- --ignored --nocapture
    #[test]
    #[ignore]
    fn counts_real() {
        for _ in 0..2 {
            let i = std::time::Instant::now();
            let c = super::count(crate::grow::load(super::FILE), Default::default());
            println!("{} ms，{} 个文件：{:?}", i.elapsed().as_millis(), c.files.len(), c.list);
        }
    }
}
