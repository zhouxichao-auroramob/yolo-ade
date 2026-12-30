//! 两台 Mac 上同一个任务的对话都变了：比内容，不比大小和时间，决定用哪份、怎么合。
//!
//! 每条说过的话 / 工具调用算一条（[`Key`]）；设置、用量、路径这类不算。
//! 一样 → 不动；一边包含另一边 → 用多的；一边独有的只是 ADE 自动发的提示 → 用另一边；
//! 两边都有真内容 → 接起来（[`join`]），接不了的留主的那份，另一边的话整理成一段带给它（[`carry_text`]）。

use crate::model::Message;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

/// 用户亲口说的
pub const USER: u8 = 1;
/// agent 说的话、调的工具
pub const WORK: u8 = 2;
/// 压缩过上下文：这后面的内容不能随便接
pub const COMPACT: u8 = 4;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Key(pub String, pub u8);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Same,
    /// 用这边的；`lost`：那边有几条独有的（没有实质内容）会没掉，先备份
    TakeA { lost: bool },
    TakeB { lost: bool },
    Fork,
}

fn auto(t: &str) -> bool {
    let t = t.trim_start();
    t.is_empty() || t.starts_with("（ADE") || t.starts_with("(ADE") || t.starts_with("[Request interrupted")
}

fn texts(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn has(c: Option<&Value>, kind: &str) -> bool {
    c.and_then(Value::as_array).is_some_and(|a| a.iter().any(|b| b.get("type").and_then(Value::as_str) == Some(kind)))
}

fn claude_key(v: &Value) -> Option<Key> {
    let id = v.get("uuid")?.as_str()?;
    let c = v.pointer("/message/content");
    let yes = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    let f = match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "system" if v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") => COMPACT,
        _ if yes("isCompactSummary") => COMPACT,
        "assistant" if !yes("isApiErrorMessage") => WORK,
        "user" if v.pointer("/toolUseResult/answers").is_some() => USER,
        "user" if has(c, "tool_result") => WORK,
        "user" if yes("isMeta") => 0,
        "user" if has(c, "image") => USER,
        "user" => {
            let t = texts(c);
            let t = t.trim_start();
            if auto(t) || (t.starts_with('<') && !t.starts_with("<command-") && !t.starts_with("<bash-input>")) { 0 } else { USER }
        }
        "attachment" if v.pointer("/attachment/type").and_then(Value::as_str) == Some("queued_command") => {
            let typed = v.pointer("/attachment/commandMode").and_then(Value::as_str).is_none_or(|m| m == "prompt");
            let img = has(v.pointer("/attachment/prompt"), "image");
            let t = texts(v.pointer("/attachment/prompt"));
            if typed && (img || !auto(&t) && !crate::transcript::claude_injected(t.trim_start())) { USER } else { 0 }
        }
        _ => 0,
    };
    Some(Key(id.to_string(), f))
}

fn codex_key(v: &Value, homes: &[&str]) -> Option<Key> {
    use std::hash::{Hash, Hasher};
    let p = v.get("payload")?;
    let kind = p.get("type").and_then(Value::as_str).unwrap_or("");
    let f = match v.get("type")?.as_str()? {
        "compacted" => COMPACT,
        "response_item" => match (kind, p.get("role").and_then(Value::as_str)) {
            ("message", Some("assistant")) => WORK,
            ("message", Some("user")) => {
                let t = texts(p.get("content"));
                let t = t.trim_start();
                if !has(p.get("content"), "input_image") && (auto(t) || t.starts_with('<') || t.starts_with("# AGENTS.md")) { 0 } else { USER }
            }
            ("message", _) | ("configuration_update" | "additional_tools", _) => return None,
            _ => WORK,
        },
        _ => return None,
    };
    // 带上几点几分几毫秒：同一句话说两遍是两条，重复抄了一遍的是一条
    let mut s = p.to_string();
    for h in homes {
        s = s.replace(h, "~");
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (v.get("timestamp").and_then(Value::as_str), s).hash(&mut h);
    Some(Key(format!("{:016x}", h.finish()), f))
}

fn key_of(cli: &str, line: &str, homes: &[&str]) -> Option<Key> {
    let v: Value = serde_json::from_str(line).ok()?;
    if cli == "codex" { codex_key(&v, homes) } else { claude_key(&v) }
}

/// 一段 jsonl 里说过的话
pub fn keys_of(cli: &str, bytes: &[u8], homes: &[&str]) -> Vec<Key> {
    let mut seen = HashSet::new();
    bytes.split(|b| *b == b'\n').filter_map(|l| key_of(cli, std::str::from_utf8(l).ok()?, homes)).filter(|k| seen.insert(k.0.clone())).collect()
}

/// 一份会话文件里说过的话；读不出来就报错，不当成空的（当成空的会被另一份盖掉）
pub fn keys(cli: &str, path: &Path, homes: &[&str]) -> Result<Vec<Key>, String> {
    let out = if cli == "agy" { crate::agy_log::sync_keys(path)? } else { keys_of(cli, &std::fs::read(path).map_err(|e| e.to_string())?, homes) };
    if out.is_empty() { Err("读不出对话内容".into()) } else { Ok(out) }
}

/// `a` 比 `b` 多出来的
fn extra<'a>(a: &'a [Key], b: &[Key]) -> Vec<&'a Key> {
    let has: HashSet<&str> = b.iter().map(|k| k.0.as_str()).collect();
    a.iter().filter(|k| !has.contains(k.0.as_str())).collect()
}

