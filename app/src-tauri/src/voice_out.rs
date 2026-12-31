//! 语音模式念出来的声音：本机的 Qwen3-TTS（第一次要下载），边生成边给 yade-asr 放。
//! 没下好、起不来、电脑太忙来不及时，都由系统嗓音顶上，话不会丢
use crate::{asr, Shared};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::Emitter;

const KEY: &str = "voice_out";
const SYSTEM: &str = "system";
const VOICES: [&str; 5] = ["dylan", "serena", "vivian", "uncle_fu", SYSTEM];
/// 这么久没开口就用系统嗓音：平时 0.2 秒；刚起来要先读模型，多等一会儿
const LATE: Duration = Duration::from_millis(3000);
const LOADING: Duration = Duration::from_secs(6);
/// 换成系统嗓音后先用它这么久，再试
const SYSTEM_FOR: Duration = Duration::from_secs(10);
/// 空着这么久就退出，把内存还回去；你一开口又会备好
const IDLE: Duration = Duration::from_secs(600);
const REQ: &str = include_str!("voice_out/req.txt");
const MODEL: &str = include_str!("voice_out/model.json");
const FILES: [(&str, &str); 5] = [
    ("get.sh", include_str!("voice_out/get.sh")), ("get.py", include_str!("voice_out/get.py")), ("speak.py", include_str!("voice_out/speak.py")),
    ("req.txt", REQ), ("model.json", MODEL),
];

fn dir() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("voice").join("speak")
}
/// 模型要 Apple 芯片、macOS 15 起
fn fits() -> bool {
    static OS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(target_arch = "aarch64") && *OS.get_or_init(|| {
        let v = Command::new("/usr/bin/sw_vers").arg("-productVersion").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        v.split('.').next().and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n >= 15)
    })
}
fn write_files() -> std::io::Result<()> {
    std::fs::create_dir_all(dir())?;
    FILES.iter().try_for_each(|(n, t)| std::fs::write(dir().join(n), t))
}
/// 都下好了，而且是这一版要的
fn have() -> bool {
    let same = |n: &str, t: &str| std::fs::read_to_string(dir().join(n)).is_ok_and(|x| x == t);
    same("env/req.done", REQ) && same("model/done", MODEL)
}
fn chosen(app: &Shared) -> String {
    app.store.setting(KEY).filter(|v| VOICES.contains(&v.as_str())).unwrap_or_else(|| VOICES[0].into())
}

// ---------- 设置里看的、下载 ----------

/// 下到百分之几、上次为什么没下成
static GETTING: Mutex<(Option<u64>, Option<String>)> = Mutex::new((None, None));

pub fn info(app: &Shared) -> Value {
    let (pct, error) = GETTING.lock().unwrap().clone();
    let state = if !fits() { "unfit" } else if pct.is_some() { "getting" } else if have() { "ready" } else { "none" };
    json!({"voice": chosen(app), "state": state, "pct": pct, "error": error})
}
pub fn choose(app: &Shared, voice: &str) -> Result<(), String> {
    if !VOICES.contains(&voice) {
        return Err("没有这个声音".into());
    }
    app.store.set_setting(KEY, voice).map_err(|e| e.to_string())?;
    if voice == SYSTEM { close(|_| true) }
    Ok(())
}
/// 开始下载；已经在下就不管。进度走事件 voice-out
pub fn get(handle: tauri::AppHandle, app: Shared) {
    {
        let mut g = GETTING.lock().unwrap();
        if g.0.is_some() || !fits() {
            return;
        }
        *g = (Some(0), None);
    }
    std::thread::spawn(move || {
        let tell = || { let _ = handle.emit("voice-out", info(&app)); };
        tell();
        let r = fetch(|p| { GETTING.lock().unwrap().0 = Some(p); tell(); });
        *GETTING.lock().unwrap() = (None, r.err());
        tell();
    });
}
fn fetch(mut at: impl FnMut(u64)) -> Result<(), String> {
    write_files().map_err(|e| format!("写不了文件：{e}"))?;
    let _ = std::fs::remove_file(dir().join("model/done"));
    let mut c = Command::new("/bin/bash").arg("get.sh").arg(dir()).current_dir(dir()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let (mut ok, mut why, mut last) = (false, None, 0);
    for v in asr::lines_of(c.stdout.take().unwrap()) {
        if let Some(p) = v["pct"].as_u64().filter(|p| *p > last) {
            last = p;
            at(p);
        }
        ok |= v["ok"] == true;
        why = v["error"].as_str().map(String::from).or(why);
    }
    let _ = c.wait();
    if !ok {
        return Err(why.unwrap_or_else(|| "没下载完，再点一次会接着下".into()));
    }
    std::fs::write(dir().join("model/done"), MODEL).map_err(|e| e.to_string())
}

// ---------- 念 ----------

struct Engine {
    no: u64,
    child: Child,
    ready: bool,
    used: Instant,
}
struct Sentence {
    n: u64,
    text: String,
    /// 出过声了：再断掉也不从头念
    voiced: bool,
}
/// 等着念、正在念的。从空到有告诉小工具 pcmbegin，念空了 pcmend：中间断一会儿，页面不会以为念完了
struct Line {
    all: Vec<Sentence>,
    /// 最近一次有动静
    moved: Option<Instant>,
    /// 刚换成系统嗓音顶上，这之前来的都用它
    system_till: Option<Instant>,
}
/// 两把锁都要时先 LINE 后 ENGINE；拿着 ENGINE 不能再去拿 LINE
static LINE: Mutex<Line> = Mutex::new(Line { all: vec![], moved: None, system_till: None });
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);
static NO: AtomicU64 = AtomicU64::new(1);

