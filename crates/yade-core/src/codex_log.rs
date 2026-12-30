//! 读 Codex 的会话记录（~/.codex/sessions/年/月/日/rollout-*.jsonl），让 Codex 的任务也能在页面上看到对话和实时步骤。
//! 记录文件名里没有 ADE 的任务编号：按「工作目录一样、任务开起来之后才建的最早那个」对上，对上一次就记住。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use crate::model::{Activity, Message};
use crate::transcript::{parse_rfc3339_ms, shorten, tail_lines};

const TAIL_BYTES: u64 = 1_500_000;

static FOUND: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

/// 任务 → Codex 记录的对应存在文件里：重启、改标题都不会对错
fn map_file() -> PathBuf {
    crate::store::workspace_root().join("run/codex-sessions.json")
}

fn load(found: &mut Option<HashMap<String, PathBuf>>) -> &mut HashMap<String, PathBuf> {
    found.get_or_insert_with(|| std::fs::read_to_string(map_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

fn save(map: &HashMap<String, PathBuf>) {
    if let Ok(t) = serde_json::to_string(map) {
        let _ = std::fs::write(map_file(), t);
    }
}

/// 刚开的 Codex 任务：等它的记录出来（里面有这次交给它的话），记下对应关系
pub fn bind_new(task: &str, cwd: &str, since_ms: i64, prompt: &str) -> Option<PathBuf> {
    // 交给它的话里挑一段不带引号、换行的，用来认记录
    let needle: String = prompt.lines().rev().find(|l| l.chars().count() >= 12 && !l.contains(['"', '\\'])).map(|l| l.chars().take(30).collect()).unwrap_or_default();
    if needle.is_empty() {
        return None;
    }
    let mut found = FOUND.lock().unwrap();
    let map = load(&mut found);
    let taken: Vec<PathBuf> = map.values().cloned().collect();
    let p = candidates(cwd, since_ms).into_iter().map(|(_, f)| f).find(|f| !taken.contains(f) && mentions(f, &needle))?;
    map.insert(task.to_string(), p.clone());
    save(map);
    Some(p)
}

/// 这个目录里、这个时间之后开的 Codex 记录，按开始时间排
fn candidates(cwd: &str, since_ms: i64) -> Vec<(i64, PathBuf)> {
    let root = crate::home().join(".codex/sessions");
    let mut days: Vec<PathBuf> = vec![];
    'outer: for y in dirs_desc(&root) {
        for m in dirs_desc(&y) {
            for d in dirs_desc(&m) {
                days.push(d);
                if days.len() >= 3 {
                    break 'outer;
                }
            }
        }
    }
    let mut cands = vec![];
    for day in days {
        for f in std::fs::read_dir(&day).into_iter().flatten().flatten().map(|e| e.path()) {
            let fresh = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|d| d.as_millis() as i64 >= since_ms - 60_000);
            if !fresh || f.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some((meta_cwd, at)) = session_meta(&f) {
                if meta_cwd == cwd && at >= since_ms - 10_000 {
                    cands.push((at, f));
                }
            }
        }
    }
    cands.sort();
    cands
}

/// 另一台同步过来的对应关系：内存里那份一起改，不然下次存的时候把它盖掉
pub fn remember(task: &str, file: PathBuf) {
    let mut found = FOUND.lock().unwrap();
    let map = load(&mut found);
    map.insert(task.to_string(), file);
    save(map);
}

/// 已经记下的这个任务的 Codex 记录（不去找，便宜）
pub fn known(task: &str) -> Option<PathBuf> {
    let mut found = FOUND.lock().unwrap();
    load(&mut found).get(task).cloned()
}

/// 这个任务对应的 Codex 记录。先查记下的对应关系；没记过（以前开的）就按目录、时间和标题对，对上了也记下来
pub fn find(task: &str, cwd: &str, since_ms: i64, title: &str) -> Option<PathBuf> {
    let mut found = FOUND.lock().unwrap();
    let map = load(&mut found);
    if let Some(p) = map.get(task) {
        if session_meta(p).is_some() {
            return Some(p.clone());
        }
        // 文件没了（被清理 / 挪走）或读不出来：忘掉，重新对（不然一直读旧路径，对话空白、状态卡住）
        map.remove(task);
        save(map);
    }
    let taken: Vec<PathBuf> = map.values().cloned().collect();
    let cands: Vec<(i64, PathBuf)> = candidates(cwd, since_ms).into_iter().filter(|(_, f)| !taken.contains(f)).collect();
    let hint = hint_of(title);
    if let Some((_, p)) = cands.iter().find(|(_, f)| hint.chars().count() >= 6 && mentions(f, &hint)) {
        map.insert(task.to_string(), p.clone());
        save(map);
        return Some(p.clone());
    }
    // 标题对不上：只有一份候选就用它（刚开 2 分钟内先不记下来，等 bind_new 按交给它的话认）；
    // 好几份的：刚开的先不认（同目录同时开两个时，先出来的那份不一定是它的），开了一阵的先用最早那份，但不记下来，之后还能改
    let young = crate::now_ms() - since_ms < 120_000;
    match cands.as_slice() {
        [] => None,
        [(_, p)] => {
            if !young {
                map.insert(task.to_string(), p.clone());
                save(map);
            }
            Some(p.clone())
        }
        _ if young => None,
        [(_, p), ..] => Some(p.clone()),
    }
}

/// 标题里能拿来对内容的一小段：去掉「评审：」和开头「你是…。」这类套话，取前 20 个字
fn hint_of(title: &str) -> String {
    let t = title.split_once('：').filter(|(r, _)| r.chars().count() <= 8).map_or(title, |(_, t)| t);
    let t = crate::transcript::strip_brief(t);
    t.trim_end_matches('…').chars().take_while(|c| !matches!(c, '"' | '\\' | '\n')).take(20).collect()
}

/// 记录开头一段里有没有这句话
fn mentions(f: &Path, hint: &str) -> bool {
    use std::io::Read;
    let mut buf = vec![];
    std::fs::File::open(f).and_then(|x| x.take(3_000_000).read_to_end(&mut buf)).is_ok() && String::from_utf8_lossy(&buf).contains(hint)
}

fn dirs_desc(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    v.sort();
    v.reverse();
    v
}

/// 第一行 session_meta 里的工作目录和开始时间
fn session_meta(f: &Path) -> Option<(String, i64)> {
    use std::io::BufRead;
    let line = std::io::BufReader::new(std::fs::File::open(f).ok()?).lines().next()?.ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    let p = v.get("payload")?;
    // Codex 自己开的小会话（「自动」权限模式下审命令的 guardian 等）不是哪个任务的记录
    if p.get("parent_thread_id").is_some() || p.get("thread_source").and_then(Value::as_str).is_some_and(|s| s != "user") {
        return None;
    }
    Some((p.get("cwd")?.as_str()?.to_string(), p.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms)?))
}

