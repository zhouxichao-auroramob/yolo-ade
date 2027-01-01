//! 读 Claude Code 的对话记录（~/.claude/projects/<目录>/<会话>.jsonl）。
//! 记录可能有上 GB，标题只读开头，消息和实时进展只读末尾一段。

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use crate::model::{Activity, Message};

const HEAD_LINES: usize = 400;
const TAIL_BYTES: u64 = 1_500_000;
/// 去掉图片数据后还超过这么长的一行才跳过（以前 256KB 就跳：命令输出长的那一步收不到结果，一直显示「正在跑」）
pub(crate) const LINE_MAX: usize = 8_000_000;

#[derive(Clone, Default)]
pub struct Head {
    pub cwd: Option<String>,
    pub title: Option<String>,
    /// 后台处理进程（claude -p）的记录：sdk-cli
    pub background: bool,
    /// bot-listen 处理进程第一条指令里带的主会话 id
    pub parent: Option<String>,
}

const CONTEXT_MARK: &str = "uno-relay-context/";

/// 开头几百行里找工作目录、第一条真正的用户消息，以及是不是 bot-listen 的后台处理。
pub fn read_head(path: &Path) -> Head {
    let mut head = Head::default();
    let mut first_user_seen = false;
    let Ok(f) = File::open(path) else { return head };
    for line in BufReader::new(f).lines().take(HEAD_LINES).map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if head.cwd.is_none() {
            if let Some(c) = v.get("cwd").and_then(Value::as_str) {
                head.cwd = Some(c.to_string());
                head.background = v.get("entrypoint").and_then(Value::as_str) == Some("sdk-cli");
            }
        }
        if v.get("type").and_then(Value::as_str) == Some("user") {
            let text = user_text(&v);
            if !first_user_seen {
                first_user_seen = true;
                head.parent = text.as_deref().and_then(parent_session);
            }
            if head.title.is_none() {
                head.title = text.filter(|t| is_real_prompt(t)).and_then(|t| clean_title(&t));
            }
        }
        if head.cwd.is_some() && head.title.is_some() && first_user_seen {
            break;
        }
    }
    head
}

/// 从「…/uno-relay-context/<会话 id>.md」里取出主会话 id。
fn parent_session(text: &str) -> Option<String> {
    let rest = &text[text.find(CONTEXT_MARK)? + CONTEXT_MARK.len()..];
    let id: String = rest.chars().take_while(|c| c.is_ascii_hexdigit() || *c == '-').collect();
    (id.len() == 36).then_some(id)
}

/// 标题去掉「[Image #1]」和粘贴进来的文件路径；只剩图片时写「图片消息」。
fn clean_title(t: &str) -> Option<String> {
    let mut lines = t.lines().map(|l| {
        let mut s = l.to_string();
        while let Some(i) = s.find("[Image #") {
            let end = s[i..].find(']').map(|e| i + e + 1).unwrap_or(s.len());
            s.replace_range(i..end, "");
        }
        s.trim().to_string()
    });
    // 跳过粘贴块的标签行（<pasted_content …>）和文件路径
    let pick = lines.find(|l| !l.is_empty() && !l.starts_with('<') && !l.starts_with('/') && !l.starts_with("~/"));
    Some(shorten(pick.as_deref().unwrap_or("图片消息"), 40))
}

/// 末尾一段里的消息（最多 limit 条）和实时进展。
/// 末尾的消息。先读最后 1.5MB；不够 limit 条、文件还更长，就往前多读（×4，最多 64MB）。
/// 读图、截屏的结果一行就上 MB，几张图就能把开头那句话挤出窗口，页面上就只剩空白
pub fn read_tail(path: &Path, limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    static CACHE: Grown = std::sync::Mutex::new(None);
    grow_read(&CACHE, path, limit, read_window)
}

pub(crate) type Tail = (Vec<Message>, Activity, Option<String>);
/// 文件 → (读的时候多大, 读了末尾多少字节, 当时要的条数, 结果)
pub(crate) type Grown = std::sync::Mutex<Option<std::collections::HashMap<std::path::PathBuf, (u64, u64, usize, Tail)>>>;

/// 末尾 limit 条消息：先读最后 1.5MB，不够、文件还更长，就往前多读（×4，最多 64MB）。
/// 记住每个文件上次读到多大才够、读出来的结果：文件没变直接用上次的（几十 MB 的记录不用每次刷新都重读），变了从上次的大小开始读
pub(crate) fn grow_read(cache: &Grown, path: &Path, limit: usize, read: fn(&Path, u64, usize) -> Tail) -> Tail {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    // 文件没变、上次要的条数不比这次少：用上次的，只留末尾 limit 条（先要 1 条、再要 60 条时不能拿那 1 条凑数）
    let mut window = match cache.lock().unwrap().as_ref().and_then(|m| m.get(path)) {
        Some((l, _, n, out)) if *l == len && *n >= limit => {
            let mut out = out.clone();
            let cut = out.0.len().saturating_sub(limit);
            out.0.drain(..cut);
            return out;
        }
        Some((_, w, _, _)) => *w,
        None => TAIL_BYTES,
    };
    loop {
        let out = read(path, window, limit);
        if out.0.len() >= limit || window >= len || window >= 64_000_000 {
            cache.lock().unwrap().get_or_insert_with(Default::default).insert(path.to_path_buf(), (len, window, limit, out.clone()));
            return out;
        }
        window = (window * 4).min(64_000_000);
    }
}

/// 上下文压缩那一处，页面上画成一条分隔线
/// auto：CLI 自己压的（上下文满了，或者闲了快一小时）/ 你或 ADE 叫它压的（/compact）/ 不知道
pub(crate) fn compact_note(at: i64, before: Option<u64>, auto: Option<bool>) -> Message {
    let n = before.map(|t| format!("（压缩前 {}k）", t / 1000)).unwrap_or_default();
    let why = match auto {
        Some(true) => "自动压缩了一次上下文",
        Some(false) => "按 /compact 压缩了一次",
        None => "压缩了一次上下文",
    };
    Message { role: "compact".into(), text: format!("{why}{n}：之前的细节它只记得摘要"), at, ..Default::default() }
}

/// CLI 自己换了型号、还没换回来：记在对话记录里，之后可能隔很远。读过的不再读，只看新写进来的
pub fn swap_of(path: &Path) -> Option<crate::model::ModelSwap> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Seen = HashMap<std::path::PathBuf, (u64, Option<crate::model::ModelSwap>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    const FIRST: u64 = 32_000_000;
    let len = std::fs::metadata(path).ok()?.len();
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let (at, mut now) = g.get_or_insert_with(HashMap::new).get(path).cloned().filter(|(at, _)| *at <= len).unwrap_or((len.saturating_sub(FIRST), None));
    if at < len {
        let mut buf = Vec::new();
        let mut f = File::open(path).ok()?;
        f.seek(SeekFrom::Start(at)).ok()?;
        f.take(len - at).read_to_end(&mut buf).ok()?;
        // 最后半行还没写完：下次再看
        let end = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        for line in String::from_utf8_lossy(&buf[..end]).lines() {
            swap_step(&mut now, line);
        }
        g.get_or_insert_with(HashMap::new).insert(path.to_path_buf(), (at + end as u64, now.clone()));
    }
    now
}

/// 看一行：换走了、换回来了（用户自己 /model，或者又是别的型号在答）
fn swap_step(now: &mut Option<crate::model::ModelSwap>, line: &str) {
    if line.contains("\"model_refusal_fallback\"") {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        // 只重试这一句的不算：整段对话都换了才算
        if v.get("subtype").and_then(Value::as_str) == Some("model_refusal_fallback") && s("scope").as_deref() == Some("session") {
            if let (Some(from), Some(to)) = (s("originalModel"), s("fallbackModel")) {
                *now = Some(crate::model::ModelSwap { from, to, at: timestamp(&v), auto: false });
            }
        }
        return;
    }
    let Some(to) = now.as_ref().map(|s| s.to.clone()) else { return };
    let command = line.contains("<command-name>/model</command-name>");
    if !command && !line.contains("\"model\":\"claude") {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return; // 子 agent 用什么型号跟这段对话没关系
    }
    let typed = command && matches!(v.get("type").and_then(Value::as_str), Some("user" | "system"));
    let by = v.get("message").filter(|_| v.get("type").and_then(Value::as_str) == Some("assistant")).and_then(|m| m.get("model")).and_then(Value::as_str);
    if typed || by.is_some_and(|m| m.starts_with("claude") && m != to) {
        *now = None;
    }
}

/// 当前会话占了多少上下文：最后一次调模型时送进去的 token 数、模型的上下文上限
pub fn context_of(path: &Path, settings_model: Option<&str>, task_model: Option<&str>) -> Option<crate::model::ContextUse> {
    for bytes in [400_000u64, 4_000_000] {
        for line in tail_lines(path, bytes).iter().rev() {
            let boundary = line.len() <= 262_144 && line.contains("compact_boundary");
            if !boundary && (line.len() > 262_144 || !line.contains("\"usage\"") || line.contains("\"isSidechain\":true")) {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            // 压缩完还没再调过模型：再往前就是压缩前的数了，不能当现在的用
            if v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") {
                return None;
            }
            let Some(m) = v.get("message").filter(|m| m.get("model").and_then(Value::as_str) != Some("<synthetic>")) else { continue };
            let Some(u) = m.get("usage") else { continue };
            let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
            let used = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens") + n("output_tokens");
            if used == 0 {
                continue;
            }
            // 上限：现在的 Opus / Sonnet 都是 1M（用 --model claude-opus-5-5 起的也一样，过了 200k 不压缩）；
            // 只有 Haiku 没写 [1m] 的按 200k。以前按「名字带 [1m] 才算 1M」，199k 时显示 100%，其实才 20%
            let name = m.get("model").and_then(Value::as_str).or(task_model).or(settings_model).unwrap_or("");
            let small = name.contains("haiku") && !task_model.or(settings_model).is_some_and(|x| x.contains("[1m]")) && used <= 200_000;
            return Some(crate::model::ContextUse { used, window: if small { 200_000 } else { 1_000_000 } });
        }
    }
    None
}

