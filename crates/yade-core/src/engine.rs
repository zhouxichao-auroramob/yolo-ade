//! 编排引擎：轮询式状态机。所有状态都在 SQLite 里，daemon 重启后接着推进，不靠内存。
//! 阵型：write_review（写+审，默认）、solo（单干）、review_only（只审现有改动，不改代码）。
use crate::db::{self, i, s};
use crate::runner::{self, RunState};
use crate::{git, review, util};
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const NEEDS_ME: [&str; 3] = ["needs_decision", "failed", "unknown"];
const T_AUTHOR: i64 = 3600;
const T_REVIEW: i64 = 1800;
const T_VALIDATE: i64 = 1200;
const DIFF_LIMIT: usize = 60_000;

pub fn get_task(c: &Connection, id: i64) -> Result<Value> {
    db::row(c, "SELECT * FROM tasks WHERE id=?1", &[&id])?.ok_or_else(|| anyhow!("任务 #{id} 不存在"))
}
fn get_project(c: &Connection, id: i64) -> Result<Value> {
    db::row(c, "SELECT * FROM projects WHERE id=?1", &[&id])?.ok_or_else(|| anyhow!("项目 {id} 不存在"))
}
fn get_member(c: &Connection, id: i64) -> Result<Value> {
    db::row(c, "SELECT * FROM members WHERE id=?1", &[&id])?.ok_or_else(|| anyhow!("成员 {id} 不存在"))
}
pub fn get_runner(c: &Connection, id: &str) -> Result<Value> {
    let r = db::row(c, "SELECT * FROM runners WHERE id=?1", &[&id])?.ok_or_else(|| anyhow!("执行端 {id} 不存在"))?;
    let mut cfg: Value = serde_json::from_str(&s(&r, "config"))?;
    cfg["id"] = json!(id);
    cfg["kind"] = json!(s(&r, "kind"));
    Ok(cfg)
}

fn set(c: &Connection, id: i64, sets: &[(&str, Value)]) -> Result<()> {
    for (k, v) in sets {
        let sql = format!("UPDATE tasks SET {k}=?1, updated_at=?2 WHERE id=?3");
        match v {
            Value::Null => c.execute(&sql, params![rusqlite::types::Null, util::now(), id])?,
            Value::String(x) => c.execute(&sql, params![x, util::now(), id])?,
            Value::Number(n) => c.execute(&sql, params![n.as_i64().unwrap_or(0), util::now(), id])?,
            Value::Bool(b) => c.execute(&sql, params![*b as i64, util::now(), id])?,
            other => c.execute(&sql, params![other.to_string(), util::now(), id])?,
        };
    }
    let st = s(&get_task(c, id)?, "status");
    c.execute("UPDATE tasks SET needs_me=?1 WHERE id=?2", params![NEEDS_ME.contains(&st.as_str()) as i64, id])?;
    Ok(())
}

fn status(c: &Connection, id: i64, st: &str, note: &str) -> Result<()> {
    set(c, id, &[("status", json!(st)), ("status_note", json!(note))])?;
    db::event(c, id, "status", &format!("{st}：{note}"))?;
    if NEEDS_ME.contains(&st) || ["ready", "reviewed"].contains(&st) {
        let t = get_task(c, id)?;
        let label = match st { "ready" => "待交付", "reviewed" => "审查完成", "failed" => "失败", "unknown" => "状态未知", _ => "需要你拍板" };
        c.execute("INSERT INTO outbox(task_id,text,created_at) VALUES (?1,?2,?3)",
            params![id, format!("任务 #{id}「{}」{label}：{note}", s(&t, "title")), util::now()])?;
    }
    Ok(())
}

fn step(c: &Connection, id: i64, st: &str) -> Result<()> { set(c, id, &[("step", json!(st))]) }

fn repo_of(c: &Connection, t: &Value) -> Result<PathBuf> { Ok(PathBuf::from(s(&get_project(c, i(t, "project_id"))?, "path"))) }

