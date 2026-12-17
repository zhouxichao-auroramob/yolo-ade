//! 交叉审协议：提示词、结构化输出解析、问题账本更新、PASS 判定。
//! 原则：审者只读，作者唯一写入；PASS 由程序计算，模型说 PASS 不算数。
use crate::db::{self, i, oi, s};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub const BLOCKING: [&str; 2] = ["critical", "major"];
/// 这些状态的 critical/major 会挡住 PASS。
pub const UNRESOLVED: [&str; 4] = ["open", "claimed_fixed", "rebutted", "disputed"];

/// 从模型输出里取最后一个 ```json 代码块（或最后一个顶层 {...}）。
pub fn extract_json(out: &str) -> Option<Value> {
    let mut last = None;
    let mut rest = out;
    while let Some(st) = rest.find("```json") {
        let after = &rest[st + 7..];
        if let Some(en) = after.find("```") {
            if let Ok(v) = serde_json::from_str::<Value>(after[..en].trim()) { last = Some(v); }
            rest = &after[en + 3..];
        } else { break; }
    }
    if last.is_some() { return last; }
    // 兜底：从末尾往前找能解析的 {...}
    let bytes: Vec<(usize, char)> = out.char_indices().collect();
    for (idx, ch) in bytes.iter().rev() {
        if *ch == '{' {
            if let Some(end) = out.rfind('}') {
                if end > *idx {
                    if let Ok(v) = serde_json::from_str::<Value>(&out[*idx..=end]) {
                        if v.is_object() { return Some(v); }
                    }
                }
            }
        }
    }
    None
}

pub fn ledger(c: &Connection, task_id: i64) -> Result<Vec<Value>> {
    db::rows(c, "SELECT * FROM findings WHERE task_id=?1 ORDER BY seq", &[&task_id])
}

fn ledger_text(items: &[Value]) -> String {
    if items.is_empty() { return "（空）".into(); }
    items.iter().map(|f| format!("- F{} [{}] {} {}:{} — {}{}",
        i(f, "seq"), s(f, "severity"), s(f, "status"), s(f, "file"), i(f, "line"), s(f, "claim"),
        if s(f, "status") == "rebutted" || s(f, "status") == "claimed_fixed" {
            let h: Vec<Value> = serde_json::from_str(&s(f, "history")).unwrap_or_default();
            h.last().map(|x| format!("（作者：{}）", s(x, "note"))).unwrap_or_default()
        } else { String::new() }
    )).collect::<Vec<_>>().join("\n")
}

pub fn contract_text(contract: &Value) -> String {
    let mut t = String::new();
    if let Some(a) = contract.get("criteria").and_then(|x| x.as_array()) {
        for c in a { t.push_str(&format!("- {}\n", c.as_str().unwrap_or(""))); }
    }
    if let Some(a) = contract.get("validate").and_then(|x| x.as_array()) {
        for c in a { t.push_str(&format!("- 验证命令必须通过：`{}`\n", c.as_str().unwrap_or(""))); }
    }
    if t.is_empty() { "（未写验收清单：以需求描述为准）".into() } else { t }
}

pub fn author_prompt(task: &Value, member_rules: &str, project_rules: &str, open: &[Value], round: i64) -> String {
    let contract: Value = serde_json::from_str(&s(task, "contract")).unwrap_or(json!({}));
    let mut p = format!(
"# 角色\n{member_rules}\n\n# 项目规则\n{project_rules}\n\n# 任务 #{} ：{}\n{}\n\n# 验收清单\n{}\n",
        i(task, "id"), s(task, "title"), s(task, "goal"), contract_text(&contract));
    if round <= 1 || open.is_empty() {
        p.push_str("\n# 要求\n直接在当前目录修改文件完成任务。不要提交 git（系统会自动做快照）。完成后用一两句话说明改了什么。\n");
    } else {
        p.push_str(&format!("\n# 第 {round} 轮：审查者提出的问题（逐条处理）\n{}\n\n", ledger_text(open)));
        p.push_str("# 要求\n对每条问题：要么修复，要么给出证据反驳（不要为了让审查通过而做错误修改）。不要提交 git。\n\
最后输出一个 ```json 代码块：\n```json\n{\"responses\":[{\"id\":\"F1\",\"disposition\":\"fixed|rebut\",\"note\":\"修了什么 / 反驳的证据\"}]}\n```\n");
    }
    p
}