/// 从第 from 个字节往后，用户说过的话（什么时候、原话）和读到了哪里。记录有几百 MB 的，一行一行过，只解析用户说话的那些
pub fn said_from(path: &Path, from: u64) -> (Vec<(i64, String)>, u64) {
    use std::io::BufRead;
    let Ok(mut f) = File::open(path) else { return (vec![], from) };
    // 比上次还短：文件换过了，从头读
    let mut to = if f.metadata().is_ok_and(|m| m.len() < from) { 0 } else { from };
    if f.seek(SeekFrom::Start(to)).is_err() {
        return (vec![], from);
    }
    let (mut r, mut buf, mut lines) = (std::io::BufReader::with_capacity(1 << 20, f), vec![], vec![]);
    // 最后一行还没写完的留到下次
    while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) && buf.ends_with(b"\n") {
        to += buf.len() as u64;
        if let Ok(l) = std::str::from_utf8(&buf) {
            let mine = l.contains("\"type\":\"user\"") && !l.contains("\"tool_use_id\"") || l.contains("\"type\":\"queued_command\"") || l.contains("\"scheduled_task_fire\"");
            if mine {
                lines.push(if l.len() > 262_144 { strip_image_data(l) } else { l.to_string() });
            }
        }
        buf.clear();
    }
    let said = parse(path, &lines, usize::MAX).0.into_iter().filter(|m| m.role == "user").map(|m| (m.at, m.text)).collect();
    (said, to)
}

fn read_window(path: &Path, window: u64, limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    parse(path, &tail_lines(path, window), limit)
}

fn parse(path: &Path, lines: &[String], limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    let mut messages = Vec::new();
    let mut tools = crate::model::Ran::default();
    let mut said: Option<String> = None;
    let mut model: Option<String> = None;
    // 它最近用 Read 打开的图片：紧跟着 Claude Code 会塞一条「[Image: original …]」的隐藏说明，换成这张图
    let mut last_img: Option<String> = None;
    // 刚有一个定时到点：紧跟着的隐藏消息就是它要做的事
    let mut fired = false;
    for line in lines {
        // 几百 KB 以上的一行多半是带图的：工具结果里的截图，或者用户贴的图。先把图片数据去掉再看，
        // 用户贴图那条消息不能因为大就丢了（以前整行跳过，用户的话就没了）
        let small;
        let line: &str = if line.len() > 262_144 {
            small = strip_image_data(line);
            if small.len() > LINE_MAX {
                continue;
            }
            &small
        } else {
            line
        };
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let at = timestamp(&v);
        for b in result_blocks(&v) {
            let (out, failed) = result_of(b);
            tools.edited(&mut messages, b.get("tool_use_id").and_then(Value::as_str).unwrap_or(""), crate::edits::summary(&crate::edits::of_claude(&v)));
            tools.finish_with(&mut messages, b.get("tool_use_id").and_then(Value::as_str).unwrap_or(""), at, &out, failed);
        }
        if let Some((ask, answer)) = answered(&v) {
            messages.push(Message { role: "assistant".into(), text: ask, at, ..Default::default() });
            messages.push(Message { role: "user".into(), text: answer, at, ..Default::default() });
        }
        if let Some(note) = notice_of(&v) {
            tools.add(&mut messages, "", crate::model::Step { at, done: Some(at), ..note });
        }
        match v.get("type").and_then(Value::as_str) {
            // Claude Code 自己塞的隐藏消息（isMeta）：不是谁说的话。
            // 「[Image: source: 路径]」是用户贴的图（紧跟在用户那句话后面）；只有尺寸说明的是它用 Read 打开的图
            Some("user") if v.get("isMeta").and_then(Value::as_bool) == Some(true) => {
                let raw = raw_text(&v);
                let src: Vec<String> = raw.lines().filter_map(|l| l.trim().strip_prefix("[Image: source: ").and_then(|x| x.strip_suffix(']'))).map(|x| x.trim().to_string()).collect();
                if !src.is_empty() {
                    let mine = messages.last().is_some_and(|m: &Message| m.role == "user" && (at - m.at).abs() < 5_000);
                    // 图直接摆出来了，那句「（贴了一张图）」就不要了
                    if mine {
                        if let Some(m) = messages.last_mut().filter(|m| m.text.ends_with("张图）")) {
                            if let Some(i) = m.text.rfind("（贴了") {
                                m.text = m.text[..i].trim_end().to_string();
                            }
                        }
                    }
                    for p in src {
                        messages.push(Message { role: if mine { "user-image" } else { "image" }.into(), text: p, at, ..Default::default() });
                    }
                // 主代理后来发给子代理的话：外面包了一层英文说明，只留原话
                } else if v.pointer("/origin/kind").and_then(Value::as_str) == Some("coordinator") {
                    let t = unwrap_pasted(raw.trim().trim_start_matches("The coordinator sent a message while you were working:").trim_end().trim_end_matches("Address this before completing your current task."));
                    if !t.is_empty() {
                        messages.push(Message { role: "user".into(), text: t, at, ..Default::default() });
                    }
                } else if std::mem::take(&mut fired) {
                    messages.push(Message { role: "command".into(), text: format!("定时到点：{}", raw.trim().chars().take(6000).collect::<String>()), at, ..Default::default() });
                } else if user_text(&v).is_none() {
                    // 你自己贴的图，你那句话下面已经有了：它读的时候不再摆一张大的
                    if let Some(p) = last_img.take().filter(|p| !messages.iter().any(|m| (m.role == "user-image" && m.text == *p) || (m.role == "user" && m.text.contains(p.as_str())))) {
                        messages.push(Message { role: "image".into(), text: p, at, ..Default::default() });
                    }
                }
            }
            Some("user") => {
                // 打的 / 命令（<command-name>/x</command-name>）和它的输出（<local-command-stdout>）：页面上画成命令胶囊
                if let Some(c) = user_text(&v).and_then(|t| slash_of(&t)) {
                    messages.push(Message { role: "command".into(), text: c, at, ..Default::default() });
                } else if let Some(o) = user_text(&v).and_then(|t| between(&t, "<local-command-stdout>", "</local-command-stdout>")) {
                    if !o.trim().is_empty() {
                        messages.push(Message { role: "command-out".into(), text: crate::transcript::strip_esc(&o), at, ..Default::default() });
                    }
                // 你用 ! 直接跑的命令和它的输出
                } else if let Some(c) = user_text(&v).and_then(|t| between(&t, "<bash-input>", "</bash-input>")) {
                    messages.push(Message { role: "command".into(), text: format!("! {c}"), at, ..Default::default() });
                } else if let Some(o) = user_text(&v).and_then(|t| bash_out(&t)) {
                    if !o.is_empty() {
                        messages.push(Message { role: "command-out".into(), text: o, at, ..Default::default() });
                    }
                } else if let Some(t) = user_text(&v).and_then(|t| relayed(&t, path)) {
                    messages.push(Message { at, ..t });
                } else if user_text(&v).is_some_and(|t| t.starts_with("[Request interrupted")) {
                    messages.push(Message { role: "command-out".into(), text: "你打断了它".into(), at, ..Default::default() });
                // 用了某个技能：Claude Code 把技能全文当一条用户消息塞进来。不是用户说的话，页面上只显示技能名，点开看全文
                } else if let Some(t) = user_text(&v).filter(|t| is_skill_load(t)) {
                    messages.push(Message { role: "skill".into(), text: t, at, ..Default::default() });
                } else if let Some(t) = user_text(&v).filter(|t| is_real_prompt(t)) {
                    last_img = None;
                    tools.new_turn(&mut messages, at);
                    messages.push(input(t, at));
                    said = None;
                }
            }
            // 它在干活时用户又说的话：Claude Code 不记成一条用户消息，而是记成 queued_command 附件，插在被它读到的那个位置
            Some("attachment") if v.pointer("/attachment/type").and_then(Value::as_str) == Some("queued_command")
                // 开子代理时，CLI 把主对话最近的几句附在它的记录开头当背景：不是给它的话
                && v.pointer("/attachment/forwardedIntent").is_none()
                && v.pointer("/attachment/commandMode").and_then(Value::as_str).is_none_or(|m| m == "prompt") =>
            {
                // 只有字时是一个字符串；带了图时是一组块（字 + 图），图存在哪另外列着
                let text = match v.pointer("/attachment/prompt") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(a)) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                let imgs: Vec<String> = v.pointer("/attachment/inlinedImagePaths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                let n = v.pointer("/attachment/prompt").and_then(Value::as_array).map_or(0, |a| a.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("image")).count());
                if let Some(t) = relayed(&text, path) {
                    messages.push(Message { at, ..t });
                    continue;
                }
                let mut text = strip_image_tags(&unwrap_pasted(&text));
                if text.is_empty() && imgs.is_empty() && n > 0 {
                    text = format!("（贴了{}张图）", if n == 1 { "一".to_string() } else { n.to_string() });
                }
                if !text.is_empty() || !imgs.is_empty() {
                    messages.push(input(text, at));
                    messages.extend(imgs.into_iter().map(|p| Message { role: "user-image".into(), text: p, at, ..Default::default() }));
                }
            }
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("scheduled_task_fire") => fired = true,
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") => {
                let before = v.pointer("/compactMetadata/preTokens").and_then(Value::as_u64);
                let auto = v.pointer("/compactMetadata/trigger").and_then(Value::as_str).map(|t| t == "auto");
                messages.push(compact_note(at, before, auto));
            }
            Some("assistant") => {
                let msg = v.get("message");
                let by = msg.and_then(|m| m.get("model")).and_then(Value::as_str);
                if let Some(m) = by.filter(|m| *m != "<synthetic>") {
                    model = Some(m.to_string());
                }
                let Some(content) = msg.and_then(|m| m.get("content")).and_then(Value::as_array) else { continue };
                for block in content {
                    match block.get("type").and_then(Value::as_str) {
                        // 干活途中说的话，新版记成带字的 thinking（标着 updates），终端里照样显示成它说的话。
                        // 别家模型借 Claude Code 跑时也这么标、里面却是整段推理，不算
                        Some(kind @ ("text" | "thinking")) => {
                            let update = v.get("thinkingDisplay").and_then(Value::as_str) == Some("updates") && by.is_some_and(|m| m.starts_with("claude"));
                            if let Some(t) = block.get(kind).and_then(Value::as_str).filter(|_| kind == "text" || update) {
                                let t = t.trim();
                                // Claude Code 自己补的占位，不是它说的
                                if !t.is_empty() && !(by == Some("<synthetic>") && t == "No response requested.") {
                                    messages.push(Message { role: "assistant".into(), text: t.to_string(), at, ..Default::default() });
                                    said = Some(last_sentences(t));
                                }
                            }
                        }
                        Some("tool_use") => {
                            if block.get("name").and_then(Value::as_str) == Some("Read") {
                                last_img = block.pointer("/input/file_path").and_then(Value::as_str).filter(|p| is_image_path(p)).map(str::to_string);
                            }
                            tools.add(&mut messages, block.get("id").and_then(Value::as_str).unwrap_or(""), step_of(block, at));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if messages.len() > limit {
        messages.drain(..messages.len() - limit);
    }
    (messages, crate::model::activity_of(&tools.steps, said), model)
}

/// 最后一条用户消息之后它做过的步骤（运行命令、读写文件…），给任务页实时显示
pub fn steps_since_prompt(path: &Path) -> crate::model::Turn {
    // 先看末尾一段；这一轮工具输出多、开头那句话不在末尾里，就往前多读一次（最多 40MB）找到这一轮几点开始的。
    // 开头那句话比末尾这段还早，说明之后没新问题，记下来以后直接用，不用每次都重读
    let mut t = turn_in(path, 400_000);
    match t.started {
        // 末尾就有这一轮的开头：以前记的作废（那是上一轮的）
        Some(_) => crate::transcript::forget_start(path),
        None => t.started = crate::transcript::earlier_start(path, || turn_in(path, 40_000_000).started),
    }
    t
}

fn turn_in(path: &Path, bytes: u64) -> crate::model::Turn {
    let mut turn = crate::model::Turn::default();
    let mut ids: std::collections::HashMap<String, usize> = Default::default();
    for line in tail_lines(path, bytes) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).unwrap_or(0);
        for id in results_in(&v) {
            if let Some(s) = ids.remove(id).and_then(|i| turn.steps.get_mut(i)) {
                s.done = Some(at);
            }
        }
        match v.get("type").and_then(Value::as_str) {
            Some("user") if v.get("isMeta").and_then(Value::as_bool) != Some(true) && user_text(&v).is_some_and(|t| is_real_prompt(&t)) => {
                turn = crate::model::Turn { started: Some(at), ..Default::default() };
                ids.clear();
            }
            Some("user") if interrupted(&v) => turn.ended = Some(at),
            Some("assistant") if !synthetic(&v) => {
                turn.resume(at);
                let content = v.pointer("/message/content").and_then(Value::as_array);
                for block in content.into_iter().flatten() {
                    if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                        if let Some(id) = block.get("id").and_then(Value::as_str) {
                            ids.insert(id.to_string(), turn.steps.len());
                        }
                        turn.steps.push(step_of(block, at));
                    }
                }
            }
            // Claude 一轮做完会记一条 turn_duration
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("turn_duration") => turn.ended = Some(at),
            _ => {}
        }
    }
    turn
}

/// Claude Code 自己补的占位（报错、「No response requested.」），不是模型说的
fn synthetic(v: &Value) -> bool {
    v.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>")
}

fn interrupted(v: &Value) -> bool {
    user_text(v).is_some_and(|t| t.starts_with("[Request interrupted"))
}

/// 上一轮已经结束、之后没人说话、它也没接着做。Claude Code 这时说自己在忙，忙的是压缩上下文
/// （闲了快一小时自动压，或者 /compact），不是在干活
pub(crate) fn at_rest(path: &Path) -> bool {
    static SEEN: ByLen<bool> = std::sync::Mutex::new(None);
    // 在干活的，最后一两行就看得出来；压缩完补的摘要、附件很长，看不出来才多读
    by_len(&SEEN, path, |p| [64_000, 400_000].into_iter().find_map(|n| tail_lines(p, n).iter().rev().find_map(|l| rest_mark(l))).unwrap_or(false))
}

/// 从记录里算出来的一个小结果，文件没变就用上次的（页面一秒要问好几次）
pub(crate) type ByLen<T> = std::sync::Mutex<Option<std::collections::HashMap<std::path::PathBuf, (u64, T)>>>;

pub(crate) fn by_len<T: Copy>(cache: &ByLen<T>, path: &Path, read: impl FnOnce(&Path) -> T) -> T {
    let len = std::fs::metadata(path).map_or(0, |m| m.len());
    let known = cache.lock().unwrap().as_ref().and_then(|m| m.get(path)).filter(|(l, _)| *l == len).map(|(_, v)| *v);
    known.unwrap_or_else(|| {
        let v = read(path);
        cache.lock().unwrap().get_or_insert_with(Default::default).insert(path.to_path_buf(), (len, v));
        v
    })
}

/// 这一行说明它停着（true）、在干活（false），还是看不出来
fn rest_mark(line: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(line).ok()?;
    let yes = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    if yes("isSidechain") {
        return None;
    }
    match v.get("type").and_then(Value::as_str)? {
        "system" => (v.get("subtype").and_then(Value::as_str) == Some("turn_duration")).then_some(true),
        "assistant" => (!synthetic(&v)).then_some(false),
        "queue-operation" => Some(false),
        "user" if interrupted(&v) => Some(true),
        // 压缩后的摘要、本地命令（/compact、/model）的记录：不是交给它的活
        "user" => {
            let local = user_text(&v).is_some_and(|t| ["<command-name>", "<local-command-", "Caveat:"].iter().any(|p| t.starts_with(p)));
            (!local && !yes("isCompactSummary")).then_some(false)
        }
        _ => None,
    }
}

/// Claude 的记录里最后一次真有动静的时间：你的话、它的话、排队的话。
/// 重开时它会往文件末尾补几行杂项（标题、权限模式…）和「后台命令停了」的通知，那些不算——以前当成有动静，丢了的话就没人补送
pub fn last_real_activity(path: &Path) -> Option<i64> {
    tail_lines(path, 400_000).iter().rev().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        // 重开时它自己补的两种占位：「No response requested.」和「没跑完的命令结果没了」，也不算
        let filler = v.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>") && l.contains("No response requested.")
            || v.get("toolUseResult").and_then(Value::as_str).is_some_and(|r| r.starts_with("[Tool call interrupted: the session ended"));
        let real = !filler && match v.get("type").and_then(Value::as_str)? {
            "assistant" | "system" => true,
            "user" => v.pointer("/origin/kind").and_then(Value::as_str) != Some("task-notification"),
            "queue-operation" => v.get("content").and_then(Value::as_str).is_some_and(|c| !c.trim_start().starts_with("<task-notification>")),
            _ => false,
        };
        real.then(|| v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms))?
    })
}

