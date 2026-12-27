//! 要用户输密码、验证码的命令：agent 跑 `ade secret "<为什么>" '<命令>'`，不再弹系统终端窗口。
//!
//! 电脑和手机上都出一张卡片，写着为什么、要跑的完整命令。用户输了，命令才开始跑（先跑起来等人，会超时断开），
//! 等它真的来要密码时送进去；不对、或者还要别的，再问一次。输的东西只在内存里、跑完就丢：
//! 不写库、不写日志、不进对话，输出里要是带出来了先盖掉再给 agent。

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::Emitter;

use crate::Shared;

#[derive(Clone, Default, PartialEq, Debug)]
enum State {
    /// 等用户看过命令、输第一次
    #[default]
    Ask,
    Running,
    /// 跑着跑着又来问：它的原话；是不是密码（不是的话框里看得见字）
    Again { prompt: String, hidden: bool },
    Done { code: Option<i32>, text: String },
}

#[derive(Clone, Serialize, Deserialize)]
struct Job {
    id: String,
    task: String,
    why: String,
    cmd: String,
    cwd: String,
    path: String,
    at: i64,
    #[serde(skip)]
    state: State,
    #[serde(skip)]
    pid: Option<u32>,
    /// 用户刚输的，等跑命令的那条线取走
    #[serde(skip)]
    typed: Option<String>,
    /// agent 最后一次来问结果；结果给过它没有
    #[serde(skip)]
    polled: i64,
    #[serde(skip)]
    given: bool,
    /// 跑到一半用户不想跑了
    #[serde(skip)]
    stopped: bool,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static APP: Mutex<Option<tauri::AppHandle>> = Mutex::new(None);

fn with<T>(id: &str, f: impl FnOnce(&mut Job) -> T) -> Option<T> {
    JOBS.lock().unwrap().iter_mut().find(|j| j.id == id).map(f)
}

fn file() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/secret.json")
}

/// 有变化：还没跑的记到盘上（ADE 重启了卡片还在），通知电脑窗口和手机
fn changed() {
    let waiting: Vec<Job> = JOBS.lock().unwrap().iter().filter(|j| j.state == State::Ask).cloned().collect();
    let handle = APP.lock().unwrap().clone();
    let Some(h) = handle else { return };
    let _ = std::fs::write(file(), serde_json::to_string(&waiting).unwrap_or_default());
    let _ = h.emit("secret-changed", ());
    let _ = h.emit("tasks-changed", ());
}

pub fn boot(handle: tauri::AppHandle) {
    let old: Vec<Job> = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let now = yade_core::now_ms();
    JOBS.lock().unwrap().extend(old.into_iter().filter(|j| now - j.at < 3 * 86_400_000));
    *APP.lock().unwrap() = Some(handle);
}

/// agent 要跑一条得输密码的命令
pub fn start(task: &str, why: &str, cmd: &str, cwd: &str, path: &str) -> Result<String, String> {
    let (why, cmd) = (why.trim(), cmd.trim());
    if why.is_empty() || cmd.is_empty() {
        return Err("用法：ade secret \"<为什么要输、输哪个密码>\" '<命令>'".into());
    }
    let mut jobs = JOBS.lock().unwrap();
    // 同一条命令还在等：接着用那张卡片，不多出一张
    if let Some(j) = jobs.iter_mut().find(|j| j.task == task && j.cmd == cmd && !matches!(j.state, State::Done { .. })) {
        j.why = why.into();
        return Ok(j.id.clone());
    }
    let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    jobs.push(Job {
        id: id.clone(), task: task.into(), why: why.into(), cmd: cmd.into(), cwd: cwd.into(), path: path.into(),
        at: yade_core::now_ms(), state: State::Ask, pid: None, typed: None, polled: 0, given: false, stopped: false,
    });
    let n = jobs.len();
    if n > 60 {
        // 只清早就跑完的
        let old = n - 60;
        let mut cut = 0;
        jobs.retain(|j| !(matches!(j.state, State::Done { .. }) && { cut += 1; cut <= old }));
    }
    drop(jobs);
    changed();
    Ok(id)
}

