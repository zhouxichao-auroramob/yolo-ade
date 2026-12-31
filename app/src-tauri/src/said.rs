//! 从开始用 ADE 到现在，你说过多少句、几点说的、常说哪些短句。
//! 记一本账（run/said.json）：第一次从头读完所有对话记录，以后只读新增的；旧记录被 CLI 清理了，账还在
use crate::{suggest, translate, Shared};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Deserialize, Clone)]
pub struct One {
    pub at: i64,
    /// 多少字
    pub n: usize,
    /// 短句才留原话，长的只记字数
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub short: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Book {
    /// 任务 → 它的 Claude 记录读到第几个字节
    read: HashMap<String, u64>,
    /// 旧→新
    said: Vec<One>,
}

/// 短句：去掉句尾标点，不超过 16 个字；回答问题的（1A、「2B 先不上」「第 1 条：放行」）不算
fn short_of(t: &str) -> String {
    let t = t.trim().trim_end_matches(['。', '！', '？', '?', '!', '.', '，']);
    let picked = t.strip_prefix(|c: char| c.is_ascii_digit()).is_some_and(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(|c: char| c.is_ascii_uppercase()));
    if picked || t.starts_with("第 ") && t.contains(" 条：") || suggest::is_option_answer(t) || t.chars().count() > 16 || t.contains(['\n', '/']) { String::new() } else { t.to_string() }
}

/// 把新说的记进账里，给出整本
pub fn all(app: &Shared) -> Vec<One> {
    all_in(app, &yade_core::store::workspace_root().join("run/said.json"))
}
fn all_in(app: &Shared, path: &std::path::Path) -> Vec<One> {
    // 每天自动算、你点「重新总结」可能赶在一起：一个一个来，免得互相盖掉
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut book: Book = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut seen: HashSet<(i64, usize)> = book.said.iter().map(|x| (x.at, x.n)).collect();
    for c in app.scanner.overview(&app.store).conversations.iter().filter(|c| c.host.is_none() && c.parent.is_none()) {
        let new = match crate::transcript_of(&c.id) {
            Some(p) => {
                let from = book.read.entry(c.id.clone()).or_default();
                let (new, to) = yade_core::transcript::said_from(&p, *from);
                *from = to;
                new
            }
            // Codex、Gemini 的记录不大，每次整个读
            None => app.scanner.detail_n(&app.store, &c.id, 5000).map_or(vec![], |d| d.messages.into_iter().filter(|m| m.role == "user").map(|m| (m.at, m.text)).collect()),
        };
        for (at, t) in new {
            let t = suggest::own(&translate::said(&c.id, &t));
            let n = t.chars().count();
            if n > 0 && seen.insert((at, n)) {
                book.said.push(One { at, n, short: short_of(&t) });
            }
        }
    }
    book.said.sort_by_key(|x| x.at);
    // 先写到旁边再换过去：写到一半断电，账不会坏
    let tmp = path.with_extension("tmp");
    if serde_json::to_vec(&book).ok().and_then(|b| std::fs::write(&tmp, b).ok()).is_some() {
        let _ = std::fs::rename(&tmp, path);
    }
    book.said
}

/// 短句和次数：多的在前，一样多的新的在前
pub fn shorts(said: &[One]) -> Vec<(String, usize)> {
    let mut n: HashMap<&str, (usize, i64)> = HashMap::new();
    for x in said.iter().filter(|x| !x.short.is_empty()) {
        let v = n.entry(&x.short).or_default();
        *v = (v.0 + 1, x.at);
    }
    let mut l: Vec<_> = n.into_iter().collect();
    l.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    l.into_iter().take(300).map(|(k, x)| (k.to_string(), x.0)).collect()
}

/// 意思一样的由模型归成一句（给的是编号），次数自己加；没归出来就用一字不差的
pub fn phrases(v: &serde_json::Value, short: &[(String, usize)]) -> Vec<(String, usize)> {
    let mut used = HashSet::new();
    let mut l: Vec<(String, usize)> = v["phrases"].as_array().into_iter().flatten().filter_map(|p| {
        let n = p["ids"].as_array()?.iter().filter_map(|i| i.as_u64()).filter(|i| used.insert(*i)).filter_map(|i| short.get((i as usize).checked_sub(1)?)).map(|x| x.1).sum();
        Some((p["text"].as_str()?.trim().to_string(), n))
    }).filter(|x| !x.0.is_empty()).collect();
    if l.is_empty() {
        l = short.to_vec();
    }
    l.retain(|x| x.1 >= 2);
    l.sort_by_key(|x| std::cmp::Reverse(x.1));
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_meaning_counts_as_one_phrase() {
        let said: Vec<One> = ["发", "发吧。", "发", "都发", "继续", "1A", "2B 先不上", "第 1 条：放行", "这句话特别特别特别特别特别长不算短句"].iter().map(|t| One { at: 0, n: 1, short: short_of(t) }).collect();
        let short = shorts(&said);
        assert_eq!(short[0], ("发".into(), 2));
        assert_eq!(short.len(), 4);
        let id = |t: &str| short.iter().position(|x| x.0 == t).unwrap() + 1;
        let v = serde_json::json!({"phrases": [{"text": "发吧", "ids": [id("发"), id("发吧"), id("都发"), 99, 0]}, {"text": "再来", "ids": [id("发"), id("继续")]}]});
        assert_eq!(phrases(&v, &short), [("发吧".to_string(), 4)], "一句只算一次，编号不对的不算");
        assert_eq!(phrases(&serde_json::json!({}), &short), [("发".to_string(), 2)]);
    }

    /// 真数据；账记在临时目录，不动用户的
    #[test]
    #[ignore]
    fn real_all() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let path = std::env::temp_dir().join(format!("yade-said-{}.json", std::process::id()));
        for _ in 0..2 {
            let t = std::time::Instant::now();
            let v = all_in(&app, &path);
            println!("REAL {} 句，用时 {:?}", v.len(), t.elapsed());
            let mut m = std::collections::BTreeMap::new();
            v.iter().for_each(|x| *m.entry(crate::ymd(x.at)).or_insert(0) += 1);
            println!("REAL {m:?}");
        }
        shorts(&all_in(&app, &path)).iter().enumerate().for_each(|(i, (t, c))| println!("{} {t} ×{c}", i + 1));
    }
}