/// Claude 停在接口报错上（断流、没网、过载…）：最后说的那句是它自己记的报错，之后没人说话、它也没接着做。
/// 返回（报错, 几点, 是不是得人去处理）。看记录比认屏幕准：报错的写法很多，屏幕上还可能被挤掉
pub fn stopped_by_error(path: &Path) -> Option<(String, i64, bool)> {
    for l in tail_lines(path, 400_000).iter().rev() {
        let Ok(v) = serde_json::from_str::<Value>(l) else { continue };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        match v.get("type").and_then(Value::as_str) {
            Some("assistant") if v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) => {
                let text = v.pointer("/message/content/0/text").and_then(Value::as_str).unwrap_or("API Error").trim().to_string();
                let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms)?;
                // 登录、授权、付费、型号不对、内容本身不合格：再试也一样
                let kind = v.get("error").and_then(Value::as_str).unwrap_or("");
                let human = ["auth", "oauth", "billing", "model_not_found", "invalid_request", "permission"].iter().any(|k| kind.contains(k));
                return Some((text, at, human));
            }
            // 附件里只有排队的话算「有人说话」；hook、诊断的记录不算（报错之后常跟着一条）
            Some("attachment") if v.pointer("/attachment/type").and_then(Value::as_str) == Some("queued_command") => return None,
            Some("assistant") => return None,
            Some("user") if v.get("isMeta").and_then(Value::as_bool) != Some(true) => return None,
            _ => {}
        }
    }
    None
}

/// 重开以后（since 起）Claude 记了「后台命令没跑完、上次就断了」，之后没人说话、它自己也没接着做
pub fn cut_off_jobs(path: &Path, since: i64) -> bool {
    let mut cut = false;
    for l in tail_lines(path, 400_000) {
        let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
        if v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).is_none_or(|t| t < since) {
            continue;
        }
        match v.get("type").and_then(Value::as_str) {
            Some("user") if v.pointer("/origin/kind").and_then(Value::as_str) == Some("task-notification") => {
                cut |= l.contains("before the previous session ended");
            }
            Some("user" | "assistant") => cut = false,
            _ => {}
        }
    }
    cut
}

/// 去掉开头「你是……。」这句身份说明（主 agent 派活时常这么写），剩下的才是要做的事
pub fn strip_brief(t: &str) -> &str {
    match t.trim_start().strip_prefix("你是").and_then(|r| r.split_once('。')) {
        Some((head, rest)) if head.chars().count() <= 30 && !rest.trim().is_empty() => rest.trim_start(),
        _ => t,
    }
}

/// 这一轮开头比末尾那段还早时，往前找到的开始时间（按文件记住；有新问题会出现在末尾里，用不到这个）
static STARTS: std::sync::Mutex<Option<std::collections::HashMap<std::path::PathBuf, Option<i64>>>> = std::sync::Mutex::new(None);

pub(crate) fn forget_start(path: &Path) {
    STARTS.lock().unwrap().get_or_insert_with(Default::default).remove(path);
}

pub(crate) fn earlier_start(path: &Path, find: impl FnOnce() -> Option<i64>) -> Option<i64> {
    if let Some(v) = STARTS.lock().unwrap().get_or_insert_with(Default::default).get(path) {
        return *v;
    }
    let v = find();
    STARTS.lock().unwrap().get_or_insert_with(Default::default).insert(path.to_path_buf(), v);
    v
}

pub(crate) fn tail_lines(path: &Path, max: u64) -> Vec<String> {
    let Ok(mut f) = File::open(path) else { return vec![] };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(max);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return vec![];
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return vec![];
    }
    let text = String::from_utf8_lossy(&buf);
    let mut it = text.lines();
    if start > 0 {
        it.next(); // 第一行多半是被截断的半行
    }
    it.map(str::to_string).collect()
}

