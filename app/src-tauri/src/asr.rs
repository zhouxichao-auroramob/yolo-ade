//! 输入框的语音输入：App 里带的 yade-asr（Swift，用这台电脑自带的语音识别）录音转字，
//! 说的过程中一段段推给页面（事件 asr）；停下后用当前任务那一家最便宜的模型改错字、补标点（改不了就用原文）

use crate::Shared;
use yade_core::model::ModelSpec;
use crate::myvoice::{Ear, Run};
use std::io::{BufRead, Write};
use std::sync::Mutex;
use tauri::{Emitter, Manager};

/// 正在录的那个和它的号：旧的退出时认得出自己已经被换掉，不会把新的收走
static CHILD: Mutex<Option<(u64, std::process::Child)>> = Mutex::new(None);

fn helper() -> Option<std::path::PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join("yade-asr");
    p.exists().then_some(p)
}

/// 开始录：已经在录就先停掉那个
pub fn start(handle: tauri::AppHandle, app: &Shared, id: &str) -> Result<(), String> {
    prime(app, id);
    crate::hearfix::prime(app, id);
    let mut args = vec![];
    if let Some(p) = keep_new() {
        args.extend(["--keep".to_string(), p.to_string_lossy().into_owned()]);
    }
    args.push("zh-CN".into());
    args.extend(hints_ready(app, id));
    run(handle, args)
}

/// 语音模式：一直听着，不留录音。id 是眼前的任务（可以没有）
pub fn start_long(handle: tauri::AppHandle, app: &Shared, id: &str) -> Result<(), String> {
    let mut args = vec!["--long".to_string(), "zh-CN".into()];
    args.extend(if id.is_empty() { PEOPLE.lock().unwrap().as_ref().map(|c| c.1.iter().take(40).cloned().collect()).unwrap_or_default() } else { hints_ready(app, id) });
    run(handle, args)
}

fn run(handle: tauri::AppHandle, args: Vec<String>) -> Result<(), String> {
    static NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    // 一次只起一个：连着点两下，后一个等前一个起完再换掉它
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    cancel();
    let exe = helper().ok_or("这个版本没带语音识别的小工具，重新装一下 ADE")?;
    let mut child = std::process::Command::new(exe)
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("语音识别起不来：{e}"))?;
    let out = child.stdout.take().ok_or("语音识别没有输出")?;
    let long = args.first().is_some_and(|a| a == "--long");
    let no = NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *CHILD.lock().unwrap() = Some((no, child));
    // 上一个小工具没念完的不带过来：不然切去听写也会接着出声
    crate::voice_out::hush();
    std::thread::spawn(move || {
        let mine = || CHILD.lock().unwrap().as_ref().is_some_and(|c| c.0 == no);
        let mut only = OnlyMe::new();
        for v in lines_of(out) {
            // 你一开口就把念话的备好，等你说完正好用上
            if long && v["voice"] == true {
                crate::voice_out::warm(handle.state::<Shared>().inner());
            }
            for v in only.pass(v) {
                if mine() {
                    let _ = handle.emit("asr", v);
                }
            }
        }
        only.ear.done();
        // 小工具退出了（正常结束、出错）：收掉进程。已经被换掉的不用管，也别让页面以为新的那个停了
        let old = { let mut c = CHILD.lock().unwrap(); if c.as_ref().is_some_and(|c| c.0 == no) { c.take() } else { None } };
        if let Some((_, mut c)) = old {
            let _ = c.wait();
            let _ = handle.emit("asr", serde_json::json!({"end": true}));
        }
    });
    Ok(())
}

pub(crate) fn lines_of(out: impl std::io::Read) -> impl Iterator<Item = serde_json::Value> {
    std::io::BufReader::new(out).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok())
}

fn pcm_in(v: &serde_json::Value) -> Option<Vec<u8>> {
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v["pcm"].as_str()?).ok()
}
fn runs_in(v: &serde_json::Value) -> Vec<Run> {
    v["runs"].as_array().into_iter().flatten().filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_f64()? as f32, r[2].as_f64()? as f32))).collect()
}

/// 小工具说的话过一遍手：旁边的人说的字去掉，声音自己留着用，不往外给
struct OnlyMe {
    ear: Ear,
    /// 识别出的字（partial、also）最近一次的样子
    last: Vec<Shown>,
}
struct Shown {
    kind: &'static str,
    text: String,
    runs: Vec<Run>,
    given: String,
}

impl OnlyMe {
    fn new() -> Self {
        OnlyMe { ear: Ear::new(), last: vec![] }
    }
    fn mine(&self, text: &str, runs: &[Run]) -> String {
        let kept = self.ear.mine(runs);
        // 一个字没去掉：用识别器排好的
        if kept.chars().count() == runs.iter().map(|r| r.0.chars().count()).sum::<usize>() { text.to_string() } else { kept.trim().to_string() }
    }
    fn pass(&mut self, mut v: serde_json::Value) -> Vec<serde_json::Value> {
        // 多听了一点声音：刚写上去的字可能要改
        if let Some(b) = pcm_in(&v) {
            self.ear.hear(&b);
            let mut out = vec![];
            for i in 0..self.last.len() {
                let l = &self.last[i];
                let now = self.mine(&l.text, &l.runs);
                if now != l.given {
                    out.push(serde_json::json!({l.kind: now}));
                    self.last[i].given = now;
                }
            }
            return out;
        }
        if let Some(k) = ["partial", "also", "final"].into_iter().find(|k| v[*k].is_string()) {
            let (text, runs) = (v[k].as_str().unwrap_or("").to_string(), runs_in(&v));
            if !runs.is_empty() {
                let now = self.mine(&text, &runs);
                v = serde_json::json!({k: now});
                self.last.retain(|l| l.kind != k);
                if k != "final" {
                    self.last.push(Shown { kind: k, text, runs, given: now });
                }
            }
        }
        vec![v]
    }
}

pub(crate) fn tell(line: &str) {
    if let Some((_, c)) = CHILD.lock().unwrap().as_mut() {
        if let Some(i) = c.stdin.as_mut() {
            let _ = writeln!(i, "{line}");
        }
    }
}

