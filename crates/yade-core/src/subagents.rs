//! CLI 自己开的子代理（不是 ADE 派的角色）：只读各家落盘的记录，挂到任务下面显示。
//! - Claude：<会话>.jsonl 旁边的 <会话>/subagents/agent-*.jsonl，`.meta.json` 里有 description、agentType、finished
//! - Codex：子代理是单独一份 rollout，第一行 session_meta 里 parent_thread_id 指回主会话；
//!   source.subagent.other == "guardian" 的是 Codex 自动审批的审查员，不算
//! - agy：子代理是单独一个会话 DB；主会话 DB 里 invoke_subagent 的结果写着它的 conversationId，子代理 DB 里有它的 Role
//!
//! 判断还在不在跑：记录最近还在长（Claude 另看 finished）。进程被打断时 finished 不会改，所以超时也当做完了。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SubAgent {
    /// 子代理的记录文件（点开看来往用）
    pub id: String,
    /// 显示的名字：描述 / 角色
    pub name: String,
    /// 种类：general-purpose、research、explorer…
    #[serde(default)]
    pub kind: String,
    pub running: bool,
    /// 开始时间、最后动静（毫秒）
    pub started: i64,
    pub last: i64,
}

fn mtime(p: &Path) -> i64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

fn ctime(p: &Path) -> i64 {
    std::fs::metadata(p).and_then(|m| m.created()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or_else(|| mtime(p), |d| d.as_millis() as i64)
}

/// 记录超过这么久没动，就算它没写 finished 也当做完了（被打断、ADE 重启）
const STALE_MS: i64 = 10 * 60_000;

/// Claude 子代理的名字：派活时写的那句说明，没写就用种类
fn name_in(meta: &serde_json::Value) -> String {
    [&meta["description"], &meta["agentType"]].into_iter().filter_map(|v| v.as_str()).map(str::trim).find(|s| !s.is_empty()).unwrap_or("").to_string()
}

/// Claude：按 id 找它开的子代理叫什么
pub(crate) fn claude_name(session: &Path, id: &str) -> Option<String> {
    if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    let s = std::fs::read_to_string(session.with_extension("").join(format!("subagents/agent-{id}.meta.json"))).ok()?;
    Some(name_in(&serde_json::from_str(&s).ok()?)).filter(|n| !n.is_empty())
}

/// Claude：`<会话>.jsonl` → 它开的子代理
pub fn claude(session: &Path, now: i64) -> Vec<SubAgent> {
    let dir = session.with_extension("").join("subagents");
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut out = vec![];
    for e in rd.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        let Some(stem) = name.strip_suffix(".meta.json") else { continue };
        let meta: serde_json::Value = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let log = dir.join(format!("{stem}.jsonl"));
        let last = mtime(&log).max(mtime(&p));
        let finished = meta["finished"].as_bool().unwrap_or(false);
        let kind = meta["agentType"].as_str().unwrap_or("").to_string();
        out.push(SubAgent {
            id: log.to_string_lossy().into_owned(),
            name: name_in(&meta),
            kind,
            running: !finished && now - last < STALE_MS,
            started: ctime(&log),
            last,
        });
    }
    out
}

/// Codex rollout 第一行：(这份记录的 id, 父会话 id, 名字, 种类)；session_meta 不会再变，按文件记住
static CODEX_HEAD: Mutex<Option<HashMap<PathBuf, Option<(String, String, String, String)>>>> = Mutex::new(None);

fn codex_head(p: &Path) -> Option<(String, String, String, String)> {
    if let Some(v) = CODEX_HEAD.lock().unwrap().get_or_insert_with(HashMap::new).get(p) {
        return v.clone();
    }
    use std::io::{BufRead, Read};
    let mut line = String::new();
    let got = std::fs::File::open(p).ok().and_then(|f| std::io::BufReader::new(f).take(4 << 20).read_line(&mut line).ok()).is_some();
    let v: serde_json::Value = if got { serde_json::from_str(&line).unwrap_or_default() } else { Default::default() };
    // 还没写完第一行：先不记
    if !line.ends_with('\n') {
        return None;
    }
    let pl = &v["payload"];
    let id = pl["id"].as_str().unwrap_or("").to_string();
    let parent = pl["parent_thread_id"].as_str().unwrap_or("").to_string();
    let sub = &pl["source"]["subagent"];
    let res = if id.is_empty() {
        None
    } else if sub.is_null() || sub["other"].as_str() == Some("guardian") {
        Some((id, String::new(), String::new(), String::new()))
    } else {
        let spawn = &sub["thread_spawn"];
        let pick = |k: &str| spawn[k].as_str().or_else(|| sub[k].as_str()).unwrap_or("").to_string();
        let kind = pick("agent_role");
        let name = [pick("agent_nickname"), kind.clone(), sub["other"].as_str().unwrap_or("").to_string()].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "子代理".into());
        Some((id, parent, name, kind))
    };
    CODEX_HEAD.lock().unwrap().get_or_insert_with(HashMap::new).insert(p.to_path_buf(), res.clone());
    res
}