fn user_text(v: &Value) -> Option<String> {
    let content = v.get("message")?.get("content")?;
    if let Some(s) = content.as_str() {
        // 只有图片说明（看图时 Claude Code 塞的那句）：不算话
        let t = unwrap_pasted(s).lines().filter(|l| !is_image_note(l)).collect::<Vec<_>>().join("\n").trim().to_string();
        return (!t.is_empty()).then_some(t);
    }
    let blocks = content.as_array()?;
    // 贴的图：Claude Code 在旁边加一句「[Image: original 5410x500, displayed at …]」「[Image #3]」给模型看，页面上不显示这句，写成「（贴了一张图）」
    let images = blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("image")).count();
    let text: Vec<String> = blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .map(|t| unwrap_pasted(t).lines().filter(|l| !is_image_note(l)).map(strip_image_tags).collect::<Vec<_>>().join("\n"))
        .filter(|t| !t.trim().is_empty())
        .collect();
    let text = text.join("\n").trim().to_string();
    let pics = match images {
        0 => String::new(),
        1 => "（贴了一张图）".to_string(),
        n => format!("（贴了 {n} 张图）"),
    };
    match (text.is_empty(), pics.is_empty()) {
        (true, true) => None,
        (true, false) => Some(pics),
        (false, true) => Some(text),
        (false, false) => Some(format!("{text}\n{pics}")),
    }
}

/// 一次贴进去的长段话：Claude Code 记成 <pasted_content id="…">原话</pasted_content>。去掉这层，留原话
/// （不去的话整条以「<」开头，被当成系统消息丢掉：页面上一直「发送中」，这一轮的计时也从上一句算起）
fn unwrap_pasted(t: &str) -> String {
    let mut out = t.to_string();
    // 开头和结尾的标记都可能带 id：<pasted_content id="8972"> … </pasted_content id="8972">
    for tag in ["</pasted_content", "<pasted_content"] {
        while let Some(i) = out.find(tag) {
            let Some(j) = out[i..].find('>') else { break };
            out.replace_range(i..i + j + 1, "");
        }
    }
    own_words(out.trim())
}

/// 用户的话里 ADE 加的东西去掉：前面带的说明更新（「[ADE · Updated instructions…] … --- 你的话」）只留你的话
pub fn own_words(t: &str) -> String {
    let t = t.trim();
    if t.starts_with("[ADE · Updated instructions") || t.starts_with(crate::sync_talk::CARRY_HEAD) {
        return t.rsplit_once("\n---\n").map_or("", |(_, r)| r).trim().to_string();
    }
    t.to_string()
}

const PEER: &str = "\n\n[ADE · 这句来自另一个任务「";

/// 发给另一个任务的话：后面附上是谁发的、怎么回
pub fn to_peer(text: &str, title: &str, id: &str) -> String {
    format!("{text}{PEER}{title}」（id {id}），回它用 ade send {id} \"…\"]")
}

/// 对话里收到的一句：另一个任务发来的、ADE 自动发的，跟用户说的分开
pub(crate) fn input(t: String, at: i64) -> Message {
    let from_task = || {
        let (body, tail) = t.trim_end().strip_suffix(']')?.rsplit_once(PEER)?;
        let (title, id) = tail.split_once("），回它用 ade send ")?.0.rsplit_once("」（id ")?;
        Some((id, format!("任务「{title}」发来消息\n\n{}", body.trim())))
    };
    let from_ade = || ["（ADE ", "（用户在 ADE 里"].iter().any(|p| t.starts_with(p)).then(|| ("ade", format!("ADE 自动发的\n\n{t}")));
    match from_task().or_else(from_ade) {
        Some((from, text)) => Message { role: "relayed".into(), from: Some(from.into()), text, at, ..Default::default() },
        None => Message { role: "user".into(), text: t, at, ..Default::default() },
    }
}

/// 行里夹着的「[Image #7]」去掉
fn strip_image_tags(l: &str) -> String {
    let mut out = l.to_string();
    while let Some(i) = out.find("[Image #") {
        let Some(j) = out[i..].find(']') else { break };
        out.replace_range(i..i + j + 1, "");
    }
    out.trim().to_string()
}