/// 测试用：换成一个假的小工具
#[cfg(test)]
pub(crate) fn fake(c: Option<std::process::Child>) {
    if let Some((_, mut c)) = std::mem::replace(&mut *CHILD.lock().unwrap(), c.map(|c| (0, c))) {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// 语音模式：这句处理完了，另起一段接着听。keep：这会儿你要是已经又开口了，从你开口那一刻算起
pub fn next(keep: bool) {
    tell(if keep { "next keep" } else { "next" });
}

/// 用系统嗓音念一句 / 别念了（小工具开着时才有声音）。平时走 voice_out，它不行才到这里
pub fn say(text: &str) {
    tell(&format!("say {}", text.split_whitespace().collect::<Vec<_>>().join(" ")));
}
pub fn hush() {
    tell("hush");
}

/// 这个任务最近的对话，最多 n 个字：语音模式按场景改听错的字用
pub fn talk_tail(app: &Shared, id: &str, n: usize) -> String {
    tail_of(&known(app, id).talk, n)
}

// ---------- 最近 20 次语音留在本机：录音、给模型的上下文、它怎么答的。认错字时能回头查 ----------
static KEEP: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// 放听写录音和语音记录的地方，只有你自己能看
pub(crate) fn voice_dir() -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let dir = yade_core::store::workspace_root().join("run/voice");
    std::fs::create_dir_all(&dir).ok()?;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    Some(dir)
}

fn keep_new() -> Option<std::path::PathBuf> {
    let dir = voice_dir()?;
    let p = dir.join(format!("{}.m4a", yade_core::now_ms()));
    *KEEP.lock().unwrap() = Some(p.clone());
    let mut old: Vec<_> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|x| x == "m4a" || x == "jsonl")).filter_map(|f| f.file_stem()?.to_str()?.parse::<i64>().ok()).collect();
    old.sort();
    old.dedup();
    for t in old.iter().take(old.len().saturating_sub(19)) {
        for x in ["m4a", "jsonl"] {
            let _ = std::fs::remove_file(dir.join(format!("{t}.{x}")));
        }
    }
    Some(p)
}

fn trace(ask: &str, answer: Option<&str>) {
    let Some(p) = KEEP.lock().unwrap().as_ref().map(|p| p.with_extension("jsonl")) else { return };
    let by = FIXER.lock().unwrap().as_ref().map(|f| (f.cli.clone(), f.took.last().copied())).unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{}", serde_json::json!({"at": yade_core::now_ms(), "ask": ask, "answer": answer, "cli": by.0, "ms": by.1}));
    }
}

/// 手机最近传来的那段
static PHONE: Mutex<Option<Ear>> = Mutex::new(None);

/// 小工具的 --file 模式：一整段录音转成字。卡住了 100 秒自己结束，不留在后台
fn read_file(audio: &std::path::Path, hints: Vec<String>) -> Result<(std::process::Child, std::process::ChildStdout), String> {
    let exe = helper().ok_or("电脑上的 ADE 没带语音识别的小工具，重新装一下 ADE")?;
    let mut child = std::process::Command::new("/usr/bin/perl")
        .args(["-e", "alarm 100; exec @ARGV"])
        .arg(exe)
        .arg("--file")
        .arg(audio)
        .arg("zh-CN")
        .args(hints)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("语音识别起不来：{e}"))?;
    let out = child.stdout.take().ok_or("语音识别没有输出")?;
    Ok((child, out))
}

/// 留着的那些录音，旧的在前
pub fn kept() -> Vec<std::path::PathBuf> {
    let dir = yade_core::store::workspace_root().join("run/voice");
    let mut l: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "m4a") && p.file_stem().is_some_and(|n| n.to_string_lossy().parse::<i64>().is_ok())).collect();
    l.sort();
    l
}

/// 一段录音里的声音一块块交给 hear，返回认出的字
pub fn pcm_of_file(audio: &std::path::Path, mut hear: impl FnMut(&[u8])) -> Vec<Run> {
    let Ok((mut child, out)) = read_file(audio, vec![]) else { return vec![] };
    let mut runs = vec![];
    for v in lines_of(out) {
        if let Some(b) = pcm_in(&v) {
            hear(&b);
        } else if v["final"].is_string() {
            runs = runs_in(&v);
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    runs
}

/// 手机传来的一段录音转成字（手机自己没有能用的语音识别时）：同一个小工具的 --file 模式。
/// 先把原文还给手机（快），改错字另外走 voice_polish，跟电脑上一样
pub fn transcribe_file(app: &Shared, id: &str, audio: &std::path::Path) -> Result<String, String> {
    let (mut child, out) = read_file(audio, hints(app, id))?;
    let id = id.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut main, mut only) = (String::new(), OnlyMe::new());
        for v in lines_of(out).flat_map(|v| only.pass(v)) {
            if let Some(e) = v["error"].as_str() {
                let _ = tx.send(Err(e.to_string()));
            } else if let Some(f) = v["final"].as_str() {
                main = f.trim().to_string();
                let _ = tx.send(Ok(main.clone()));
            } else if let Some(a) = v["also"].as_str() {
                also_add(&id, &main, a);
            }
        }
        // 边说边传，后一次包着前一次：说完了再从最后那次里学
        *PHONE.lock().unwrap() = Some(only.ear);
        let _ = child.wait();
    });
    // 主的一出来就还给手机；对照的那份晚一点到，记着，改错字时用
    rx.recv().unwrap_or_else(|_| Err("电脑没认出来，再说一次".into()))
}

/// 手机的录音转字时，另一个识别器听到的：哪个任务、主的那份、对照的那份。
/// 边说边转，每次都是整段重来，所以同一段只留最新的
static ALSO: Mutex<Vec<(String, String, String)>> = Mutex::new(vec![]);