pub fn reviewer_prompt(task: &Value, member_rules: &str, diff: &str, truncated: bool, ledger_items: &[Value], validation: &str, round: i64) -> String {
    let contract: Value = serde_json::from_str(&s(task, "contract")).unwrap_or(json!({}));
    format!(
"# 角色\n{member_rules}\n你是只读审查者：不要修改任何文件，不要运行会改动状态的命令。\n\n\
# 任务 #{} ：{}\n{}\n\n# 验收清单\n{}\n\n# 本轮快照 {}（第 {round} 轮）的改动\n{}{}\n\n# 验证命令结果\n{}\n\n# 历史问题账本\n{}\n\n\
# 输出要求\n\
1. 对账本里每条未关闭的问题，用原 ID 给出 status：closed（已解决，说明依据）或 open（仍存在）。\n\
2. 新问题不带 id。每条必须有 file、line、claim（问题）、evidence（证据：代码片段或推理）、verify（怎么验证）。\n\
3. severity：critical=安全/数据丢失/崩溃；major=核心需求或关键路径失效；minor=不阻塞。风格偏好只能是 minor。\n\
4. complete：是否完整审完全部改动（上下文被截断时必须为 false 并说明）。\n\
最后输出一个 ```json 代码块，且只输出一个：\n\
```json\n{{\"complete\":true,\"summary\":\"一句话结论\",\"findings\":[{{\"id\":\"F1\",\"status\":\"closed\",\"evidence\":\"...\"}},{{\"severity\":\"major\",\"file\":\"src/a.rs\",\"line\":12,\"claim\":\"...\",\"evidence\":\"...\",\"verify\":\"...\"}}]}}\n```\n",
        i(task, "id"), s(task, "title"), s(task, "goal"), contract_text(&contract),
        &s(task, "snapshot_sha").chars().take(10).collect::<String>(),
        diff, if truncated { "\n\n（注意：改动过长已截断，你看到的不是全部，complete 必须为 false）" } else { "" },
        if validation.is_empty() { "（项目没有配置验证命令）" } else { validation },
        ledger_text(ledger_items))
}

fn push_history(c: &Connection, fid: i64, entry: Value) -> Result<()> {
    let h: String = c.query_row("SELECT history FROM findings WHERE id=?1", [fid], |r| r.get(0))?;
    let mut arr: Vec<Value> = serde_json::from_str(&h).unwrap_or_default();
    arr.push(entry);
    c.execute("UPDATE findings SET history=?1 WHERE id=?2", params![serde_json::to_string(&arr)?, fid])?;
    Ok(())
}

fn parse_ref(v: &Value) -> Option<i64> {
    let id = v.get("id")?;
    if let Some(n) = id.as_i64() { return Some(n); }
    id.as_str()?.trim().trim_start_matches(['F', 'f', '#']).parse().ok()
}

/// 应用作者对问题的回应：fixed → claimed_fixed；rebut → rebutted。
pub fn apply_author(c: &Connection, task_id: i64, round: i64, out: &str) -> Result<()> {
    let Some(v) = extract_json(out) else { return Ok(()) };
    for r in v.get("responses").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let Some(seq) = parse_ref(&r) else { continue };
        let Some(f) = db::row(c, "SELECT * FROM findings WHERE task_id=?1 AND seq=?2", &[&task_id, &seq])? else { continue };
        let st = s(&f, "status");
        if !["open", "claimed_fixed", "rebutted"].contains(&st.as_str()) { continue; }
        // 主人已裁定「采纳审者」的问题，作者不能再反驳
        let upheld = s(&f, "history").contains("\"owner_upheld\"");
        let disp = if s(&r, "disposition") == "rebut" && !upheld { "rebutted" } else { "claimed_fixed" };
        c.execute("UPDATE findings SET status=?1 WHERE id=?2", params![disp, i(&f, "id")])?;
        push_history(c, i(&f, "id"), json!({"round":round,"by":"author","action":disp,"note":s(&r,"note")}))?;
    }
    Ok(())
}

pub struct ReviewOutcome { pub parsed: bool, pub complete: bool, pub summary: String, pub new_count: usize }