/// 新建 run 记录并启动。
fn start_run(c: &Connection, t: &Value, role: &str, runner_id: &str, cwd: &Path, prompt: &str, system: &str, timeout: i64) -> Result<i64> {
    let tid = i(t, "id");
    let cfg = if role == "validate" { json!({"kind":"cli","id":"validate"}) } else { get_runner(c, runner_id)? };
    c.execute("INSERT INTO runs(task_id,role,round,runner_id,runner_snapshot,status,cwd,started_at,input_sha,timeout_s) VALUES (?1,?2,?3,?4,?5,'running',?6,?7,?8,?9)",
        params![tid, role, i(t, "round"), runner_id, cfg.to_string(), cwd.to_string_lossy(), util::now(), s(t, "snapshot_sha"), timeout])?;
    let rid = c.last_insert_rowid();
    let sp = if role == "validate" {
        runner::spawn_cli(rid, cwd, "", prompt, "")
    } else if runner::cfg_str(&cfg, "kind") == "http" {
        if role == "author" { Err(anyhow!("HTTP 执行端没有工具循环，不能当作者（写代码）")) }
        else { runner::spawn_http(rid, &cfg, system, prompt) }
    } else {
        let cmd = runner::cfg_str(&cfg, if role == "author" { "author_cmd" } else { "review_cmd" });
        if cmd.is_empty() { Err(anyhow!("执行端 {runner_id} 没有配置 {role} 命令")) }
        else { runner::spawn_cli(rid, cwd, &runner::cfg_str(&cfg, "pre"), &cmd, prompt) }
    };
    match sp {
        Ok(sp) => {
            c.execute("UPDATE runs SET pid=?1, dir=?2 WHERE id=?3", params![sp.pid, sp.dir.to_string_lossy(), rid])?;
            set(c, tid, &[("cur_run", json!(rid))])?;
            db::event(c, tid, "run", &format!("第 {} 轮 {} 开始（{}）run #{rid}", i(t, "round"), role_cn(role), if runner_id.is_empty() { "本机" } else { runner_id }))?;
            Ok(rid)
        }
        Err(e) => {
            c.execute("UPDATE runs SET status='failed', error=?1, ended_at=?2 WHERE id=?3", params![e.to_string(), util::now(), rid])?;
            Err(e)
        }
    }
}

pub fn role_cn(r: &str) -> &str { match r { "author" => "作者", "reviewer" => "审查", "validate" => "验证", _ => r } }

enum Wait { Running, Done(i32, String), Lost(bool) }

/// 等当前 run：超时就杀；结束返回输出。Lost(is_http)。
fn wait_run(c: &Connection, t: &Value) -> Result<Wait> {
    let rid = i(t, "cur_run");
    let r = db::row(c, "SELECT * FROM runs WHERE id=?1", &[&rid])?.ok_or_else(|| anyhow!("run 丢失"))?;
    let dir = PathBuf::from(s(&r, "dir"));
    match runner::inspect(&dir, i(&r, "pid")) {
        RunState::Running => {
            if util::now() - i(&r, "started_at") > i(&r, "timeout_s") {
                runner::kill_tree(i(&r, "pid"));
                c.execute("UPDATE runs SET status='failed', error='超时', ended_at=?1 WHERE id=?2", params![util::now(), rid])?;
                return Ok(Wait::Done(-2, format!("超时（{} 秒）", i(&r, "timeout_s"))));
            }
            Ok(Wait::Running)
        }
        RunState::Exited(code) => {
            let st = if code == 0 { "ok" } else { "failed" };
            c.execute("UPDATE runs SET status=?1, exit_code=?2, ended_at=?3 WHERE id=?4 AND status='running'", params![st, code, util::now(), rid])?;
            Ok(Wait::Done(code, runner::output(&dir)))
        }
        RunState::Lost => {
            let is_http = s(&r, "runner_snapshot").contains("\"kind\":\"http\"");
            if s(&r, "status") == "running" {
                c.execute("UPDATE runs SET status='unknown', ended_at=?1, error='进程不在了且没有退出码' WHERE id=?2", params![util::now(), rid])?;
            }
            Ok(Wait::Lost(is_http))
        }
    }
}

/// 推进一个任务一步。返回是否有变化。
pub fn advance(c: &Connection, id: i64) -> Result<bool> {
    let t = get_task(c, id)?;
    if !["queued", "running"].contains(&s(&t, "status").as_str()) { return Ok(false); }
    let r = advance_inner(c, &t);
    if let Err(e) = &r {
        status(c, id, "failed", &e.to_string())?;
    }
    r
}