/// codex resume 要用的会话编号（session_meta 里的 id）
pub fn session_id(f: &Path) -> Option<String> {
    use std::io::BufRead;
    let line = std::io::BufReader::new(std::fs::File::open(f).ok()?).lines().next()?.ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    v.pointer("/payload/id").and_then(Value::as_str).map(str::to_string)
}

/// Codex 自己塞进对话的那几种（AGENTS.md、环境、图片标签…），不是用户的话。
/// 只认这些固定格式：用户自己发的「# 评审稿」「<template …>」照样是用户的话
fn codex_injected(t: &str) -> bool {
    if t.starts_with("# AGENTS.md instructions") || t.starts_with("<INSTRUCTIONS>") || t.starts_with("<no retained transcript delta") || t.starts_with("<image") || t.starts_with("</image>") {
        return true;
    }
    // <environment_context>、<turn_aborted>、<guardian_context_omission>…：小写加下划线、紧跟「>」的标签
    t.strip_prefix('<').and_then(|r| r.split_once('>')).is_some_and(|(tag, _)| !tag.is_empty() && tag.contains('_') && tag.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
}

/// ADE 放在问题前面的说明不算用户的话：只留「用户的需求：」「要做的事：」后面那段
fn user_words(t: &str) -> Option<String> {
    let t = t.trim();
    if codex_injected(t) {
        return None;
    }
    let t = ["User request:\n", "Your task:\n", "用户的需求：\n", "要做的事：\n"].iter().find_map(|m| t.split_once(m).map(|(_, r)| r)).unwrap_or(t);
    let owned = crate::transcript::own_words(t);
    let t = owned.as_str();
    Some(t.trim().to_string()).filter(|t| !t.is_empty())
}

/// 一次工具调用写成一步：运行 xxx、修改文件、问你：xxx
fn call_id(p: &Value) -> &str {
    p.get("call_id").and_then(Value::as_str).unwrap_or("")
}

fn step_of(p: &Value, at: i64) -> Option<crate::model::Step> {
    // 标题里已经是命令了，放不下的才另外放全的
    let full = command(p);
    let cmd = full.as_deref().filter(|c| c.chars().count() > 100 || c.contains('\n'));
    let id = full.as_ref().map(|_| call_id(p).to_string()).filter(|i| !i.is_empty());
    describe(p).map(|text| crate::model::Step { text, at, cmd: cmd.and_then(crate::model::clip_cmd), id, done: None, ..Default::default() })
}

/// 这一步跑的命令原文：直接跑的、写在小脚本（exec）里的都认
fn command(p: &Value) -> Option<String> {
    let args: Value = p.get("arguments").and_then(Value::as_str).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
    match p.get("name").and_then(Value::as_str)? {
        "exec_command" => args.get("cmd").and_then(Value::as_str).map(str::to_string),
        "shell" => args.get("command").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        "exec" => p.get("input").and_then(Value::as_str).filter(|i| i.contains("tools.exec_command")).map(|i| script_arg(i, "cmd").filter(|c| !c.trim().is_empty()).unwrap_or_else(|| i.trim().to_string())),
        _ => None,
    }
}

/// 一条记录里的全文：命令，或者（out）命令的输出
pub(crate) fn text_of(p: &Value, out: bool) -> Option<String> {
    let kind = p.get("type").and_then(Value::as_str)?;
    match (out, kind.ends_with("_output")) {
        (true, true) => Some(output(p)).map(|o| o.split_once("Output:\n").map_or(o.clone(), |(_, r)| r.to_string())),
        (false, false) => command(p),
        _ => None,
    }
}

fn output(p: &Value) -> String {
    match p.get("output") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// 脚本里 key:"…" / key:'…' / key:`…` 的值（Codex 三种引号都用），转义还原
fn script_arg(input: &str, key: &str) -> Option<String> {
    let mut rest = input;
    while let Some(i) = rest.find(&format!("{key}:")) {
        rest = &rest[i + key.len() + 1..];
        let r = rest.trim_start();
        let Some(q) = r.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else { continue };
        let (mut out, mut it) = (String::new(), r[1..].chars());
        while let Some(c) = it.next() {
            match c {
                '\\' => match it.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => {}
                    Some('\n') => {}
                    Some(x @ ('"' | '\'' | '`' | '\\' | '$' | '/')) => out.push(x),
                    Some(x) => out.extend(['\\', x]),
                    None => {}
                },
                c if c == q => break,
                c => out.push(c),
            }
        }
        return Some(out);
    }
    None
}

fn describe(p: &Value) -> Option<String> {
    let name = p.get("name").and_then(Value::as_str)?;
    let args: Value = p.get("arguments").and_then(Value::as_str).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
    let input = p.get("input").and_then(Value::as_str).unwrap_or("");
    Some(match name {
        "exec_command" => format!("运行 {}", shorten(args.get("cmd").and_then(Value::as_str).unwrap_or(""), 100)),
        "shell" => format!("运行 {}", shorten(&args.get("command").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default(), 100)),
        "apply_patch" => "修改文件".to_string(),
        "update_plan" => "更新计划".to_string(),
        "wait" => "等结果".to_string(),
        "request_user_input" | "request_user_input_async" => format!("问你：{}", shorten(&question_title(&args), 100)),
        // exec 是一小段脚本，里面调 tools.xxx(…)：看它主要调了什么
        "exec" => exec_step(input),
        other => other.replace('_', " "),
    })
}

/// 脚本里第一个 tools.xxx 调用写成一步：搜索 xx、在网页里找 xx、运行 xx、等命令输出
fn exec_step(input: &str) -> String {
    let arg = |key: &str| script_arg(input, key).map(|v| shorten(&v, 100));
    let names: Vec<&str> = input.split("tools.").skip(1).filter_map(|r| r.split_once('(').map(|(n, _)| n)).filter(|n| !n.starts_with("clock")).collect();
    let web = || match (arg("q"), arg("pattern")) {
        (Some(q), _) => format!("搜索 {q}"),
        (None, Some(p)) => format!("在网页里找 {p}"),
        _ if input.contains("open:") || input.contains("ref_id") => "打开网页".to_string(),
        _ => "查网页".to_string(),
    };
    match names.first().copied() {
        _ if names.contains(&"exec_command") => format!("运行 {}", arg("cmd").filter(|c| !c.is_empty()).unwrap_or_else(|| "一段脚本".into())),
        Some(n) if n.starts_with("web") => web(),
        Some("write_stdin") => "等命令输出".to_string(),
        Some(n) => n.replace("__", " ").replace('_', " "),
        None if input.contains("search_query") => web(),
        None if input.contains("store(") || input.contains("load(") => "整理查到的资料".to_string(),
        None if input.contains("clock") => "看时间".to_string(),
        None => "运行脚本".to_string(),
    }
}

/// Codex 用 request_user_input_async 问了你、还没回的问题：(那次调用的编号, [(问题, 选项)])。
/// 这种问法不卡住它（它问完接着干），你下一句话就是回答；问完之后你又说过话，就算回过了
pub fn pending_question(path: &Path) -> Option<(String, Vec<(String, Vec<String>)>)> {
    let mut found: Option<(String, Vec<(String, Vec<String>)>)> = None;
    for line in tail_lines(path, TAIL_BYTES) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(p) = v.get("payload") else { continue };
        match p.get("type").and_then(Value::as_str) {
            Some("function_call") if p.get("name").and_then(Value::as_str) == Some("request_user_input_async") => {
                let args: Value = p.get("arguments").and_then(Value::as_str).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
                let qs: Vec<(String, Vec<String>)> = args
                    .get("questions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|q| {
                        let t = q.get("title").and_then(Value::as_str)?.to_string();
                        let o = q.get("options").and_then(Value::as_array).map(|o| o.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                        Some((t, o))
                    })
                    .collect();
                let id = p.get("call_id").and_then(Value::as_str).unwrap_or("").to_string();
                found = (!qs.is_empty()).then_some((id, qs));
            }
            // 你说了话就算回过了（新版记成 role=user 的 message，旧版是 user_message）；Codex 自己塞的说明、ADE 自动发的进展通知不算
            Some("message") if p.get("role").and_then(Value::as_str) == Some("user") => {
                let text: String = p.get("content").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
                if user_words(&text).is_some_and(|t| !t.trim_start().starts_with("[ADE")) {
                    found = None;
                }
            }
            Some("user_message") if !p.get("message").and_then(Value::as_str).is_some_and(|m| m.trim_start().starts_with("[ADE")) => found = None,
            _ => {}
        }
    }
    found
}