/// 消息里所有文字块原样拼起来（不去掉图片说明）
fn raw_text(v: &Value) -> String {
    match v.pointer("/message/content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// 去掉一行里的 base64 图片数据（Claude 的 "data":"……"、Codex 的 "image_url":"data:image/…"），剩下的 JSON 照样能解析
pub(crate) fn strip_image_data(line: &str) -> String {
    let out = strip_after(line, "\"data\":\"");
    strip_after(&out, "\"image_url\":\"")
}

fn strip_after(line: &str, key: &str) -> String {
    let mut out = String::with_capacity(4096);
    let mut rest = line;
    while let Some(i) = rest.find(key) {
        let start = i + key.len();
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let end = tail.find('"').unwrap_or(tail.len());
        if end < 1000 {
            out.push_str(&tail[..end]);
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn is_image_path(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".heic"].iter().any(|e| l.ends_with(e))
}

/// Claude Code 给图片加的说明行
fn is_image_note(l: &str) -> bool {
    let l = l.trim();
    (l.starts_with("[Image: original ") || l.starts_with("[Image #") || l.starts_with("[Image: source:")) && l.ends_with(']')
}

/// 排除工具结果、系统提醒、斜杠命令回显这类不是人打的内容。
/// 「<command-name>/compact</command-name>…<command-args>xx</command-args>」→「/compact xx」
fn slash_of(t: &str) -> Option<String> {
    let name = between(t, "<command-name>", "</command-name>")?;
    let args = between(t, "<command-args>", "</command-args>").unwrap_or_default();
    let name = if name.starts_with('/') { name } else { format!("/{name}") };
    Some(if args.trim().is_empty() { name } else { format!("{name} {}", args.trim()) })
}

fn between(t: &str, a: &str, b: &str) -> Option<String> {
    let i = t.find(a)? + a.len();
    let j = t[i..].find(b)? + i;
    Some(t[i..j].trim().to_string())
}

/// 命令输出里的终端颜色码去掉
pub(crate) fn strip_esc(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                while let Some(&n) = it.peek() {
                    it.next();
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// 技能被加载时塞进对话的那条（「Base directory for this skill: …」）
pub(crate) fn is_skill_load(t: &str) -> bool {
    t.starts_with("Base directory for this skill:")
}

/// Claude Code 自己塞进对话的标签（<system-reminder>、<task-notification>、<bash-input>、<command-name>…）都带连字符；
/// 用户自己发的 <div …>、粘贴的 <pasted_content …> 不算
pub(crate) fn claude_injected(t: &str) -> bool {
    t.strip_prefix('<').map(|r| r.split(|c: char| c == '>' || c.is_whitespace()).next().unwrap_or("")).is_some_and(|tag| tag.contains('-') && tag.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
}

/// 别的 agent 发来的，不是用户说的话：子代理交回的报告（<agent-message>）、别的会话发来的消息（<cross-session-message>）。
/// 返回：第一行是谁发来的，空一行，下面是正文（报告前面 CLI 加的英文说明、每行加的缩进都去掉）
fn relayed(t: &str, session: &Path) -> Option<Message> {
    let (head, rest) = t.trim_start().strip_prefix('<')?.split_once('>')?;
    let tag = head.split_whitespace().next()?;
    let body = rest.trim_end().strip_suffix(&format!("</{tag}>")).unwrap_or(rest).trim_matches('\n');
    let attr = |k: &str| between(head, &format!(" {k}=\""), "\"").filter(|x| !x.is_empty());
    let named = |who: &str, name: Option<String>| name.map_or(who.to_string(), |n| format!("{who}「{n}」"));
    let (title, body) = match tag {
        "agent-message" => {
            let who = named("子代理", attr("from").and_then(|id| crate::subagents::claude_name(session, &id)));
            match body.strip_prefix("[Subagent hand-back]") {
                Some(b) => {
                    let report = b.split_once("The report follows:\n").map_or(b, |(_, r)| r);
                    (format!("{who}交回了"), report.lines().map(|l| l.strip_prefix("  ").unwrap_or(l)).collect::<Vec<_>>().join("\n"))
                }
                None => (format!("{who}发来消息"), body.to_string()),
            }
        }
        "cross-session-message" => (format!("{}发来消息", named("会话", attr("from-name"))), body.to_string()),
        _ => return None,
    };
    let from = (tag == "cross-session-message").then(|| "session".to_string());
    Some(Message { role: "relayed".into(), text: format!("{title}\n\n{}", body.trim()), from, ..Default::default() })
}

fn is_real_prompt(t: &str) -> bool {
    !t.is_empty()
        && !is_skill_load(t)
        && !claude_injected(t)
        && !t.starts_with("Caveat:")
        && !t.starts_with("[Request interrupted")
        && !t.starts_with("This session is being continued")
}

/// 一步的全文（页面上放的是截过的）：out = 输出，不然是原命令。Claude、Codex 的记录都认
pub fn step_text(record: &std::path::Path, id: &str, out: bool) -> Option<String> {
    use std::io::BufRead;
    if id.len() < 6 {
        return None;
    }
    let mut r = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(record).ok()?);
    let mut line = Vec::new();
    while { line.clear(); r.read_until(b'\n', &mut line).ok()? > 0 } {
        let s = String::from_utf8_lossy(&line);
        if !s.contains(id) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&s) else { continue };
        let hit = if v.pointer("/payload/call_id").and_then(Value::as_str) == Some(id) {
            crate::codex_log::text_of(&v["payload"], out)
        } else if out {
            result_blocks(&v).find(|b| b.get("tool_use_id").and_then(Value::as_str) == Some(id)).map(|b| result_of(b).0)
        } else {
            v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten().find(|b| b.get("id").and_then(Value::as_str) == Some(id)).and_then(|b| b.pointer("/input/command")?.as_str().map(str::to_string))
        };
        if let Some(t) = hit {
            return Some(strip_esc(&t).trim_matches('\n').to_string());
        }
    }
    None
}

/// 一步的原命令全文（步骤里放的是截过的）：按 tool_use 的 id 去记录里找
pub fn command_of(record: &std::path::Path, id: &str) -> Option<String> {
    use std::io::BufRead;
    if id.len() < 6 {
        return None;
    }
    let mut r = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(record).ok()?);
    let mut line = Vec::new();
    while { line.clear(); r.read_until(b'\n', &mut line).ok()? > 0 } {
        let s = String::from_utf8_lossy(&line);
        if !s.contains(id) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&s) else { continue };
        let hit = v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten().find(|b| b.get("id").and_then(Value::as_str) == Some(id)).and_then(|b| b.pointer("/input/command")).and_then(Value::as_str);
        if let Some(c) = hit {
            return Some(c.trim().to_string());
        }
    }
    None
}

fn step_of(block: &Value, at: i64) -> crate::model::Step {
    // 有说明的命令，说明当标题、原命令另外放；没说明的标题就是命令，太长才另外放全的
    let cmd = block.pointer("/input/command").and_then(Value::as_str).filter(|c| block.pointer("/input/description").is_some() || c.chars().count() > 100 || c.contains('\n'));
    // 命令带上编号：复制时按它去记录里取全文
    let id = block.pointer("/input/command").and_then(|_| block.get("id")).and_then(Value::as_str).map(str::to_string);
    crate::model::Step { text: describe_tool(block), at, cmd: cmd.and_then(crate::model::clip_cmd), id, done: None, ..Default::default() }
}

/// ! 命令的输出：正常的和报错的接在一起，太长只留开头
fn bash_out(t: &str) -> Option<String> {
    let (o, e) = (between(t, "<bash-stdout>", "</bash-stdout>"), between(t, "<bash-stderr>", "</bash-stderr>"));
    if o.is_none() && e.is_none() {
        return None;
    }
    let all = [o, e].into_iter().flatten().filter(|x| !x.is_empty() && x != "(Bash completed with no output)").collect::<Vec<_>>().join("\n");
    Some(shorten(&strip_esc(&all), 4000))
}

fn result_blocks(v: &Value) -> impl Iterator<Item = &Value> {
    let content = (v.get("type").and_then(Value::as_str) == Some("user")).then(|| v.pointer("/message/content").and_then(Value::as_array)).flatten();
    content.into_iter().flatten().filter(|b| b.get("tool_use_id").is_some())
}

/// 一步的结果：(输出, 没成)
fn result_of(b: &Value) -> (String, bool) {
    let failed = b.get("is_error").and_then(Value::as_bool) == Some(true);
    let text = match b.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    if failed && text.starts_with("The user doesn't want to") {
        let why = text.split_once("the user said:\n").map(|(_, r)| r.trim()).filter(|r| !r.is_empty());
        return (why.map_or("你没同意".to_string(), |w| format!("你没同意，说：{w}")), true);
    }
    // 自动模式的检查拦下的：原话是写给模型看的一大段英文，换成一句人话，原因留着
    if failed && text.starts_with("Permission for this action was denied") {
        let why = text.split_once("Reason: ").map(|(_, r)| r.split(". If you have").next().unwrap_or(r).trim().chars().take(200).collect::<String>()).filter(|r| !r.is_empty());
        return (format!("{}{}", crate::model::DENIED, why.map(|w| format!("。原因：{w}")).unwrap_or_default()), true);
    }
    // 别的没让跑的几种，原话也是写给模型看的
    const NOT_RUN: [(&str, &str); 4] = [
        ("Permission for this command was denied by a built-in", "被 Claude 的安全检查拦下了，没有执行"),
        ("The server-side auto mode classifier gave no verdict", "自动权限检查没给出结果，没有执行"),
        ("This is not a judgement against", "自动权限检查要它重新提交一次，没有执行"),
        ("[Tool call interrupted", "会话中途断了，这一步做没做完不清楚"),
    ];
    if let Some((_, said)) = NOT_RUN.iter().find(|(head, _)| failed && text.starts_with(head)) {
        return (said.to_string(), true);
    }
    (text.replace("<tool_use_error>", "").replace("</tool_use_error>", ""), failed)
}

/// 它弹出来问你、你选过的：(问题和选项, 你的回答)
fn answered(v: &Value) -> Option<(String, String)> {
    let r = v.get("toolUseResult")?;
    let (qs, given) = (r.get("questions")?.as_array()?, r.get("answers")?.as_object()?);
    let say = |a: &Value| match a {
        Value::String(s) => s.clone(),
        Value::Array(x) => x.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("、"),
        _ => String::new(),
    };
    let (mut asks, mut answers) = (vec![], vec![]);
    for q in qs {
        let title = q.get("question").and_then(Value::as_str)?;
        let opts: Vec<String> = q.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(|o| o.get("label").and_then(Value::as_str)).enumerate().map(|(i, o)| format!("{}. {o}", i + 1)).collect();
        asks.push(format!("**问你：**{title}\n{}", opts.join("\n")));
        answers.extend(given.get(title).map(say).filter(|a| !a.is_empty()));
    }
    (!answers.is_empty()).then(|| (asks.join("\n\n"), answers.join("\n")))
}

/// 后台命令跑完、盯着的东西有动静：Claude Code 塞进来的通知，写成一步
fn notice_of(v: &Value) -> Option<crate::model::Step> {
    let raw = match v.get("type").and_then(Value::as_str)? {
        "user" => raw_text(v),
        "attachment" if v.pointer("/attachment/commandMode").and_then(Value::as_str) == Some("task-notification") => v.pointer("/attachment/prompt")?.as_str()?.to_string(),
        _ => return None,
    };
    if !raw.trim_start().starts_with("<task-notification>") {
        return None;
    }
    let sum = between(&raw, "<summary>", "</summary>")?;
    let status = between(&raw, "<status>", "</status>").unwrap_or_default();
    let name = sum.split_once('"').and_then(|(_, r)| r.rsplit_once('"')).map(|(n, _)| n.to_string());
    let failed = status == "failed";
    let event = between(&raw, "<event>", "</event>");
    let text = match (&name, status.as_str()) {
        (Some(n), _) if event.is_some() => format!("盯着的有动静：{n}"),
        (Some(n), "completed") => format!("后台做完了：{n}"),
        (Some(n), "failed") => format!("后台没跑成：{n}"),
        (Some(n), "stopped" | "killed") => format!("后台停了：{n}"),
        _ => shorten(&sum, 100),
    };
    let out = event.or(failed.then_some(sum)).and_then(|e| crate::model::clip_out(&e, failed));
    Some(crate::model::Step { text, out, failed, ..Default::default() })
}

/// 这一行里是哪几步的结果
fn results_in(v: &Value) -> impl Iterator<Item = &str> {
    result_blocks(v).filter_map(|b| b.get("tool_use_id").and_then(Value::as_str))
}

fn describe_tool(block: &Value) -> String {
    let name = block.get("name").and_then(Value::as_str).unwrap_or("工具");
    let input = block.get("input");
    let field = |k: &str| input.and_then(|i| i.get(k)).and_then(Value::as_str).map(str::to_string);
    let file = || field("file_path").map(|p| p.rsplit('/').next().unwrap_or(&p).to_string());
    match name {
        "Bash" => format!("运行 {}", field("description").unwrap_or_else(|| shorten(&field("command").unwrap_or_default(), 100))),
        "Read" => format!("读取 {}", file().unwrap_or_default()),
        "Edit" | "MultiEdit" => format!("修改 {}", file().unwrap_or_default()),
        "Write" => format!("写入 {}", file().unwrap_or_default()),
        "Grep" | "Glob" => format!("搜索 {}", shorten(&field("pattern").unwrap_or_default(), 80)),
        "Agent" | "Task" => format!("派了个帮手：{}", field("description").unwrap_or_default()),
        "WebSearch" => format!("搜索网页 {}", shorten(&field("query").unwrap_or_default(), 100)),
        "WebFetch" => format!("打开网页 {}", shorten(field("url").unwrap_or_default().trim_start_matches("https://").trim_start_matches("http://"), 100)),
        other => other.trim_start_matches("mcp__").replace("__", " ").to_string(),
    }
}

fn timestamp(v: &Value) -> i64 {
    v.get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_rfc3339_ms)
        .unwrap_or(0)
}

/// 只解析 2026-12-15T02:48:55.141Z 这种 UTC 格式，够用且不引入时间库。
pub(crate) fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, se) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let ms = if b.get(19) == Some(&b'.') { num(20, 23).unwrap_or(0) } else { 0 };
    // 公历日期转天数（Howard Hinnant 的算法）
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(((days * 86400 + h * 3600 + mi * 60 + se) * 1000) + ms)
}

pub fn shorten(t: &str, n: usize) -> String {
    let mut out: String = t.chars().take(n).collect();
    if t.chars().count() > n {
        out.push('…');
    }
    out
}

