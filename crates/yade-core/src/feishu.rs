//! 飞书入口（一期）：现有的 uno-relay 消息处理进程把消息交给 `yade feishu ingest`。
//! 固定规则优先：卡片答复 → 明确命令（新任务 / #12 … / 状态 #12 / @角色 …），都不匹配就返回 handled=false，
//! 由调用方按普通问答处理。模型不参与授权判断：只有主人发的消息能建任务、拍板。
use crate::db::{self, i, s};
use crate::{engine, rpc, util};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

fn done(c: &Connection, mid: &str, task: Option<i64>, reply: &str) -> Result<Value> {
    if !mid.is_empty() {
        c.execute("INSERT OR IGNORE INTO feishu_msgs(message_id,task_id,reply,ts) VALUES (?1,?2,?3,?4)", params![mid, task, reply, util::now()])?;
    }
    Ok(json!({"handled": true, "reply": reply, "task_id": task}))
}

fn task_line(t: &Value) -> String {
    format!("#{} {} · {}{}", i(t, "id"), s(t, "title"), status_cn(&s(t, "status")),
        if s(t, "status_note").is_empty() { String::new() } else { format!("（{}）", s(t, "status_note")) })
}

pub fn status_cn(st: &str) -> &str {
    match st { "queued" => "排队", "running" => "进行中", "needs_decision" => "待你拍板", "ready" => "待交付", "failed" => "失败",
        "unknown" => "状态未知", "stopped" => "已停止", "delivered" => "已交付", "discarded" => "已丢弃", "reviewed" => "审查完成", x => x }
}