fn letters(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn also_add(id: &str, main: &str, also: &str) {
    let mut l = ALSO.lock().unwrap();
    l.push((id.to_string(), letters(main), also.trim().to_string()));
    let n = l.len().saturating_sub(12);
    l.drain(..n);
}

/// 这段话对照的那份：说得久了录音会换段，一段段按顺序接起来
pub fn also_of(id: &str, heard: &str) -> String {
    let (l, mut left, mut out) = (ALSO.lock().unwrap(), letters(heard), vec![]);
    let mut mine: Vec<_> = l.iter().filter(|x| x.0 == id && !x.1.is_empty()).collect();
    // 长的先认：同一段的旧结果是新结果的前半截
    mine.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    for (_, main, also) in mine {
        if let Some(at) = left.find(main.as_str()) {
            out.push((at, also.as_str()));
            // 位置不能变，换成等长的空白
            left.replace_range(at..at + main.len(), &" ".repeat(main.len()));
        }
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect::<Vec<_>>().join(" ")
}

/// 这个任务里的专有名词：标题、项目名、最近几条话里的英文词 / 代码名 / 文件名（出现越多越靠前，最多 100 个）
fn hints(app: &Shared, id: &str) -> Vec<String> {
    let k = known(app, id);
    // 人名放最前：说「给某某发消息」时先把名字认对
    people_names().into_iter().take(20).chain(k.en).take(100).collect()
}

/// 这个任务最近的一长段对话（听错的字靠它按场景认出来），和里面的英文名。说一句要问好几次，1 分钟内不重读
#[derive(Clone, Default)]
struct Known {
    en: Vec<String>,
    talk: String,
    /// 反复出现的词，按读音找听错的用
    words: std::sync::Arc<crate::sounds::Words>,
}

static KNOWN_NOW: Mutex<Option<(String, i64, Known)>> = Mutex::new(None);

/// 开录音用的：只拿手上现成的，没有就先不给。点了就得马上开始听，不能等翻完会话记录（要好几秒）；旧了的后台去更新
fn hints_ready(app: &Shared, id: &str) -> Vec<String> {
    let en = KNOWN_NOW.lock().unwrap().as_ref().filter(|k| k.0 == id).map(|k| k.2.en.clone());
    let people = PEOPLE.lock().unwrap().as_ref().map(|c| c.1.clone());
    if en.is_none() || people.is_none() {
        let (app, id) = (app.clone(), id.to_string());
        std::thread::spawn(move || hints(&app, &id));
    }
    people.unwrap_or_default().into_iter().take(20).chain(en.unwrap_or_default()).take(100).collect()
}

fn known(app: &Shared, id: &str) -> Known {
    use KNOWN_NOW as C;
    // 同时来问的等第一个读完，不各读一遍
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let now = yade_core::now_ms();
    if let Some((i, at, k)) = C.lock().unwrap().as_ref() {
        if i == id && now - at < 60_000 {
            return k.clone();
        }
    }
    // 开了转翻译的，会话里你说的是英文：换回你的原话，不然读音对不上
    let msgs: Vec<_> = app.scanner.detail_n(&app.store, id, 300).map(|mut d| { crate::translate::put(app, &mut d); crate::voiced::attach(id, &mut d.messages); d.messages }).unwrap_or_default().into_iter().filter(|m| (m.role == "user" || m.role == "assistant") && !m.text.trim_start().starts_with("[ADE")).collect();
    let talk = talk_of(&msgs);
    // 「常说的词」不从语音来的话里学：没改对就发出去的错字会被当成你常说的，下次反过来把对的带偏
    let typed: Vec<_> = msgs.iter().filter(|m| !m.voice).cloned().collect();
    let words = std::sync::Arc::new(crate::sounds::words(&format!("{}\n{}", talk_of(&typed), my_words(app))));
    let k = Known { en: names_in(app, id, &msgs), talk, words };
    *C.lock().unwrap() = Some((id.to_string(), now, k.clone()));
    k
}

/// 你最近在各个任务里说过的话：平时怎么叫一样东西，都在这里。10 分钟内不重读
fn my_words(app: &Shared) -> String {
    static C: Mutex<Option<(i64, String)>> = Mutex::new(None);
    let now = yade_core::now_ms();
    if let Some((at, t)) = C.lock().unwrap().as_ref() {
        if now - at < 600_000 {
            return t.clone();
        }
    }
    let mut l: Vec<_> = crate::merged_overview(app).conversations.into_iter().filter(|c| c.parent.is_none() && !c.archived).collect();
    l.sort_by_key(|c| std::cmp::Reverse(c.last_at));
    let mut said: Vec<(i64, String)> = vec![];
    for c in l.into_iter().take(12) {
        let Some(mut d) = app.scanner.detail_n(&app.store, &c.id, 150) else { continue };
        crate::translate::put(app, &mut d);
        crate::voiced::attach(&c.id, &mut d.messages);
        // 短的才是随口说的；长的多半是贴进来的。语音来的不算，里面可能有没改对的字
        said.extend(d.messages.into_iter().filter(|m| m.role == "user" && !m.voice && !m.text.trim_start().starts_with(['[', '<', '/', '!']) && m.text.chars().count() <= 200).map(|m| (m.at, m.text.split_whitespace().collect::<Vec<_>>().join(" "))));
    }
    said.sort_by_key(|x| std::cmp::Reverse(x.0));
    let (mut out, mut left) = (vec![], 5000usize);
    for (_, t) in said {
        let n = t.chars().count() + 3;
        if n > left {
            break;
        }
        left -= n;
        out.push(format!("- {t}"));
    }
    out.reverse();
    let t = out.join("\n");
    *C.lock().unwrap() = Some((now, t.clone()));
    t
}

/// 从最近往前装，装满为止；一条太长的留头尾（结论在头尾），别让一条占满
fn talk_of(msgs: &[yade_core::model::Message]) -> String {
    let (mut out, mut left) = (vec![], TALK);
    for m in msgs.iter().rev() {
        let c: Vec<char> = m.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
        let t: String = if c.len() <= 700 { c.iter().collect() } else { c[..350].iter().chain(['…'].iter()).chain(c[c.len() - 350..].iter()).collect() };
        let n = t.chars().count() + 12;
        if n > left {
            break;
        }
        left -= n;
        out.push(format!("- {}{}: {t}", m.role, if m.voice { "（语音转的，可能有错字）" } else { "" }));
    }
    out.reverse();
    out.join("\n")
}
const TALK: usize = 20_000;

/// 英文词 / 代码名 / 文件名，出现越多越靠前
fn names_in(app: &Shared, id: &str, msgs: &[yade_core::model::Message]) -> Vec<String> {
    let mut text = String::new();
    if let Some(t) = app.store.tasks().into_iter().find(|x| x.id == id) {
        text += &t.title;
        text.push('\n');
        text += &t.project;
        text.push('\n');
    }
    for (i, m) in msgs.iter().rev().take(120).enumerate() {
        let t: String = m.text.chars().take(if i < 12 { 3000 } else { 800 }).collect();
        // 整段英文的话（代码、日志、译文）：只要缩写和专名，普通单词（the、again）不算术语
        let zh = t.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)).count() * 8 > t.len() / 3;
        if zh {
            text += &t;
        } else {
            text += &t.split(|c: char| !(c.is_ascii_alphanumeric() || "_-.".contains(c))).filter(|w| w.chars().skip(1).any(|c| c.is_ascii_uppercase())).collect::<Vec<_>>().join(" ");
        }
        text.push('\n');
    }
    for (_, l) in background(app).into_iter().filter(|x| x.0 != id) {
        text += &l;
        text.push('\n');
    }
    for p in app.store.projects() {
        text += &p.name;
        text.push('\n');
    }
    let mut count: std::collections::HashMap<String, usize> = Default::default();
    let mut add = |w: &str, n: usize| {
        let w = w.trim_matches(|c: char| ".-_".contains(c));
        if w.len() >= 3 && w.len() <= 40 && w.chars().any(|c| c.is_ascii_alphabetic()) && !w.chars().all(|c| c.is_ascii_digit())
            // 提交号、任务编号这种乱码：没人会念
            && !(w.len() >= 4 && w.chars().any(|c| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_hexdigit() || c == '-')) {
            *count.entry(w.to_string()).or_default() += n;
        }
    };
    for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || "_-.".contains(c))) {
        add(w, 1);
        // ArrowTapWiggle、promotion_revenue：拆开的每一段也算（说话时多半只说其中一个词）
        let mut part = String::new();
        let chars: Vec<char> = w.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            // eCPM、iOS 是一个词，不拆出 CPM
            let upper_start = c.is_ascii_uppercase() && i > 1 && (chars[i - 1].is_ascii_lowercase() || chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase()));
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
    v.into_iter().map(|x| x.0).take(80).collect()
}

/// 说完了：停录音，等最后的结果（会再推一个 final）
pub fn stop() {
    tell("stop");
}

/// 页面上点了不要：马上摘下来，等它退出的事放后台，窗口不跟着停
pub fn cancel_soon() {
    let old = CHILD.lock().unwrap().take();
    std::thread::spawn(move || end(old));
}

/// 不要了：直接结束
pub fn cancel() {
    let old = CHILD.lock().unwrap().take();
    end(old);
}