fn question_title(args: &Value) -> String {
    args.pointer("/questions/0/title").and_then(Value::as_str).unwrap_or("").to_string()
}

/// 问你的问题写成一条消息：问题 + 选项，在输入框里回答
fn question_text(args: &Value) -> Option<String> {
    let qs = args.get("questions")?.as_array()?;
    let parts: Vec<String> = qs
        .iter()
        .filter_map(|q| {
            let title = q.get("title").and_then(Value::as_str)?;
            let opts: Vec<String> = q.get("options").and_then(Value::as_array).map(|o| o.iter().filter_map(Value::as_str).enumerate().map(|(i, o)| format!("{}. {o}", i + 1)).collect()).unwrap_or_default();
            Some(format!("**Codex 问你：**{title}\n{}", opts.join("\n")))
        })
        .collect();
    Some(parts.join("\n\n")).filter(|s| !s.is_empty())
}

/// 末尾一段里的消息（最多 limit 条）、最近的步骤和用的模型
pub fn read(path: &Path, limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    static CACHE: crate::transcript::Grown = std::sync::Mutex::new(None);
    crate::transcript::grow_read(&CACHE, path, limit, read_window)
}

fn read_window(path: &Path, window: u64, limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    let mut messages = vec![];
    let mut steps = crate::model::Ran::default();
    let mut model = None;
    for line in tail_lines(path, window) {
        // 压缩那一行带着压缩前的全部历史，几 MB：只看行首认出来，不解析
        let head = &line[..line.floor_char_boundary(200)];
        if head.contains("\"type\":\"compacted\"") {
            let at = head.split_once("\"timestamp\":\"").and_then(|(_, r)| r.split_once('"')).and_then(|(t, _)| parse_rfc3339_ms(t)).unwrap_or(0);
            messages.push(crate::transcript::compact_note(at, None, None));
            continue;
        }
        // 只解析消息、工具调用、模型那几种行；几百 KB 的工具输出不解析
        if !(line.contains("\"response_item\"") || line.contains("\"turn_context\"")) {
            continue;
        }
        // 很大的一行多半带图（用户贴的图、截图）：去掉图片数据再看，用户的话不能因为大就丢了
        let small;
        let line: &str = if line.len() > 262_144 {
            small = crate::transcript::strip_image_data(&line);
            if small.len() > crate::transcript::LINE_MAX {
                continue;
            }
            &small
        } else {
            &line
        };
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).unwrap_or(0);
        let Some(p) = v.get("payload") else { continue };
        if v.get("type").and_then(Value::as_str) == Some("turn_context") {
            model = p.get("model").and_then(Value::as_str).map(str::to_string).or(model);
        }
        if v.get("type").and_then(Value::as_str) != Some("response_item") {
            continue;
        }
        match p.get("type").and_then(Value::as_str) {
            Some("message") => {
                let role = p.get("role").and_then(Value::as_str).unwrap_or("");
                let text: String = p.get("content").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
                match role {
                    "user" => {
                        if let Some(t) = user_words(&text) {
                            steps.new_turn(&mut messages, at);
                            messages.push(Message { role: "user".into(), text: t, at, ..Default::default() });
                        }
                    }
                    "assistant" if !text.trim().is_empty() => messages.push(Message { role: "assistant".into(), text: text.trim().to_string(), at, ..Default::default() }),
                    _ => {}
                }
            }
            Some("function_call") | Some("custom_tool_call") => {
                if matches!(p.get("name").and_then(Value::as_str), Some("request_user_input" | "request_user_input_async")) {
                    let args: Value = p.get("arguments").and_then(Value::as_str).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
                    if let Some(q) = question_text(&args) {
                        messages.push(Message { role: "assistant".into(), text: q, at, ..Default::default() });
                    }
                }
                if let Some(s) = step_of(p, at) {
                    steps.add(&mut messages, call_id(p), s);
                    steps.edited(&mut messages, call_id(p), crate::edits::summary(&crate::edits::of_codex(p)));
                }
            }
            Some("function_call_output") | Some("custom_tool_call_output") => {
                let out = output(p);
                let failed = out.split_once("exited with code ").is_some_and(|(_, r)| !r.starts_with('0')) || out.contains("apply_patch verification failed");
                steps.finish_with(&mut messages, call_id(p), at, out.split_once("Output:\n").map_or(out.as_str(), |(_, o)| o), failed)
            }
            _ => {}
        }
    }
    if messages.len() > limit {
        messages.drain(..messages.len() - limit);
    }
    (messages, crate::model::activity_of(&steps.steps, None), model)
}