pub fn ingest(c: &Connection, p: &Value) -> Result<Value> {
    let mid = s(p, "message_id");
    if !mid.is_empty() {
        if let Some(prev) = db::row(c, "SELECT * FROM feishu_msgs WHERE message_id=?1", &[&mid])? {
            return Ok(json!({"handled": true, "duplicate": true, "reply": s(&prev, "reply"), "task_id": prev.get("task_id")}));
        }
    }
    let from_owner = p.get("from_owner").and_then(|x| x.as_bool()).unwrap_or(false);
    let mut text = s(p, "content").trim().to_string();
    if !from_owner {
        // 同事的消息不在这里建任务、不拍板：沿用 bot-listen 的权限规则处理
        return Ok(json!({"handled": false, "reason": "非主人消息，按 bot-listen 规则处理"}));
    }

    // 1) 卡片答复：「选择：采纳审者（回答你的请示「… [D12v1]」；原消息 om_…）」
    if let Some(rest) = text.strip_prefix("选择：").or_else(|| text.strip_prefix("选择:")) {
        let answer: String = rest.chars().take_while(|ch| *ch != '（' && *ch != '(').collect::<String>().trim().to_string();
        if let Some((did, ver)) = parse_decision_tag(&text) {
            let r = engine::decide(c, did, &answer, "主人（飞书）", Some(ver))?;
            let tid = db::row(c, "SELECT task_id FROM decisions WHERE id=?1", &[&did])?.map(|d| i(&d, "task_id"));
            return done(c, &mid, tid, &r);
        }
        return Ok(json!({"handled": false, "reason": "选择卡片里没有决策编号"}));
    }

    // 去掉开头 @分身 之类的称呼（但保留 @角色）
    let member_names: Vec<String> = db::rows(c, "SELECT DISTINCT name FROM members", &[])?.iter().map(|m| s(m, "name")).collect();
    if text.starts_with('@') {
        let first: String = text[1..].chars().take_while(|ch| !ch.is_whitespace()).collect();
        if !member_names.contains(&first) {
            text = text[1 + first.len()..].trim().to_string();
        }
    }

    // 2) 状态 / 列表
    if text == "任务" || text == "列表" || text == "状态" {
        let ts = db::rows(c, "SELECT * FROM tasks WHERE status NOT IN ('delivered','discarded') ORDER BY needs_me DESC, updated_at DESC LIMIT 10", &[])?;
        let body = if ts.is_empty() { "没有进行中的任务".to_string() } else { ts.iter().map(task_line).collect::<Vec<_>>().join("\n") };
        return done(c, &mid, None, &body);
    }
    if let Some(n) = text.strip_prefix("状态").map(|x| x.trim().trim_start_matches('#').to_string()) {
        if let Ok(id) = n.parse::<i64>() {
            let t = engine::get_task(c, id)?;
            let open: i64 = c.query_row("SELECT COUNT(*) FROM findings WHERE task_id=?1 AND status IN ('open','claimed_fixed','rebutted','disputed')", [id], |r| r.get(0))?;
            return done(c, &mid, Some(id), &format!("{}\n第 {} 轮 · 未关闭问题 {open} 条", task_line(&t), i(&t, "round")));
        }
    }

    // 3) 新任务
    for pre in ["新任务：", "新任务:", "新任务 "] {
        if let Some(goal) = text.strip_prefix(pre) {
            let t = rpc::create_task(c, &json!({"goal": goal.trim(), "source": "feishu", "source_ref": mid}))?;
            return done(c, &mid, Some(i(&t, "id")), &format!("已接，任务 #{}（写+审：{}）。有结果或要你拍板时再找你。", i(&t, "id"), s(&t, "title")));
        }
    }

    // 4) #12 …：在任务上操作
    if let Some(rest) = text.strip_prefix('#') {
        let num: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if let Ok(id) = num.parse::<i64>() {
            let cmd = rest[num.len()..].trim().to_string();
            engine::get_task(c, id)?;
            let reply = match cmd.as_str() {
                "" | "状态" => task_line(&engine::get_task(c, id)?),
                "停止" | "停" => { engine::stop(c, id)?; format!("任务 #{id} 已停止") }
                "重跑" => { engine::retry(c, id)?; format!("任务 #{id} 重跑当前步骤") }
                "接受" | "保留分支" => engine::accept(c, id, "branch")?,
                "合并" => engine::accept(c, id, "merge")?,
                "丢弃" => { engine::discard(c, id)?; format!("任务 #{id} 已丢弃") }
                other => {
                    let ds = db::rows(c, "SELECT * FROM decisions WHERE task_id=?1 AND status='open' ORDER BY id", &[&id])?;
                    let hit = ds.iter().find(|d| s(d, "options").contains(&format!("\"{other}\"")));
                    match hit {
                        Some(d) => engine::decide(c, i(d, "id"), other, "主人（飞书）", None)?,
                        None => {
                            db::event(c, id, "note", &format!("主人（飞书）：{other}"))?;
                            format!("已记到任务 #{id}（下一轮会带给执行者）")
                        }
                    }
                }
            };
            return done(c, &mid, Some(id), &reply);
        }
    }

    // 5) @角色 …：直接派给这个成员
    if let Some(rest) = text.strip_prefix('@') {
        let name: String = rest.chars().take_while(|ch| !ch.is_whitespace()).collect();
        let goal = rest[name.len()..].trim();
        if member_names.contains(&name) && !goal.is_empty() {
            let m = db::row(c, "SELECT * FROM members WHERE name=?1 ORDER BY id DESC LIMIT 1", &[&name])?.unwrap();
            let (form, key) = if i(&m, "can_write") == 1 { ("solo", "author") } else { ("review_only", "reviewer") };
            let t = rpc::create_task(c, &json!({"goal": goal, "project_id": i(&m, "project_id"), "formation": form, key: i(&m, "id"),
                "kind": if s(&m, "role") == "art" { "image" } else { "code" }, "source": "feishu", "source_ref": mid}))?;
            return done(c, &mid, Some(i(&t, "id")), &format!("[{name}] 已接，任务 #{}，做完发你。", i(&t, "id")));
        }
    }
    Ok(json!({"handled": false, "reason": "不是 ADE 命令"}))
}

/// 从请示文本里取 [D12v1]。
pub fn parse_decision_tag(text: &str) -> Option<(i64, i64)> {
    let st = text.find("[D")?;
    let rest = &text[st + 2..];
    let end = rest.find(']')?;
    let inner = &rest[..end];
    let (d, v) = inner.split_once('v')?;
    Some((d.parse().ok()?, v.parse().ok()?))
}
