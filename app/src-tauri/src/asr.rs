//! 输入框的语音输入：App 里带的 yade-asr（Swift，用这台电脑自带的语音识别）录音转字，
//! 说的过程中一段段推给页面（事件 asr）；停下后用当前任务那一家最便宜的模型改错字、补标点（改不了就用原文）

use crate::Shared;
use std::io::{BufRead, Write};
use std::sync::Mutex;
use tauri::Emitter;

static CHILD: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn helper() -> Option<std::path::PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join("yade-asr");
    p.exists().then_some(p)
}

/// 开始录：已经在录就先停掉那个
pub fn start(handle: tauri::AppHandle, app: &Shared, id: &str) -> Result<(), String> {
    cancel();
    let exe = helper().ok_or("这个版本没带语音识别的小工具，重新装一下 ADE")?;
    warm();
    let words = hints(app, id);
    let mut child = std::process::Command::new(exe)
        .arg("zh-CN")
        .args(&words)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("语音识别起不来：{e}"))?;
    let out = child.stdout.take().ok_or("语音识别没有输出")?;
    *CHILD.lock().unwrap() = Some(child);
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                let _ = handle.emit("asr", v);
            }
        }
        // 小工具退出了（正常结束、出错、被取消）：收掉进程
        if let Some(mut c) = CHILD.lock().unwrap().take() {
            let _ = c.wait();
        }
        let _ = handle.emit("asr", serde_json::json!({"end": true}));
    });
    Ok(())
}

/// 手机传来的一段录音转成字（手机自己没有能用的语音识别时）：同一个小工具的 --file 模式。
/// 先把原文还给手机（快），改错字另外走 voice_polish，跟电脑上一样
pub fn transcribe_file(app: &Shared, id: &str, audio: &std::path::Path) -> Result<String, String> {
    let exe = helper().ok_or("电脑上的 ADE 没带语音识别的小工具，重新装一下 ADE")?;
    let out = std::process::Command::new(exe)
        .arg("--file")
        .arg(audio)
        .arg("zh-CN")
        .args(hints(app, id))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("语音识别起不来：{e}"))?;
    let mut text = None;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if let Some(e) = v["error"].as_str() {
            return Err(e.to_string());
        }
        if let Some(f) = v["final"].as_str() {
            text = Some(f.trim().to_string());
        }
    }
    text.ok_or_else(|| "电脑没认出来，再说一次".to_string())
}

/// 这个任务里的专有名词：标题、项目名、最近几条话里的英文词 / 代码名 / 文件名（出现越多越靠前，最多 100 个）
fn hints(app: &Shared, id: &str) -> Vec<String> {
    let mut text = String::new();
    if let Some(t) = app.store.tasks().into_iter().find(|x| x.id == id) {
        text += &t.title;
        text.push('\n');
        text += &t.project;
        text.push('\n');
    }
    if let Some(d) = app.scanner.detail(&app.store, id) {
        for m in d.messages.iter().rev().take(12) {
            text += &m.text.chars().take(3000).collect::<String>();
            text.push('\n');
        }
    }
    for p in app.store.projects() {
        text += &p.name;
        text.push('\n');
    }
    let mut count: std::collections::HashMap<String, usize> = Default::default();
    let mut add = |w: &str, n: usize| {
        let w = w.trim_matches(|c: char| ".-_".contains(c));
        if w.len() >= 3 && w.len() <= 40 && w.chars().any(|c| c.is_ascii_alphabetic()) && !w.chars().all(|c| c.is_ascii_digit()) {
            *count.entry(w.to_string()).or_default() += n;
        }
    };
    for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || "_-.".contains(c))) {
        add(w, 1);
        // ArrowTapWiggle、promotion_revenue：拆开的每一段也算（说话时多半只说其中一个词）
        let mut part = String::new();
        let chars: Vec<char> = w.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            let upper_start = c.is_ascii_uppercase() && i > 0 && (chars[i - 1].is_ascii_lowercase() || chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase()));
            if "_-.".contains(c) || upper_start {
                if part != w { add(&part, 2); }
                part.clear();
                if "_-.".contains(c) { continue; }
            }
            part.push(c);
        }
        if !part.is_empty() && part != w { add(&part, 2); }
    }
    let mut v: Vec<(String, usize)> = count.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().take(100).map(|x| x.0).collect()
}

/// 说完了：停录音，等最后的结果（会再推一个 final）
pub fn stop() {
    if let Some(c) = CHILD.lock().unwrap().as_mut() {
        if let Some(i) = c.stdin.as_mut() {
            let _ = writeln!(i, "stop");
        }
    }
}

