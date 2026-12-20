//! 下一句输入的提示 + 个人习惯
//! - 一轮做完、输入框还空着：用当前主 agent 那一家最便宜的模型（Claude→haiku，Codex→mini 或低档，agy→flash 或低档）
//!   看最后一条回复的结尾 + 你在这个任务里说过的话 + 你的习惯，猜你下一句想说什么（≤20 字，你的口吻）。不落盘、不带工具，超时就不给。
//! - 习惯：一天一次，用这周剩余用量最多的那家，把最近 7 天你在 ADE 里说过的话总结成几条（常用说法、偏好、忌讳），
//!   存 run/habits.md；你可以自己改，改过的不再自动覆盖（文件开头有「手动」两个字就不动）。

use std::collections::HashMap;
use std::sync::Mutex;

use crate::Shared;

fn habits_path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/habits.md")
}

pub fn habits() -> String {
    std::fs::read_to_string(habits_path()).unwrap_or_default()
}

pub fn set_habits(text: &str) -> Result<(), String> {
    let t = text.trim();
    let body = if t.is_empty() || t.starts_with("手动") { t.to_string() } else { format!("手动\n{t}") };
    std::fs::write(habits_path(), body).map_err(|e| e.to_string())
}

/// 跑一条一次性的命令（$YADE_Q 是问题），超时就杀掉；取最后一段非空输出
fn run(cmd: &str, prompt: &str, timeout: std::time::Duration) -> Option<String> {
    use std::io::Read;
    let dir = yade_core::store::workspace_root().join("run/quick");
    std::fs::create_dir_all(&dir).ok()?;
    let mut child = std::process::Command::new("/bin/zsh")
        .args(["-l", "-i", "-c", cmd])
        .env("YADE_Q", prompt)
        .current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(150)),
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out.trim().to_string()).filter(|s| !s.is_empty())
}

/// 这一家最便宜的那个：命令行
fn cheap_cmd(app: &Shared, cli: &str) -> Option<String> {
    let vars: Vec<String> = app.store.models().into_iter().filter(|m| m.host.is_none() && m.cli() == cli).flat_map(|m| m.variants.into_iter().filter(|v| v.works != Some(false)).map(|v| v.id)).collect();
    let pick = |k: &str| vars.iter().find(|v| v.to_lowercase().contains(k)).cloned();
    Some(match cli {
        "claude" => r#"claude -p "$YADE_Q" --model haiku --no-session-persistence --tools """#.to_string(),
        "codex" => match pick("mini") {
            Some(m) => format!(r#"codex exec --skip-git-repo-check --ephemeral -s read-only -m {m} -c model_reasoning_effort="low" "$YADE_Q""#),
            None => r#"codex exec --skip-git-repo-check --ephemeral -s read-only -c model_reasoning_effort="low" "$YADE_Q""#.to_string(),
        },
        "agy" => match pick("flash") {
            Some(m) => format!(r#"agy -p "$YADE_Q" --model {m} --effort low --disable-slash-commands --print-timeout 20s"#),
            None => r#"agy -p "$YADE_Q" --effort low --disable-slash-commands --print-timeout 20s"#.to_string(),
        },
        _ => return None,
    })
}

/// 任务 id → (最后一条回复的记号, 提示)。同一轮只算一次
static NEXT: Mutex<Option<HashMap<String, (String, Option<String>)>>> = Mutex::new(None);

fn own(t: &str) -> String {
    let t = t.split("\n\n[ADE · 提到的任务]").next().unwrap_or(t);
    if t.starts_with("[ADE · ") { String::new() } else { t.trim().to_string() }
}

/// 给这个任务猜下一句；没有就 None
pub fn next_for(app: &Shared, id: &str) -> Option<String> {
    let d = app.scanner.detail_n(&app.store, id, 40)?;
    let cli = d.conversation.cli.clone();
    let last = d.messages.iter().rev().find(|m| m.role == "assistant")?;
    let key = format!("{}:{}", last.at, last.text.len());
    if let Some((k, v)) = NEXT.lock().unwrap().get_or_insert_with(HashMap::new).get(id) {
        if *k == key {
            return v.clone();
        }
    }
    let mine: Vec<String> = d.messages.iter().filter(|m| m.role == "user").map(|m| own(&m.text)).filter(|t| !t.is_empty()).map(|t| t.chars().take(160).collect()).collect();
    let mine = mine[mine.len().saturating_sub(12)..].join("\n- ");
    let tail: String = { let c: Vec<char> = last.text.chars().collect(); c[c.len().saturating_sub(1800)..].iter().collect() };
    let hb = habits();
    let prompt = format!(
        "你在帮一个用户猜他看完 AI 助手这轮回复后，下一句最可能打什么。\n\
         只输出那一句话本身：中文、用户的口吻、不超过 20 个字，不要引号、不要解释。猜不出就只输出「无」。\n\n\
         用户的习惯：\n{}\n\n用户在这个任务里说过的话（旧→新）：\n- {}\n\n助手这轮回复的结尾：\n{}",
        if hb.trim().is_empty() { "（还没有）".into() } else { hb.trim_start_matches("手动").trim().chars().take(1200).collect::<String>() },
        if mine.is_empty() { "（还没有）".into() } else { mine },
        tail
    );
    let out = cheap_cmd(app, &cli).and_then(|cmd| run(&cmd, &prompt, std::time::Duration::from_secs(25)));
    let s = out.and_then(|o| {
        let l = o.lines().map(str::trim).rfind(|l| !l.is_empty())?.trim_matches(|c| matches!(c, '"' | '“' | '”' | '「' | '」' | '*' | '`')).trim().to_string();
        (!l.is_empty() && l != "无" && l.chars().count() <= 30).then_some(l)
    });
    NEXT.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), (key, s.clone()));
    s
}