fn last_sentences(t: &str) -> String {
    let flat = t.replace('\n', " ");
    let parts: Vec<&str> = flat.split_inclusive(['。', '！', '？']).filter(|p| !p.trim().is_empty()).collect();
    let tail = if parts.len() > 2 { parts[parts.len() - 2..].concat() } else { flat.clone() };
    shorten(tail.trim(), 120)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_steps_say_why_in_plain_words() {
        let said = |t: &str| result_of(&serde_json::json!({"is_error": true, "content": t}));
        for (raw, want) in [
            ("Permission for this command was denied by a built-in Claude Code safety check. Do not retry.", "被 Claude 的安全检查拦下了，没有执行"),
            ("The server-side auto mode classifier gave no verdict for this call.", "自动权限检查没给出结果，没有执行"),
        ] {
            assert_eq!(said(raw), (want.to_string(), true));
        }
        // 正常输出里提到这些字的不算
        assert!(!result_of(&serde_json::json!({"content": "Permission for this command was denied by a built-in check"})).1);
    }

    #[test]
    fn a_model_the_cli_swapped_by_itself_shows_until_it_is_swapped_back() {
        let p = std::env::temp_dir().join(format!("yade-swap-{}.jsonl", std::process::id()));
        let add = |l: &str| {
            use std::io::Write;
            std::fs::OpenOptions::new().create(true).append(true).open(&p).unwrap().write_all(l.as_bytes()).unwrap();
        };
        let say = |m: &str, side: bool| format!("{{\"type\":\"assistant\",\"isSidechain\":{side},\"message\":{{\"model\":\"{m}\",\"content\":[]}}}}\n");
        let swap = |scope: &str| format!("{{\"type\":\"system\",\"subtype\":\"model_refusal_fallback\",\"scope\":\"{scope}\",\"originalModel\":\"claude-big\",\"fallbackModel\":\"claude-old\",\"timestamp\":\"2026-12-22T01:00:00Z\"}}\n");
        let to = || swap_of(&p).map(|s| (s.from, s.to));
        let on = Some(("claude-big".to_string(), "claude-old".to_string()));
        let _ = std::fs::remove_file(&p);
        add(&say("claude-big", false));
        add(&swap("turn"));
        assert_eq!(to(), None, "只重试一句的不算");
        let s = swap("session");
        add(&s[..40]);
        assert_eq!(to(), None, "半行先不看");
        add(&s[40..]);
        assert_eq!(to(), on);
        add(&say("claude-old", false));
        add(&say("claude-big", true));
        add(&say("<synthetic>", false));
        assert_eq!(to(), on, "子 agent、占位的不算换回");
        add(&say("claude-big", false));
        assert_eq!(to(), None);
        add(&s);
        add("{\"type\":\"user\",\"message\":{\"content\":\"<command-name>/model</command-name>\"}}\n");
        assert_eq!(to(), None, "自己选了型号");
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn compacting_while_idle_is_not_working() {
        let p = std::env::temp_dir().join(format!("yade-rest-{}.jsonl", std::process::id()));
        let line = |at: &str, rest: &str| format!(r#"{{"timestamp":"2026-12-16T{at}Z",{rest}}}"#);
        let mut log = vec![
            line("10:00:00", r#""type":"user","message":{"content":"把文案改好"}"#),
            line("10:00:05", r#""type":"assistant","message":{"model":"claude-x","content":[{"type":"text","text":"改好了"}]}"#),
        ];
        let see = |log: &[String]| {
            std::fs::write(&p, log.join("\n") + "\n").unwrap();
            (at_rest(&p), steps_since_prompt(&p))
        };
        assert!(!see(&log).0, "这一轮还没结束");
        log.push(line("10:00:10", r#""type":"system","subtype":"turn_duration""#));
        log.push(r#"{"type":"last-prompt"}"#.into());
        assert!(see(&log).0);
        // 闲了快一小时自己压缩：压的时候、压完补摘要的时候都不算在干活，上一轮的用时不变
        log.push(line("10:55:00", r#""type":"system","subtype":"compact_boundary""#));
        log.push(line("10:55:00", r#""type":"user","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation"}"#));
        log.push(line("10:55:00", r#""type":"user","message":{"content":"<command-name>/compact</command-name>"}"#));
        let (rest, turn) = see(&log);
        let secs = |t: &crate::model::Turn, end: i64| (end - t.started.unwrap()) / 1000;
        assert!(rest && secs(&turn, turn.ended.unwrap()) == 10);
        // 压缩时你发的话先排着：要算在干活
        let mut queued = log.clone();
        queued.push(line("10:55:01", r#""type":"queue-operation","operation":"enqueue","content":"再短一点""#));
        assert!(!see(&queued).0);
        // 后台命令跑完把它叫醒：在干活，用时接着上次的 10 秒往上加，不从一小时前算起
        log.push(line("11:00:00", r#""type":"user","message":{"content":"<task-notification>done</task-notification>"}"#));
        assert!(!see(&log).0);
        log.push(line("11:00:02", r#""type":"assistant","message":{"model":"claude-x","content":[{"type":"text","text":"跑完了"}]}"#));
        let (rest, turn) = see(&log);
        assert!(!rest && turn.ended.is_none());
        assert_eq!(secs(&turn, parse_rfc3339_ms("2026-12-16T11:00:05Z").unwrap()), 13);
        // 打断：停着
        log.push(line("11:00:06", r#""type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}"#));
        let (rest, turn) = see(&log);
        assert!(rest && turn.ended.is_some());
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn unchanged_file_is_read_once() {
        static SEEN: ByLen<usize> = std::sync::Mutex::new(None);
        let p = std::env::temp_dir().join(format!("yade-bylen-{}", std::process::id()));
        std::fs::write(&p, "a").unwrap();
        let reads = std::cell::Cell::new(0);
        let get = || by_len(&SEEN, &p, |_| { reads.set(reads.get() + 1); reads.get() });
        assert_eq!((get(), get(), get()), (1, 1, 1));
        std::fs::write(&p, "ab").unwrap();
        assert_eq!((get(), get()), (2, 2));
        std::fs::remove_file(&p).unwrap();
    }

    /// 真实记录：YADE_F=<jsonl> cargo test … -- --ignored --nocapture real_rest
    #[test]
    #[ignore]
    fn real_rest() {
        let p = std::path::PathBuf::from(std::env::var("YADE_F").unwrap());
        let t0 = std::time::Instant::now();
        let r = at_rest(&p);
        let t = steps_since_prompt(&p);
        println!("停着={r} {:?} 用时={:?}秒 结束={:?}", t0.elapsed(), t.ended.zip(t.started).map(|(e, s)| (e - s) / 1000), t.ended);
    }

    #[test]
    fn knows_when_claude_stopped_on_an_api_error() {
        let dir = std::env::temp_dir().join(format!("yade-apierr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        let err = |kind: &str, text: &str| format!(r#"{{"type":"assistant","isApiErrorMessage":true,"error":"{kind}","timestamp":"2026-12-16T10:00:00Z","message":{{"model":"<synthetic>","content":[{{"type":"text","text":"{text}"}}]}}}}"#);
        let tail = r#"{"type":"system","subtype":"turn_duration","timestamp":"2026-12-16T10:00:01Z"}
{"type":"last-prompt"}"#;
        let see = |s: String| { std::fs::write(&p, s).unwrap(); stopped_by_error(&p).map(|(t, _, h)| (t, h)) };
        let cut = "API Error: The response stopped arriving. The response above may be incomplete.";
        assert_eq!(see(format!("{}\n{tail}\n", err("server_error", cut))), Some((cut.into(), false)));
        assert_eq!(see(format!("{}\n", err("authentication_failed", "Login expired"))), Some(("Login expired".into(), true)));
        assert_eq!(see(format!("{}\n", err("model_not_found", "x"))).map(|x| x.1), Some(true));
        let hook = r#"{"type":"attachment","attachment":{"type":"hook_success"}}"#;
        assert!(see(format!("{}\n{hook}\n", err("server_error", cut))).is_some());
        // 之后有人说话、它又接着说了：不算停着
        for next in [r#"{"type":"user","message":{"content":"继续"}}"#, r#"{"type":"assistant","message":{"content":[{"type":"text","text":"好"}]}}"#] {
            assert_eq!(see(format!("{}\n{next}\n", err("server_error", cut))), None);
        }
    }

    #[test]
    fn user_message_with_big_pasted_image_is_kept() {
        let dir = std::env::temp_dir().join(format!("yade-bigimg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        let big = "A".repeat(400_000);
        let line1 = format!(r#"{{"type":"assistant","timestamp":"2026-12-16T10:00:00Z","message":{{"model":"x","content":[{{"type":"tool_use","name":"Read","input":{{"file_path":"/tmp/old.png"}}}}]}}}}"#);
        let line2 = format!(r#"{{"type":"user","timestamp":"2026-12-16T10:00:05Z","message":{{"role":"user","content":[{{"type":"text","text":"[Image #7] 已经完成了"}},{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{big}"}}}}]}}}}"#);
        let line3 = r#"{"type":"user","isMeta":true,"timestamp":"2026-12-16T10:00:05Z","message":{"role":"user","content":[{"type":"text","text":"[Image: source: /tmp/up/粘贴的图片.png]"}]}}"#;
        std::fs::write(&p, format!("{line1}\n{line2}\n{line3}\n")).unwrap();
        let (msgs, _, _) = read_window(&p, 4 << 20, 50);
        let roles: Vec<(&str, &str)> = msgs.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect();
        assert_eq!(roles, vec![("user", "已经完成了"), ("user-image", "/tmp/up/粘贴的图片.png")]);
    }

    #[test]
    fn user_words_survive_paste_wrapper_and_instruction_update() {
        let raw = "\n\n<pasted_content id=\"8972\">\n[ADE · Updated instructions. They replace the ones you got at the start.]\nYou are the lead.\n\n---\n1A\n</pasted_content id=\"8972\">\n";
        assert_eq!(unwrap_pasted(raw), "1A");
        assert_eq!(unwrap_pasted("<pasted_content id=\"1\">一大段日志</pasted_content id=\"1\">"), "一大段日志");
        assert_eq!(own_words("普通的话"), "普通的话");
    }

    #[test]
    fn same_as_the_terminal() {
        let dir = std::env::temp_dir().join(format!("yade-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let say = |model: &str, t: &str| format!(r#"{{"timestamp":"2026-12-22T01:00:01.000Z","type":"assistant","thinkingDisplay":"updates","message":{{"model":"{model}","content":[{{"type":"thinking","thinking":"{t}"}}]}}}}"#);
        let run = |id: &str, d: &str| format!(r#"{{"timestamp":"2026-12-22T01:00:02.000Z","type":"assistant","message":{{"model":"claude-opus-5-6","content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"ls {id}","description":"{d}"}}}}]}}}}"#);
        let lines = [
            r#"{"timestamp":"2026-12-22T01:00:00.000Z","type":"user","message":{"content":"进度？"}}"#.to_string(),
            say("claude-opus-5-6", "发布已完成。"),
            say("claude-opus-5-6", ""),
            say("qwen4-max", "Let me think about it"),
            run("a", "全量测试"),
            run("b", "看报错"),
            r#"{"timestamp":"2026-12-22T01:00:04.000Z","type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","content":"ok"}]}}"#.to_string(),
            r#"{"timestamp":"2026-12-22T01:00:05.000Z","type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":[{"type":"text","text":"[Image #4] 一样吗？"},{"type":"image","source":{"data":"x"}}],"inlinedImagePaths":["/tmp/a.png"]}}"#.to_string(),
            r#"{"timestamp":"2026-12-22T01:00:06.000Z","type":"assistant","message":{"model":"<synthetic>","content":[{"type":"text","text":"No response requested."}]}}"#.to_string(),
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let (m, act, model) = super::read_window(&p, 1_000_000, 60);
        assert_eq!(m.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect::<Vec<_>>(), [("user", "进度？"), ("assistant", "发布已完成。"), ("user", "一样吗？"), ("user-image", "/tmp/a.png")]);
        // 同时发了两条，后一条先跑完：正在做的是前一条
        assert_eq!(m[1].ran.iter().map(|s| (s.cmd.as_deref().unwrap(), s.done.is_some())).collect::<Vec<_>>(), [("ls a", false), ("ls b", true)]);
        assert_eq!((act.doing.as_deref(), model.as_deref()), (Some("运行 全量测试"), Some("claude-opus-5-6")));
        let t = super::turn_in(&p, 1_000_000);
        assert_eq!(crate::model::doing_now(&t.steps).map(|s| s.text.as_str()), Some("运行 全量测试"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_terminal_shows_besides_words_is_kept() {
        let dir = std::env::temp_dir().join(format!("yade-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        let user = |c: &str| format!(r#"{{"timestamp":"2026-12-22T01:00:01.000Z","type":"user","message":{{"content":{c}}}}}"#);
        let run = |id: &str| format!(r#"{{"timestamp":"2026-12-22T01:00:02.000Z","type":"assistant","message":{{"model":"claude-opus-5-6","content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"make","description":"编译"}}}}]}}}}"#);
        let long = "x".repeat(300_000);
        let lines = [
            user(r#""<bash-input>ls</bash-input>""#),
            user(r#""<bash-stdout>a.txt</bash-stdout><bash-stderr>坏了</bash-stderr>""#),
            user(r#""开始""#),
            run("a"),
            user(r#"[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"Exit code 1\n找不到文件"}]"#),
            run("b"),
            user(&format!(r#"[{{"type":"tool_result","tool_use_id":"b","content":"{long}"}}]"#)),
            user(r#""<task-notification>\n<status>completed</status>\n<summary>Background command \"跑测试\" completed (exit code 0)</summary>\n</task-notification>""#),
            r#"{"timestamp":"2026-12-22T01:00:03.000Z","type":"user","message":{"content":[]},"toolUseResult":{"questions":[{"question":"发吗？","options":[{"label":"发"},{"label":"不发"}]}],"answers":{"发吗？":"发"}}}"#.to_string(),
            user(r#"[{"type":"text","text":"[Request interrupted by user]"}]"#),
            r#"{"timestamp":"2026-12-22T01:00:04.000Z","type":"system","subtype":"scheduled_task_fire","content":"Running"}"#.to_string(),
            r#"{"timestamp":"2026-12-22T01:00:04.000Z","type":"user","isMeta":true,"message":{"content":"每小时汇报"}}"#.to_string(),
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let (m, _, _) = read_window(&p, 10_000_000, 60);
        assert_eq!(m.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect::<Vec<_>>(), [
            ("command", "! ls"), ("command-out", "a.txt\n坏了"), ("user", "开始"),
            ("assistant", "**问你：**发吗？\n1. 发\n2. 不发"), ("user", "发"), ("command-out", "你打断了它"), ("command", "定时到点：每小时汇报"),
        ]);
        let ran = &m[2].ran;
        assert_eq!((ran[0].failed, ran[0].out.as_deref()), (true, Some("Exit code 1\n找不到文件")));
        assert!(ran[1].done.is_some() && !ran[1].failed && ran[1].out.as_ref().unwrap().chars().count() == 301);
        assert_eq!((ran[2].text.as_str(), ran[2].done.is_some()), ("后台做完了：跑测试", true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn message_sent_mid_turn_is_shown_where_it_was_read() {
        let dir = std::env::temp_dir().join(format!("yade-midturn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.jsonl");
        std::fs::write(&p, concat!(
            r#"{"type":"user","timestamp":"2026-12-17T12:00:00Z","message":{"role":"user","content":"查一下填充率"}}"#, "\n",
            r#"{"type":"assistant","timestamp":"2026-12-17T12:10:00Z","message":{"model":"x","content":[{"type":"text","text":"先看截图。"}]}}"#, "\n",
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-12-17T12:20:22Z","content":"看一下 ArrowTemplate"}"#, "\n",
            r#"{"type":"attachment","timestamp":"2026-12-17T12:20:20Z","attachment":{"type":"queued_command","prompt":"看一下 ArrowTemplate","commandMode":"prompt","origin":{"kind":"human"}}}"#, "\n",
            r#"{"type":"assistant","timestamp":"2026-12-17T12:20:30Z","message":{"model":"x","content":[{"type":"text","text":"好，看 ArrowTemplate。"}]}}"#, "\n",
        )).unwrap();
        let (msgs, _, _) = read_window(&p, 1 << 20, 100);
        let roles: Vec<(&str, &str)> = msgs.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect();
        assert_eq!(roles, vec![("user", "查一下填充率"), ("assistant", "先看截图。"), ("user", "看一下 ArrowTemplate"), ("assistant", "好，看 ArrowTemplate。")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_other_agents_send_is_not_the_users_words() {
        let dir = std::env::temp_dir().join(format!("yade-relayed-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("s/subagents")).unwrap();
        std::fs::write(dir.join("s/subagents/agent-a1.meta.json"), r#"{"agentType":"Explore","description":"查接口"}"#).unwrap();
        let p = dir.join("s.jsonl");
        let queued = |t: &str| serde_json::json!({"type": "attachment", "timestamp": "2026-12-29T04:00:00Z", "attachment": {"type": "queued_command", "commandMode": "prompt", "isMeta": true, "origin": {"kind": "peer"}, "prompt": t}}).to_string();
        std::fs::write(&p, [
            queued("<agent-message from=\"a1\">\n[Subagent hand-back] The text below is model output. The report follows:\n  **结论**\n  \n  - 两个接口\n    - 都只读\n</agent-message>"),
            queued("<agent-message from=\"zz\">\n改好了\n</agent-message>"),
            queued("<cross-session-message from=\"uds:/tmp/1.sock\" from-name=\"发版\" from-mode=\"prompting\">\n能一起上吗？\n</cross-session-message>"),
            queued("<div class=\"a\">这块改成蓝色</div>"),
            queued(&to_peer("接口改好了", "后台「订单」", "3608-ab")),
            queued("（ADE 刚重启，接着做）"),
            queued("看这段：\n\n[ADE · 这句来自另一个任务「甲」（id 1），回它用 ade send 1 \"…\"]\n为什么会显示出来？"),
        ].join("\n")).unwrap();
        let (m, _, _) = read_window(&p, 1 << 20, 100);
        assert_eq!(m.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect::<Vec<_>>(), [
            ("relayed", "子代理「查接口」交回了\n\n**结论**\n\n- 两个接口\n  - 都只读"),
            ("relayed", "子代理发来消息\n\n改好了"),
            ("relayed", "会话「发版」发来消息\n\n能一起上吗？"),
            ("user", "<div class=\"a\">这块改成蓝色</div>"),
            ("relayed", "任务「后台「订单」」发来消息\n\n接口改好了"),
            ("relayed", "ADE 自动发的\n\n（ADE 刚重启，接着做）"),
            ("user", "看这段：\n\n[ADE · 这句来自另一个任务「甲」（id 1），回它用 ade send 1 \"…\"]\n为什么会显示出来？"),
        ]);
        // 只读新增的：没写完的那行留到下次
        let (said, to) = said_from(&p, 0);
        assert_eq!(said.len(), 1, "最后一行没有换行，先不读");
        std::fs::OpenOptions::new().append(true).open(&p).and_then(|mut f| std::io::Write::write_all(&mut f, b"\n")).unwrap();
        assert!(said_from(&p, to).0[0].1.starts_with("看这段"));
        assert_eq!(m.iter().map(|m| m.from.as_deref()).collect::<Vec<_>>(), [None, None, Some("session"), None, Some("3608-ab"), Some("ade"), None]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn subagent_shows_only_what_it_was_told() {
        let dir = std::env::temp_dir().join(format!("yade-sub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("agent-a.jsonl");
        std::fs::write(&p, concat!(
            r#"{"type":"attachment","timestamp":"2026-12-29T04:00:00Z","attachment":{"type":"queued_command","isMeta":true,"origin":{"kind":"unclassified"},"forwardedIntent":{"source":"typed"},"prompt":"<pasted_content id=\"67dd\">\n主对话里的话\n</pasted_content id=\"67dd\">"}}"#, "\n",
            r#"{"type":"user","isSidechain":true,"timestamp":"2026-12-29T04:00:01Z","message":{"role":"user","content":"查一下接口"}}"#, "\n",
            r#"{"type":"attachment","timestamp":"2026-12-29T04:01:00Z","attachment":{"type":"queued_command","isMeta":true,"origin":{"kind":"coordinator"},"prompt":"<pasted_content id=\"1\">\n只看只读接口\n</pasted_content id=\"1\">"}}"#, "\n",
            r#"{"type":"user","isMeta":true,"isSidechain":true,"origin":{"kind":"coordinator"},"timestamp":"2026-12-29T04:02:00Z","message":{"role":"user","content":"The coordinator sent a message while you were working:\n再补测试\n\nAddress this before completing your current task."}}"#, "\n",
        )).unwrap();
        let (msgs, _, _) = read_window(&p, 1 << 20, 100);
        let got: Vec<(&str, &str)> = msgs.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect();
        assert_eq!(got, vec![("user", "查一下接口"), ("user", "只看只读接口"), ("user", "再补测试")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn meta_image_note_becomes_image() {
        let dir = std::env::temp_dir().join(format!("yade-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        std::fs::write(&p, concat!(
            r#"{"type":"user","timestamp":"2026-12-16T10:00:00Z","message":{"role":"user","content":"看一下这张图"}}"#, "\n",
            r#"{"type":"assistant","timestamp":"2026-12-16T10:00:01Z","message":{"model":"x","content":[{"type":"tool_use","name":"Read","input":{"file_path":"/tmp/a/shot.png"}}]}}"#, "\n",
            r#"{"type":"user","timestamp":"2026-12-16T10:00:02Z","message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}"#, "\n",
            r#"{"type":"user","isMeta":true,"timestamp":"2026-12-16T10:00:02Z","message":{"role":"user","content":"[Image: original 1440x3600, displayed at 1030x2576. Multiply coordinates by 1.40 to map to original image.]"}}"#, "\n",
        )).unwrap();
        let (msgs, _, _) = read_window(&p, 1 << 20, 50);
        let roles: Vec<(&str, &str)> = msgs.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect();
        assert_eq!(roles, vec![("user", "看一下这张图"), ("image", "/tmp/a/shot.png")]);
    }

    /// 你贴的图它去读了一遍：不再单独摆；它自己找来看的图照样摆
    #[test]
    fn a_picture_you_sent_is_not_shown_again() {
        let p = std::env::temp_dir().join(format!("yade-img-mine-{}.jsonl", std::process::id()));
        let read = |f: &str| format!(
            "{}\n{}\n",
            serde_json::json!({"type":"assistant","timestamp":"2026-12-16T10:00:01Z","message":{"model":"x","content":[{"type":"tool_use","name":"Read","input":{"file_path":f}}]}}),
            serde_json::json!({"type":"user","isMeta":true,"timestamp":"2026-12-16T10:00:02Z","message":{"role":"user","content":"[Image: original 10x10, displayed at 10x10.]"}}),
        );
        let said = serde_json::json!({"type":"user","timestamp":"2026-12-16T10:00:00Z","message":{"role":"user","content":"[图1：/tmp/a/粘贴的图片-1.png] 这个加说明"}});
        std::fs::write(&p, format!("{said}\n{}{}", read("/tmp/a/粘贴的图片-1.png"), read("/tmp/a/result.png"))).unwrap();
        let (msgs, _, _) = read_window(&p, 1 << 20, 50);
        let _ = std::fs::remove_file(&p);
        let pics: Vec<&str> = msgs.iter().filter(|m| m.role == "image").map(|m| m.text.as_str()).collect();
        assert_eq!(pics, ["/tmp/a/result.png"]);
    }

    #[test]
    fn parses_utc_timestamp() {
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(parse_rfc3339_ms("2026-12-15T02:48:55.141Z"), Some(1_797_302_935_141));
    }

    /// 重开后只写了杂项和「后台命令停了」的通知：不算动静，丢了的话要补送
    #[test]
    fn bookkeeping_is_not_activity() {
        let p = std::env::temp_dir().join(format!("yade-activity-{}.jsonl", std::process::id()));
        let old = r#"{"type":"assistant","timestamp":"2026-12-22T08:36:36Z","message":{"content":[]}}"#;
        let noise = [
            r#"{"type":"user","origin":{"kind":"task-notification"},"timestamp":"2026-12-22T08:37:01Z","message":{"content":"<task-notification>"}}"#,
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-12-22T08:37:00Z","content":"<task-notification>\n"}"#,
            r#"{"type":"attachment","timestamp":"2026-12-22T08:37:02Z"}"#,
            r#"{"type":"user","timestamp":"2026-12-22T08:37:03Z","toolUseResult":"[Tool call interrupted: the session ended before this call's result was recorded]","message":{"content":[]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-22T08:37:03Z","message":{"model":"<synthetic>","content":[{"type":"text","text":"No response requested."}]}}"#,
            r#"{"type":"permission-mode","permissionMode":"auto"}"#,
        ];
        std::fs::write(&p, format!("{old}\n{}\n", noise.join("\n"))).unwrap();
        assert_eq!(last_real_activity(&p), parse_rfc3339_ms("2026-12-22T08:36:36Z"));
        let said = r#"{"type":"user","origin":{"kind":"human"},"timestamp":"2026-12-22T08:38:00Z","message":{"content":"接着做"}}"#;
        std::fs::write(&p, format!("{old}\n{}\n{said}\n", noise.join("\n"))).unwrap();
        assert_eq!(last_real_activity(&p), parse_rfc3339_ms("2026-12-22T08:38:00Z"));
        let _ = std::fs::remove_file(&p);
    }

    /// 重开后只有「后台命令断了」的通知：要让它重新跑；它已经接着做了、或者是重开以前的通知就不用
    #[test]
    fn sees_jobs_cut_off_by_reopening() {
        let p = std::env::temp_dir().join(format!("yade-cutoff-{}.jsonl", std::process::id()));
        let at = |s: &str| parse_rfc3339_ms(s).unwrap();
        let note = r#"{"type":"user","origin":{"kind":"task-notification"},"timestamp":"2026-12-22T08:37:01Z","message":{"content":"<summary>Background shell command didn't finish before the previous session ended</summary>"}}"#;
        std::fs::write(&p, format!("{note}\n")).unwrap();
        assert!(cut_off_jobs(&p, at("2026-12-22T08:36:54Z")));
        assert!(!cut_off_jobs(&p, at("2026-12-22T08:59:00Z")));
        let more = r#"{"type":"assistant","timestamp":"2026-12-22T08:37:09Z","message":{"content":[]}}"#;
        std::fs::write(&p, format!("{note}\n{more}\n")).unwrap();
        assert!(!cut_off_jobs(&p, at("2026-12-22T08:36:54Z")));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn cleans_titles() {
        assert_eq!(clean_title("[Image #1] 看一下陈航的消息").as_deref(), Some("看一下陈航的消息"));
        assert_eq!(clean_title("/Users/x/Library/a.png\n这个报错怎么回事").as_deref(), Some("这个报错怎么回事"));
        assert_eq!(clean_title("[Image #2]").as_deref(), Some("图片消息"));
        assert_eq!(clean_title("[Image #1]<pasted_content id=\"x\">\n数据核对一下").as_deref(), Some("数据核对一下"));
    }

    #[test]
    fn finds_parent_session() {
        let t = "本 session 上下文：/var/T/uno-relay-context/5313af65-8a5f-4c0d-bdbc-10fab064b3fd.md";
        assert_eq!(parent_session(t).as_deref(), Some("5313af65-8a5f-4c0d-bdbc-10fab064b3fd"));
        assert_eq!(parent_session("没有"), None);
    }

    #[test]
    fn filters_system_text() {
        assert!(!is_real_prompt("<system-reminder>x"));
        assert!(!is_real_prompt("<task-notification>\n<task-id>1</task-id>"));
        assert!(!is_real_prompt("<command-name>/clear</command-name>"));
        assert!(is_real_prompt("<pasted_content id=\"a\">日志</pasted_content>\n看下"));
        assert!(is_real_prompt("<div class=\"header\">这个地方改成蓝色</div>"));
        assert!(is_real_prompt("帮我看下这个报错"));
    }
}

#[cfg(test)]
mod image_note_tests {
    #[test]
    fn hides_image_notes() {
        let v: serde_json::Value = serde_json::from_str(r#"{"message":{"content":[{"type":"text","text":"[Image: original 5410x500, displayed at 2576x238. Multiply coordinates by 2.10 to map to original image.]"},{"type":"image","source":{}}]}}"#).unwrap();
        assert_eq!(super::user_text(&v).as_deref(), Some("（贴了一张图）"));
        let v: serde_json::Value = serde_json::from_str(r#"{"message":{"content":[{"type":"text","text":"看这个\n[Image #3]"},{"type":"image","source":{}}]}}"#).unwrap();
        assert_eq!(super::user_text(&v).as_deref(), Some("看这个\n（贴了一张图）"));
        assert_eq!(super::slash_of("<command-message>bot-listen</command-message>\n<command-name>/bot-listen</command-name>\n<command-args>my.bot</command-args>").as_deref(), Some("/bot-listen my.bot"));
        assert_eq!(super::slash_of("<command-name>/compact</command-name><command-args></command-args>").as_deref(), Some("/compact"));
        let v: serde_json::Value = serde_json::from_str(r#"{"message":{"content":"\n\n<pasted_content id=\"8972\">\n第 6、7 关先选哪种调整\n</pasted_content>"}}"#).unwrap();
        let t = super::user_text(&v).unwrap();
        assert_eq!(t, "第 6、7 关先选哪种调整");
        assert!(super::is_real_prompt(&t));
    }
}

#[cfg(test)]
mod denied_test {
    use super::*;
    #[test]
    fn denied_command() {
        let b = serde_json::json!({"tool_use_id":"toolu_abc","is_error":true,"content":"Permission for this action was denied by the Claude Code auto mode classifier. Reason: [Undermining Oversight]. If you have other tasks"});
        let (out, failed) = result_of(&b);
        assert!(failed && out.starts_with(crate::model::DENIED) && out.ends_with("[Undermining Oversight]"), "{out}");
        let p = std::env::temp_dir().join(format!("ade-denied-{}.jsonl", std::process::id()));
        let l = serde_json::json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_abc","name":"Bash","input":{"command":"cat <<'E'\nx\nE\n","description":"d"}}]}});
        std::fs::write(&p, format!("{{\"x\":\"toolu_abc\"}}\n{l}\n")).unwrap();
        assert_eq!(command_of(&p, "toolu_abc").as_deref(), Some("cat <<'E'\nx\nE"));
        assert_eq!(command_of(&p, "toolu_zzz"), None);
        // 复制：Claude、Codex 的命令和输出都是全文，不是页面上截过的那段
        let long = "行\n".repeat(400);
        let rows = [
            serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_abc","content":long}]}}),
            serde_json::json!({"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"call_12345","arguments":"{\"cmd\":\"ls\\npwd\"}"}}),
            serde_json::json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"call_12345","output":format!("Exit code: 0\nOutput:\n{long}")}}),
            serde_json::json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"call_67890","input":"await tools.exec_command({cmd:\"echo \\\"a\\\"\\nls\"})"}}),
        ];
        std::fs::write(&p, std::iter::once(l.to_string()).chain(rows.iter().map(|r| r.to_string())).collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(step_text(&p, "toolu_abc", false).as_deref(), Some("cat <<'E'\nx\nE"));
        assert_eq!(step_text(&p, "toolu_abc", true).as_deref(), Some(long.trim_end()));
        assert_eq!(step_text(&p, "call_12345", false).as_deref(), Some("ls\npwd"));
        assert_eq!(step_text(&p, "call_12345", true).as_deref(), Some(long.trim_end()));
        assert_eq!(step_text(&p, "call_67890", false).as_deref(), Some("echo \"a\"\nls"));
        assert_eq!(step_text(&p, "call_zzzzz", false), None);
        let _ = std::fs::remove_file(&p);
    }
}