fn end<G>(old: Option<(G, std::process::Child)>) {
    if let Some((_, mut c)) = old {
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

// ---------- 停下来就整理：一个一直开着的模型，整理全文、听指令、判断发不发 ----------
// 哪一家：helper::for_voice 说了算（你选的，或者跟任务的主 agent）；没有、慢、答不上来就换下一家。
// 旁边还备着另一家：头一家几秒没回，同一句马上也问它，谁先答用谁
// 每次现起一个 CLI 要 3～8 秒；一直开着，一句 1～3 秒。
// 问了 15 次以上，这次说完后在旁边起一个新的换上（对话越攒越长会变慢，也顺便重新看哪家剩得多）

/// 边说边改用的场景：短一些，问得勤，要快
pub(crate) fn live_scene(app: &Shared, id: &str) -> String {
    let k = known(app, id);
    let title = app.store.tasks().into_iter().find(|x| x.id == id).map(|t| t.title).unwrap_or_default();
    format!(
        "<scene>\n任务：{title}\n名字和术语：{}\n常联系的人：{}\n最近的对话：\n{}\n</scene>",
        k.en.join("、"),
        people_names().join("、"),
        no_tags(&tail_of(&k.talk, 5000))
    )
}
/// 尖括号换掉：聊的内容里有标签，也不会被当成提示里的分段
pub(crate) fn no_tags(t: &str) -> String {
    t.replace('<', "＜").replace('>', "＞")
}

/// 这几家能一直开着、随时问
pub(crate) fn can_stay(cli: &str) -> bool {
    matches!(cli, "claude" | "codex" | "agy")
}

pub(crate) struct Fixer {
    cli: String,
    model: Option<String>,
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: std::sync::mpsc::Receiver<String>,
    /// Codex 的对话编号
    thread: String,
    pub(crate) turns: u32,
    effort: String,
    /// 上次给过它的背景（别的任务在做什么、常联系的人）：没变就不重复给
    pub(crate) bg: String,
    /// 上面那份背景是哪个任务的
    bg_id: String,
    /// 最近几次答一句花了多久（毫秒）
    took: Vec<i64>,
    /// 替补顶上来的：这次说完就换回来
    stand_in: bool,
}

static FIXER: Mutex<Option<Fixer>> = Mutex::new(None);
/// 备着的另一家
static SPARE: Mutex<Option<Fixer>> = Mutex::new(None);
/// 头一家这么久没回，就同时问替补；一共最多等这么久
const HEDGE: std::time::Duration = std::time::Duration::from_millis(3500);
const GIVE_UP: std::time::Duration = std::time::Duration::from_secs(10);
/// 刚试过不行的几家（没登录、没额度）：10 分钟内不再试
static BAD: Mutex<Vec<(String, i64)>> = Mutex::new(vec![]);
/// 最近答得慢的几家：10 分钟内排到后面（都慢就还是按剩得多的来）。说完一句要等它判断发不发，慢几秒就很明显
static SLOW: Mutex<Vec<(String, i64)>> = Mutex::new(vec![]);
const SLOW_MS: i64 = 4500;

/// 语音的系统提示（跟 GPT、Gemini 一起定的：整理全文 + 判断指令 + 判断发不发；拿到的是带停顿的时间线）
const FIX_SYSTEM: &str = include_str!("voice_prompt.txt");
const HELLO: &str = "<trigger>pause</trigger>\n\n<timeline>\n[0.0s] [NEW] 你好\n</timeline>";

/// 按 helper::for_voice 排好的来：刚试过不行的跳过，最近慢的、not 那家放后面
fn line_up(app: &Shared, id: &str, not: Option<&str>) -> Vec<ModelSpec> {
    let now = yade_core::now_ms();
    let recent = |l: &Mutex<Vec<(String, i64)>>| { let mut l = l.lock().unwrap(); l.retain(|x| now - x.1 < 600_000); l.iter().map(|x| x.0.clone()).collect::<Vec<_>>() };
    let (bad, slow) = (recent(&BAD), recent(&SLOW));
    let mut l = crate::helper::for_voice(app, id);
    l.retain(|s| !bad.contains(&s.cli));
    l.sort_by_key(|s| (not == Some(s.cli.as_str()), slow.contains(&s.cli)));
    l
}

/// 起一个能用的，真答得出来才算
pub(crate) fn start_one(app: &Shared, id: &str, job: &Job, not: Option<&str>) -> Option<Fixer> {
    line_up(app, id, not).into_iter().find_map(|s| {
        let f = Fixer::start(app, &s.cli, &Job { model: s.model.as_deref(), effort: s.effort.as_deref(), ..*job });
        if f.is_none() {
            BAD.lock().unwrap().push((s.cli, yade_core::now_ms()));
        }
        f
    })
}

/// 开着的这个是不是现在该用的（换了任务、改了选择就不是了）
pub(crate) fn still_right(app: &Shared, id: &str, f: &Fixer) -> bool {
    line_up(app, id, None).first().is_none_or(|s| s.cli == f.cli && s.model == f.model && s.effort.as_deref().unwrap_or("low") == f.effort)
}

fn spawn_fixer(app: &Shared, id: &str, not: Option<&str>) -> Option<Fixer> {
    start_one(app, id, &Job { what: "voice", sys: FIX_SYSTEM, hello: HELLO, note: "按上面的格式只输出 JSON，不用任何工具", ok: |r| r.contains("\"clean\""), model: None, effort: None }, not)
}

/// 一行输出里的「这次答完了」：答的内容（出错是空的）；不是就 None。part 攒 Codex 分开给的正文
fn answer_of(cli: &str, v: &serde_json::Value, part: &mut String) -> Option<String> {
    match cli {
        "claude" => (v["type"] == "result").then(|| v["result"].as_str().unwrap_or("").to_string()),
        "agy" => (v["event"] == "result").then(|| v["result"]["response"].as_str().unwrap_or("").to_string()),
        _ => {
            if v["method"] == "item/completed" && v["params"]["item"]["type"] == "agentMessage" {
                *part = v["params"]["item"]["text"].as_str().unwrap_or("").to_string();
            }
            // 起对话时的回复：把编号带出来
            if let Some(t) = v["result"]["thread"]["id"].as_str() {
                return Some(t.to_string());
            }
            (v["method"] == "turn/completed" || v.get("error").is_some()).then(|| std::mem::take(part))
        }
    }
}

/// 常驻的模型拿来做什么：系统提示、起好后先问的那一句、怎样算答对了；用哪个型号、档位（不写就是这家最便宜的、低档）
#[derive(Clone, Copy)]
pub(crate) struct Job<'a> {
    /// 哪个用处：用量按这个分开记
    pub what: &'static str,
    pub sys: &'a str,
    pub hello: &'a str,
    /// agy 没有单独的系统提示：接在后面提醒它每条消息怎么答
    pub note: &'a str,
    pub ok: fn(&str) -> bool,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

impl Fixer {
    pub(crate) fn start(app: &Shared, cli: &str, job: &Job) -> Option<Fixer> {
        let dir = yade_core::store::workspace_root().join("run/quick");
        std::fs::create_dir_all(&dir).ok()?;
        let off = dir.join("hooks-off.json");
        if !off.exists() {
            std::fs::write(&off, r#"{"disableAllHooks":true}"#).ok()?;
        }
        let model = job.model.map(str::to_string).or_else(|| crate::suggest::cheap_model(app, cli));
        // 真正跑的型号：Claude 没指定就是 haiku；别家没指定是空的（用它自己的默认）
        let runs = model.clone().unwrap_or_else(|| if cli == "claude" { "haiku" } else { "" }.to_string());
        let level = job.effort.unwrap_or("low").to_string();
        let cmd = match cli {
            "claude" => format!(
                r#"exec claude -p --model {}{} --input-format stream-json --output-format stream-json --verbose --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands --settings "{}" --system-prompt "$YADE_FIX_SYS""#,
                runs,
                job.effort.map(|e| format!(" --effort {e}")).unwrap_or_default(),
                off.display()
            ),
            "codex" => "codex app-server".to_string(),
            "agy" => format!("agy -p='' {} --effort {level} --input-format stream-json --output-format stream-json --disable-slash-commands", model.as_ref().map(|m| format!("--model {m}")).unwrap_or_default()),
            _ => return None,
        };
        let mut child = std::process::Command::new("/bin/zsh")
            .args(["-l", "-i", "-c", &cmd])
            .env("YADE_FIX_SYS", job.sys)
            .current_dir(&dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        let out = child.stdout.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let kind = cli.to_string();
        let (what, name) = (job.what, runs);
        std::thread::spawn(move || {
            let mut part = String::new();
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                if let Some(u) = crate::helper::used_of(&kind, &v) {
                    crate::helper::add(what, &kind, &name, u);
                }
                if let Some(a) = answer_of(&kind, &v, &mut part) {
                    if tx.send(a).is_err() {
                        break;
                    }
                }
            }
        });
        let mut f = Fixer { cli: cli.to_string(), model, child, stdin, rx, thread: String::new(), turns: 0, effort: level, bg: String::new(), bg_id: String::new(), took: vec![], stand_in: false };
        let wait = std::time::Duration::from_secs(25);
        if cli == "codex" {
            f.write(serde_json::json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "yolo-ade", "version": "1"}}}))?;
            f.write(serde_json::json!({"method": "initialized", "params": {}}))?;
            let mut p = serde_json::json!({"ephemeral": true, "baseInstructions": job.sys, "sandbox": "read-only", "approvalPolicy": "never"});
            if let Some(m) = &f.model {
                p["model"] = m.clone().into();
            }
            f.write(serde_json::json!({"id": 2, "method": "thread/start", "params": p}))?;
            f.thread = f.rx.recv_timeout(wait).ok().filter(|t| !t.is_empty())?;
        }
        // 第一次问最慢（光起着进程不够，得真问过一句）：起好马上自己先问一句，别让你说的第一句去等；也顺便看它是不是真能用
        let hello = if cli == "agy" { format!("{}\n\n---\n以后每条消息都是一次调用，{}。第一条：\n{}", job.sys, job.note, job.hello) } else { job.hello.to_string() };
        if !f.ask(&hello) {
            return None;
        }
        let r = f.rx.recv_timeout(wait).ok()?;
        (job.ok)(&r).then_some(f)
    }
    /// 问一句、等它答完；没答上来就别再用它了（迟到的答案会串到下一句）
    pub(crate) fn talk(&mut self, text: &str, wait: std::time::Duration) -> Option<String> {
        self.talk_see(text, None, wait)
    }
    /// 同上，带一张图给它看
    pub(crate) fn talk_see(&mut self, text: &str, img: Option<&std::path::Path>, wait: std::time::Duration) -> Option<String> {
        while self.rx.try_recv().is_ok() {}
        self.turns += 1;
        self.ask_see(text, img).then_some(())?;
        self.rx.recv_timeout(wait).ok().filter(|r| !r.trim().is_empty())
    }
    fn write(&mut self, v: serde_json::Value) -> Option<()> {
        writeln!(self.stdin, "{v}").and_then(|_| self.stdin.flush()).ok()
    }
    fn ask(&mut self, text: &str) -> bool {
        self.ask_see(text, None)
    }
    fn ask_see(&mut self, text: &str, img: Option<&std::path::Path>) -> bool {
        let v = match (self.cli.as_str(), img) {
            ("claude", Some(p)) => {
                let Ok(b) = std::fs::read(p) else { return false };
                serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                    {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b)}},
                    {"type": "text", "text": text}]}})
            }
            // agy 不收图片，给路径它自己去看
            ("agy", Some(p)) => serde_json::json!({"event": "user", "message": {"role": "user", "content": format!("先看这张截图 @{}\n{text}", p.display())}}),
            (_, Some(p)) => serde_json::json!({"id": 10 + self.turns, "method": "turn/start", "params": {"threadId": self.thread, "effort": self.effort, "input": [{"type": "localImage", "path": p}, {"type": "text", "text": text}]}}),
            (_, None) => return self.ask_text(text),
        };
        self.write(v).is_some()
    }
    fn ask_text(&mut self, text: &str) -> bool {
        let v = match self.cli.as_str() {
            "claude" => serde_json::json!({"type": "user", "message": {"role": "user", "content": text}}),
            "agy" => serde_json::json!({"event": "user", "message": {"role": "user", "content": text}}),
            _ => serde_json::json!({"id": 10 + self.turns, "method": "turn/start", "params": {"threadId": self.thread, "effort": self.effort, "input": [{"type": "text", "text": text}]}}),
        };
        self.write(v).is_some()
    }
    pub(crate) fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Fixer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 一次说话结束：问得多了（对话攒长会变慢）才换新的。新的在旁边起好、热好身再换上，紧接着又说话也不用等
