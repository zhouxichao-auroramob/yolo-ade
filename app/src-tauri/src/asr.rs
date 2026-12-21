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
    let mut child = std::process::Command::new(exe)
        .arg("zh-CN")
        .args(hints(app, id))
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
    let mut count: std::collections::HashMap<String, usize> = Default::default();
    for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || "_-.".contains(c))) {
        let w = w.trim_matches(|c: char| ".-_".contains(c));
        if w.len() >= 3 && w.len() <= 40 && w.chars().any(|c| c.is_ascii_alphabetic()) && !w.chars().all(|c| c.is_ascii_digit()) {
            *count.entry(w.to_string()).or_default() += 1;
        }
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