pub fn decide(a: &[Key], b: &[Key]) -> Verdict {
    let (xa, xb) = (extra(a, b), extra(b, a));
    let real = |x: &[&Key]| x.iter().any(|k| k.1 != 0);
    match (xa.is_empty(), xb.is_empty()) {
        (true, true) => Verdict::Same,
        (false, true) => Verdict::TakeA { lost: false },
        (true, false) => Verdict::TakeB { lost: false },
        _ if !real(&xb) => Verdict::TakeA { lost: true },
        _ if !real(&xa) => Verdict::TakeB { lost: true },
        _ => Verdict::Fork,
    }
}

/// 这段新长出来的里有没有真内容（只有设置、标题这类的，不值得为它重开终端）
pub fn worth(keys: &[Key]) -> bool {
    keys.iter().any(|k| k.1 != 0)
}

/// 把 `other` 独有的接到 `main` 后面（两份都已经是同一个家目录的写法）。接不了返回 None：
/// 压缩过、`main` 最后停在没跑完的工具调用上，硬接会让对话打不开
pub fn join(cli: &str, main: &[u8], other: &[u8], homes: &[&str]) -> Option<Vec<u8>> {
    let mk = keys_of(cli, main, homes);
    let ok = keys_of(cli, other, homes);
    if extra(&mk, &ok).iter().chain(extra(&ok, &mk).iter()).any(|k| k.1 & COMPACT != 0) {
        return None;
    }
    let had: HashSet<&str> = mk.iter().map(|k| k.0.as_str()).collect();
    let mut out = main[..main.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)].to_vec();
    let lines = || other.split(|b| *b == b'\n').filter_map(|l| std::str::from_utf8(l).ok()).filter(|l| !l.trim().is_empty());
    match cli {
        "claude" => {
            let on_chain = |v: &Value| v.get("uuid").is_some() && !v.get("isSidechain").and_then(Value::as_bool).unwrap_or(false);
            let last: Value = main.split(|b| *b == b'\n').rev().filter_map(|l| serde_json::from_slice::<Value>(l).ok()).find(|v| on_chain(v))?;
            if last.get("type").and_then(Value::as_str) == Some("assistant") && has(last.pointer("/message/content"), "tool_use") {
                return None;
            }
            let mut leaf = last.get("uuid")?.as_str()?.to_string();
            let mut mine: HashSet<String> = HashSet::new();
            for l in lines() {
                let Ok(mut v) = serde_json::from_str::<Value>(l) else { continue };
                let Some(id) = v.get("uuid").and_then(Value::as_str).map(str::to_string) else { continue };
                if had.contains(id.as_str()) || mine.contains(&id) {
                    continue;
                }
                let chain = on_chain(&v);
                // 接在分叉点（或更早）上的，改接到前一段的最后
                if chain && v.get("parentUuid").and_then(Value::as_str).is_none_or(|p| !mine.contains(p)) {
                    v["parentUuid"] = leaf.clone().into();
                }
                if chain {
                    leaf = id.clone();
                }
                mine.insert(id);
                out.extend(v.to_string().bytes());
                out.push(b'\n');
            }
        }
        "codex" => {
            // 最后一条两边都有的后面，全是那边独有的一段；开头的 session_meta 不要第二份
            let all: Vec<&str> = lines().collect();
            let start = all.iter().rposition(|l| key_of(cli, l, homes).is_some_and(|k| had.contains(k.0.as_str()))).map_or(0, |i| i + 1);
            let kind = |l: &str| serde_json::from_str::<Value>(l).ok().and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string));
            for l in &all[start..] {
                if kind(l).is_some_and(|k| k != "session_meta") {
                    out.extend(l.bytes());
                    out.push(b'\n');
                }
            }
        }
        _ => return None,
    }
    // 接完两边的话都得在，少一条都不算数
    let got = keys_of(cli, &out, homes);
    (extra(&mk, &got).is_empty() && extra(&ok, &got).is_empty()).then_some(out)
}