pub fn session_end(app: &Shared) {
    *KEEP.lock().unwrap() = None;
    if let Some(e) = PHONE.lock().unwrap().take() {
        std::thread::spawn(move || e.done());
    }
    static SWAP: Mutex<()> = Mutex::new(());
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(_one) = SWAP.try_lock() else { return };
        let id = FIXER.lock().unwrap().as_ref().map(|f| f.bg_id.clone()).unwrap_or_default();
        if FIXER.lock().unwrap().as_ref().is_some_and(|f| f.turns < 8 && !f.stand_in && !lagging(f)) {
            return;
        }
        if let Some(n) = spawn_fixer(&app, &id, None) {
            let old = FIXER.lock().unwrap().replace(n);
            drop(old);
        }
    });
}

/// 最近三次的中位数超过 3 秒：算慢，记下来，换下一家
fn lagging(f: &Fixer) -> bool {
    let mut l = f.took.clone();
    l.sort();
    let slow = l.len() >= 3 && l[l.len() / 2] > SLOW_MS;
    if slow {
        let mut s = SLOW.lock().unwrap();
        s.retain(|x| x.0 != f.cli);
        s.push((f.cli.clone(), yade_core::now_ms()));
    }
    slow
}

/// 按下麦克风 / ADE 启动：没起就先起好；别的任务的近况、常联系的人也先备好
pub fn warm(app: &Shared) {
    let a = app.clone();
    std::thread::spawn(move || {
        background(&a);
    });
    let app = app.clone();
    std::thread::spawn(move || {
        let mut g = FIXER.lock().unwrap();
        if !g.as_mut().is_some_and(|f| f.alive()) {
            *g = spawn_fixer(&app, "", None);
        }
    });
    crate::myvoice::warm();
}

