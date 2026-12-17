use anyhow::Result;
use rusqlite::{params_from_iter, types::ValueRef, Connection, ToSql};
use serde_json::{json, Map, Value};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE IF NOT EXISTS projects (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE,
  base_branch TEXT, rules TEXT DEFAULT '', validate_cmds TEXT DEFAULT '[]',
  env_checks TEXT DEFAULT '[]', created_at INTEGER);
CREATE TABLE IF NOT EXISTS runners (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, config TEXT NOT NULL,
  probe TEXT, probed_at INTEGER, data_flow TEXT DEFAULT 'unknown');
CREATE TABLE IF NOT EXISTS members (
  id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, role TEXT NOT NULL, name TEXT NOT NULL,
  runner_id TEXT, alt_runner_ids TEXT DEFAULT '[]', rules TEXT DEFAULT '',
  write_scope TEXT DEFAULT '[]', can_write INTEGER DEFAULT 0, reviewer_member_id INTEGER,
  notify TEXT DEFAULT 'failures', created_at INTEGER,
  UNIQUE(project_id, name));
CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, title TEXT NOT NULL, goal TEXT NOT NULL,
  kind TEXT DEFAULT 'code', formation TEXT NOT NULL,
  author_member_id INTEGER, reviewer_member_id INTEGER,
  status TEXT NOT NULL, status_note TEXT DEFAULT '', round INTEGER DEFAULT 0, max_rounds INTEGER DEFAULT 2,
  worktree TEXT, branch TEXT, base_sha TEXT, input_sha TEXT, snapshot_sha TEXT, reviewed_sha TEXT,
  takeover INTEGER DEFAULT 0, contract TEXT DEFAULT '{}', step TEXT DEFAULT 'prepare',
  source TEXT DEFAULT 'cli', source_ref TEXT, needs_me INTEGER DEFAULT 0,
  pass INTEGER DEFAULT 0, delivery TEXT DEFAULT 'none', cur_run INTEGER, last_review TEXT DEFAULT '{}',
  created_at INTEGER, updated_at INTEGER);
CREATE TABLE IF NOT EXISTS runs (
  id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL, role TEXT NOT NULL, round INTEGER,
  runner_id TEXT, runner_snapshot TEXT, status TEXT NOT NULL, pid INTEGER DEFAULT 0,
  dir TEXT, cwd TEXT, started_at INTEGER, ended_at INTEGER, exit_code INTEGER,
  input_sha TEXT, error TEXT, timeout_s INTEGER DEFAULT 1800);
CREATE TABLE IF NOT EXISTS findings (
  id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL, seq INTEGER NOT NULL,
  severity TEXT NOT NULL, status TEXT NOT NULL, file TEXT, line INTEGER,
  claim TEXT, evidence TEXT, verify TEXT, created_round INTEGER, verified INTEGER DEFAULT 1,
  history TEXT DEFAULT '[]', UNIQUE(task_id, seq));
CREATE TABLE IF NOT EXISTS events (
  id INTEGER PRIMARY KEY, task_id INTEGER, ts INTEGER, kind TEXT, text TEXT);
CREATE TABLE IF NOT EXISTS decisions (
  id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL, finding_id INTEGER, kind TEXT NOT NULL,
  question TEXT, options TEXT, version INTEGER DEFAULT 1, status TEXT DEFAULT 'open',
  answer TEXT, answered_by TEXT, answered_at INTEGER, created_at INTEGER);
CREATE TABLE IF NOT EXISTS feishu_msgs (
  message_id TEXT PRIMARY KEY, task_id INTEGER, reply TEXT, ts INTEGER);
CREATE TABLE IF NOT EXISTS outbox (
  id INTEGER PRIMARY KEY, task_id INTEGER, text TEXT, options TEXT, decision_id INTEGER, created_at INTEGER, sent_at INTEGER);
CREATE INDEX IF NOT EXISTS idx_runs_task ON runs(task_id);
CREATE INDEX IF NOT EXISTS idx_findings_task ON findings(task_id);
CREATE INDEX IF NOT EXISTS idx_events_task ON events(task_id);
"#;

pub fn open(path: &std::path::Path) -> Result<Connection> {
    let c = Connection::open(path)?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.pragma_update(None, "busy_timeout", 5000)?;
    c.execute_batch(SCHEMA)?;
    Ok(c)
}

fn to_json(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(_) => Value::Null,
    }
}

/// 查询多行，返回 JSON 对象数组（列名为键）。
pub fn rows(c: &Connection, sql: &str, args: &[&dyn ToSql]) -> Result<Vec<Value>> {
    let mut st = c.prepare(sql)?;
    let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let mut out = vec![];
    let mut rs = st.query(params_from_iter(args.iter()))?;
    while let Some(r) = rs.next()? {
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            m.insert(n.clone(), to_json(r.get_ref(i)?));
        }
        out.push(Value::Object(m));
    }
    Ok(out)
}

pub fn row(c: &Connection, sql: &str, args: &[&dyn ToSql]) -> Result<Option<Value>> {
    Ok(rows(c, sql, args)?.into_iter().next())
}

pub fn event(c: &Connection, task_id: i64, kind: &str, text: &str) -> Result<()> {
    c.execute("INSERT INTO events(task_id, ts, kind, text) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![task_id, crate::util::now(), kind, text])?;
    Ok(())
}

pub fn s(v: &Value, k: &str) -> String { v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string() }
pub fn i(v: &Value, k: &str) -> i64 { v.get(k).and_then(|x| x.as_i64()).unwrap_or(0) }
pub fn oi(v: &Value, k: &str) -> Option<i64> { v.get(k).and_then(|x| x.as_i64()) }
