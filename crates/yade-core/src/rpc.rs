//! daemon 对外接口（CLI 和 App 共用）：method + params(JSON) → JSON。
use crate::db::{self, i, s};
use crate::{engine, feishu, git, roles, runner, util};
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::PathBuf;

fn p_s(p: &Value, k: &str) -> String { p.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string() }
fn p_i(p: &Value, k: &str) -> Result<i64> {
    p.get(k).and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.trim_start_matches('#').parse().ok())))
        .ok_or_else(|| anyhow!("缺少参数 {k}"))
}

pub fn ensure_presets(c: &Connection) -> Result<()> {
    for p in runner::presets() {
        let id = s(&p, "id");
        let exists: i64 = c.query_row("SELECT COUNT(*) FROM runners WHERE id=?1", [&id], |r| r.get(0))?;
        if exists == 0 {
            c.execute("INSERT INTO runners(id,kind,config,data_flow) VALUES (?1,?2,?3,?4)",
                params![id, s(&p, "kind"), p.to_string(), s(&p, "data_flow")])?;
        }
    }
    Ok(())
}

pub fn handle(c: &Connection, method: &str, p: &Value) -> Result<Value> {
    match method {
        "ping" => Ok(json!({"ok": true, "version": env!("CARGO_PKG_VERSION"), "pid": std::process::id()})),

        // ---------- 项目 ----------
        "project.list" => {
            let mut ps = db::rows(c, "SELECT * FROM projects ORDER BY id", &[])?;
            for pr in ps.iter_mut() {
                let id = i(pr, "id");
                pr["active"] = json!(c.query_row("SELECT COUNT(*) FROM tasks WHERE project_id=?1 AND status IN ('queued','running')", [id], |r| r.get::<_, i64>(0))?);
                pr["needs_me"] = json!(c.query_row("SELECT COUNT(*) FROM tasks WHERE project_id=?1 AND needs_me=1", [id], |r| r.get::<_, i64>(0))?);
            }
            Ok(json!(ps))
        }
        "project.add" => {
            let path = p_s(p, "path");
            if path.is_empty() { bail!("缺少 path"); }
            let top = git::toplevel(&PathBuf::from(&path)).map_err(|_| anyhow!("{path} 不是 git 仓库"))?;
            if let Some(ex) = db::row(c, "SELECT * FROM projects WHERE path=?1", &[&top])? { return Ok(ex); }
            let name = { let n = p_s(p, "name"); if n.is_empty() { PathBuf::from(&top).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or(top.clone()) } else { n } };
            let base = git::branch(&PathBuf::from(&top)).unwrap_or_default();
            let validate: Vec<String> = p.get("validate").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            c.execute("INSERT INTO projects(name,path,base_branch,validate_cmds,created_at) VALUES (?1,?2,?3,?4,?5)",
                params![name, top, base, serde_json::to_string(&validate)?, util::now()])?;
            let pid = c.last_insert_rowid();
            // 默认团队：研发写、测试审（不同厂商），另有产品 / 美术 / 文档
            for (role, runner) in [("pm", "claude"), ("art", "codex"), ("dev", "claude"), ("qa", "codex"), ("doc", "kimi")] {
                let t = roles::template(role).unwrap();
                c.execute("INSERT INTO members(project_id,role,name,runner_id,rules,write_scope,can_write,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![pid, role, s(&t, "name"), runner, s(&t, "rules"), t["write_scope"].to_string(), t["can_write"].as_bool().unwrap_or(false) as i64, util::now()])?;
            }
            let qa: i64 = c.query_row("SELECT id FROM members WHERE project_id=?1 AND role='qa'", [pid], |r| r.get(0))?;
            c.execute("UPDATE members SET reviewer_member_id=?1 WHERE project_id=?2 AND role='dev'", params![qa, pid])?;
            Ok(db::row(c, "SELECT * FROM projects WHERE id=?1", &[&pid])?.unwrap())
        }
        "project.update" => {
            let id = p_i(p, "id")?;
            if let Some(v) = p.get("validate") { c.execute("UPDATE projects SET validate_cmds=?1 WHERE id=?2", params![v.to_string(), id])?; }
            if let Some(v) = p.get("rules").and_then(|x| x.as_str()) { c.execute("UPDATE projects SET rules=?1 WHERE id=?2", params![v, id])?; }
            if let Some(v) = p.get("base_branch").and_then(|x| x.as_str()) { c.execute("UPDATE projects SET base_branch=?1 WHERE id=?2", params![v, id])?; }
            if let Some(v) = p.get("name").and_then(|x| x.as_str()) { c.execute("UPDATE projects SET name=?1 WHERE id=?2", params![v, id])?; }
            Ok(db::row(c, "SELECT * FROM projects WHERE id=?1", &[&id])?.unwrap())
        }
        "project.remove" => {
            let id = p_i(p, "id")?;
            let active: i64 = c.query_row("SELECT COUNT(*) FROM tasks WHERE project_id=?1 AND status IN ('queued','running')", [id], |r| r.get(0))?;
            if active > 0 { bail!("还有 {active} 个任务在跑，先停止"); }
            c.execute("DELETE FROM members WHERE project_id=?1", [id])?;
            c.execute("DELETE FROM projects WHERE id=?1", [id])?;
            Ok(json!({"ok": true}))
        }

        // ---------- 成员 ----------
        "role.templates" => Ok(json!(roles::templates())),
        "member.list" => {
            let pid = p_i(p, "project_id")?;
            let mut ms = db::rows(c, "SELECT * FROM members WHERE project_id=?1 ORDER BY id", &[&pid])?;
            for m in ms.iter_mut() {
                let mid = i(m, "id");
                m["color"] = json!(roles::color(&s(m, "role")));
                let busy = db::row(c, "SELECT t.id, t.title, t.status_note FROM tasks t WHERE t.status='running' AND
                    ((t.step LIKE 'author%' AND t.author_member_id=?1) OR (t.step LIKE 'review%' AND t.reviewer_member_id=?1)) LIMIT 1", &[&mid])?;
                m["busy"] = busy.unwrap_or(Value::Null);
                m["runner"] = db::row(c, "SELECT id, kind, probe, data_flow FROM runners WHERE id=?1", &[&s(m, "runner_id")])?.unwrap_or(Value::Null);
            }
            Ok(json!(ms))
        }
        "member.save" => {
            let pid = p_i(p, "project_id")?;
            let role = p_s(p, "role");
            let tpl = roles::template(&role).unwrap_or(json!({"name": role, "rules": "", "write_scope": [], "can_write": false}));
            let name = { let n = p_s(p, "name"); if n.is_empty() { s(&tpl, "name") } else { n } };
            let rules = p.get("rules").and_then(|x| x.as_str()).map(|x| x.to_string()).unwrap_or(s(&tpl, "rules"));
            let scope = p.get("write_scope").cloned().unwrap_or(tpl["write_scope"].clone());
            let can_write = p.get("can_write").and_then(|x| x.as_bool()).unwrap_or(tpl["can_write"].as_bool().unwrap_or(false));
            let runner_id = p_s(p, "runner_id");
            if !runner_id.is_empty() { engine::get_runner(c, &runner_id)?; }
            let reviewer = p.get("reviewer_member_id").and_then(|x| x.as_i64());
            if let Some(id) = p.get("id").and_then(|x| x.as_i64()) {
                c.execute("UPDATE members SET role=?1,name=?2,runner_id=?3,rules=?4,write_scope=?5,can_write=?6,reviewer_member_id=?7 WHERE id=?8",
                    params![role, name, runner_id, rules, scope.to_string(), can_write as i64, reviewer, id])?;
                Ok(db::row(c, "SELECT * FROM members WHERE id=?1", &[&id])?.unwrap())
            } else {
                c.execute("INSERT INTO members(project_id,role,name,runner_id,rules,write_scope,can_write,reviewer_member_id,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![pid, role, name, runner_id, rules, scope.to_string(), can_write as i64, reviewer, util::now()])?;
                let id = c.last_insert_rowid();
                Ok(db::row(c, "SELECT * FROM members WHERE id=?1", &[&id])?.unwrap())
            }
        }
        "member.remove" => {
            let id = p_i(p, "id")?;
            let used: i64 = c.query_row("SELECT COUNT(*) FROM tasks WHERE status IN ('queued','running') AND (author_member_id=?1 OR reviewer_member_id=?1)", [id], |r| r.get(0))?;
            if used > 0 { bail!("这个成员有任务在跑"); }
            c.execute("DELETE FROM members WHERE id=?1", [id])?;
            Ok(json!({"ok": true}))
        }

        // ---------- 执行端 ----------
        "runner.list" => Ok(json!(db::rows(c, "SELECT * FROM runners ORDER BY kind, id", &[])?)),
        "runner.save" => {
            let id = p_s(p, "id");
            if id.is_empty() { bail!("缺少 id"); }
            let cfg = p.get("config").cloned().ok_or_else(|| anyhow!("缺少 config"))?;
            let kind = runner::cfg_str(&cfg, "kind");
            if !["cli", "http"].contains(&kind.as_str()) { bail!("kind 只能是 cli / http"); }
            let key = runner::cfg_str(&cfg, "key");
            if !key.is_empty() && !key.starts_with("env:") && !key.starts_with("keychain:") { bail!("密钥只能写引用（env:变量名），不要写明文"); }
            let flow = { let f = runner::cfg_str(&cfg, "data_flow"); if f.is_empty() { "unknown".into() } else { f } };
            c.execute("INSERT INTO runners(id,kind,config,data_flow) VALUES (?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET kind=?2, config=?3, data_flow=?4",
                params![id, kind, cfg.to_string(), flow])?;
            Ok(db::row(c, "SELECT * FROM runners WHERE id=?1", &[&id])?.unwrap())
        }
        "runner.remove" => {
            let id = p_s(p, "id");
            c.execute("DELETE FROM runners WHERE id=?1", [&id])?;
            Ok(json!({"ok": true}))
        }
        "runner.probe" => {
            let ids: Vec<String> = if p_s(p, "id").is_empty() {
                db::rows(c, "SELECT id FROM runners", &[])?.iter().map(|r| s(r, "id")).collect()
            } else { vec![p_s(p, "id")] };
            let mut out = vec![];
            for id in ids {
                let cfg = engine::get_runner(c, &id)?;
                let pr = runner::probe(&cfg);
                c.execute("UPDATE runners SET probe=?1, probed_at=?2 WHERE id=?3", params![pr.to_string(), util::now(), id])?;
                out.push(json!({"id": id, "probe": pr}));
            }
            Ok(json!(out))
        }

        // ---------- 任务 ----------
        "task.create" => create_task(c, p),
        "task.list" => {
            let mut sql = String::from("SELECT t.*, p.name AS project_name FROM tasks t JOIN projects p ON p.id=t.project_id WHERE 1=1");
            if let Some(pid) = p.get("project_id").and_then(|x| x.as_i64()) { sql.push_str(&format!(" AND t.project_id={pid}")); }
            if p.get("mine").and_then(|x| x.as_bool()).unwrap_or(false) { sql.push_str(" AND t.needs_me=1"); }
            sql.push_str(" ORDER BY t.needs_me DESC, t.updated_at DESC LIMIT 200");
            let mut ts = db::rows(c, &sql, &[])?;
            for t in ts.iter_mut() { decorate(c, t)?; }
            Ok(json!(ts))
        }
        "task.show" => {
            let id = p_i(p, "id")?;
            let mut t = engine::get_task(c, id)?;
            decorate(c, &mut t)?;
            t["findings"] = json!(crate::review::ledger(c, id)?);
            t["runs"] = json!(db::rows(c, "SELECT id,role,round,runner_id,status,exit_code,started_at,ended_at,error,dir FROM runs WHERE task_id=?1 ORDER BY id", &[&id])?);
            t["events"] = json!(db::rows(c, "SELECT ts,kind,text FROM events WHERE task_id=?1 ORDER BY id", &[&id])?);
            t["decisions"] = json!(db::rows(c, "SELECT * FROM decisions WHERE task_id=?1 AND status='open'", &[&id])?);
            Ok(t)
        }
        "task.log" => {
            let id = p_i(p, "id")?;
            let rid = match p.get("run_id").and_then(|x| x.as_i64()) { Some(r) => r, None => i(&engine::get_task(c, id)?, "cur_run") };
            let r = db::row(c, "SELECT * FROM runs WHERE id=?1 AND task_id=?2", &[&rid, &id])?.ok_or_else(|| anyhow!("没有 run"))?;
            let out = runner::output(&PathBuf::from(s(&r, "dir")));
            let max = p.get("max").and_then(|x| x.as_u64()).unwrap_or(20000) as usize;
            Ok(json!({"run_id": rid, "role": s(&r, "role"), "status": s(&r, "status"), "text": util::tail(&out, max)}))
        }
        "task.diff" => {
            let id = p_i(p, "id")?;
            let t = engine::get_task(c, id)?;
            if s(&t, "snapshot_sha").is_empty() { return Ok(json!({"text": "（还没有快照）"})); }
            let repo = PathBuf::from(s(&db::row(c, "SELECT path FROM projects WHERE id=?1", &[&i(&t, "project_id")])?.unwrap(), "path"));
            let d = git::diff(&repo, &s(&t, "base_sha"), &s(&t, "snapshot_sha"))?;
            Ok(json!({"text": util::truncate(&d, 200_000).0}))
        }
        "task.stop" => { engine::stop(c, p_i(p, "id")?)?; Ok(json!({"ok": true})) }
        "task.retry" => { engine::retry(c, p_i(p, "id")?)?; Ok(json!({"ok": true})) }
        "task.accept" => { let m = { let x = p_s(p, "mode"); if x.is_empty() { "branch".into() } else { x } }; Ok(json!({"text": engine::accept(c, p_i(p, "id")?, &m)?})) }
        "task.discard" => { engine::discard(c, p_i(p, "id")?)?; Ok(json!({"ok": true})) }
        "decision.answer" => {
            let did = p_i(p, "decision_id")?;
            let by = { let b = p_s(p, "by"); if b.is_empty() { "本机".into() } else { b } };
            Ok(json!({"text": engine::decide(c, did, &p_s(p, "answer"), &by, p.get("version").and_then(|x| x.as_i64()))?}))
        }
        "inbox" => {
            let mut ts = db::rows(c, "SELECT t.*, p.name AS project_name FROM tasks t JOIN projects p ON p.id=t.project_id WHERE t.needs_me=1 ORDER BY t.updated_at DESC", &[])?;
            for t in ts.iter_mut() {
                decorate(c, t)?;
                t["decisions"] = json!(db::rows(c, "SELECT * FROM decisions WHERE task_id=?1 AND status='open'", &[&i(t, "id")])?);
            }
            Ok(json!(ts))
        }
        "outbox.pending" => Ok(json!(db::rows(c, "SELECT * FROM outbox WHERE sent_at IS NULL ORDER BY id", &[])?)),
        "outbox.mark_sent" => { c.execute("UPDATE outbox SET sent_at=?1 WHERE id=?2", params![util::now(), p_i(p, "id")?])?; Ok(json!({"ok": true})) }
        "feishu.ingest" => feishu::ingest(c, p),
        "auth.status" => Ok(crate::auth::status()),
        _ => bail!("未知方法 {method}"),
    }
}

fn decorate(c: &Connection, t: &mut Value) -> Result<()> {
    for (k, col) in [("author", "author_member_id"), ("reviewer", "reviewer_member_id")] {
        let mid = i(t, col);
        if mid > 0 {
            if let Some(mut m) = db::row(c, "SELECT id,name,role,runner_id FROM members WHERE id=?1", &[&mid])? {
                m["color"] = json!(roles::color(&s(&m, "role")));
                t[k] = m;
            }
        }
    }
    let id = i(t, "id");
    t["open_findings"] = json!(c.query_row("SELECT COUNT(*) FROM findings WHERE task_id=?1 AND status IN ('open','claimed_fixed','rebutted','disputed')", [id], |r| r.get::<_, i64>(0))?);
    Ok(())
}

pub fn create_task(c: &Connection, p: &Value) -> Result<Value> {
    let pid = match p.get("project_id").and_then(|x| x.as_i64()) {
        Some(x) => x,
        None => {
            // 没指定项目：按 path 找，或者用唯一 / 最近的项目
            let path = p_s(p, "path");
            if !path.is_empty() {
                let top = git::toplevel(&PathBuf::from(&path))?;
                match db::row(c, "SELECT id FROM projects WHERE path=?1", &[&top])? {
                    Some(r) => i(&r, "id"),
                    None => i(&handle(c, "project.add", &json!({"path": top}))?, "id"),
                }
            } else {
                i(&db::row(c, "SELECT id FROM projects ORDER BY id DESC LIMIT 1", &[])?.ok_or_else(|| anyhow!("还没有项目，先添加一个"))?, "id")
            }
        }
    };
    let goal = p_s(p, "goal");
    if goal.is_empty() { bail!("缺少需求描述 goal"); }
    let formation = { let f = p_s(p, "formation"); if f.is_empty() { "write_review".into() } else { f } };
    if !["write_review", "solo", "review_only"].contains(&formation.as_str()) { bail!("阵型只能是 write_review / solo / review_only"); }
    let member_by = |key: &str, role: &str| -> Result<Option<i64>> {
        if let Some(x) = p.get(key).and_then(|x| x.as_i64()) { return Ok(Some(x)); }
        let name = p_s(p, &format!("{key}_name"));
        if !name.is_empty() {
            return Ok(Some(i(&db::row(c, "SELECT id FROM members WHERE project_id=?1 AND (name=?2 OR role=?2)", &[&pid, &name])?
                .ok_or_else(|| anyhow!("项目里没有成员「{name}」"))?, "id")));
        }
        Ok(db::row(c, "SELECT id FROM members WHERE project_id=?1 AND role=?2 ORDER BY id LIMIT 1", &[&pid, &role])?.map(|r| i(&r, "id")))
    };
    let author = if formation == "review_only" { None } else { member_by("author", "dev")? };
    if formation != "review_only" && author.is_none() { bail!("项目里没有可写的成员（研发）"); }
    let reviewer = if formation == "solo" { None } else {
        let r = match author.and_then(|a| db::row(c, "SELECT reviewer_member_id FROM members WHERE id=?1", &[&a]).ok().flatten()).and_then(|m| m.get("reviewer_member_id").and_then(|x| x.as_i64())) {
            Some(x) if p.get("reviewer").is_none() && p_s(p, "reviewer_name").is_empty() => Some(x),
            _ => member_by("reviewer", "qa")?,
        };
        if r.is_none() { bail!("项目里没有审查成员（测试）"); }
        r
    };
    if let Some(a) = author {
        let m = db::row(c, "SELECT * FROM members WHERE id=?1", &[&a])?.unwrap();
        let rcfg = engine::get_runner(c, &s(&m, "runner_id"))?;
        if runner::cfg_str(&rcfg, "kind") == "http" { bail!("「{}」用的是 HTTP 执行端，只能审查，不能写代码", s(&m, "name")); }
    }
    let criteria: Vec<String> = p.get("criteria").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let proj = db::row(c, "SELECT * FROM projects WHERE id=?1", &[&pid])?.unwrap();
    let validate: Vec<String> = serde_json::from_str(&s(&proj, "validate_cmds")).unwrap_or_default();
    let contract = json!({"criteria": criteria, "validate": validate});
    let title = { let t = p_s(p, "title"); if t.is_empty() { goal.chars().take(24).collect() } else { t } };
    let max_rounds = p.get("max_rounds").and_then(|x| x.as_i64()).unwrap_or(2).clamp(1, 5);
    let takeover = p.get("takeover").and_then(|x| x.as_bool()).unwrap_or(false);
    let kind = { let k = p_s(p, "kind"); if k.is_empty() { "code".into() } else { k } };
    c.execute("INSERT INTO tasks(project_id,title,goal,kind,formation,author_member_id,reviewer_member_id,status,step,max_rounds,takeover,contract,source,source_ref,created_at,updated_at)
               VALUES (?1,?2,?3,?4,?5,?6,?7,'queued','prepare',?8,?9,?10,?11,?12,?13,?13)",
        params![pid, title, goal, kind, formation, author, reviewer, max_rounds, takeover as i64, contract.to_string(),
                { let x = p_s(p, "source"); if x.is_empty() { "cli".to_string() } else { x } }, p_s(p, "source_ref"), util::now()])?;
    let id = c.last_insert_rowid();
    db::event(c, id, "created", &format!("新建任务（{}）", match formation.as_str() { "solo" => "单干", "review_only" => "只审", _ => "写+审" }))?;
    // 审者与作者同一家执行端时提醒（交叉审要求不同厂商）
    if let (Some(a), Some(r)) = (author, reviewer) {
        let ra = s(&db::row(c, "SELECT runner_id FROM members WHERE id=?1", &[&a])?.unwrap(), "runner_id");
        let rr = s(&db::row(c, "SELECT runner_id FROM members WHERE id=?1", &[&r])?.unwrap(), "runner_id");
        if ra == rr { db::event(c, id, "warn", &format!("作者和审者用的是同一个执行端 {ra}，交叉审效果会打折"))?; }
    }
    engine::get_task(c, id)
}