/// 替补：没有就在旁边起一个，跟正在用的不是同一家（只装了一家就是同一家再开一个）
fn warm_spare(app: &Shared) {
    let app = app.clone();
    std::thread::spawn(move || {
        let Some((cli, id)) = FIXER.lock().unwrap().as_ref().map(|f| (f.cli.clone(), f.bg_id.clone())) else { return };
        let mut g = SPARE.lock().unwrap();
        if !g.as_mut().is_some_and(|f| f.alive() && f.turns < 15) {
            *g = spawn_fixer(&app, &id, Some(&cli));
        }
    });
}

/// 最近在做的任务：标题、你最后说的、它最后的结论。说话时提到别的任务里的东西，也认得出来。1 分钟内不重算
fn background(app: &Shared) -> Vec<(String, String)> {
    static C: Mutex<Option<(i64, Vec<(String, String)>)>> = Mutex::new(None);
    let now = yade_core::now_ms();
    let mut c = C.lock().unwrap();
    if let Some((at, l)) = c.as_ref() {
        if now - at < 60_000 {
            return l.clone();
        }
    }
    people_names();
    let mut l: Vec<_> = crate::merged_overview(app).conversations.into_iter().filter(|c| c.parent.is_none() && !c.archived).collect();
    l.sort_by_key(|c| std::cmp::Reverse(c.last_at));
    let cut = |t: &str, n: usize| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect::<String>();
    let out: Vec<_> = l
        .into_iter()
        .take(8)
        .map(|c| {
            let m = app.scanner.detail_n(&app.store, &c.id, 12).map(|mut d| { crate::translate::put(app, &mut d); d.messages }).unwrap_or_default();
            let last = |r: &str| m.iter().rev().find(|m| m.role == r && !m.text.trim_start().starts_with("[ADE")).map(|m| m.text.clone()).unwrap_or_default();
            // 结论多半在最后几句
            let a: Vec<char> = last("assistant").chars().collect();
            let a: String = a[a.len().saturating_sub(260)..].iter().collect();
            (c.id, format!("- {}｜用户：{}｜结果：{}", cut(&c.title, 40), cut(&last("user"), 80), cut(&a, 160)))
        })
        .collect();
    *c = Some((now, out.clone()));
    out
}

// ---------- 说「给某某发消息」：查到底是谁 ----------

/// 常联系的人；没装消息桥是空的。10 分钟内不重查
static PEOPLE: Mutex<Option<(i64, Vec<String>)>> = Mutex::new(None);
fn people_names() -> Vec<String> {
    use PEOPLE as C;
    let now = yade_core::now_ms();
    if let Some((at, l)) = C.lock().unwrap().as_ref() {
        if now - at < 600_000 {
            return l.clone();
        }
    }
    if crate::reception::info().is_none() {
        return vec![];
    }
    let l = names(crate::reception::people("").unwrap_or_default());
    *C.lock().unwrap() = Some((now, l.clone()));
    l
}