/// 当前会话占了多少上下文：最后一个带数的 token_count（last_token_usage.total_tokens / model_context_window）
pub fn context_of(path: &Path) -> Option<crate::model::ContextUse> {
    for bytes in [400_000u64, 4_000_000] {
        for line in tail_lines(path, bytes).iter().rev() {
            if line.len() > 262_144 || !line.contains("\"token_count\"") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let Some(info) = v.pointer("/payload/info").filter(|i| !i.is_null()) else { continue };
            let used = info.pointer("/last_token_usage/total_tokens").and_then(Value::as_u64).unwrap_or(0);
            let window = info.get("model_context_window").and_then(Value::as_u64).unwrap_or(0);
            if used > 0 && window > 0 {
                return Some(crate::model::ContextUse { used, window });
            }
        }
    }
    None
}

/// 这一轮走到哪了
#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Done,
    /// 刚开始、还什么都没写（什么时候开始的）
    Opening(i64),
    Working,
}

/// 开始了这么久还什么都没写：是在压缩上下文，不是在干活（真来了话，几秒内就会写进来）
const OPENING_MS: i64 = 8_000;

/// 这一轮做完了没有：最后一个 task_started 之后有没有 task_complete / turn_aborted
pub fn turn_done(path: &Path) -> bool {
    // 往前多读一次可能要读几十 MB
    static SEEN: crate::transcript::ByLen<Phase> = Mutex::new(None);
    match crate::transcript::by_len(&SEEN, path, phase_read) {
        Phase::Done => true,
        Phase::Opening(at) => crate::now_ms() - at > OPENING_MS,
        Phase::Working => false,
    }
}