fn advance_inner(c: &Connection, t: &Value) -> Result<bool> {
    let id = i(t, "id");
    let form = s(t, "formation");
    let repo = repo_of(c, t)?;
    let proj = get_project(c, i(t, "project_id"))?;
    match s(t, "step").as_str() {
        "prepare" => {
            status(c, id, "running", "准备中")?;
            let base = git::head(&repo)?;
            if form == "review_only" {
                let snap = git::snapshot_working_tree(&repo, &format!("refs/yade/task-{id}/input"))?;
                set(c, id, &[("base_sha", json!(base)), ("input_sha", json!(snap)), ("snapshot_sha", json!(snap)), ("round", json!(1))])?;
                db::event(c, id, "snapshot", &format!("冻结输入快照 {}（含未提交改动）", &snap[..10]))?;
                step(c, id, "validate")?;
                return Ok(true);
            }
            let wt = crate::paths::worktrees_dir().join(format!("task-{id}"));
            let branch = format!("yade/task-{id}");
            let mut start = base.clone();
            if i(t, "takeover") == 1 && git::has_changes(&repo)? {
                let snap = git::snapshot_working_tree(&repo, &format!("refs/yade/task-{id}/input"))?;
                set(c, id, &[("input_sha", json!(snap))])?;
                db::event(c, id, "snapshot", &format!("接管未提交改动，输入快照 {}", &snap[..10]))?;
                start = snap;
            }
            git::worktree_add(&repo, &wt, &branch, &base)?;
            if start != base { git::overlay(&wt, &start)?; }
            set(c, id, &[("base_sha", json!(base)), ("worktree", json!(wt.to_string_lossy())), ("branch", json!(branch)), ("round", json!(1))])?;
            db::event(c, id, "worktree", &format!("独立工作区 {}（分支 {branch}）", wt.display()))?;
            step(c, id, "author")?;
            Ok(true)
        }
        "author" => {
            let m = get_member(c, i(t, "author_member_id"))?;
            let open: Vec<Value> = review::ledger(c, id)?.into_iter()
                .filter(|f| s(f, "status") == "open").collect();
            let prompt = review::author_prompt(t, &s(&m, "rules"), &s(&proj, "rules"), &open, i(t, "round"));
            status(c, id, "running", &format!("第 {} 轮：{}写", i(t, "round"), s(&m, "name")))?;
            start_run(c, t, "author", &s(&m, "runner_id"), Path::new(&s(t, "worktree")), &prompt, &s(&m, "rules"), T_AUTHOR)?;
            step(c, id, "author_wait")?;
            Ok(true)
        }
        "author_wait" => match wait_run(c, t)? {
            Wait::Running => Ok(false),
            Wait::Done(code, out) => {
                if code != 0 {
                    status(c, id, "failed", &format!("作者执行失败（exit {code}）：{}", util::tail(out.trim(), 300)))?;
                    return Ok(true);
                }
                if i(t, "round") > 1 { review::apply_author(c, id, i(t, "round"), &out)?; }
                step(c, id, "validate")?;
                Ok(true)
            }
            Wait::Lost(_) => {
                status(c, id, "unknown", "作者进程不在了且没有退出码：可能改了一半。先看 worktree 再决定重跑或放弃")?;
                Ok(true)
            }
        },
        "validate" => {
            let cmds: Vec<String> = serde_json::from_str(&s(&proj, "validate_cmds")).unwrap_or_default();
            if cmds.is_empty() {
                set(c, id, &[("last_review", json!(merge_lr(t, json!({"validation_ok": true, "validation": ""}))))])?;
                step(c, id, "snapshot")?;
                return Ok(true);
            }
            let cwd = if form == "review_only" {
                // 只读审查不建 worktree：在临时目录检出快照再验证，不碰用户工作区
                let d = std::env::temp_dir().join(format!("yade-validate-{id}"));
                let _ = std::fs::remove_dir_all(&d);
                git::run(&repo, &["worktree", "add", "--detach", &d.to_string_lossy(), &s(t, "snapshot_sha")])?;
                d
            } else { PathBuf::from(s(t, "worktree")) };
            let mut script = String::from("fails=0\n");
            for (n, cmd) in cmds.iter().enumerate() {
                script.push_str(&format!("echo '### [{}] {}'\n( {} )\nrc=$?\necho \"### exit=$rc\"\n[ $rc -eq 0 ] || fails=$((fails+1))\n", n + 1, cmd.replace('\'', ""), cmd));
            }
            script.push_str("exit $fails\n");
            status(c, id, "running", &format!("第 {} 轮：跑验证命令", i(t, "round")))?;
            start_run(c, t, "validate", "", &cwd, &script, "", T_VALIDATE)?;
            step(c, id, "validate_wait")?;
            Ok(true)
        }
        "validate_wait" => match wait_run(c, t)? {
            Wait::Running => Ok(false),
            Wait::Done(code, out) => {
                if form == "review_only" {
                    let d = std::env::temp_dir().join(format!("yade-validate-{id}"));
                    let _ = git::worktree_remove(&repo, &d);
                }
                let ok = code == 0;
                db::event(c, id, "validate", if ok { "验证命令全部通过" } else { "验证命令有失败" })?;
                set(c, id, &[("last_review", json!(merge_lr(t, json!({"validation_ok": ok, "validation": util::tail(&out, 4000)}))))])?;
                step(c, id, "snapshot")?;
                Ok(true)
            }
            Wait::Lost(_) => {
                set(c, id, &[("last_review", json!(merge_lr(t, json!({"validation_ok": false, "validation": "验证进程丢失"}))))])?;
                step(c, id, "snapshot")?;
                Ok(true)
            }
        },
        "snapshot" => {
            if form != "review_only" {
                let wt = PathBuf::from(s(t, "worktree"));
                let sha = git::commit_all(&wt, &format!("yade: 任务 #{id} 第 {} 轮快照", i(t, "round")))?;
                set(c, id, &[("snapshot_sha", json!(sha))])?;
                db::event(c, id, "snapshot", &format!("第 {} 轮快照 {}", i(t, "round"), &sha[..10]))?;
            }
            if form == "solo" {
                let lr: Value = serde_json::from_str(&s(&get_task(c, id)?, "last_review")).unwrap_or(json!({}));
                let ok = lr["validation_ok"].as_bool().unwrap_or(false);
                set(c, id, &[("pass", json!(ok)), ("step", json!("done"))])?;
                status(c, id, "ready", if ok { "单干完成，验证通过" } else { "单干完成，但验证未通过" })?;
                return Ok(true);
            }
            step(c, id, "review")?;
            Ok(true)
        }
        "review" => {
            let t = get_task(c, id)?;
            let m = get_member(c, i(&t, "reviewer_member_id"))?;
            let d = git::diff(&repo, &s(&t, "base_sha"), &s(&t, "snapshot_sha"))?;
            let (diff, cut) = util::truncate(&d, DIFF_LIMIT);
            let lr: Value = serde_json::from_str(&s(&t, "last_review")).unwrap_or(json!({}));
            let prompt = review::reviewer_prompt(&t, &s(&m, "rules"), &diff, cut, &review::ledger(c, id)?,
                lr["validation"].as_str().unwrap_or(""), i(&t, "round"));
            // 审者在空目录里跑，看不到也改不了仓库
            let empty = std::env::temp_dir().join(format!("yade-review-{id}-{}", i(&t, "round")));
            std::fs::create_dir_all(&empty)?;
            status(c, id, "running", &format!("第 {} 轮：{}审查", i(&t, "round"), s(&m, "name")))?;
            set(c, id, &[("reviewed_sha", json!(s(&t, "snapshot_sha")))])?;
            start_run(c, &t, "reviewer", &s(&m, "runner_id"), &empty, &prompt, &s(&m, "rules"), T_REVIEW)?;
            step(c, id, "review_wait")?;
            Ok(true)
        }
        "review_wait" => match wait_run(c, t)? {
            Wait::Running => Ok(false),
            Wait::Lost(is_http) => {
                if is_http && retry_count(c, id, "reviewer")? < 2 {
                    db::event(c, id, "retry", "HTTP 审查被中断（只读、无副作用），自动重跑一次")?;
                    step(c, id, "review")?;
                } else {
                    status(c, id, "unknown", "审查进程不在了且没有退出码")?;
                }
                Ok(true)
            }
            Wait::Done(code, out) => {
                if code != 0 {
                    status(c, id, "failed", &format!("审查执行失败（exit {code}）：{}", util::tail(out.trim(), 300)))?;
                    return Ok(true);
                }
                let snap = s(t, "snapshot_sha");
                let oc = review::apply_review(c, t, i(t, "round"), &out, &repo, &snap)?;
                if !oc.parsed && retry_count(c, id, "reviewer")? < 2 {
                    db::event(c, id, "retry", "审查输出不符合协议，重审一次")?;
                    step(c, id, "review")?;
                    return Ok(true);
                }
                let lr = merge_lr(t, json!({"parsed": oc.parsed, "complete": oc.complete, "summary": oc.summary}));
                set(c, id, &[("last_review", json!(lr.clone()))])?;
                db::event(c, id, "review", &format!("审查：{}（新问题 {} 条）", if oc.summary.is_empty() { "-" } else { &oc.summary }, oc.new_count))?;
                evaluate(c, id)?;
                Ok(true)
            }
        },
        _ => Ok(false),
    }
}

