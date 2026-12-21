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
// 说了 30 句或者 10 分钟没用就关掉重开（对话越攒越长会变慢）

struct Fixer {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    turns: u32,
    used: std::time::Instant,
}

static FIXER: Mutex<Option<Fixer>> = Mutex::new(None);

const FIX_SYSTEM: &str = r#"你是 YOLO ADE 语音输入的大脑。用户按住麦克风对着一个编程 agent 的输入框说话，识别器每定下一句就交给你：你判断最新这句要做什么，并且把这次说的全部内容整理成用户真正想写的样子。
每次会给你：原文（语音识别出来的，可能有错字）、这个任务里最近的对话（用户和 agent 在聊什么、提到过哪些产品名 / 项目名 / 文件名）、常见的术语、输入框里现在的字、屏幕上能点的按钮、这个项目里别的任务的名字、能不能给同事发消息。
认名词时一定对照最近的对话和术语：识别器常把英文名、产品名听成发音相近的字母或词（比如把 Wiggle 听成 VG、wake），对话里提到过的名字优先。

你能调用的系统能力（只能用这些）：
1. type：最新这句是要打进输入框的内容（最常见）。text 写这次口述从开头到现在**整理后的全文**（不是只写这一句）：
   - 说话时常有的毛病都要收拾掉：前后说了两遍、换个说法又说一遍的（「如果不好的话查一查哪里。如果不好，查一查哪里不好。」→「如果不好，查一查哪里不好。」），只留最完整的那一遍；说到一半改口的，按改过的写；口头禅（嗯、那个、就是、我说的是）去掉；
   - 改同音错字、听错的英文名和代码名（对照最近的对话和术语），补标点；
   - 只整理，不添内容、不改意思、不回答问题、不加解释；上次整理好的部分没问题就照抄，保持稳定。
   - 另外判断用户是不是已经说完、想发出去了：ready 写 true 或 false。看内容和语气：整段话是一个完整的要求、最新这句是收尾的口气（「…就这样」「去做吧」「好了」「可以了」「辛苦了」「…吧。」、问完一个完整的问题），算 true；话说到一半、还在列条目、「然后」「还有」「另外」结尾、在犹豫，算 false。拿不准就 false。
2. send：把输入框里的字发给 agent（「发送」「发吧」「就这样发」「发出去」）。
3. interrupt：打断 agent 手上正在做的（「打断」「先停下」「别做了」）。
4. clear：清掉这次说进输入框的字（「清空」「全删了」「重新说」）。
5. undo：去掉刚才说的上一句（「上一句不要」「刚才那句删掉」）。
6. replace：改输入框里的字（「把 A 改成 B」「不是 X 是 Y」）。old 写输入框里要改的那段原字，new 写改成什么。
   用户在纠正自己刚才说的（「我说的是 X」「是 X 不是…」「不对，是 X」「X，我说的是 X」）也是 replace：old 写输入框里被听错的那个词（对照上下文判断是哪个），new 写 X；这句纠正本身不打进输入框。
7. click：点屏幕上的一个按钮（「选 A」「第一个」「用推荐的」「同意」「点继续」）。arg 写按钮列表里那个按钮的原字，必须是列表里有的。
8. mention：把话转给本项目另一个任务（「跟登录那个任务说…」「问一下 xx 任务…」）。task 写任务列表里那个任务的原名，text 写要转的话。
9. message：给同事发一条消息（「跟张三说…」「告诉张三…」「把这个发给张三」）。只有「能给同事发消息：是」时才可以用。to 写人名，text 写要发的话；要发的就是输入框里的字时 text 写 "@box"。不会马上发出去，会放进输入框等用户说发送。
10. open：打开本项目另一个任务（「去看 xx 任务」「切到 xx」）。task 写任务原名。
11. terminal：打开底部终端（「打开终端」「看一下终端」）。

规则：拿不准就用 type。一句话里同时有内容和指令（「帮我看下日志，发送」），先 type 内容，再给指令：用 then 写第二个动作。
只输出一行 JSON，不要别的，例如：
{"do":"type","text":"把这个提交推到 test 分支，然后跑一下单元测试。","ready":true}
{"do":"click","arg":"1A（推荐）"}
{"do":"type","text":"帮我看下日志。","then":{"do":"send"}}
{"do":"message","to":"张三","text":"第三项明天给你。"}"#;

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
    Some(Fixer { child, stdin, rx, turns: 0, used: std::time::Instant::now() })
}