/// agent 来等结果：最多等 20 秒。没完回 WAIT，完了回「DONE 退出码」和输出
pub fn wait(task: &str, id: &str) -> Result<String, String> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let got = with(id, |j| {
            if j.task != task {
                return None;
            }
            j.polled = yade_core::now_ms();
            Some(match &j.state {
                State::Done { code, text } => {
                    j.given = true;
                    Some(format!("DONE {}\n{text}", code.unwrap_or(130)))
                }
                _ => None,
            })
        });
        match got.flatten() {
            None => return Err("没有这个编号（跑到一半时 ADE 重启过的话，要重新跑 ade secret）".into()),
            Some(Some(t)) => return Ok(t),
            Some(None) if Instant::now() > until => return Ok("WAIT".into()),
            _ => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// 这几个任务现在要给用户看的卡片
pub fn cards(app: &crate::App, id: &str) -> Vec<Value> {
    let jobs: Vec<Job> = JOBS.lock().unwrap().iter().filter(|j| !matches!(j.state, State::Done { .. })).cloned().collect();
    if jobs.is_empty() {
        return vec![];
    }
    let tasks = app.store.tasks();
    jobs.iter()
        .filter_map(|j| {
            let t = tasks.iter().find(|t| t.id == j.task)?;
            // 派出去的、再往下派的都算：横条提的是哪几层，卡片就出哪几层
            let up = t.parent.as_deref();
            let kid = up == Some(id) || up.and_then(|p| tasks.iter().find(|t| t.id == p)).is_some_and(|p| p.parent.as_deref() == Some(id));
            (t.id == id || kid).then(|| {
                let (state, prompt, hidden) = match &j.state {
                    State::Again { prompt, hidden } => ("again", prompt.as_str(), *hidden),
                    State::Running => ("running", "", true),
                    _ => ("ask", "", true),
                };
                json!({"id": j.id, "from": if kid { t.role.clone().unwrap_or_else(|| "子任务".into()) } else { String::new() },
                       "why": j.why, "cmd": j.cmd, "state": state, "prompt": prompt, "hidden": hidden})
            })
        })
        .collect()
}

/// 列表里「要你处理」的那句
pub fn attention(id: &str, en: bool) -> Option<String> {
    let jobs = JOBS.lock().unwrap();
    let j = jobs.iter().find(|j| j.task == id && matches!(j.state, State::Ask | State::Again { .. }))?;
    Some(if en { format!("Needs your input: {}", j.why) } else { format!("要你输一下：{}", j.why) })
}

/// 用户输好了
pub fn answer(id: &str, text: String) -> Result<(), String> {
    let first = with(id, |j| {
        let first = match j.state {
            State::Ask => true,
            State::Again { .. } => false,
            State::Running => return Err("已经交给它了，正在跑"),
            State::Done { .. } => return Err("这条已经跑完了"),
        };
        j.typed = Some(text);
        j.state = State::Running;
        Ok(first)
    })
    .ok_or("这张卡片已经不在了")??;
    if first {
        let id = id.to_string();
        std::thread::spawn(move || {
            if let Err(e) = run(&id) {
                finish(&id, None, format!("没跑起来：{e}"));
            }
        });
    }
    changed();
    Ok(())
}

/// agent 自己收掉用不着的卡片（用户已经在别处跑过了、换了做法）。只收还没开始跑的
pub fn withdraw(task: &str, id: &str) -> Result<String, String> {
    with(id, |j| {
        if j.task != task {
            return Err("没有这个编号");
        }
        if !matches!(j.state, State::Ask) {
            return Err("这条已经开始跑或跑完了，收不了");
        }
        j.state = State::Done { code: None, text: "卡片已经收掉了".into() };
        j.given = true;
        Ok(())
    })
    .ok_or("没有这个编号")??;
    changed();
    Ok("卡片收掉了".into())
}

/// 用户不想输：没跑的取消，在跑的停掉
pub fn cancel(id: &str) -> Result<(), String> {
    let pid = with(id, |j| match j.state {
        State::Ask => {
            j.state = State::Done { code: None, text: "用户没输，取消了。别再弹同一张卡片，先问用户想怎么办。".into() };
            None
        }
        _ => {
            j.stopped = true;
            j.pid
        }
    })
    .ok_or("这张卡片已经不在了")?;
    if let Some(p) = pid {
        // 伪终端里的命令自己一个会话：整组停掉
        unsafe { libc::kill(-(p as i32), libc::SIGHUP) };
        let id = id.to_string();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            if with(&id, |j| j.pid) == Some(Some(p)) {
                unsafe { libc::kill(-(p as i32), libc::SIGKILL) };
            }
        });
    }
    tell_later(id);
    changed();
    Ok(())
}