fn tell_engine(v: Value) {
    if let Some(i) = ENGINE.lock().unwrap().as_mut().and_then(|e| e.child.stdin.as_mut()) {
        let _ = writeln!(i, "{v}"); // 写不进去就是它退了，读它的那边会收尾
    }
}

/// 先备着：语音模式打开时、你一开口时。没下载、选了系统嗓音的不用
pub fn warm(app: &Shared) {
    if let Some(e) = ENGINE.lock().unwrap().as_mut() {
        e.used = Instant::now();
        return;
    }
    if !fits() || chosen(app) == SYSTEM || !have() || write_files().is_err() {
        return;
    }
    let mut engine = ENGINE.lock().unwrap();
    if engine.is_some() {
        return;
    }
    let Ok(mut child) = Command::new(dir().join("env/bin/python")).args(["-I", "speak.py", "model"]).current_dir(dir()).env("HF_HUB_OFFLINE", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return };
    let (out, no) = (child.stdout.take().unwrap(), NO.fetch_add(1, Relaxed));
    *engine = Some(Engine { no, child, ready: false, used: Instant::now() });
    drop(engine);
    std::thread::spawn(move || {
        for v in asr::lines_of(out) {
            if v["ready"] == true {
                let mut l = LINE.lock().unwrap();
                l.moved = Some(Instant::now());
                if let Some(e) = ENGINE.lock().unwrap().as_mut().filter(|e| e.no == no) { e.ready = true }
            } else {
                heard(&v);
            }
        }
        close(|e| e.no == no);
    });
}

/// 生成出来的一段：锁着 LINE 递过去，喊停之后就不会再漏出一段
fn heard(v: &Value) {
    let mut l = LINE.lock().unwrap();
    let Some(i) = v["n"].as_u64().and_then(|n| l.all.iter().position(|s| s.n == n)) else { return };
    l.moved = Some(Instant::now());
    if let Some(b) = v["pcm"].as_str() {
        l.all[i].voiced = true;
        asr::tell(&format!("pcm {b}"));
    } else if v["end"] == true {
        l.all.remove(i);
        if l.all.is_empty() { asr::tell("pcmend") }
    }
}