fn phase_read(path: &Path) -> Phase {
    // 末尾一段里一个开始 / 结束都没有（这一轮工具输出特别多，把结束那行挤到前面去了）：往前多读，别当成「还在干」
    for bytes in [200_000, 5_000_000, 40_000_000] {
        let mut phase = None;
        for line in tail_lines(path, bytes) {
            if line.contains("\"task_started\"") {
                let at = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms));
                phase = Some(at.map_or(Phase::Working, Phase::Opening));
            } else if line.contains("\"task_complete\"") || line.contains("\"turn_aborted\"") {
                phase = Some(Phase::Done);
            } else if matches!(phase, Some(Phase::Opening(_))) && line.contains("\"response_item\"") {
                phase = Some(Phase::Working);
            }
        }
        if let Some(p) = phase {
            return if resting(path).is_some() { Phase::Done } else { p };
        }
        if std::fs::metadata(path).is_ok_and(|m| m.len() <= bytes) {
            break;
        }
    }
    Phase::Working
}

/// 最后一句用户的话之后：几点开始、做过的步骤（每步带开始时间）
pub fn steps_since_prompt(path: &Path) -> crate::model::Turn {
    // 先看末尾一段；这一轮工具输出多、开头那句话不在末尾里，就往前多读一次（最多 40MB）找到这一轮几点开始的。
    // 开头那句话比末尾这段还早，说明之后没新问题，记下来以后直接用，不用每次都重读
    let mut t = turn_in(path, TAIL_BYTES);
    match t.started {
        // 末尾就有这一轮的开头：以前记的作废（那是上一轮的）
        Some(_) => crate::transcript::forget_start(path),
        None => t.started = crate::transcript::earlier_start(path, || turn_in(path, 40_000_000).started),
    }
    t.ended = t.ended.or_else(|| resting(path));
    t
}

