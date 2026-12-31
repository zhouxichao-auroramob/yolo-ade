//! 两台 Mac 同步（第一步：项目、任务、标签、每个任务的设置）。
//!
//! 每台 ADE 自己导出一份快照（[`Store::sync_snapshot`]），自己应用改动（[`Store::sync_apply`]），
//! 不从外面直写对方的库。路径一律存成相对家目录（`~/…`），落到哪台再展开。
//! 合并在发起同步的那台做（[`merge`]）：拿上次同步成功时的样子当基准，三方对比——只有一边改了就用那边，
//! 两边都改了同一个字段才裁决（主优先）；基准里有、某一边没了，就是那边删了。

use crate::store::Store;
use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 快照格式的版本：两边对不上就不同步（提示升级）
/// 2：会话按内容比对、关闲着的终端再写（要两边都认得 sync-keys / sync-quiet）
pub const VERSION: u32 = 3;

/// 跟着任务走的设置（`前缀:任务id`）。重开列表、默认模型这类每台机器自己的不同步
const TASK_SETTINGS: &[&str] = &[
    "perm", "thread", "report", "lead", "reviewed", "brief-ver", "review-rounds", "ask", "reviewer",
    "review-spec", "review-off", "retitled", "moved-to", "moved-from", "carry", "mode", "pin", "pinp", "named",
    "kid-spec", "translate", "ultra", "nudge-mark",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Snap {
    pub version: u32,
    /// `proj:<id>` `dir:<项目>|<目录>` `task:<id>` `tag:<任务>|<标签>` `set:<键>` → 这一行的各列
    pub items: BTreeMap<String, Value>,
}

/// 一边要做的改动：`None` 是删掉
pub type Changes = Vec<(String, Option<Value>)>;

/// 家目录 ↔ `~`
fn to_tilde(s: &str, home: &str) -> String {
    if s == home {
        "~".into()
    } else if let Some(r) = s.strip_prefix(&format!("{home}/")) {
        format!("~/{r}")
    } else {
        s.to_string()
    }
}

fn from_tilde(s: &str, home: &str) -> String {
    if s == "~" {
        home.into()
    } else if let Some(r) = s.strip_prefix("~/") {
        format!("{home}/{r}")
    } else {
        s.to_string()
    }
}

/// 设置的值（JSON 文本，正文里也可能带路径）：家目录换成一个不会撞上的记号，到了那台再换回来
const HOME_MARK: &str = "{{ADE_HOME}}/";

fn tilde_text(s: &str, home: &str) -> String {
    s.replace(&format!("{home}/"), HOME_MARK)
}

fn untilde_text(s: &str, home: &str) -> String {
    s.replace(HOME_MARK, &format!("{home}/"))
}

fn is_task_setting(key: &str) -> bool {
    key.split_once(':').is_some_and(|(p, _)| TASK_SETTINGS.contains(&p))
}

impl Store {
    /// 导出这台机器上要同步的东西（路径换成 `~`）
    pub fn sync_snapshot(&self, home: &str) -> Result<Snap> {
        let conn = self.conn.lock().unwrap();
        let mut items = BTreeMap::new();
        let mut st = conn.prepare("SELECT id, path, name, added_at, host FROM proj")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?)))?.flatten() {
            // 远程机器上的项目（host 不空）路径是那台的，不同步
            if !r.4.is_empty() {
                continue;
            }
            items.insert(format!("proj:{}", r.0), serde_json::json!({"path": to_tilde(&r.1, home), "name": r.2, "added_at": r.3}));
        }
        let mut st = conn.prepare("SELECT project, path, pos FROM project_dir")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?.flatten() {
            items.insert(format!("dir:{}|{}", r.0, to_tilde(&r.1, home)), serde_json::json!({"pos": r.2}));
        }
        // 回收站里的不导出：另一台看到它没了，就也放进回收站
        let mut st = conn.prepare("SELECT id, project, cli, title, created_at, host, cwd, parent, role, model, effort, archived FROM task WHERE deleted_at = 0")?;
        for r in st
            .query_map([], |r| {
                let mut m = Map::new();
                let cols = ["project", "cli", "title", "created_at", "host", "cwd", "parent", "role", "model", "effort", "archived"];
                for (i, c) in cols.iter().enumerate() {
                    let v: Value = match *c {
                        "created_at" | "archived" => Value::from(r.get::<_, i64>(i + 1)?),
                        _ => Value::from(r.get::<_, String>(i + 1)?),
                    };
                    m.insert(c.to_string(), v);
                }
                Ok((r.get::<_, String>(0)?, m))
            })?
            .flatten()
        {
            let (id, mut m) = r;
            // 在远程机器上跑的任务（host 不空）不同步：那是这台通过 SSH 开的
            if m.get("host").and_then(|v| v.as_str()).is_some_and(|h| !h.is_empty()) {
                continue;
            }
            if let Some(Value::String(c)) = m.get("cwd").cloned() {
                m.insert("cwd".into(), Value::from(to_tilde(&c, home)));
            }
            items.insert(format!("task:{id}"), Value::Object(m));
        }
        let mut st = conn.prepare("SELECT conv, tag FROM tags")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.flatten() {
            items.insert(format!("tag:{}|{}", r.0, r.1), Value::Bool(true));
        }
        let mut st = conn.prepare("SELECT key, value FROM setting")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.flatten() {
            if is_task_setting(&r.0) {
                items.insert(format!("set:{}", r.0), Value::from(tilde_text(&r.1, home)));
            }
        }
        Ok(Snap { version: VERSION, items })
    }

    /// 应用一批改动（一个事务）；路径展开成这台的家目录
    pub fn sync_apply(&self, changes: &Changes, home: &str) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let n = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
        let mut done = 0;
        for (key, val) in changes {
            let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
            match (kind, val) {
                ("proj", Some(v)) => {
                    tx.execute(
                        "INSERT INTO proj(id, path, name, added_at, host) VALUES(?1, ?2, ?3, ?4, '')
                         ON CONFLICT(id) DO UPDATE SET path = excluded.path, name = excluded.name",
                        params![rest, from_tilde(&s(v, "path"), home), s(v, "name"), n(v, "added_at")],
                    )?;
                }
                ("proj", None) => {
                    tx.execute("DELETE FROM proj WHERE id = ?1 AND host = ''", params![rest])?;
                }
                ("dir", v) => {
                    let (p, d) = rest.split_once('|').unwrap_or((rest, ""));
                    let d = from_tilde(d, home);
                    match v {
                        Some(v) => tx.execute(
                            "INSERT INTO project_dir(project, path, pos) VALUES(?1, ?2, ?3) ON CONFLICT(project, path) DO UPDATE SET pos = excluded.pos",
                            params![p, d, n(v, "pos")],
                        )?,
                        None => tx.execute("DELETE FROM project_dir WHERE project = ?1 AND path = ?2", params![p, d])?,
                    };
                }
                ("task", Some(v)) => {
                    let cwd = from_tilde(&s(v, "cwd"), home);
                    tx.execute(
                        "INSERT INTO task(id, project, cli, title, created_at, host, cwd, parent, role, model, effort, archived)
                         VALUES(?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8, ?9, ?10, ?11)
                         ON CONFLICT(id) DO UPDATE SET project = excluded.project, cli = excluded.cli, title = excluded.title,
                           cwd = excluded.cwd, parent = excluded.parent, role = excluded.role, model = excluded.model,
                           effort = excluded.effort, archived = excluded.archived, deleted_at = 0",
                        params![rest, s(v, "project"), s(v, "cli"), s(v, "title"), n(v, "created_at"), cwd, s(v, "parent"), s(v, "role"), s(v, "model"), s(v, "effort"), n(v, "archived")],
                    )?;
                }
                ("task", None) => {
                    tx.execute("UPDATE task SET deleted_at = ?2 WHERE id = ?1 AND host = '' AND deleted_at = 0", params![rest, crate::now_ms()])?;
                }
                ("tag", v) => {
                    let (c, t) = rest.split_once('|').unwrap_or((rest, ""));
                    match v {
                        Some(_) => tx.execute("INSERT OR IGNORE INTO tags(conv, tag) VALUES(?1, ?2)", params![c, t])?,
                        None => tx.execute("DELETE FROM tags WHERE conv = ?1 AND tag = ?2", params![c, t])?,
                    };
                }
                ("set", Some(v)) if is_task_setting(rest) => {
                    tx.execute(
                        "INSERT INTO setting(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        params![rest, untilde_text(v.as_str().unwrap_or(""), home)],
                    )?;
                }
                ("set", None) if is_task_setting(rest) => {
                    tx.execute("DELETE FROM setting WHERE key = ?1", params![rest])?;
                }
                _ => continue,
            }
            done += 1;
        }
        tx.commit()?;
        Ok(done)
    }
}