fn finish(id: &str, code: Option<i32>, text: String) {
    with(id, |j| {
        let text = if j.stopped { format!("用户中途停掉了。\n{text}") } else { text };
        j.state = State::Done { code, text: text.clone() };
        (j.typed, j.pid) = (None, None);
        // 接待重新登录用的：没有 agent 在等它
        let app = APP.lock().unwrap().as_ref().map(|h| tauri::Manager::state::<Shared>(h).inner().clone());
        if let Some(app) = app.filter(|a| crate::reception::get(a, &j.task).is_some()) {
            crate::reception::login_done(&app, &j.task, code, &text);
            j.given = true;
        }
    });
    tell_later(id);
    changed();
}

/// 跑完了 agent 却没在等：送一句到它那儿，让它来取
fn tell_later(id: &str) {
    let id = id.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        let task = with(&id, |j| (matches!(j.state, State::Done { .. }) && !j.given).then(|| j.task.clone())).flatten();
        let app = APP.lock().unwrap().as_ref().map(|h| tauri::Manager::state::<Shared>(h).inner().clone());
        if let Some(t) = task.filter(|t| app.is_none_or(|a| crate::reception::get(&a, t).is_none())) {
            crate::progress::tell_now(&t, format!("[ADE] The `ade secret` command {id} has ended. Get its output with: ade secret --wait {id}"));
        }
    });
}

/// 最后一行像不像在问东西。`off`：终端关了回显；`raw`：整个终端交给了 ssh 这类程序，回显看不出来，只能看字
fn asking(line: &str, off: bool, raw: bool, quiet: Duration) -> Option<bool> {
    let l = line.trim();
    if l.is_empty() || quiet < Duration::from_millis(300) {
        return None;
    }
    let low = l.to_lowercase();
    let tail: String = low.chars().rev().take(90).collect::<Vec<_>>().into_iter().rev().collect();
    let ends = l.ends_with([':', '：', '?', '？', '>', ']', ')']);
    let word = ["password", "passphrase", "passcode", "verification code", "one-time", "otp", "token", "密码", "口令", "验证码"].iter().any(|w| tail.contains(w));
    if word && ends || off && !raw {
        return Some(true);
    }
    // 别的问题（yes/no、选编号）：多等一会儿，确定它真停在这儿了
    (ends && quiet > Duration::from_secs(8)).then_some(false)
}

/// 终端关没关回显、是不是整行模式之外（原样透传）
fn echo_off(fd: i32) -> (bool, bool) {
    let mut t = unsafe { std::mem::zeroed::<libc::termios>() };
    if unsafe { libc::tcgetattr(fd, &mut t) } != 0 {
        return (false, true);
    }
    (t.c_lflag & libc::ECHO == 0, t.c_lflag & libc::ICANON == 0)
}