fn retry_count(c: &Connection, id: i64, role: &str) -> Result<i64> {
    let t = get_task(c, id)?;
    Ok(c.query_row("SELECT COUNT(*) FROM runs WHERE task_id=?1 AND role=?2 AND round=?3", params![id, role, i(&t, "round")], |r| r.get(0))?)
}

fn merge_lr(t: &Value, add: Value) -> String {
    let mut lr: Value = serde_json::from_str(&s(t, "last_review")).unwrap_or(json!({}));
    if !lr.is_object() { lr = json!({}); }
    for (k, v) in add.as_object().unwrap() { lr[k] = v.clone(); }
    lr.to_string()
}

/// 审查后判定：PASS → 待交付；争议 / 超轮次 → 找主人；否则进入下一轮修复。
pub fn evaluate(c: &Connection, id: i64) -> Result<()> {
    let t = get_task(c, id)?;
    let lr: Value = serde_json::from_str(&s(&t, "last_review")).unwrap_or(json!({}));
    let (pass, why) = review::judge(c, &t, lr["parsed"].as_bool().unwrap_or(false),
        lr["complete"].as_bool().unwrap_or(false), lr["validation_ok"].as_bool().unwrap_or(false))?;
    set(c, id, &[("pass", json!(pass))])?;
    if s(&t, "formation") == "review_only" {
        set(c, id, &[("step", json!("done"))])?;
        let n: i64 = c.query_row("SELECT COUNT(*) FROM findings WHERE task_id=?1", [id], |r| r.get(0))?;
        return status(c, id, "reviewed", &if pass { format!("PASS（{n} 条问题均不阻塞）") } else { format!("不通过：{}", why.join("；")) });
    }
    if pass {
        set(c, id, &[("step", json!("done"))])?;
        return status(c, id, "ready", "PASS：问题全部关闭、验证通过，等你接受或丢弃");
    }
    let disputed = db::rows(c, "SELECT * FROM findings WHERE task_id=?1 AND status='disputed'", &[&id])?;
    if !disputed.is_empty() {
        for f in &disputed {
            let exists: i64 = c.query_row("SELECT COUNT(*) FROM decisions WHERE task_id=?1 AND finding_id=?2 AND status='open'", params![id, i(f, "id")], |r| r.get(0))?;
            if exists == 0 {
                c.execute("INSERT INTO decisions(task_id,finding_id,kind,question,options,created_at) VALUES (?1,?2,'dispute',?3,?4,?5)",
                    params![id, i(f, "id"), format!("F{} {}：{}", i(f, "seq"), s(f, "severity"), s(f, "claim")),
                            json!(["采纳审者", "采纳作者", "豁免"]).to_string(), util::now()])?;
                let did = c.last_insert_rowid();
                c.execute("INSERT INTO outbox(task_id,text,options,decision_id,created_at) VALUES (?1,?2,?3,?4,?5)",
                    params![id, format!("任务 #{id} 争议 F{}：{} [D{did}v1]", i(f, "seq"), s(f, "claim")), "采纳审者|采纳作者|豁免", did, util::now()])?;
            }
        }
        set(c, id, &[("step", json!("decide"))])?;
        return status(c, id, "needs_decision", &format!("{} 条争议等你裁决", disputed.len()));
    }
    if i(&t, "round") >= i(&t, "max_rounds") {
        c.execute("INSERT INTO decisions(task_id,kind,question,options,created_at) VALUES (?1,'rounds',?2,?3,?4)",
            params![id, format!("已到 {} 轮上限仍未通过：{}", i(&t, "max_rounds"), why.join("；")), json!(["再来一轮", "停下"]).to_string(), util::now()])?;
        let did = c.last_insert_rowid();
        c.execute("INSERT INTO outbox(task_id,text,options,decision_id,created_at) VALUES (?1,?2,?3,?4,?5)",
            params![id, format!("任务 #{id} 到轮次上限：{} [D{did}v1]", why.join("；")), "再来一轮|停下", did, util::now()])?;
        set(c, id, &[("step", json!("decide"))])?;
        return status(c, id, "needs_decision", &format!("到轮次上限：{}", why.join("；")));
    }
    let lr_parsed = lr["parsed"].as_bool().unwrap_or(false);
    if !lr_parsed {
        return status(c, id, "failed", "审查输出两次都不符合协议");
    }
    set(c, id, &[("round", json!(i(&t, "round") + 1)), ("step", json!("author"))])?;
    db::event(c, id, "round", &format!("未通过（{}），进入第 {} 轮修复", why.join("；"), i(&t, "round") + 1))?;
    Ok(())
}