/// 对象按字段三方合并：只有一边改了用那边；两边都改了同一字段，`prefer_local` 决定听谁的
fn merge_value(base: Option<&Value>, local: &Value, remote: &Value, prefer_local: bool) -> Value {
    match (local, remote) {
        (Value::Object(l), Value::Object(r)) => {
            let empty = Map::new();
            let b = base.and_then(|b| b.as_object()).unwrap_or(&empty);
            let mut out = Map::new();
            for k in l.keys().chain(r.keys()) {
                if out.contains_key(k) {
                    continue;
                }
                let (lv, rv, bv) = (l.get(k), r.get(k), b.get(k));
                let v = match (lv, rv) {
                    (Some(lv), Some(rv)) if lv == rv => lv.clone(),
                    (Some(lv), Some(rv)) => {
                        if Some(lv) == bv {
                            rv.clone()
                        } else if Some(rv) == bv {
                            lv.clone()
                        } else if prefer_local {
                            lv.clone()
                        } else {
                            rv.clone()
                        }
                    }
                    (Some(v), None) | (None, Some(v)) => v.clone(),
                    (None, None) => continue,
                };
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        _ => {
            if Some(local) == base {
                remote.clone()
            } else if Some(remote) == base || prefer_local {
                local.clone()
            } else {
                remote.clone()
            }
        }
    }
}

/// 三方合并：返回（本机要做的改动，对方要做的改动，合并后的样子——下次的基准）。
/// `local_is_primary`：两边都改了同一字段时听本机的
pub fn merge(base: &Snap, local: &Snap, remote: &Snap, local_is_primary: bool) -> (Changes, Changes, Snap) {
    let mut to_local = vec![];
    let mut to_remote = vec![];
    let mut merged = BTreeMap::new();
    let keys: std::collections::BTreeSet<&String> = base.items.keys().chain(local.items.keys()).chain(remote.items.keys()).collect();
    for k in keys {
        let (b, l, r) = (base.items.get(k), local.items.get(k), remote.items.get(k));
        let result: Option<Value> = match (l, r) {
            (Some(l), Some(r)) if l == r => Some(l.clone()),
            (Some(l), Some(r)) => Some(merge_value(b, l, r, local_is_primary)),
            // 只有一边有：基准里有 = 另一边删了（这边没改过就跟着删；改过就留下）；基准里没有 = 这边新加的
            (Some(l), None) => match b {
                Some(b) if b == l => None,
                _ => Some(l.clone()),
            },
            (None, Some(r)) => match b {
                Some(b) if b == r => None,
                _ => Some(r.clone()),
            },
            (None, None) => None,
        };
        if result.as_ref() != l {
            to_local.push((k.clone(), result.clone()));
        }
        if result.as_ref() != r {
            to_remote.push((k.clone(), result.clone()));
        }
        if let Some(v) = result {
            merged.insert(k.clone(), v);
        }
    }
    (to_local, to_remote, Snap { version: VERSION, items: merged })
}

// ---------- 会话文件 ----------

/// 会话记录（jsonl）的一行：只换 `cwd` 这类明确的路径字段里的家目录，聊天正文不动；解析不了的行原样
pub fn rewrite_line(line: &str, from_home: &str, to_home: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else { return line.to_string() };
    fn walk(v: &mut Value, from: &str, to: &str) -> bool {
        let mut changed = false;
        match v {
            Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    if matches!(k.as_str(), "cwd" | "workdir" | "rollout_path") {
                        if let Value::String(s) = x {
                            if s == from || s.starts_with(&format!("{from}/")) {
                                *s = format!("{to}{}", &s[from.len()..]);
                                changed = true;
                            }
                        }
                    } else {
                        changed |= walk(x, from, to);
                    }
                }
            }
            Value::Array(a) => {
                for x in a {
                    changed |= walk(x, from, to);
                }
            }
            _ => {}
        }
        changed
    }
    if walk(&mut v, from_home, to_home) {
        serde_json::to_string(&v).unwrap_or_else(|_| line.to_string())
    } else {
        line.to_string()
    }
}