/// 去掉颜色、进度条的反复重画（一行里 \r 重画了好几遍的只留最后一遍）
fn clean(raw: &str) -> String {
    raw.split('\n')
        .map(|l| crate::pty::strip_ansi(l.trim_end_matches('\r').rsplit('\r').next().unwrap_or("")).trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// 输出里带出来的密码盖掉（原样的、base64 的、写进网址的）
fn mask(text: &str, secrets: &[String]) -> String {
    use base64::Engine;
    let mut out = text.to_string();
    let mut all: Vec<String> = vec![];
    for s in secrets.iter().filter(|s| s.chars().count() >= 2) {
        let url: String = s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        all.extend([s.clone(), base64::engine::general_purpose::STANDARD.encode(s), url]);
    }
    // 长的先盖：一个是另一个的开头时不会留下尾巴
    all.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for s in all {
        out = out.replace(&s, "••••");
    }
    out
}

fn run(id: &str) -> anyhow::Result<()> {
    let job = with(id, |j| j.clone()).ok_or_else(|| anyhow::anyhow!("卡片不在了"))?;
    let pty = native_pty_system().openpty(PtySize { rows: 40, cols: 200, pixel_width: 0, pixel_height: 0 })?;
    let mut c = CommandBuilder::new("/bin/zsh");
    c.args(["-c", &job.cmd]);
    c.cwd(if std::path::Path::new(&job.cwd).is_dir() { job.cwd.clone().into() } else { yade_core::home() });
    c.env("TERM", "xterm-256color");
    if !job.path.is_empty() {
        c.env("PATH", &job.path);
    }
    let mut child = pty.slave.spawn_command(c)?;
    drop(pty.slave);
    let mut writer = pty.master.take_writer()?;
    let mut reader = pty.master.try_clone_reader()?;
    with(id, |j| j.pid = child.process_id());
    let buf = Arc::new(Mutex::new((Vec::<u8>::new(), Instant::now(), 0usize)));
    let b2 = buf.clone();
    let reading = std::thread::spawn(move || {
        let mut b = [0u8; 8192];
        while let Ok(n) = reader.read(&mut b) {
            if n == 0 {
                break;
            }
            let mut g = b2.lock().unwrap();
            g.0.extend_from_slice(&b[..n]);
            g.1 = Instant::now();
            g.2 += n;
            // 只留最后 1 MB
            if g.0.len() > 2 << 20 {
                let cut = g.0.len() - (1 << 20);
                g.0.drain(..cut);
            }
        }
    });
    // 用户先输好的那个：留给它第一次来要密码时用
    let mut first = with(id, |j| j.typed.take()).flatten();
    let mut secrets: Vec<String> = first.iter().cloned().collect();
    // 上次送进去时已经有多少输出：之后又冒出新的一行问题，才算又问了一次
    let mut sent_at = None;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        std::thread::sleep(Duration::from_millis(100));
        let (tail, quiet, total) = {
            let g = buf.lock().unwrap();
            let from = g.0.len().saturating_sub(4000);
            (String::from_utf8_lossy(&g.0[from..]).to_string(), g.1.elapsed(), g.2)
        };
        if sent_at == Some(total) {
            continue;
        }
        let last = clean(tail.rsplit('\n').next().unwrap_or(""));
        let (off, raw) = pty.master.as_raw_fd().map_or((false, true), echo_off);
        let Some(hidden) = asking(&last, off, raw, quiet) else { continue };
        let typed = match first.take_if(|_| hidden) {
            Some(t) => t,
            None => {
                // 又来问了（不对、还要别的，或者问的不是密码）：再请用户输
                let prompt = mask(&last, &secrets);
                with(id, |j| j.state = State::Again { prompt, hidden });
                changed();
                let got = loop {
                    if child.try_wait()?.is_some() {
                        break None;
                    }
                    if let Some(t) = with(id, |j| j.typed.take()).flatten() {
                        break Some(t);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                };
                let Some(t) = got else { continue };
                t
            }
        };
        sent_at = Some(buf.lock().unwrap().2);
        writer.write_all(typed.as_bytes())?;
        writer.write_all(b"\r")?;
        writer.flush()?;
        if hidden {
            secrets.push(typed);
        }
    };
    // 输出读完再收；有后台子进程占着终端时不死等
    let until = Instant::now() + Duration::from_secs(2);
    while !reading.is_finished() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    let text = mask(&clean(&String::from_utf8_lossy(&buf.lock().unwrap().0)), &secrets);
    let n = text.chars().count();
    let text = if n > 30_000 { format!("（前面还有 {} 字没显示）\n{}", n - 30_000, text.chars().skip(n - 30_000).collect::<String>()) } else { text };
    finish(id, Some(status.exit_code() as i32), text);
    Ok(())
}

#[tauri::command(async)]
pub fn secret_cards(app: tauri::State<'_, Shared>, id: String) -> Vec<Value> {
    cards(&app, &id)
}

#[tauri::command(async)]
pub fn secret_answer(id: String, text: String) -> Result<(), String> {
    answer(&id, text)
}

#[tauri::command(async)]
pub fn secret_cancel(id: String) -> Result<(), String> {
    cancel(&id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(id: &str) -> State {
        with(id, |j| j.state.clone()).unwrap()
    }
    fn until(id: &str, ok: impl Fn(&State) -> bool) -> State {
        for _ in 0..150 {
            let s = state(id);
            if ok(&s) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("等不到：{:?}", state(id));
    }
    fn go(cmd: &str) -> String {
        start(&uuid::Uuid::new_v4().to_string(), "测试", cmd, "/tmp", "/usr/bin:/bin").unwrap()
    }
    fn done(id: &str) -> (Option<i32>, String) {
        match until(id, |s| matches!(s, State::Done { .. })) {
            State::Done { code, text } => (code, text),
            _ => unreachable!(),
        }
    }

    #[test]
    fn agent_can_withdraw_a_card_nobody_needs() {
        let id = go("read -rs p; echo ran");
        let task = with(&id, |j| j.task.clone()).unwrap();
        assert!(withdraw("别的任务", &id).is_err());
        assert!(withdraw(&task, &id).is_ok() && attention(&task, false).is_none());
        assert!(answer(&id, "x".into()).is_err() && withdraw(&task, &id).is_err());
    }

    #[test]
    fn password_reaches_the_command_and_never_the_agent() {
        // 用户没输之前命令不会跑
        let mark = std::env::temp_dir().join(format!("ade-secret-{}", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        let id = go(&format!("touch {}; printf 'Enter password: '; read -rs p; echo; echo got=$p len=${{#p}}; printf %s \"$p\" | base64; [ \"$p\" = 'pa ss:w0rd!' ]", mark.display()));
        std::thread::sleep(Duration::from_millis(400));
        assert!(!mark.exists());
        answer(&id, "pa ss:w0rd!".into()).unwrap();
        let (code, text) = done(&id);
        let _ = std::fs::remove_file(&mark);
        assert_eq!(code, Some(0), "{text}");
        assert!(text.contains("got=•••• len=11") && !text.contains("w0rd") && !text.contains("cGEgc3M6"), "{text}");
        let task = with(&id, |j| (j.typed.is_none(), j.task.clone())).unwrap();
        assert!(task.0, "跑完不留着");
        assert!(wait(&task.1, &id).unwrap().starts_with("DONE 0\n"));
        assert!(wait("别的任务", &id).is_err());
    }

    #[test]
    fn wrong_password_asks_again_and_cancel_stops_it() {
        let id = go("for i in 1 2 3; do printf 'Password: '; read -rs p; echo; [ \"$p\" = right ] && { echo in; exit 0; }; echo 'Access denied'; done; exit 1");
        answer(&id, "wrong".into()).unwrap();
        let s = until(&id, |s| matches!(s, State::Again { .. }));
        assert_eq!(s, State::Again { prompt: "Password:".into(), hidden: true });
        answer(&id, "right".into()).unwrap();
        let (code, text) = done(&id);
        assert!(code == Some(0) && text.ends_with("in"), "{text}");

        let id = go("printf 'Password: '; read -rs p; echo; printf 'Password: '; read -rs p; echo never");
        answer(&id, "x1".into()).unwrap();
        until(&id, |s| matches!(s, State::Again { .. }));
        cancel(&id).unwrap();
        assert!(!done(&id).1.contains("never"));

        // 还没跑就取消
        let id = go("echo never");
        cancel(&id).unwrap();
        assert!(done(&id).0.is_none());
        assert!(answer(&id, "x".into()).is_err());
    }

    #[test]
    fn knows_a_prompt_from_ordinary_output() {
        let (s, l) = (Duration::from_millis(500), Duration::from_secs(9));
        assert_eq!(asking("Enter password:", false, true, s), Some(true), "ssh 里的 mysql：回显看不出来");
        assert_eq!(asking("[sudo] password for me:", true, false, s), Some(true));
        assert_eq!(asking("Enter it", true, false, s), Some(true));
        assert_eq!(asking("Enter password:", true, true, Duration::from_millis(50)), None, "还在往外吐字");
        assert_eq!(asking("Are you sure you want to continue connecting (yes/no/[fingerprint])?", false, false, s), None);
        assert_eq!(asking("Are you sure you want to continue connecting (yes/no/[fingerprint])?", false, false, l), Some(false));
        assert_eq!(asking("Connecting to host", false, true, l), None);
        assert_eq!(asking("password changed", false, false, l), None);
        assert_eq!(clean("a\r\n10%\r20%\r\n\x1b[31mred\x1b[0m\r\n"), "a\n20%\nred");
    }
}