/// 主人裁决。version 用于防止过期卡片生效。
pub fn decide(c: &Connection, decision_id: i64, answer: &str, by: &str, version: Option<i64>) -> Result<String> {
    let d = db::row(c, "SELECT * FROM decisions WHERE id=?1", &[&decision_id])?.ok_or_else(|| anyhow!("决策 {decision_id} 不存在"))?;
    if s(&d, "status") != "open" { return Ok(format!("已失效：这个决策已经由{}答复为「{}」", s(&d, "answered_by"), s(&d, "answer"))); }
    if let Some(v) = version { if v != i(&d, "version") { return Ok("已失效：卡片版本过期".into()); } }
    let opts: Vec<String> = serde_json::from_str(&s(&d, "options")).unwrap_or_default();
    if !opts.iter().any(|o| o == answer) { bail!("答案必须是：{}", opts.join(" / ")); }
    let n = c.execute("UPDATE decisions SET status='answered', answer=?1, answered_by=?2, answered_at=?3 WHERE id=?4 AND status='open'",
        params![answer, by, util::now(), decision_id])?;
    if n == 0 { return Ok("已失效：别处已先答复".into()); }
    c.execute("UPDATE outbox SET sent_at=COALESCE(sent_at, ?1) WHERE decision_id=?2", params![util::now(), decision_id])?;
    let tid = i(&d, "task_id");
    if s(&d, "kind") == "dispute" {
        let fid = i(&d, "finding_id");
        let (st, act) = match answer { "采纳审者" => ("open", "owner_upheld"), "采纳作者" => ("closed", "owner_closed"), _ => ("waived", "owner_waived") };
        c.execute("UPDATE findings SET status=?1 WHERE id=?2", params![st, fid])?;
        let h: String = c.query_row("SELECT history FROM findings WHERE id=?1", [fid], |r| r.get(0))?;
        let mut arr: Vec<Value> = serde_json::from_str(&h).unwrap_or_default();
        arr.push(json!({"by": by, "action": act, "note": answer}));
        c.execute("UPDATE findings SET history=?1 WHERE id=?2", params![serde_json::to_string(&arr)?, fid])?;
    }
    db::event(c, tid, "decision", &format!("{by} 裁决：{} → {answer}", s(&d, "question")))?;
    let open: i64 = c.query_row("SELECT COUNT(*) FROM decisions WHERE task_id=?1 AND status='open'", [tid], |r| r.get(0))?;
    if open > 0 { return Ok(format!("已记录，还有 {open} 个决定待做")); }
    let t = get_task(c, tid)?;
    if s(&d, "kind") == "rounds" && answer == "停下" {
        status(c, tid, "stopped", "主人决定停下")?;
        return Ok("已停下".into());
    }
    if s(&d, "kind") == "rounds" {
        set(c, tid, &[("max_rounds", json!(i(&t, "max_rounds") + 1))])?;
    }
    // 重新判定：裁决后可能已经全部关闭
    let lr: Value = serde_json::from_str(&s(&t, "last_review")).unwrap_or(json!({}));
    let (pass, _) = review::judge(c, &t, lr["parsed"].as_bool().unwrap_or(false), lr["complete"].as_bool().unwrap_or(false), lr["validation_ok"].as_bool().unwrap_or(false))?;
    if pass {
        set(c, tid, &[("pass", json!(true)), ("step", json!("done"))])?;
        status(c, tid, "ready", "裁决后全部关闭，PASS")?;
        return Ok("已裁决，任务通过，等你接受".into());
    }
    set(c, tid, &[("round", json!(i(&t, "round") + 1)), ("step", json!("author"))])?;
    status(c, tid, "running", "按裁决继续修复")?;
    Ok("已裁决，继续下一轮".into())
}