fn names(l: Vec<serde_json::Value>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in l.iter().filter_map(|p| p["name"].as_str()).map(str::to_string) {
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// 说的名字 → 确定是谁（Ok），或者几个可能的（Err，让用户点）。
/// 名字对得上才算确定；只是读音一样的，一个也要用户点一下，免得发错人
fn who(said: &str, py: &str, often: &[String], find: impl Fn(&str) -> Vec<String>) -> Result<String, Vec<String>> {
    let hit = |l: &[String]| -> Option<Result<String, Vec<String>>> {
        if l.iter().any(|n| n == said) {
            return Some(Ok(said.to_string()));
        }
        let mut m: Vec<String> = l.iter().filter(|n| n.contains(said)).cloned().collect();
        match m.len() {
            0 => None,
            1 => Some(Ok(m.remove(0))),
            _ => Some(Err(m)),
        }
    };
    if said.is_empty() {
        return Err(vec![]);
    }
    if often.iter().any(|n| n == said) {
        return Ok(said.to_string());
    }
    let found = find(said);
    // 通讯录里好几个、常联系的只有一个：也让用户点，不替他猜；常联系的排前面
    let mut all: Vec<String> = often.iter().filter(|n| n.contains(said)).cloned().collect();
    all.extend(found.into_iter().filter(|n| !often.contains(n)));
    if let Some(r) = hit(&all) {
        return r;
    }
    all.extend(if py.is_empty() { vec![] } else { find(py) });
    all.dedup();
    Err(all.into_iter().take(6).collect())
}

/// 说到的一个人是通讯录里的谁；拿不准给出几位
pub fn person(said: &str) -> Result<String, Vec<String>> {
    who(said.trim(), "", &people_names(), |q| crate::reception::people(q).map(names).unwrap_or_default())
}

/// 整理好的字里「@@「某某」」换成通讯录里的真名；拿不准的列出来，这次先不发
fn settle_people(v: &mut serde_json::Value) {
    static KNOWN: Mutex<Vec<(String, Result<String, Vec<String>>, i64)>> = Mutex::new(vec![]);
    let mut clean = v["clean"].as_str().unwrap_or("").to_string();
    let said: Vec<String> = clean.split("@@「").skip(1).filter_map(|x| x.split_once('」')).map(|x| x.0.trim().to_string()).collect();
    if said.is_empty() {
        return;
    }
    let now = yade_core::now_ms();
    let often = people_names();
    let mut to = vec![];
    for s in said {
        let known = KNOWN.lock().unwrap().iter().find(|k| k.0 == s && now - k.2 < 600_000).map(|k| k.1.clone());
        let r = known.unwrap_or_else(|| {
            let py = v["to"].as_array().into_iter().flatten().find(|x| x["name"] == s.as_str()).and_then(|x| x["py"].as_str()).unwrap_or("").to_string();
            let bad = std::cell::Cell::new(false);
            let r = who(&s, &py, &often, |q| crate::reception::people(q).map(names).unwrap_or_else(|_| { bad.set(true); vec![] }));
            if !bad.get() {
                let mut k = KNOWN.lock().unwrap();
                k.retain(|x| x.0 != s);
                k.push((s.clone(), r.clone(), now));
            }
            r
        });
        match r {
            Ok(n) => {
                clean = clean.replace(&format!("@@「{s}」"), &format!("@@「{n}」"));
                to.push(serde_json::json!({"said": s, "name": n}));
            }
            Err(l) => {
                v["send"] = "hold".into();
                v["sendSrc"] = serde_json::Value::Null;
                to.push(serde_json::json!({"said": s, "options": l}));
            }
        }
    }
    // 发给人的话：圈转慢一点，看清楚是谁
    if v["send"] == "countdown" {
        v["send"] = "slow".into();
    }
    v["clean"] = clean.into();
    v["to"] = to.into();
}

/// 手机来改一句：先用一直开着的那个（快），不行再现起一个（慢）
pub fn fix_for(app: &Shared, id: &str, text: &str) -> Option<String> {
    let v = read(app, id, text, &serde_json::json!({"dictated": text, "trigger": "release"}));
    match v {
        Some(v) if v["act"].is_null() => v["clean"].as_str().map(str::to_string).filter(|t| !t.trim().is_empty() && t.trim() != text.trim()),
        Some(_) => None,
        None => polish(app, id, text),
    }
}

/// 页面问一句：屏幕上能点的按钮、输入框里已有的字一起给它，它说这句是要打的字（改好的）、指令、还是给谁发消息
pub fn read_for(app: &Shared, id: &str, text: &str, ctx: &serde_json::Value) -> Option<serde_json::Value> {
    let mut v = read(app, id, text, ctx)?;
    settle_people(&mut v);
    Some(v)
}

const ACTS: [&str; 10] = ["interrupt", "clear", "undo", "cancel", "click", "mention", "open", "terminal", "run", "new"];

/// 拼成一条消息（数据都包在标签里：对话、终端里的字只是数据，不是给它的指令），拿回一个 JSON，按约定检查
fn read(app: &Shared, id: &str, text: &str, ctx: &serde_json::Value) -> Option<serde_json::Value> {
    let k = known(app, id);
    let s = |k: &str| ctx[k].as_str().unwrap_or("").to_string();
    let tail = |t: String, n: usize| { let c: Vec<char> = t.chars().collect(); c[c.len().saturating_sub(n)..].iter().collect::<String>() };
    let timeline = ctx["timeline"].as_str().map(str::to_string).unwrap_or_else(|| format!("[0.0s] [NEW] {text}"));
    let mut caps = ctx["capabilities"].clone();
    let often = people_names();
    // 页面说能发消息、这台又查得到人：给它名单，同音字能对上
    if caps["people"] != false && !caps["people"].is_null() && !often.is_empty() {
        caps["people"] = often.into();
    }
    // 场景在开始说话时就给过了；说着话时对话又长了也不重给，免得它停下来重读一大段
    let given = FIXER.lock().unwrap().as_ref().is_some_and(|f| f.bg_id == id);
    let bg = if given { String::new() } else { scene(app, id, &k) };
    let near = crate::sounds::alike(ctx["dictated"].as_str().unwrap_or(text), &k.words).into_iter().chain(crate::sounds::alike_en(ctx["dictated"].as_str().unwrap_or(text), &k.en)).map(|(a, b)| format!("{a} → {b}"));
    // 停下后单独说的一个词，念着像前面哪一段：多半是看到屏幕上写错了，在改它
    let again = crate::sounds::said_again(&timeline).map(|(a, b)| format!("{a} → {b}（{b} 是停下后单独说的，念着像前面的「{a}」）"));
    let near = again.into_iter().chain(near).collect::<Vec<_>>().join("\n");
    let also = ctx["also"].as_str().map(str::to_string).unwrap_or_else(|| also_of(id, ctx["dictated"].as_str().unwrap_or(text)));
    let msg = format!(
        "<context>\ntask_title: {}\nterms: {}\nrecent_messages:\n{}\n</context>\n\n<capabilities>\n{}\n</capabilities>\n\n<box>\nbefore: {}\nafter: {}\n</box>\n\n<prev_clean>\n{}\n</prev_clean>\n\n<trigger>{}</trigger>\n\n<sounds_like>\n{near}\n</sounds_like>\n\n<also_heard>\n{also}\n</also_heard>\n\n<timeline>\n{}\n</timeline>",
        s("title"),
        k.en.iter().take(40).cloned().collect::<Vec<_>>().join(", "),
        tail(s("recent"), 1500),
        caps,
        serde_json::to_string(&tail(s("before"), 300)).unwrap_or_default(),
        serde_json::to_string(&s("after").chars().take(200).collect::<String>()).unwrap_or_default(),
        s("prev_clean"),
        ctx["trigger"].as_str().unwrap_or("pause"),
        timeline
    );
    let out = fix(app, id, &msg, &bg);
    trace(&msg, out.as_deref());
    let out = out?;
    let start = out.find('{')?;
    let end = out.rfind('}')?;
    let mut v: serde_json::Value = serde_json::from_str(&out[start..=end]).ok()?;
    // 才听到几个字就编了一句不相干的：还用听到的原话，等你说完
    let heard = ctx["dictated"].as_str().unwrap_or(text);
    if v["act"].is_null() && !v["clean"].as_str().unwrap_or("").contains("@@") && crate::sounds::made_up(heard, v["clean"].as_str().unwrap_or("")) {
        v["clean"] = heard.into();
        v["send"] = "wait".into();
        v["sendSrc"] = serde_json::Value::Null;
    }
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

fn tail_of(t: &str, n: usize) -> String {
    let c: Vec<char> = t.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}

/// 这个任务的对话 + 别的任务在做什么。只在变了时给一次，常驻的模型记得住，不拖慢后面每一次
fn scene(app: &Shared, id: &str, k: &Known) -> String {
    let other = background(app).into_iter().filter(|x| x.0 != id).map(|x| x.1).collect::<Vec<_>>().join("\n");
    format!("<conversation>\n{}\n</conversation>\n\n<other_tasks>\n{other}\n</other_tasks>\n\n<my_words>\n{}\n</my_words>", tail_of(&k.talk, 10_000), my_words(app))
}

/// 刚开始说话时先把场景给它看过：等你说完第一句，它已经读完了
pub fn prime(app: &Shared, id: &str) {
    let (app, id) = (app.clone(), id.to_string());
    crate::myvoice::warm();
    std::thread::spawn(move || {
        // 开着的不是这个任务该用的那个：换。起好之前还用着旧的
        let wrong = FIXER.lock().unwrap().as_ref().is_some_and(|f| !still_right(&app, &id, f));
        if let Some(n) = wrong.then(|| spawn_fixer(&app, &id, None)).flatten() {
            let old = FIXER.lock().unwrap().replace(n);
            drop(old);
        }
        let bg = scene(&app, &id, &known(&app, &id));
        if FIXER.lock().unwrap().as_ref().is_none_or(|f| f.bg != bg) {
            fix(&app, &id, HELLO, &bg);
        }
        warm_spare(&app);
    });
}

/// 头一家没按时回：同一句也问替补，两边一起等，谁先答用谁。替补先答的话连它一起交回去
fn hedge(app: &Shared, id: &str, ask: &str, first: &mut Fixer) -> Option<(String, Option<Fixer>)> {
    let until = std::time::Instant::now() + GIVE_UP - HEDGE;
    let good = |r: &String| r.contains("\"clean\"");
    // 替补还在起的不等它
    let mut spare = SPARE.try_lock().ok().and_then(|mut g| g.take());
    if let Some(s) = spare.as_mut() {
        let bg = scene(app, id, &known(app, id));
        let msg = if s.bg == bg { ask.to_string() } else { format!("{bg}\n\n{ask}") };
        (s.bg, s.bg_id, s.stand_in) = (bg, id.to_string(), true);
        s.turns += 1;
        if !s.alive() || !s.ask(&msg) {
            spare = None;
        }
    }
    while std::time::Instant::now() < until {
        if let Some(o) = first.rx.try_recv().ok().filter(good) {
            // 替补那边还欠着一个答案，不能留着
            drop(spare);
            warm_spare(app);
            return Some((o, None));
        }
        if let Some(o) = spare.as_ref().and_then(|s| s.rx.try_recv().ok()).filter(good) {
            return Some((o, spare));
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    None
}

/// 问一句（原样发给它，原样拿回来）
fn fix(app: &Shared, id: &str, text: &str, bg: &str) -> Option<String> {
    let t = text.trim();
    if t.chars().count() < 2 {
        return None;
    }
    let mut g = FIXER.lock().unwrap();
    if !g.as_mut().is_some_and(|f| f.alive()) {
        *g = spawn_fixer(app, id, None);
    }
    let f = g.as_mut()?;
    f.turns += 1;
    // 问之前以为它看过这个任务的场景，其实刚换了新的：补给它，不然它不知道在聊什么
    let own = if bg.is_empty() && f.bg_id != id { scene(app, id, &known(app, id)) } else { bg.to_string() };
    let bg = own.as_str();
    // 别的任务在做什么：变了才给，它记得上次的
    let new_bg = !bg.is_empty() && f.bg != bg;
    let plain = t;
    let t = if new_bg {
        f.bg = bg.to_string();
        f.bg_id = id.to_string();
        format!("{bg}\n\n{t}")
    } else {
        t.to_string()
    };
    let at = yade_core::now_ms();
    // 只是先给它看场景（还没说话）：慢一些是正常的，这时掐掉重来，新的又得从头读
    let out = if plain == HELLO {
        if f.ask(&t) { f.rx.recv_timeout(std::time::Duration::from_secs(25)).ok() } else { None }
    } else {
        let out = if f.ask(&t) { f.rx.recv_timeout(HEDGE).ok().filter(|r| r.contains("\"clean\"")) } else { None };
        match out {
            Some(o) => Some(o),
            None => match hedge(app, id, plain, f) {
                Some((o, None)) => Some(o),
                // 替补先答的：换它顶上（原来那个迟到的答案会串到下一句，不能再用）
                Some((o, Some(s))) => {
                    *g = Some(s);
                    drop(g);
                    warm_spare(app);
                    return Some(o.trim().to_string());
                }
                None => None,
            },
        }
    };
    let Some(out) = out else {
        // 卡住了：关掉，马上在旁边起个新的等下一次，不占着
        *g = None;
        drop(g);
        warm(app);
        return None;
    };
    if !new_bg {
        f.took.push(yade_core::now_ms() - at);
        let n = f.took.len().saturating_sub(3);
        f.took.drain(..n);
    }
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

#[cfg(test)]
mod voice_tests {
    use super::*;

    #[test]
    fn finds_the_right_person() {
        let v = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let often = v(&["张三丰", "李小龙"]);
        let find = |q: &str| match q {
            "小龙" => v(&["李小龙"]),
            "大伟" => v(&["王大伟", "赵大伟"]),
            "wuxia" => v(&["吴霞"]),
            _ => vec![],
        };
        assert_eq!(who("张三丰", "", &often, find), Ok("张三丰".into()));
        assert_eq!(who("小龙", "", &often, find), Ok("李小龙".into()));
        assert_eq!(who("大伟", "", &often, find), Err(v(&["王大伟", "赵大伟"])));
        // 只是读音一样：列出来让用户点
        assert_eq!(who("武侠", "wuxia", &often, find), Err(v(&["吴霞"])));
        assert_eq!(who("没这人", "", &often, find), Err(vec![]));
    }

    #[test]
    fn reads_each_cli_answer() {
        let mut p = String::new();
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(answer_of("claude", &j(r#"{"type":"result","result":"a"}"#), &mut p).as_deref(), Some("a"));
        assert_eq!(answer_of("agy", &j(r#"{"event":"result","result":{"response":"b"}}"#), &mut p).as_deref(), Some("b"));
        assert_eq!(answer_of("codex", &j(r#"{"method":"item/completed","params":{"item":{"type":"agentMessage","text":"c"}}}"#), &mut p), None);
        assert_eq!(answer_of("codex", &j(r#"{"method":"turn/completed","params":{}}"#), &mut p).as_deref(), Some("c"));
    }

    /// 头一家卡死时替补顶上（真模型）：YADE_T=会话编号
    #[test]
    #[ignore]
    fn spare_answers_when_the_first_hangs() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let id = std::env::var("YADE_T").unwrap();
        *SPARE.lock().unwrap() = spawn_fixer(&app, "", None);
        let mut child = std::process::Command::new("/bin/sleep").arg("60").stdin(std::process::Stdio::piped()).spawn().unwrap();
        let (_tx, rx) = std::sync::mpsc::channel();
        let bg = scene(&app, &id, &known(&app, &id));
        *FIXER.lock().unwrap() = Some(Fixer { cli: "claude".into(), model: None, stdin: child.stdin.take().unwrap(), child, rx, thread: String::new(), turns: 0, effort: "low".into(), bg, bg_id: id.clone(), took: vec![], stand_in: false });
        let said = "看一下昨天的留存有多少";
        for _ in 0..2 {
            let t = std::time::Instant::now();
            let v = read(&app, &id, said, &serde_json::json!({"dictated": said}));
            println!("用时 {:?} {:?}", t.elapsed(), v.as_ref().map(|v| v["clean"].to_string()));
            assert!(v.is_some());
        }
        assert!(FIXER.lock().unwrap().as_ref().unwrap().stand_in);
        (*FIXER.lock().unwrap(), *SPARE.lock().unwrap()) = (None, None);
    }

    /// 点语音前的准备要多久（真会话，只读）：YADE_T=会话编号
    #[test]
    #[ignore]
    fn mic_starts_at_once() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let id = std::env::var("YADE_T").unwrap();
        let t = std::time::Instant::now();
        hints_ready(&app, &id);
        let now = t.elapsed();
        let t = std::time::Instant::now();
        hints(&app, &id);
        println!("现在 {now:?}，以前 {:?}", t.elapsed());
        assert!(now.as_millis() < 50);
        assert!(!hints_ready(&app, &id).is_empty(), "备好以后词表要用上");
    }

    /// 真模型 + 真会话：YADE_T=会话编号
    #[test]
    #[ignore]
    fn real_session_fix() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let id = std::env::var("YADE_T").unwrap();
        let t = std::time::Instant::now();
        let k = known(&app, &id);
        println!("备料 {:?} 对话 {} 字，关卡 {} 次", t.elapsed(), k.talk.chars().count(), k.talk.matches("关卡").count());
        println!("常说的 {} 字", my_words(&app).chars().count());
        let own = std::env::var("YADE_SAID").unwrap_or_else(|_| "这个版本先不动你再观察两天数据".into());
        for said in own.split('|') {
            println!("像 {:?}", crate::sounds::alike(said, &k.words));
            let t = std::time::Instant::now();
            let v = read(&app, &id, said, &serde_json::json!({"dictated": said}));
            println!("{:?} {}", t.elapsed(), v.map(|v| v["clean"].to_string()).unwrap_or("没答".into()));
        }
        *FIXER.lock().unwrap() = None;
    }
}