/// 按下麦克风就先把它起好（第一句要等它起来，七八秒）
pub fn warm() {
    std::thread::spawn(|| {
        let mut g = FIXER.lock().unwrap();
        let stale = g.as_mut().is_none_or(|f| !matches!(f.child.try_wait(), Ok(None)) || f.turns >= 30 || f.used.elapsed().as_secs() > 600);
        if stale {
            if let Some(mut f) = g.take() {
                let _ = f.child.kill();
                let _ = f.child.wait();
            }
            *g = spawn_fixer();
        }
    });
}

/// 手机来改一句：先用一直开着的那个（快），不行再现起一个（慢）
pub fn fix_for(app: &Shared, id: &str, text: &str) -> Option<String> {
    let v = read(text, &hints(app, id), &serde_json::json!({"dictated": text}));
    match v {
        Some(v) if v["do"] == "type" && v["then"].is_null() => v["text"].as_str().map(str::to_string).filter(|t| t.trim() != text.trim()),
        Some(_) => None,
        None => polish(app, id, text),
    }
}

/// 页面问一句：屏幕上能点的按钮、输入框里已有的字一起给它，它说这句是要打的字（改好的）、指令、还是给谁发消息
pub fn read_for(app: &Shared, id: &str, text: &str, ctx: &serde_json::Value) -> Option<serde_json::Value> {
    read(text, &hints(app, id), ctx)
}

/// 能做的动作（跟页面上执行的一一对应）；别的一律当成要打的字
const ACTS: [&str; 11] = ["type", "send", "interrupt", "clear", "undo", "replace", "click", "mention", "message", "open", "terminal"];

fn read(text: &str, hints: &[String], ctx: &serde_json::Value) -> Option<serde_json::Value> {
    let t = text.trim();
    let n = t.chars().count() as f64;
    let list = |k: &str, max: usize| ctx[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).take(max).map(|x| format!("「{x}」")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let boxed: String = { let b: Vec<char> = ctx["box"].as_str().unwrap_or("").chars().collect(); b[b.len().saturating_sub(300)..].iter().collect() };
    let msg = format!(
        "最近的对话：\n{}\n术语：{}\n输入框里现在的字：{}\n按钮：{}\n别的任务：{}\n能给同事发消息：{}\n这次口述从开头到现在的原文：{}\n上次整理好的：{}\n最新这句（原文）：{t}",
        { let r: Vec<char> = ctx["recent"].as_str().unwrap_or("").chars().collect(); r[r.len().saturating_sub(1500)..].iter().collect::<String>() },
        hints.iter().take(40).cloned().collect::<Vec<_>>().join("、"),
        if boxed.trim().is_empty() { "（空）".into() } else { boxed },
        list("buttons", 24),
        list("tasks", 30),
        if ctx["people"].as_bool().unwrap_or(false) { "是" } else { "否" },
        ctx["dictated"].as_str().unwrap_or(t),
        ctx["cleaned"].as_str().filter(|c| !c.is_empty()).unwrap_or("（还没有）")
    );
    let out = fix(&msg, &[])?;
    let line = out.lines().map(str::trim).find(|l| l.starts_with('{'))?;
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let ok = |v: &serde_json::Value| v["do"].as_str().is_some_and(|d| ACTS.contains(&d));
    if !ok(&v) || (!v["then"].is_null() && !ok(&v["then"])) {
        return None;
    }
    // 整理出来的比说的长出一大截（像是在回答问题）：不要
    if v["do"] == "type" {
        let all = ctx["dictated"].as_str().map_or(n, |d| d.chars().count() as f64);
        let m = v["text"].as_str()?.chars().count() as f64;
        if !(m > 0.0 && m < all * 1.3 + 12.0) {
            return None;
        }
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
    let ok = g.as_mut().is_some_and(|f| matches!(f.child.try_wait(), Ok(None)) && f.turns < 30);
    if !ok {
        if let Some(mut f) = g.take() {
            let _ = f.child.kill();
            let _ = f.child.wait();
        }
        *g = spawn_fixer();
    }
    let f = g.as_mut()?;
    while f.rx.try_recv().is_ok() {}
    let msg = t.to_string();
    let line = serde_json::json!({"type": "user", "message": {"role": "user", "content": msg}}).to_string();
    writeln!(f.stdin, "{line}").ok()?;
    f.stdin.flush().ok()?;
    f.turns += 1;
    f.used = std::time::Instant::now();
    // 第一句要等它起来
    let wait = if f.turns == 1 { 20 } else { 6 };
    let out = f.rx.recv_timeout(std::time::Duration::from_secs(wait));
    if out.is_err() {
        // 卡住了：关掉，下次重开
        if let Some(mut f) = g.take() {
            let _ = f.child.kill();
            let _ = f.child.wait();
        }
        return None;
    }
    let out = out.ok()?;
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