pub fn say(app: &Shared, text: &str) {
    let voice = chosen(app);
    if voice != SYSTEM { warm(app) }
    say_as(&voice, text)
}
fn say_as(voice: &str, text: &str) {
    let mut l = LINE.lock().unwrap();
    let now = Instant::now();
    if voice == SYSTEM || l.system_till.is_some_and(|t| t > now) || ENGINE.lock().unwrap().is_none() {
        return asr::say(text);
    }
    if l.all.is_empty() {
        l.moved = Some(now);
        asr::tell("pcmbegin");
    }
    let n = NO.fetch_add(1, Relaxed);
    l.all.push(Sentence { n, text: text.into(), voiced: false });
    // 锁着递：喊停不会插在中间，把刚排上的这句也停掉
    tell_engine(json!({"n": n, "say": text, "voice": voice}));
    drop(l);
    watch();
}
/// 盯着：迟迟不出声就换系统嗓音
fn watch() {
    static ON: AtomicBool = AtomicBool::new(false);
    if ON.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(100));
        let mut l = LINE.lock().unwrap();
        if l.all.is_empty() {
            ON.store(false, Relaxed);
            return;
        }
        let loading = ENGINE.lock().unwrap().as_ref().is_some_and(|e| !e.ready);
        if l.moved.is_some_and(|t| t.elapsed() >= if loading { LOADING } else { LATE }) { to_system(&mut l) }
    });
}
/// 还没念的都交给系统嗓音；念到一半断了的不从头再念
fn to_system(l: &mut Line) {
    if l.all.is_empty() {
        return;
    }
    l.system_till = Some(Instant::now() + SYSTEM_FOR);
    l.all.drain(..).filter(|s| !s.voiced).for_each(|s| asr::say(&s.text));
    asr::tell("pcmend"); // 放在 say 后面：先说念完了，页面会当真
    tell_engine(json!({"hush": true}));
}
pub fn hush() {
    let mut l = LINE.lock().unwrap();
    l.all.clear();
    l.system_till = None;
    asr::hush();
    tell_engine(json!({"hush": true}));
}
/// 收掉引擎（自己退了的也要收），没念的换系统嗓音
fn close(which: impl FnOnce(&mut Engine) -> bool) {
    let gone = ENGINE.lock().unwrap().take_if(which);
    let Some(mut e) = gone else { return };
    to_system(&mut LINE.lock().unwrap());
    let _ = e.child.kill();
    let _ = e.child.wait();
}
pub fn close_idle() {
    close(|e| e.used.elapsed() > IDLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 不生成声音的假引擎 + 把收到的命令记进文件的假小工具
    #[test]
    fn no_words_get_lost() {
        let log = std::env::temp_dir().join(format!("yade-voice-out-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let sink = |to: &str| Command::new("/bin/sh").args(["-c", &format!("cat > '{to}'")]).stdin(Stdio::piped()).spawn().unwrap();
        asr::fake(Some(sink(&log.to_string_lossy())));
        let told = || { std::thread::sleep(Duration::from_millis(150)); std::fs::read_to_string(&log).unwrap_or_default() };
        let engine = || *ENGINE.lock().unwrap() = Some(Engine { no: 0, child: sink("/dev/null"), ready: true, used: Instant::now() });
        let last = || LINE.lock().unwrap().all.last().unwrap().n;

        // 没有引擎：直接系统嗓音
        say_as("dylan", "没引擎");
        assert_eq!(told(), "say 没引擎\n");
        // 两句接着念：第二句完了才算念完
        engine();
        say_as("dylan", "一");
        let a = last();
        say_as("dylan", "二");
        let b = last();
        for v in [json!({"n": a, "pcm": "AA"}), json!({"n": a, "end": true}), json!({"n": b, "pcm": "BB"}), json!({"n": b, "end": true})] { heard(&v) }
        assert!(told().ends_with("没引擎\npcmbegin\npcm AA\npcm BB\npcmend\n"));
        // 喊停之后，迟到的不放
        say_as("dylan", "三");
        let c = last();
        hush();
        heard(&json!({"n": c, "pcm": "CC"}));
        assert!(told().ends_with("pcmend\npcmbegin\nhush\n"));
        // 迟迟不出声：换系统嗓音，紧接着的也用它；念到一半的不重念
        say_as("dylan", "四");
        heard(&json!({"n": last(), "pcm": "DD"}));
        say_as("dylan", "五");
        std::thread::sleep(LATE + Duration::from_millis(300));
        say_as("dylan", "六");
        assert!(told().ends_with("hush\npcmbegin\npcm DD\nsay 五\npcmend\nsay 六\n"), "{}", told());
        // 引擎没了：马上换，不等。前一句念完了、后一句还没出声的，也要告诉小工具后面没有了
        LINE.lock().unwrap().system_till = None;
        say_as("dylan", "七");
        let g = last();
        say_as("dylan", "八");
        for v in [json!({"n": g, "pcm": "GG"}), json!({"n": g, "end": true})] { heard(&v) }
        close(|_| true);
        assert!(told().ends_with("pcmbegin\npcm GG\nsay 八\npcmend\n"), "{}", told());
        asr::fake(None);
        let _ = std::fs::remove_file(log);
    }
}