/// ade done / ade ask 回给它的话都这样开头（见 app 的 api_handler）
pub const HANDED: &str = "已交回，";
pub const ASKED: &str = "已经问了，";

/// 活交回了（或问了上面），却没结束这一轮，挂着「等别的 agent」的工具干等（一等一小时）：当它做完了，
/// 不然页面一直转圈、过一会儿还说它卡住了。返回从什么时候开始等的；来了新话、手上在做别的，就不算
fn resting(path: &Path) -> Option<i64> {
    let (mut handed, mut since) = (false, None);
    for line in tail_lines(path, 200_000) {
        if !line.contains("\"response_item\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(p) = v.get("payload") else { continue };
        match p.get("type").and_then(Value::as_str).unwrap_or_default() {
            "function_call_output" | "custom_tool_call_output" => {
                since = None;
                handed |= output(p).lines().any(|l| l.starts_with(HANDED) || l.starts_with(ASKED));
            }
            "function_call" | "custom_tool_call" => {
                let wait = p.get("name").and_then(Value::as_str) == Some("wait_agent");
                since = (handed && wait).then(|| v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).unwrap_or(0));
            }
            "message" if p.get("role").and_then(Value::as_str) == Some("user") => (handed, since) = (false, None),
            _ => {}
        }
    }
    since
}

fn turn_in(path: &Path, bytes: u64) -> crate::model::Turn {
    let mut turn = crate::model::Turn::default();
    let mut ids: std::collections::HashMap<String, usize> = Default::default();
    let mut opened = false;
    for line in tail_lines(path, bytes) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).unwrap_or(0);
        let Some(p) = v.get("payload") else { continue };
        // 一轮的开始、结束（压缩上下文也写开始、结束，中间没有别的：要等写了东西才算又干起来了）
        if v.get("type").and_then(Value::as_str) == Some("event_msg") {
            match p.get("type").and_then(Value::as_str) {
                Some("task_started") => opened = true,
                // 开始之后什么都没写就结束了：压缩完了，上一轮的结束时间不动
                Some("task_complete") | Some("turn_aborted") if std::mem::take(&mut opened) && turn.ended.is_some() => {}
                Some("task_complete") | Some("turn_aborted") => turn.ended = Some(at),
                _ => {}
            }
            continue;
        }
        if v.get("type").and_then(Value::as_str) != Some("response_item") {
            continue;
        }
        if std::mem::take(&mut opened) {
            turn.resume(at);
        }
        match p.get("type").and_then(Value::as_str) {
            Some("message") if p.get("role").and_then(Value::as_str) == Some("user") => {
                let text: String = p.get("content").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("text").and_then(Value::as_str)).collect();
                if user_words(&text).is_some() {
                    turn = crate::model::Turn { started: Some(at), ..Default::default() };
                    ids.clear();
                }
            }
            Some("function_call") | Some("custom_tool_call") => {
                if let Some(s) = step_of(p, at) {
                    ids.insert(call_id(p).to_string(), turn.steps.len());
                    turn.steps.push(s);
                }
            }
            Some("function_call_output") | Some("custom_tool_call_output") => {
                if let Some(s) = ids.remove(call_id(p)).and_then(|i| turn.steps.get_mut(i)) {
                    s.done = Some(at);
                }
            }
            _ => {}
        }
    }
    turn
}