/// 一段字节（只要完整的行）逐行改写；返回（改写后的内容，用掉了多少原始字节——到最后一个换行为止）
pub fn rewrite_chunk(bytes: &[u8], from_home: &str, to_home: &str) -> (Vec<u8>, usize) {
    let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else { return (vec![], 0) };
    let text = String::from_utf8_lossy(&bytes[..=end]);
    let mut out = String::with_capacity(end + 1);
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        out.push_str(&rewrite_line(body, from_home, to_home));
        out.push('\n');
    }
    (out.into_bytes(), end + 1)
}

/// Claude 会话放在 `~/.claude/projects/<目录名>/`，目录名是 cwd 把 `/` `.` 换成 `-`
pub fn claude_dir_name(cwd: &str) -> String {
    cwd.chars().map(|c| if c == '/' || c == '.' { '-' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snap(items: &[(&str, Value)]) -> Snap {
        Snap { version: VERSION, items: items.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() }
    }

    #[test]
    fn merge_takes_the_side_that_changed_and_detects_deletes() {
        let base = snap(&[("task:a", json!({"title": "旧", "archived": 0})), ("task:d", json!({"title": "要删"}))]);
        // 本机改了标题，对方归档了：两个字段各听改了的那边
        let local = snap(&[("task:a", json!({"title": "新", "archived": 0})), ("task:d", json!({"title": "要删"})), ("task:n", json!({"title": "本机新建"}))]);
        let remote = snap(&[("task:a", json!({"title": "旧", "archived": 1})), ("task:r", json!({"title": "对方新建"}))]);
        let (to_l, to_r, merged) = merge(&base, &local, &remote, true);
        assert_eq!(merged.items["task:a"], json!({"title": "新", "archived": 1}));
        // 对方删了 d，本机没改过：本机也删
        assert!(to_l.contains(&("task:d".into(), None)));
        assert!(!merged.items.contains_key("task:d"));
        // 两边新建的互相补上
        assert!(to_r.iter().any(|(k, v)| k == "task:n" && v.is_some()));
        assert!(to_l.iter().any(|(k, v)| k == "task:r" && v.is_some()));
    }

    #[test]
    fn both_changed_same_field_primary_wins() {
        let base = snap(&[("task:a", json!({"title": "旧"}))]);
        let local = snap(&[("task:a", json!({"title": "主改的"}))]);
        let remote = snap(&[("task:a", json!({"title": "辅改的"}))]);
        assert_eq!(merge(&base, &local, &remote, true).2.items["task:a"], json!({"title": "主改的"}));
        assert_eq!(merge(&base, &local, &remote, false).2.items["task:a"], json!({"title": "辅改的"}));
    }

    #[test]
    fn deleted_on_one_side_but_changed_on_the_other_is_kept() {
        let base = snap(&[("task:a", json!({"title": "旧"}))]);
        let local = snap(&[]);
        let remote = snap(&[("task:a", json!({"title": "那边还在改"}))]);
        let (to_l, _, merged) = merge(&base, &local, &remote, true);
        assert_eq!(merged.items["task:a"], json!({"title": "那边还在改"}));
        assert!(to_l.iter().any(|(k, v)| k == "task:a" && v.is_some()));
    }

    #[test]
    fn snapshot_and_apply_round_trip_with_paths_moved_to_the_other_home() {
        let a = Store::in_memory().unwrap();
        let pid = a.add_project("/Users/a/code/x", "X", None).unwrap();
        a.add_task(&crate::store::Task { id: "t1".into(), project: pid.clone(), cli: "codex".into(), title: "活".into(), created_at: 5, cwd: Some("/Users/a/code/x".into()), ..Default::default() }).unwrap();
        a.set_setting("thread:t1", r#"[{"text":"见 /Users/a/code/x/a.md"}]"#).unwrap();
        a.set_setting("restore", "[\"t1\"]").unwrap();
        let s = a.sync_snapshot("/Users/a").unwrap();
        assert_eq!(s.items[&format!("proj:{pid}")]["path"], json!("~/code/x"));
        assert!(!s.items.contains_key("set:restore"), "每台机器自己的设置不同步");
        let b = Store::in_memory().unwrap();
        let (_, to_b, _) = merge(&Snap::default(), &s, &Snap::default(), true);
        b.sync_apply(&to_b, "/Users/b").unwrap();
        assert_eq!(b.tasks()[0].cwd.as_deref(), Some("/Users/b/code/x"));
        assert_eq!(b.projects()[0].path, "/Users/b/code/x");
        assert_eq!(b.setting("thread:t1").unwrap(), r#"[{"text":"见 /Users/b/code/x/a.md"}]"#);
        assert_eq!(b.sync_snapshot("/Users/b").unwrap(), s, "换到另一台再导出，跟原来一样");
    }

    #[test]
    fn rewrites_only_path_fields_and_whole_lines() {
        let l = r#"{"cwd":"/Users/a/code/x","message":{"content":"/Users/a/code/x 里的文件"}}"#;
        let out = rewrite_line(l, "/Users/a", "/Users/bb");
        assert!(out.contains(r#""cwd":"/Users/bb/code/x""#));
        assert!(out.contains("/Users/a/code/x 里的文件"), "正文不动");
        let (bytes, used) = rewrite_chunk(b"{\"cwd\":\"/Users/a\"}\n{\"half", "/Users/a", "/Users/b");
        assert_eq!(String::from_utf8(bytes).unwrap(), "{\"cwd\":\"/Users/b\"}\n");
        assert_eq!(used, 19, "只到最后一个换行，半行留着下次");
        assert_eq!(claude_dir_name("/Users/a/code/yolo-ade/.e2e"), "-Users-a-code-yolo-ade--e2e");
    }
}