static INFLIGHT: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);

/// 手机来看这个任务时用：算过就直接给；没算过、这轮做完了，就在后台开始算（下一次推送带上），这次先不给
pub fn peek_or_start(app: &Shared, id: &str, busy: bool, last_key: &str) -> Option<String> {
    if let Some((k, v)) = NEXT.lock().unwrap().get_or_insert_with(HashMap::new).get(id) {
        if k == last_key {
            return v.clone();
        }
    }
    if busy || last_key.is_empty() || !INFLIGHT.lock().unwrap().get_or_insert_with(Default::default).insert(id.to_string()) {
        return None;
    }
    let (app, id) = (app.clone(), id.to_string());
    std::thread::spawn(move || {
        let _ = next_for(&app, &id);
        INFLIGHT.lock().unwrap().get_or_insert_with(Default::default).remove(&id);
    });
    None
}

/// 这周剩余用量最多的那家（看不到用量的不算）
fn roomiest(app: &Shared) -> Option<String> {
    let usable: Vec<String> = app.store.models().into_iter().filter(|m| m.host.is_none() && m.kind != "none" && m.works != Some(false)).map(|m| m.cli().to_string()).collect();
    crate::mobile::cached_usage(app)
        .into_iter()
        .filter(|u| usable.contains(&u.cli))
        .filter_map(|u| u.windows.iter().find(|w| w.label.contains("周")).map(|w| (u.cli.clone(), w.used)))
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|x| x.0)
        .or_else(|| usable.first().cloned())
}

/// 一天一次：总结最近 7 天的说话习惯（手动改过的不动）
pub fn habits_tick(app: &Shared) {
    let p = habits_path();
    let cur = habits();
    if cur.starts_with("手动") {
        return;
    }
    let fresh = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 86_400);
    if fresh && !cur.trim().is_empty() {
        return;
    }
    let since = yade_core::now_ms() - 7 * 86_400_000;
    let ov = app.scanner.overview(&app.store);
    let mut said: Vec<(i64, String)> = vec![];
    for c in ov.conversations.iter().filter(|c| c.last_at > since && c.host.is_none() && c.parent.is_none()) {
        if let Some(d) = app.scanner.detail_n(&app.store, &c.id, 40) {
            said.extend(d.messages.iter().filter(|m| m.role == "user" && m.at > since).map(|m| (m.at, own(&m.text))).filter(|(_, t)| t.chars().count() >= 2).map(|(a, t)| (a, t.chars().take(200).collect())));
        }
    }
    if said.len() < 10 {
        return;
    }
    said.sort_by_key(|x| x.0);
    let lines: Vec<String> = said.iter().rev().take(200).map(|x| x.1.replace('\n', " ")).collect();
    let mut body = lines.join("\n- ");
    if body.chars().count() > 12_000 {
        body = body.chars().take(12_000).collect();
    }
    let Some(cli) = roomiest(app) else { return };
    let cmd = match cli.as_str() {
        "claude" => r#"claude -p "$YADE_Q" --no-session-persistence --tools """#,
        "codex" => r#"codex exec --skip-git-repo-check --ephemeral -s read-only "$YADE_Q""#,
        "agy" => r#"agy -p "$YADE_Q" --disable-slash-commands --print-timeout 120s"#,
        _ => return,
    };
    let prompt = format!(
        "下面是一个用户最近 7 天对 AI 编程助手说过的话（新→旧）。总结他的交互习惯，给以后猜他下一句话用。\n\
         写 5–10 条，每条一行、以「- 」开头，总共不超过 300 字：常用的短句和口头禅（原样写出）、做事偏好、明确不让做的事、一般什么时候说「继续」「推」这类话。\n\
         只输出这几条，不要标题、不要别的。\n\n- {body}"
    );
    if let Some(out) = run(cmd, &prompt, std::time::Duration::from_secs(240)) {
        let keep: Vec<&str> = out.lines().map(str::trim).filter(|l| l.starts_with("- ")).collect();
        if keep.len() >= 3 {
            let _ = std::fs::write(&p, keep.join("\n") + "\n");
        }
    }
}