#[cfg(test)]
mod tests {
    #[test]
    fn waiting_after_handing_back_counts_as_done() {
        let f = std::env::temp_dir().join(format!("yade-rest-{}.jsonl", std::process::id()));
        let user = r#"{"timestamp":"2026-12-15T09:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"看一下这段"}]}}"#;
        let start = r#"{"timestamp":"2026-12-15T09:00:00Z","type":"event_msg","payload":{"type":"task_started"}}"#;
        let out = |t: &str| format!(r#"{{"timestamp":"2026-12-15T09:01:00Z","type":"response_item","payload":{{"type":"custom_tool_call_output","call_id":"a","output":[{{"type":"input_text","text":"Script completed"}},{{"type":"input_text","text":"{t}"}}]}}}}"#);
        let wait = r#"{"timestamp":"2026-12-15T09:01:02Z","type":"response_item","payload":{"type":"function_call","name":"wait_agent","namespace":"collaboration","arguments":"{}","call_id":"b"}}"#;
        let over = r#"{"timestamp":"2026-12-15T10:01:02Z","type":"response_item","payload":{"type":"function_call_output","call_id":"b","output":"timed out"}}"#;
        let run = r#"{"timestamp":"2026-12-15T10:01:05Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"ls\"]}","call_id":"c"}}"#;
        let handed = out(&format!("{}结束这一轮", super::HANDED));
        let done = |l: &[&str]| {
            std::fs::write(&f, l.join("\n")).unwrap();
            (super::phase_read(&f) == super::Phase::Done, super::steps_since_prompt(&f).ended.is_some())
        };
        assert_eq!(done(&[start, user, &handed, wait]), (true, true));
        assert_eq!(done(&[start, user, &handed, wait, over, wait]), (true, true), "等完接着等");
        assert_eq!(done(&[start, user, &handed]), (false, false), "刚交回，还在收尾");
        assert_eq!(done(&[start, user, &out("ok"), wait]), (false, false), "没交回，是真在等它派出去的人");
        assert_eq!(done(&[start, user, &handed, wait, over, run]), (false, false), "又接着干了");
        assert_eq!(done(&[start, user, &handed, run, &out("ok"), wait]), (true, true), "交回后收拾了一下再等");
        assert_eq!(done(&[start, user, &handed, wait, user]), (false, false), "来了新话");
        assert_eq!(done(&[start, user, &handed, wait, user, wait]), (false, false), "新活还没交回");
        std::fs::remove_file(&f).ok();
    }

    #[test]
    fn compacting_is_not_working() {
        let f = std::env::temp_dir().join(format!("yade-codex-compact-{}.jsonl", std::process::id()));
        let line = |at: &str, kind: &str, payload: &str| format!(r#"{{"timestamp":"2026-12-15T{at}Z","type":"{kind}","payload":{{{payload}}}}}"#);
        let start = |at: &str| line(at, "event_msg", r#""type":"task_started""#);
        let end = |at: &str| line(at, "event_msg", r#""type":"task_complete""#);
        let user = line("09:00:00", "response_item", r#""type":"message","role":"user","content":[{"type":"input_text","text":"看一下这段"}]"#);
        let see = |l: &[String]| {
            std::fs::write(&f, l.join("\n")).unwrap();
            (super::turn_done(&f), super::steps_since_prompt(&f))
        };
        let used = |t: &crate::model::Turn| t.ended.unwrap() - t.started.unwrap();
        let mut log = vec![start("09:00:00"), user, end("09:00:10"), start("09:50:00")];
        // 只有一个「开始」、好一会儿没下文：在压缩，上一轮的用时不变
        let (done, turn) = see(&log);
        assert!(done && used(&turn) == 10_000);
        log.extend([line("09:50:40", "compacted", ""), end("09:50:40")]);
        assert!(see(&log).0);
        // 被叫醒接着干：在干活，中间停着的不算
        log.extend([start("10:00:00"), line("10:00:01", "response_item", r#""type":"reasoning""#)]);
        let (done, turn) = see(&log);
        assert!(!done && turn.ended.is_none());
        log.push(end("10:00:05"));
        assert_eq!(used(&see(&log).1), 14_000);
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn async_question_until_user_replies() {
        let dir = std::env::temp_dir().join(format!("yade-ask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let ask = r#"{"timestamp":"2026-12-19T13:35:34.983Z","type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"c1","arguments":"{\"questions\":[{\"title\":\"用哪个渠道发？\",\"options\":[\"邮件 App\",\"SMTP\"]}]}"}}"#;
        std::fs::write(&p, format!("{ask}\n")).unwrap();
        let q = super::pending_question(&p).unwrap();
        assert_eq!((q.0.as_str(), q.1[0].0.as_str(), q.1[0].1.len()), ("c1", "用哪个渠道发？", 2));
        let note = r#"{"timestamp":"2026-12-19T13:36:00Z","type":"event_msg","payload":{"type":"user_message","message":"[ADE · 子任务进展] 研发交回了"}}"#;
        std::fs::write(&p, format!("{ask}\n{note}\n")).unwrap();
        assert!(super::pending_question(&p).is_some());
        let reply = r#"{"timestamp":"2026-12-19T13:37:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"用 SMTP"}]}}"#;
        std::fs::write(&p, format!("{ask}\n{note}\n{reply}\n")).unwrap();
        assert!(super::pending_question(&p).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_user_words_that_look_like_markup() {
        assert!(super::codex_injected("# AGENTS.md instructions for /x\n…"));
        assert!(super::codex_injected("<environment_context>\n  <cwd>/x</cwd>"));
        assert!(super::codex_injected("<turn_aborted>\nThe user interrupted"));
        assert!(!super::codex_injected("# 需求变更\n把支付按钮移到首页"));
        assert!(!super::codex_injected("<div class=\"header\">这个地方改成蓝色</div>"));
        assert!(!super::codex_injected("<template v-if=\"simResult\">"));
        assert!(!super::codex_injected("<pasted_content id=\"x\">日志</pasted_content>"));
    }

    use super::*;

    #[test]
    fn reads_codex_rollout() {
        let dir = std::env::temp_dir().join(format!("codexlog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("rollout.jsonl");
        let lines = [
            r#"{"timestamp":"2026-12-15T09:43:20.923Z","type":"session_meta","payload":{"id":"01a2-x","cwd":"/w","timestamp":"2026-12-15T09:43:20.853Z"}}"#,
            r#"{"timestamp":"2026-12-15T09:43:22.000Z","type":"turn_context","payload":{"model":"gpt-6.3-astra"}}"#,
            r##"{"timestamp":"2026-12-15T09:43:22.419Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md instructions\n…"}]}}"##,
            r#"{"timestamp":"2026-12-15T09:43:22.420Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"你是主 agent……\n\n用户的需求：\n做个吃豆人"}]}}"#,
            r#"{"timestamp":"2026-12-15T09:43:27.065Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"我先确认目标市场。"}]}}"#,
            r#"{"timestamp":"2026-12-15T09:43:33.446Z","type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","arguments":"{\"questions\":[{\"title\":\"首发市场？\",\"options\":[\"美国\",\"国内\"]}]}"}}"#,
            r#"{"timestamp":"2026-12-15T09:43:38.222Z","type":"response_item","payload":{"type":"custom_tool_call","name":"exec","input":"text(await tools.exec_command({cmd:\"pwd && ade roles\", max_output_tokens:1600}))"}}"#,
        ];
        std::fs::write(&f, lines.join("\n")).unwrap();
        let (m, a, model) = read(&f, 10);
        let texts: Vec<&str> = m.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(texts, vec!["做个吃豆人", "我先确认目标市场。", "**Codex 问你：**首发市场？\n1. 美国\n2. 国内"]);
        assert_eq!(model.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(a.doing.as_deref(), Some("运行 pwd && ade roles"));
        let turn = steps_since_prompt(&f);
        assert_eq!(turn.started, Some(1_797_327_802_420));
        assert_eq!(turn.steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), vec!["问你：首发市场？", "运行 pwd && ade roles"]);
        assert_eq!(turn.steps[1].at, 1_797_327_818_222);
        assert_eq!(exec_step(r#"const r=await tools.web__run({search_query:[{q:"Atari maze chase"}]})"#), "搜索 Atari maze chase");
        assert_eq!(exec_step(r#"text(await tools.clock__curr_time({}));text(load("reward"))"#), "整理查到的资料");
        assert_eq!(exec_step("text(await tools.exec_command({cmd:'pwd && ls -la'}))"), "运行 pwd && ls -la");
        assert_eq!(exec_step("store(\"web\",`async (a)=>{let r=await tools.web__run(a)}`);await eval(load('web'))({search_query:[{q:'site:peraturan.go.id hak cipta'}]})"), "搜索 site:peraturan.go.id hak cipta");
        assert_eq!(exec_step("text(await tools.write_stdin({session_id:1}));text(await tools.exec_command({cmd:`date`}))"), "运行 date");
        assert_eq!(session_meta(&f), Some(("/w".to_string(), 1_797_327_800_853)));
        assert_eq!(session_id(&f).as_deref(), Some("01a2-x"));
        assert!(!turn_done(&f));
        std::fs::write(&f, format!("{}\n{}", lines.join("\n"), r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#)).unwrap();
        assert!(turn_done(&f));
        std::fs::remove_dir_all(dir).ok();
    }
}