pub fn stop(c: &Connection, id: i64) -> Result<()> {
    let t = get_task(c, id)?;
    if let Some(r) = db::row(c, "SELECT * FROM runs WHERE id=?1 AND status='running'", &[&i(&t, "cur_run")])? {
        runner::kill_tree(i(&r, "pid"));
        c.execute("UPDATE runs SET status='cancelled', ended_at=?1 WHERE id=?2", params![util::now(), i(&r, "id")])?;
    }
    status(c, id, "stopped", "已停止")
}

/// 失败 / 状态未知 / 已停止 后，由主人决定重跑当前这一步（不会自动重跑）。
pub fn retry(c: &Connection, id: i64) -> Result<()> {
    let t = get_task(c, id)?;
    if !["failed", "unknown", "stopped"].contains(&s(&t, "status").as_str()) { bail!("只有失败 / 状态未知 / 已停止的任务能重跑"); }
    let st = s(&t, "step");
    let back = st.trim_end_matches("_wait").to_string();
    let back = if back == "decide" || back == "done" { "author".to_string() } else { back };
    set(c, id, &[("step", json!(back))])?;
    status(c, id, "running", "主人要求重跑")
}

pub fn accept(c: &Connection, id: i64, mode: &str) -> Result<String> {
    let t = get_task(c, id)?;
    if s(&t, "formation") == "review_only" { bail!("只读审查没有可交付的改动"); }
    if s(&t, "status") != "ready" { bail!("任务不在「待交付」状态（当前：{}）", s(&t, "status")); }
    let repo = repo_of(c, &t)?;
    let branch = s(&t, "branch");
    let proj = get_project(c, i(&t, "project_id"))?;
    let wt = PathBuf::from(s(&t, "worktree"));
    if mode == "merge" {
        let target = s(&proj, "base_branch");
        let cur = git::branch(&repo)?;
        if !target.is_empty() && cur != target { bail!("主工作区当前在 {cur}，目标分支是 {target}：请先切过去，或选「只保留分支」"); }
        if !git::is_clean(&repo)? { bail!("主工作区有未提交改动，先处理再合并，或选「只保留分支」"); }
        git::merge(&repo, &branch, &format!("YOLO ADE 任务 #{id}：{}", s(&t, "title")))?;
        git::worktree_remove(&repo, &wt)?;
        set(c, id, &[("delivery", json!("merged")), ("step", json!("done"))])?;
        status(c, id, "delivered", &format!("已合并到 {cur}"))?;
        Ok(format!("已合并到 {cur}"))
    } else {
        git::worktree_remove(&repo, &wt)?;
        set(c, id, &[("delivery", json!("branch")), ("step", json!("done"))])?;
        status(c, id, "delivered", &format!("已保留分支 {branch}"))?;
        Ok(format!("已保留分支 {branch}"))
    }
}

pub fn discard(c: &Connection, id: i64) -> Result<()> {
    let t = get_task(c, id)?;
    if s(&t, "status") == "running" { stop(c, id)?; }
    let repo = repo_of(c, &t)?;
    if !s(&t, "worktree").is_empty() { git::worktree_remove(&repo, Path::new(&s(&t, "worktree")))?; }
    if !s(&t, "branch").is_empty() { git::branch_delete(&repo, &s(&t, "branch"))?; }
    set(c, id, &[("delivery", json!("discarded")), ("step", json!("done"))])?;
    status(c, id, "discarded", "已丢弃")
}

/// 一次调度循环：推进所有活动中的任务。
pub fn tick(c: &Connection) -> Result<()> {
    let ids: Vec<i64> = db::rows(c, "SELECT id FROM tasks WHERE status IN ('queued','running')", &[])?
        .iter().map(|r| i(r, "id")).collect();
    for id in ids {
        // 一个任务一次 tick 里最多连续推进几步（不等待的步骤）
        for _ in 0..6 {
            match advance(c, id) {
                Ok(true) => continue,
                Ok(false) => break,
                Err(e) => { let _ = db::event(c, id, "error", &e.to_string()); break; }
            }
        }
    }
    Ok(())
}