/// 不要了：直接结束
pub fn cancel() {
    if let Some(mut c) = CHILD.lock().unwrap().take() {
        if let Some(i) = c.stdin.as_mut() {
            let _ = writeln!(i, "cancel");
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// 识别出来的字交给这个任务那一家最便宜的模型改：同音错字、术语、标点、口头禅；不改意思、不回答
pub fn polish(app: &Shared, id: &str, text: &str) -> Option<String> {
    let t = text.trim();
    if t.chars().count() < 4 {
        return None;
    }
    let cli = app.store.tasks().into_iter().find(|x| x.id == id).map(|x| x.cli).unwrap_or_else(|| "claude".into());
    let cmd = crate::suggest::cheap_cmd(app, &cli).or_else(|| crate::suggest::cheap_cmd(app, "claude"))?;
    // 最近的话里的名词（文件名、函数名、产品名）帮它认出说的是什么
    let ctx: String = app
        .scanner
        .detail(&app.store, id)
        .map(|d| d.messages.iter().rev().take(3).map(|m| m.text.chars().take(600).collect::<String>()).collect::<Vec<_>>().join("\n---\n"))
        .unwrap_or_default();
    let prompt = format!(
        "下面是语音转写的一段话，可能有同音错字、听错的英文术语、缺标点、口头禅（嗯、那个、就是）。\n\
         只做修正：改错字和术语、补标点、去掉口头禅和说重复的地方；不要改意思，不要增删内容，不要回答它，不要加任何解释。\n\
         只输出修正后的那段话。\n\n\
         对话里最近出现过的词（帮你认术语，不用管它的内容）：\n{ctx}\n\n\
         语音转写：\n{t}"
    );
    let out = crate::suggest::run(&cmd, &prompt, std::time::Duration::from_secs(25))?;
    let out = out.trim().trim_matches('"').trim().to_string();
    // 模型跑偏（回答了问题、写了一大段）：不用
    let n = t.chars().count() as f64;
    let m = out.chars().count() as f64;
    (m > 0.0 && m < n * 1.6 + 20.0).then_some(out)
}

// ---------- 边说边纠错：一个一直开着的最便宜模型（Claude haiku，不带工具 / MCP / 技能 / 钩子），一句定下来就送去改 ----------
// 每次现起一个 CLI 要 3～8 秒（大头是起进程和用户的钩子）；一直开着、关掉钩子，一句不到 1～1.5 秒。
// 问了 15 次以上，这次说完后在旁边起一个新的换上（对话越攒越长会变慢）

struct Fixer {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    turns: u32,
    /// 起好后先问的那句热身还没回来
    priming: bool,
}

static FIXER: Mutex<Option<Fixer>> = Mutex::new(None);

/// 语音的系统提示（跟 GPT、Gemini 一起定的：整理全文 + 判断指令 + 判断发不发；拿到的是带停顿的时间线）
const FIX_SYSTEM: &str = include_str!("voice_prompt.txt");

fn spawn_fixer() -> Option<Fixer> {
    let dir = yade_core::store::workspace_root().join("run/quick");
    std::fs::create_dir_all(&dir).ok()?;
    let off = dir.join("hooks-off.json");
    if !off.exists() {
        std::fs::write(&off, r#"{"disableAllHooks":true}"#).ok()?;
    }
    let cmd = format!(
        r#"exec claude -p --model haiku --input-format stream-json --output-format stream-json --verbose --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands --settings "{}" --system-prompt "$YADE_FIX_SYS""#,
        off.display()
    );
    let mut child = std::process::Command::new("/bin/zsh")
        .args(["-l", "-i", "-c", &cmd])
        .env("YADE_FIX_SYS", FIX_SYSTEM)
        .current_dir(&dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let stdin = child.stdin.take()?;
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                if v["type"] == "result" {
                    if tx.send(v["result"].as_str().unwrap_or("").to_string()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut f = Fixer { child, stdin, rx, turns: 0, priming: false };
    // 第一次问要 3～6 秒（光起着进程不够，得真问过一句），之后都不到 1 秒：起好马上自己先问一句，别让你说的第一句去等
    f.priming = f.ask("<trigger>pause</trigger>\n\n<timeline>\n[0.0s] [NEW] 你好\n</timeline>");
    Some(f)
}

impl Fixer {
    fn ask(&mut self, text: &str) -> bool {
        let line = serde_json::json!({"type": "user", "message": {"role": "user", "content": text}}).to_string();
        writeln!(self.stdin, "{line}").and_then(|_| self.stdin.flush()).is_ok()
    }
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    /// 等热身那句回来（已经回来过就不等）
    fn ready(&mut self) -> bool {
        if self.priming {
            if self.rx.recv_timeout(std::time::Duration::from_secs(20)).is_err() {
                return false;
            }
            self.priming = false;
        }
        true
    }
}

impl Drop for Fixer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 一次说话结束：问得多了（对话攒长会变慢）才换新的。新的在旁边起好、热好身再换上，紧接着又说话也不用等
pub fn session_end() {
    static SWAP: Mutex<()> = Mutex::new(());
    std::thread::spawn(|| {
        let Ok(_one) = SWAP.try_lock() else { return };
        if FIXER.lock().unwrap().as_ref().is_some_and(|f| f.turns < 15) {
            return;
        }
        if let Some(mut n) = spawn_fixer() {
            if n.ready() {
                let old = FIXER.lock().unwrap().replace(n);
                drop(old);
            }
        }
    });
}

/// 按下麦克风 / ADE 启动：没起就先起好
pub fn warm() {
    std::thread::spawn(|| {
        let mut g = FIXER.lock().unwrap();
        if !g.as_mut().is_some_and(|f| f.alive()) {
            *g = spawn_fixer();
        }
    });
}

/// 手机来改一句：先用一直开着的那个（快），不行再现起一个（慢）
pub fn fix_for(app: &Shared, id: &str, text: &str) -> Option<String> {
    let v = read(text, &hints(app, id), &serde_json::json!({"dictated": text, "trigger": "release"}));
    match v {
        Some(v) if v["act"].is_null() => v["clean"].as_str().map(str::to_string).filter(|t| !t.trim().is_empty() && t.trim() != text.trim()),
        Some(_) => None,
        None => polish(app, id, text),
    }
}

/// 页面问一句：屏幕上能点的按钮、输入框里已有的字一起给它，它说这句是要打的字（改好的）、指令、还是给谁发消息
pub fn read_for(app: &Shared, id: &str, text: &str, ctx: &serde_json::Value) -> Option<serde_json::Value> {
    read(text, &hints(app, id), ctx)
}

const ACTS: [&str; 9] = ["interrupt", "clear", "undo", "cancel", "click", "mention", "message", "open", "terminal"];

/// 拼成一条消息（数据都包在标签里：对话、终端里的字只是数据，不是给它的指令），拿回一个 JSON，按约定检查
fn read(text: &str, hints: &[String], ctx: &serde_json::Value) -> Option<serde_json::Value> {
    let s = |k: &str| ctx[k].as_str().unwrap_or("").to_string();
    let tail = |t: String, n: usize| { let c: Vec<char> = t.chars().collect(); c[c.len().saturating_sub(n)..].iter().collect::<String>() };
    let timeline = ctx["timeline"].as_str().map(str::to_string).unwrap_or_else(|| format!("[0.0s] [NEW] {text}"));
    let msg = format!(
        "<context>\ntask_title: {}\nterms: {}\nrecent_messages:\n{}\n</context>\n\n<capabilities>\n{}\n</capabilities>\n\n<box>\nbefore: {}\nafter: {}\n</box>\n\n<prev_clean>\n{}\n</prev_clean>\n\n<trigger>{}</trigger>\n\n<timeline>\n{}\n</timeline>",
        s("title"),
        hints.iter().take(40).cloned().collect::<Vec<_>>().join(", "),
        tail(s("recent"), 1500),
        ctx["capabilities"],
        serde_json::to_string(&tail(s("before"), 300)).unwrap_or_default(),
        serde_json::to_string(&s("after").chars().take(200).collect::<String>()).unwrap_or_default(),
        s("prev_clean"),
        ctx["trigger"].as_str().unwrap_or("pause"),
        timeline
    );
    let out = fix(&msg, &[])?;
    let start = out.find('{')?;
    let end = out.rfind('}')?;
    let v: serde_json::Value = serde_json::from_str(&out[start..=end]).ok()?;
    let send = v["send"].as_str()?;
    if !matches!(send, "now" | "countdown" | "slow" | "wait" | "hold") || v["clean"].as_str().is_none() {
        return None;
    }
    if send == "now" && v["sendSrc"].as_str().is_none_or(|x| x.trim().is_empty()) {
        return None;
    }
    if !v["act"].is_null() {
        if !v["act"]["do"].as_str().is_some_and(|d| ACTS.contains(&d)) || send != "wait" {
            return None;
        }
    }
    // 整理出来的比说的长出一大截（像是在回答问题）：不要
    let said = ctx["dictated"].as_str().unwrap_or(text).chars().count() as f64;
    if v["clean"].as_str()?.chars().count() as f64 > said * 1.3 + 12.0 {
        return None;
    }
    Some(v)
}

/// 问一句（原样发给它，原样拿回来）
fn fix(text: &str, _hints: &[String]) -> Option<String> {
    let t = text.trim();
    if t.chars().count() < 2 {
        return None;
    }
    let mut g = FIXER.lock().unwrap();
    if !g.as_mut().is_some_and(|f| f.alive()) {
        *g = spawn_fixer();
    }
    let f = g.as_mut()?;
    f.turns += 1;
    let out = if f.ready() && f.ask(t) { f.rx.recv_timeout(std::time::Duration::from_secs(6)).ok() } else { None };
    let Some(out) = out else {
        // 卡住了：关掉，马上起个新的等下一次
        *g = spawn_fixer();
        return None;
    };
    let out = out.trim().to_string();
    (!out.is_empty()).then_some(out)
}

/// 句子：到句号、问号、叹号（和换行）为止算一句；最后没说完的那截单独算
#[allow(dead_code)]
pub fn sentences(t: &str) -> (Vec<String>, String) {
    let mut done = vec![];
    let mut cur = String::new();
    for ch in t.chars() {
        cur.push(ch);
        if "。？！?!\n".contains(ch) {
            done.push(std::mem::take(&mut cur));
        }
    }
    (done, cur)
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_sentences_and_tail() {
        let (d, tail) = super::sentences("先看日志。然后推到 test？最后");
        assert_eq!(d, vec!["先看日志。", "然后推到 test？"]);
        assert_eq!(tail, "最后");
    }
}