/// 应用审查结果到账本。程序给新问题分配稳定 ID，并核对引用的文件和行是否存在。
pub fn apply_review(c: &Connection, task: &Value, round: i64, out: &str, repo: &std::path::Path, snap: &str) -> Result<ReviewOutcome> {
    let task_id = i(task, "id");
    let Some(v) = extract_json(out) else {
        return Ok(ReviewOutcome { parsed: false, complete: false, summary: "审查输出无法解析".into(), new_count: 0 });
    };
    let Some(items) = v.get("findings").and_then(|x| x.as_array()).cloned() else {
        return Ok(ReviewOutcome { parsed: false, complete: false, summary: "审查输出缺少 findings".into(), new_count: 0 });
    };
    let complete = v.get("complete").and_then(|x| x.as_bool()).unwrap_or(false);
    let summary = s(&v, "summary");
    let mut seen = std::collections::HashSet::new();
    let mut new_count = 0;
    for it in items {
        if let Some(seq) = parse_ref(&it) {
            let Some(f) = db::row(c, "SELECT * FROM findings WHERE task_id=?1 AND seq=?2", &[&task_id, &seq])? else { continue };
            seen.insert(seq);
            let prev = s(&f, "status");
            if ["closed", "waived"].contains(&prev.as_str()) { continue; }
            let st = s(&it, "status");
            let next = if st == "closed" { "closed" }
                else if prev == "rebutted" { "disputed" }   // 作者反驳、审者坚持 → 争议，交给主人
                else if prev == "disputed" { "disputed" }
                else { "open" };
            c.execute("UPDATE findings SET status=?1 WHERE id=?2", params![next, i(&f, "id")])?;
            push_history(c, i(&f, "id"), json!({"round":round,"by":"reviewer","action":next,"note":s(&it,"evidence")}))?;
            continue;
        }
        let sev = match s(&it, "severity").as_str() { "critical" => "critical", "major" => "major", _ => "minor" };
        let file = s(&it, "file");
        let line = i(&it, "line");
        // 程序核对引用：文件不存在或行号越界 → 待核实，不阻塞也不触发自动修
        let mut verified = match crate::git::line_count_at(repo, snap, &file) {
            Some(n) => line <= 0 || (line as usize) <= n.max(1),
            None => false,
        };
        // 复查轮新提的阻塞问题必须带证据
        if round > 1 && s(&it, "evidence").trim().is_empty() { verified = false; }
        let status = if verified { "open" } else { "unverified" };
        let seq: i64 = c.query_row("SELECT COALESCE(MAX(seq),0)+1 FROM findings WHERE task_id=?1", [task_id], |r| r.get(0))?;
        c.execute("INSERT INTO findings(task_id,seq,severity,status,file,line,claim,evidence,verify,created_round,verified,history)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![task_id, seq, sev, status, file, line, s(&it,"claim"), s(&it,"evidence"), s(&it,"verify"), round, verified as i64,
                    serde_json::to_string(&vec![json!({"round":round,"by":"reviewer","action":status})])?])?;
        new_count += 1;
    }
    // 没被复查覆盖的「作者说已修 / 反驳」保持原状：保守处理，不算关闭
    Ok(ReviewOutcome { parsed: true, complete, summary, new_count })
}

/// 程序判定 PASS。返回 (pass, 原因列表)。
pub fn judge(c: &Connection, task: &Value, outcome_parsed: bool, complete: bool, validation_ok: bool) -> Result<(bool, Vec<String>)> {
    let mut why = vec![];
    if !outcome_parsed { why.push("审查输出不符合协议".into()); }
    if !complete { why.push("审查不完整".into()); }
    if s(task, "snapshot_sha") != s(task, "reviewed_sha") { why.push("快照与审查时不一致".into()); }
    if !validation_ok { why.push("验证命令未全部通过".into()); }
    let tid = i(task, "id");
    for f in ledger(c, tid)? {
        if BLOCKING.contains(&s(&f, "severity").as_str()) && UNRESOLVED.contains(&s(&f, "status").as_str()) {
            why.push(format!("F{} {} 未关闭（{}）", i(&f, "seq"), s(&f, "severity"), s(&f, "status")));
        }
    }
    let _ = oi(task, "id");
    Ok((why.is_empty(), why))
}

pub fn count_status(c: &Connection, task_id: i64, status: &str) -> Result<i64> {
    Ok(c.query_row("SELECT COUNT(*) FROM findings WHERE task_id=?1 AND status=?2 AND severity IN ('critical','major')",
        params![task_id, status], |r| r.get(0))?)
}