/// Codex：主会话的 rollout → 它开的子代理（在主会话那天到今天的目录里找）
pub fn codex(rollout: &Path, now: i64) -> Vec<SubAgent> {
    let Some((me, ..)) = codex_head(rollout) else { return vec![] };
    let Some(day) = rollout.parent() else { return vec![] };
    let Some(root) = day.parent().and_then(|m| m.parent()).and_then(|y| y.parent()) else { return vec![] };
    // 主会话那天和后面紧接着的 3 个日期目录（按目录名排，跨月、跨年也对）
    let mut all: Vec<PathBuf> = vec![];
    if let Ok(years) = std::fs::read_dir(root) {
        for y in years.flatten().map(|e| e.path()) {
            for m in std::fs::read_dir(&y).into_iter().flatten().flatten().map(|e| e.path()) {
                all.extend(std::fs::read_dir(&m).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
    }
    all.sort();
    let days: Vec<PathBuf> = all.into_iter().filter(|p| p.as_path() >= day).take(4).collect();
    let _ = now;
    let mut out = vec![];
    for d in days {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p == rollout || p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            // 比主会话早开的不可能是它的子代理
            if ctime(&p) + 60_000 < ctime(rollout) {
                continue;
            }
            let Some((_, parent, name, kind)) = codex_head(&p) else { continue };
            if parent != me {
                continue;
            }
            let last = mtime(&p);
            out.push(SubAgent { id: p.to_string_lossy().into_owned(), name, kind, running: now - last < 90_000, started: ctime(&p), last });
        }
    }
    out
}

/// agy：主会话 DB → 它开的子代理（结果里的 conversationId 对上同目录的 DB）
static AGY_KIDS: Mutex<Option<HashMap<PathBuf, (i64, Vec<String>, i64)>>> = Mutex::new(None);
static AGY_ROLE: Mutex<Option<HashMap<PathBuf, (String, String)>>> = Mutex::new(None);

pub fn agy(db: &Path, now: i64) -> Vec<SubAgent> {
    // 空的 -wal 只是有人打开看了一眼（我们自己读也会建一个），不算有新内容
    let wal = db.with_extension("db-wal");
    let key = mtime(db).max(if std::fs::metadata(&wal).is_ok_and(|m| m.len() > 0) { mtime(&wal) } else { 0 });
    let cached = AGY_KIDS.lock().unwrap().get_or_insert_with(HashMap::new).get(db).cloned();
    let seen = match cached {
        Some((k, v, _)) if k == key => v,
        old => {
            let (had, from) = old.map_or((vec![], 0), |(_, v, n)| (v, n));
            match agy_kids(db, had.clone(), from) {
                Some((v, last)) => {
                    AGY_KIDS.lock().unwrap().get_or_insert_with(HashMap::new).insert(db.to_path_buf(), (key, v.clone(), last));
                    v
                }
                // 正在写、这会儿读不到：先用上次的
                None => had,
            }
        }
    };
    let dir = db.parent().unwrap_or(Path::new("."));
    let mut out = vec![];
    for id in seen {
        let p = dir.join(format!("{id}.db"));
        if !p.exists() {
            continue;
        }
        let last = mtime(&p).max(mtime(&p.with_extension("db-wal")));
        let known = AGY_ROLE.lock().unwrap().get_or_insert_with(HashMap::new).get(&p).cloned();
        let (role, kind) = known.unwrap_or_else(|| {
            let sub = String::from_utf8_lossy(&crate::agy_log::first_step_raw(&p).unwrap_or_default()).into_owned();
            let grab = |k: &str| sub.find(&format!("\"{k}\":\"")).map(|i| sub[i + k.len() + 4..].chars().take_while(|c| *c != '"').collect::<String>()).unwrap_or_default();
            let v = (grab("Role"), grab("TypeName"));
            if !v.0.is_empty() {
                AGY_ROLE.lock().unwrap().get_or_insert_with(HashMap::new).insert(p.clone(), v.clone());
            }
            v
        });
        let running = now - last < 120_000 && !crate::agy_log::turn_done(&p);
        out.push(SubAgent { id: p.to_string_lossy().into_owned(), name: if role.is_empty() { "子代理".into() } else { role }, kind, running, started: ctime(&p), last: if running { last } else { crate::agy_log::last_at(&p) } });
    }
    out
}

/// 已经找到的接着往后找：只读新写的那些步骤（回头多看 200 步，结果可能后补），长会话有上百 MB，不能每次整份读
fn agy_kids(db: &Path, mut seen: Vec<String>, from: i64) -> Option<(Vec<String>, i64)> {
    let me = db.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let (rows, last) = crate::agy_log::tool_steps(db, from - 200)?;
    for raw in rows {
        let text = String::from_utf8_lossy(&raw);
        let mut rest = &text[..];
        while let Some(i) = rest.find("\"conversationId\"") {
            rest = &rest[i + 16..];
            let s = rest.trim_start_matches([':', ' ', '"']);
            let id: String = s.chars().take_while(|c| c.is_ascii_hexdigit() || *c == '-').collect();
            if id.len() == 36 && id != me && !seen.contains(&id) {
                seen.push(id);
            }
        }
    }
    Some((seen, last))
}

/// 同一个会话 5 秒内不重算（列表刷新很勤）
static RECENT: Mutex<Option<HashMap<PathBuf, (i64, Vec<SubAgent>)>>> = Mutex::new(None);

/// 按工具分派；结果按开始时间排
pub fn of(cli: &str, session: &Path, now: i64) -> Vec<SubAgent> {
    if let Some((at, v)) = RECENT.lock().unwrap().get_or_insert_with(HashMap::new).get(session) {
        if now - at < 5_000 {
            return v.clone();
        }
    }
    let v = compute(cli, session, now);
    RECENT.lock().unwrap().get_or_insert_with(HashMap::new).insert(session.to_path_buf(), (now, v.clone()));
    v
}

fn compute(cli: &str, session: &Path, now: i64) -> Vec<SubAgent> {
    let mut v = match cli {
        "claude" => claude(session, now),
        "codex" => codex(session, now),
        "agy" => agy(session, now),
        _ => vec![],
    };
    v.sort_by_key(|s| s.started);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_claude_subagents() {
        let d = std::env::temp_dir().join(format!("yade-sub-{}", std::process::id()));
        let s = d.join("abc");
        std::fs::create_dir_all(s.join("subagents")).unwrap();
        std::fs::write(d.join("abc.jsonl"), "{}\n").unwrap();
        std::fs::write(s.join("subagents/agent-1.meta.json"), r#"{"agentType":"Explore","description":"找 API","finished":true}"#).unwrap();
        std::fs::write(s.join("subagents/agent-1.jsonl"), "{}\n").unwrap();
        std::fs::write(s.join("subagents/agent-2.meta.json"), r#"{"agentType":"general-purpose","description":"改样式","finished":false}"#).unwrap();
        std::fs::write(s.join("subagents/agent-2.jsonl"), "{}\n").unwrap();
        let now = crate::now_ms();
        let mut v = claude(&d.join("abc.jsonl"), now);
        v.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].name.as_str(), v[0].running), ("找 API", false));
        assert_eq!((v[1].name.as_str(), v[1].running), ("改样式", true));
        // 很久没动的：没写 finished 也算做完了
        assert!(!claude(&d.join("abc.jsonl"), now + STALE_MS + 1000).iter().any(|s| s.running));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn codex_skips_guardian_and_other_threads() {
        let day = std::env::temp_dir().join(format!("yade-cx-{}", std::process::id())).join("2026/12/20");
        std::fs::create_dir_all(&day).unwrap();
        let main = day.join("rollout-main.jsonl");
        std::fs::write(&main, "{\"type\":\"session_meta\",\"payload\":{\"id\":\"M\"}}\n").unwrap();
        std::fs::write(day.join("rollout-g.jsonl"), "{\"type\":\"session_meta\",\"payload\":{\"id\":\"G\",\"parent_thread_id\":\"M\",\"source\":{\"subagent\":{\"other\":\"guardian\"}}}}\n").unwrap();
        std::fs::write(day.join("rollout-s.jsonl"), "{\"type\":\"session_meta\",\"payload\":{\"id\":\"S\",\"parent_thread_id\":\"M\",\"source\":{\"subagent\":{\"thread_spawn\":{\"agent_nickname\":\"Ada\",\"agent_role\":\"explorer\"}}}}}\n").unwrap();
        std::fs::write(day.join("rollout-o.jsonl"), "{\"type\":\"session_meta\",\"payload\":{\"id\":\"O\",\"parent_thread_id\":\"X\",\"source\":{\"subagent\":{\"thread_spawn\":{}}}}}\n").unwrap();
        let v = codex(&main, crate::now_ms());
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].name.as_str(), v[0].kind.as_str(), v[0].running), ("Ada", "explorer", true));
        let _ = std::fs::remove_dir_all(day.parent().unwrap().parent().unwrap().parent().unwrap());
    }
}

#[cfg(test)]
mod real {
    /// 本机真记录（有就跑）：YADE_SUB_AGY=<主会话 db> / YADE_SUB_CLAUDE=<会话 jsonl>
    #[test]
    fn real_data() {
        for (k, cli) in [("YADE_SUB_AGY", "agy"), ("YADE_SUB_CLAUDE", "claude"), ("YADE_SUB_CODEX", "codex")] {
            if let Ok(p) = std::env::var(k) {
                for s in super::of(cli, std::path::Path::new(&p), crate::now_ms()) {
                    eprintln!("{cli}: {} | {} | running={} | {}", s.name, s.kind, s.running, s.id);
                }
            }
        }
    }
}
