//! 输入框里的「常用的话」：从用户自己最近 30 天发给 Claude / Codex 的短消息里数出最常说的几句。
//! 意思一样的说法并成一句（「现在如何了 / 好了吗 / 进度如何」都是问进度），带 prod、上线、发布的不放（一点就发，误点代价太大）。

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

const DAYS: u64 = 30;
/// 数据不够时补上的
const DEFAULTS: [&str; 5] = ["继续", "现在进度怎么样了？", "好的", "还需要我做什么？", "先停一下，说说你的打算"];

static CACHE: Mutex<Option<(i64, Vec<String>)>> = Mutex::new(None);

/// 最常说的 n 句（一小时算一次）
pub fn top(n: usize) -> Vec<String> {
    let now = crate::now_ms();
    if let Some((at, list)) = CACHE.lock().unwrap().as_ref() {
        if now - at < 3_600_000 {
            return list.iter().take(n).cloned().collect();
        }
    }
    let list = compute(n.max(5));
    *CACHE.lock().unwrap() = Some((now, list.clone()));
    list.into_iter().take(n).collect()
}

fn compute(n: usize) -> Vec<String> {
    let mut count: HashMap<String, usize> = HashMap::new();
    let home = crate::home();
    for f in recent(&home.join(".claude/projects"), 2) {
        for t in claude_prompts(&f) {
            add(&mut count, &t);
        }
    }
    for f in recent(&home.join(".codex/sessions"), 4) {
        for t in codex_prompts(&f) {
            add(&mut count, &t);
        }
    }
    let mut list: Vec<(String, usize)> = count.into_iter().filter(|(_, c)| *c >= 3).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut out: Vec<String> = list.into_iter().map(|(t, _)| t).take(n).collect();
    for d in DEFAULTS {
        if out.len() >= n {
            break;
        }
        if !out.iter().any(|x| x == d) {
            out.push(d.to_string());
        }
    }
    out
}

fn add(count: &mut HashMap<String, usize>, raw: &str) {
    if let Some(t) = canonical(raw) {
        *count.entry(t).or_default() += 1;
    }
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

fn lines(f: &Path) -> impl Iterator<Item = String> {
    std::fs::File::open(f).ok().map(BufReader::new).into_iter().flat_map(|r| r.lines().map_while(Result::ok))
}

/// 这一行是不是最近 30 天的（文件是最近改过的，里面可能还有很早的话）
fn fresh(v: &Value) -> bool {
    let cutoff = crate::now_ms() - (DAYS as i64) * 86_400_000;
    v.get("timestamp").and_then(Value::as_str).and_then(crate::transcript::parse_rfc3339_ms).is_none_or(|t| t >= cutoff)
}

/// Claude：人打的话（不是工具结果、隐藏消息、子 agent）
fn claude_prompts(f: &Path) -> Vec<String> {
    lines(f)
        .filter(|l| l.len() < 20_000 && l.contains("\"type\":\"user\"") && !l.contains("\"isMeta\":true") && !l.contains("\"isSidechain\":true") && !l.contains("tool_result"))
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .filter(fresh)
        .filter_map(|v| match v.pointer("/message/content")? {
            Value::String(s) => Some(s.clone()),
            Value::Array(a) => Some(a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")),
            _ => None,
        })
        .collect()
}

/// Codex：user_message 那几行
fn codex_prompts(f: &Path) -> Vec<String> {
    lines(f)
        .filter(|l| l.len() < 20_000 && l.contains("\"user_message\""))
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .filter(fresh)
        .filter(|v| v.pointer("/payload/type").and_then(Value::as_str) == Some("user_message"))
        .filter_map(|v| v.pointer("/payload/message").and_then(Value::as_str).map(str::to_string))
        .collect()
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
}