pub const CARRY_HEAD: &str = "[ADE · Said on the user's other Mac]";

/// 合不进去的那段对话整理成一段，下次说话时放在前面带给它
pub fn carry_text(kept: &[Message], lost: &[Message]) -> Option<String> {
    let have: HashSet<(&str, &str)> = kept.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect();
    let rows: Vec<String> = lost
        .iter()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant") && !auto(&m.text) && !have.contains(&(m.role.as_str(), m.text.as_str())))
        .map(|m| format!("{}: {}", if m.role == "user" { "User" } else { "You" }, m.text.trim().chars().take(1200).collect::<String>()))
        .collect();
    if rows.is_empty() {
        return None;
    }
    // 太长只留最近的
    let mut n = 0;
    let from = rows.iter().rposition(|r| { n += r.chars().count(); n > 8000 }).map_or(0, |i| (i + 1).min(rows.len() - 1));
    Some(format!("{CARRY_HEAD}\nThis conversation also continued on the user's other Mac. That part could not be merged into your history, so here it is. Files changed there may not exist on this machine; check before relying on them.\n\n{}", rows[from..].join("\n\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cl(id: &str, parent: Option<&str>, role: &str, text: &str) -> String {
        json!({"uuid": id, "parentUuid": parent, "type": role, "message": {"role": role, "content": text}}).to_string() + "\n"
    }
    const H: &[&str] = &["/Users/a", "/Users/b"];
    fn k(s: &str) -> Vec<Key> {
        keys_of("claude", s.as_bytes(), H)
    }

    #[test]
    fn picks_the_side_that_has_everything() {
        let base = cl("1", None, "user", "你好") + &cl("2", Some("1"), "assistant", "好");
        let more = base.clone() + &cl("3", Some("2"), "user", "接着做");
        let noise = base.clone() + "{\"type\":\"ai-title\",\"t\":1}\n";
        let auto = base.clone() + &cl("9", Some("2"), "user", "（ADE 刚重启，接着做）");
        assert_eq!(decide(&k(&base), &k(&noise)), Verdict::Same);
        assert_eq!(decide(&k(&more), &k(&base)), Verdict::TakeA { lost: false });
        assert_eq!(decide(&k(&base), &k(&more)), Verdict::TakeB { lost: false });
        assert_eq!(decide(&k(&more), &k(&auto)), Verdict::TakeA { lost: true });
        assert_eq!(decide(&k(&auto), &k(&more)), Verdict::TakeB { lost: true });
        assert_eq!(decide(&k(&more), &k(&(auto + &cl("10", Some("9"), "assistant", "跑完了")))), Verdict::Fork);
    }

    #[test]
    fn joins_two_claude_branches_into_one_chain() {
        let base = cl("1", None, "user", "你好") + &cl("2", Some("1"), "assistant", "好");
        let a = base.clone() + &cl("3", Some("2"), "user", "电脑上说的") + &cl("4", Some("3"), "assistant", "收到");
        let b = base + &cl("5", Some("2"), "user", "手机上说的") + &cl("6", Some("5"), "assistant", "收到");
        let out = join("claude", a.as_bytes(), b.as_bytes(), H).unwrap();
        let vs: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(vs.iter().map(|v| v["uuid"].as_str().unwrap()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5", "6"]);
        assert_eq!((vs[4]["parentUuid"].as_str(), vs[5]["parentUuid"].as_str()), (Some("4"), Some("5")));
        // 主那边停在没跑完的工具上：不硬接
        let open = a + &(json!({"uuid": "7", "parentUuid": "4", "type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t"}]}}).to_string() + "\n");
        assert!(join("claude", open.as_bytes(), b.as_bytes(), H).is_none());
        // 压缩过：不硬接
        let zip = b + &(json!({"uuid": "8", "parentUuid": null, "type": "system", "subtype": "compact_boundary"}).to_string() + "\n");
        assert!(join("claude", zip.as_bytes(), open.as_bytes(), H).is_none());
    }

    #[test]
    fn codex_ignores_paths_settings_and_double_copies() {
        let m = |at: &str, role: &str, t: &str| json!({"timestamp": at, "type": "response_item", "payload": {"type": "message", "role": role, "content": [{"type": "input_text", "text": t}]}}).to_string() + "\n";
        let ctx = |h: &str| json!({"timestamp": "0", "type": "turn_context", "payload": {"cwd": h}}).to_string() + "\n";
        let a = ctx("/Users/a") + &m("1", "user", "看 /Users/a/x") + &m("2", "assistant", "好");
        let b = ctx("/Users/b") + &m("1", "user", "看 /Users/b/x") + &m("2", "assistant", "好") + &m("2", "assistant", "好");
        let k = |s: &str| keys_of("codex", s.as_bytes(), H);
        assert_eq!(decide(&k(&a), &k(&b)), Verdict::Same);
        let (a2, b2) = (a + &m("3", "user", "电脑"), b + &ctx("/Users/b") + &m("4", "user", "手机"));
        assert_eq!(decide(&k(&a2), &k(&b2)), Verdict::Fork);
        let out = String::from_utf8(join("codex", a2.as_bytes(), b2.as_bytes(), H).unwrap()).unwrap();
        assert_eq!((k(&out).len(), out.lines().count()), (4, 6));
    }

    #[test]
    fn carries_only_what_the_kept_side_misses() {
        let m = |r: &str, t: &str| Message { role: r.into(), text: t.into(), ..Default::default() };
        let t = carry_text(&[m("user", "一"), m("assistant", "二")], &[m("user", "一"), m("user", "（ADE 刚重启）"), m("user", "手机上说的"), m("assistant", "好")]).unwrap();
        assert!(t.starts_with(CARRY_HEAD) && t.ends_with("User: 手机上说的\n\nYou: 好") && !t.contains("一"));
        assert!(carry_text(&[m("user", "一")], &[m("user", "一")]).is_none());
        assert_eq!(crate::transcript::own_words(&format!("{t}\n\n---\n接着做")), "接着做");
    }

    /// 真的分叉合一次，写到 TALK_OUT（再拿 CLI 接着聊，看打不打得开）
    #[test]
    #[ignore]
    fn join_real_pair() {
        let v = |k: &str| std::env::var(k).unwrap();
        let (a, b) = (std::fs::read(v("TALK_A")).unwrap(), std::fs::read(v("TALK_B")).unwrap());
        println!("{:?}", decide(&keys_of(&v("TALK_CLI"), &a, &[]), &keys_of(&v("TALK_CLI"), &b, &[])));
        std::fs::write(v("TALK_OUT"), join(&v("TALK_CLI"), &a, &b, &[]).unwrap()).unwrap();
    }

    /// 拿两台上真实的两份比一比：TALK_A / TALK_B 两个目录，文件名 <cli>-<编号>
    #[test]
    #[ignore]
    fn replay_real_pairs() {
        let (a, b) = (std::env::var("TALK_A").unwrap(), std::env::var("TALK_B").unwrap());
        let homes: Vec<String> = std::env::var("TALK_HOMES").unwrap().split(',').map(str::to_string).collect();
        let homes: Vec<&str> = homes.iter().map(String::as_str).collect();
        for f in std::fs::read_dir(&a).unwrap().flatten() {
            let n = f.file_name().to_string_lossy().to_string();
            let cli = n.split('-').next().unwrap();
            let (x, y) = (keys(cli, &f.path(), &homes), keys(cli, &Path::new(&b).join(&n), &homes));
            match (x, y) {
                (Ok(x), Ok(y)) => println!("{n}: {} / {} 多出 {} / {} → {:?}", x.len(), y.len(), extra(&x, &y).len(), extra(&y, &x).len(), decide(&x, &y)),
                (x, y) => println!("{n}: {:?} {:?}", x.err(), y.err()),
            }
        }
    }
}
