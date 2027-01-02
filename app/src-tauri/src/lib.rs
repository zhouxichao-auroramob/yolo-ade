//! YOLO ADE 桌面应用：界面在 WebView 里，所有数据都从这里的命令拿。
//! 读文件的命令放进阻塞线程池，不占界面线程。

mod api;
mod reception;
mod schedules;
mod asr;
mod hearfix;
mod helper;
mod myvoice;
mod media;
mod mobile;
mod prefs;
mod phones;
mod twomac;
mod stepsum;
mod doing;
mod quick;
mod pilot;
mod shot;
mod voice_out;
mod voiced;
mod rcsay;
mod askhelp;
mod translate;
mod uiblocks;
mod said;
mod suggest;
mod rules_review;
mod skill_review;
mod skill_update;
mod bigsend;
mod sounds;
mod codex_account;
mod profile;
mod progress;
mod live;
mod neterr;
mod recall;
mod updater;
mod secret;
mod selfup;
mod github;
mod pty;

use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager, RunEvent, State, Theme, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use yade_core::codex_log::{ASKED, HANDED};
use yade_core::model::{Catalog, ConversationDetail, ModelSpec, Overview};
use yade_core::models::{self, Host, LocalModel, Prompt};
use yade_core::store::{Store, Task};
use yade_core::{catalog, sessions::Scanner};

struct App {
    store: Store,
    scanner: Scanner,
    terminals: pty::Terminals,
}

type Shared = Arc<App>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// 内置终端里正在跑的任务：标上「可以在 ADE 里交互」。Claude 以外的模型没有会话文件，靠终端判断在不在跑。
/// 要用户本人处理的：屏幕上在等确认（权限、选项），或者报了要登录 / 没权限这种重试没用的错
fn attention_of(app: &App, id: &str) -> Option<String> {
    if let Some(a) = secret::attention(id, english(app)) {
        return Some(a);
    }
    let tail = app.terminals.tail(id, 14)?;
    if menu_on_screen(&tail) {
        let what = parse_menu(&tail).map(|m| m.title).filter(|t| !t.trim().is_empty());
        return Some(match what {
            Some(t) => format!("在等你确认：{t}"),
            None => "在等你确认（权限或选项）".into(),
        });
    }
    // 读不到记录的 CLI（agy 等）屏幕定住 2 分钟：它的确认框认不出来，多半在等人
    if let Some(m) = live::still_mins(id).filter(|m| *m >= 2) {
        if app.terminals.activity(id).is_some_and(|(alive, _)| alive) && !status_idle_prompt(&tail) {
            return Some(format!("屏幕 {m} 分钟没动了，可能在等你确认，去终端看看"));
        }
    }
    // Codex 问了你、还没回（它不等，接着干活）：也是要你处理
    if let Some(a) = codex_asking(id) {
        return Some(format!("在问你：{}", yade_core::transcript::shorten(&a.questions[0].question, 40)));
    }
    // 登录、授权这类重试没用的：要人处理。额度、限流 ADE 自己隔一阵再试，不算要你处理
    let e = current_error(app, id)?;
    needs_human(&e).then(|| format!("要你登录或授权：{e}"))
}

/// 任务的对话记录最后一次改动的时间（Claude 会话文件、Codex 会话记录、Gemini 会话库）
pub(crate) fn record_mtime(app: &App, t: &Task) -> Option<i64> {
    let mt = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|x| x.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
    match t.cli.as_str() {
        "agy" => yade_core::agy_log::find(&t.id, &app.store.dir_of(t), t.created_at, &t.title).map(|p| yade_core::agy_log::last_at(&p)),
        "codex" => {
            let cwd = app.store.dir_of(t);
            yade_core::codex_log::find(&t.id, &cwd, t.created_at, &t.title).and_then(|p| mt(&p))
        }
        "claude" => transcript_of(&t.id).and_then(|p| mt(&p)),
        _ => None,
    }
}

/// 屏幕上那条报错还是不是眼下的：第一次看到它以后，对话记录又写过（它自己重连上、接着回了话），就是旧的，不算
static ERR_SEEN: std::sync::Mutex<Option<std::collections::HashMap<String, (String, i64)>>> = std::sync::Mutex::new(None);
pub(crate) fn current_error(app: &App, id: &str) -> Option<String> {
    let e = live::error_line(&app.terminals.tail(id, 20)?)?;
    let now = yade_core::now_ms();
    let first = {
        let mut m = ERR_SEEN.lock().unwrap();
        let m = m.get_or_insert_with(Default::default);
        let entry = m.entry(id.to_string()).or_insert_with(|| (e.clone(), now));
        if entry.0 != e {
            *entry = (e.clone(), now);
        }
        entry.1
    };
    let t = app.store.tasks().into_iter().find(|t| t.id == id)?;
    let wrote = record_mtime(app, &t).unwrap_or(0);
    (wrote <= first + 3000).then_some(e)
}

type JobMap = std::collections::HashMap<String, Vec<yade_core::model::Job>>;
static JOBS: std::sync::Mutex<Option<(i64, JobMap)>> = std::sync::Mutex::new(None);

/// 各个终端里还在跑的命令：CLI 开的 shell（模型让跑的命令都经过 shell）和它下面的进程，跑了 5 秒以上的。
/// 一次 ps 拿全部进程，缓存 3 秒
pub(crate) fn terminal_jobs(app: &App) -> std::collections::HashMap<String, Vec<yade_core::model::Job>> {
    use std::collections::HashMap;
    let now = yade_core::now_ms();
    if let Some((at, v)) = JOBS.lock().unwrap().as_ref() {
        if now - at < 3000 {
            return v.clone();
        }
    }
    let out = std::process::Command::new("/bin/ps").args(["-A", "-o", "pid=,ppid=,etime=,command="]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    // etime：[[dd-]hh:]mm:ss
    let secs = |e: &str| {
        let (d, rest) = e.split_once('-').map_or((0, e), |(d, r)| (d.parse::<i64>().unwrap_or(0), r));
        d * 86400 + rest.split(':').fold(0i64, |a, x| a * 60 + x.parse::<i64>().unwrap_or(0))
    };
    let procs: Vec<(u32, u32, i64, String)> = out
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let et = secs(it.next()?);
            Some((pid, ppid, et, it.collect::<Vec<_>>().join(" ")))
        })
        .collect();
    let kids = |p: u32| procs.iter().filter(move |x| x.1 == p);
    let is_shell = |cmd: &str| {
        let exe = cmd.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").trim_start_matches('-');
        matches!(exe, "sh" | "zsh" | "bash" | "dash")
    };
    let mut res = HashMap::new();
    for t in app.terminals.list().into_iter().filter(|t| t.alive && !t.id.starts_with("shell:")) {
        let Some(root) = app.terminals.pid(&t.id) else { continue };
        let mut jobs = vec![];
        // 根是登录 shell，下一层是 CLI 本身；CLI 往下找 shell，shell 就是一条命令。
        // 登录 shell 跑最后一条命令时常常直接变成那个命令（exec）：这时根就是 CLI，从它开始找，不然它让跑的命令都看不到
        // 包 CLI 的 shell 函数会开子 shell（命令行和根一样），那不是命令，接着往下找
        let root_cmd = procs.iter().find(|x| x.0 == root).map(|x| x.3.clone()).unwrap_or_default();
        let mut stack: Vec<u32> = cli_tops(root, &procs, is_shell(&root_cmd));
        while let Some(p) = stack.pop() {
            for k in kids(p) {
                // ADE 自己的脚本不算命令；只有「让别家模型看一次」要列出来，不然等评审的几分钟像什么都没在跑
                let asks = consult_of(&k.3);
                if is_shell(&k.3) && k.3 != root_cmd && !k.3.contains("YADE_") && (asks.is_some() || !k.3.contains(".yolo/ade/bin")) {
                    if k.2 >= 5 {
                        let cmd = inner_cmd(&k.3);
                        let bare = bare_cmd(cmd);
                        let cmd = bare.as_str();
                        // CLI 自己在后台看 git 状态，不是它让跑的命令
                        if cmd.contains("protocol.ext.allow=never") {
                            continue;
                        }
                        jobs.push(yade_core::model::Job { cmd: yade_core::transcript::shorten(cmd, 600), secs: k.2, pid: k.0, service: false, who: asks.unwrap_or_default().into(), orphan: false });
                    }
                } else {
                    stack.push(k.0);
                }
            }
        }
        if !jobs.is_empty() {
            res.insert(t.id, jobs);
        }
    }
    // 终端已经不在了（ADE 重启过）、但它让跑的命令还活着的：按进程环境里的 YADE_TASK 认回是谁的
    let roots: Vec<u32> = app.terminals.list().into_iter().filter(|t| t.alive).filter_map(|t| app.terminals.pid(&t.id)).collect();
    for (task, pid, secs, cmd) in orphan_jobs(&procs, &roots) {
        res.entry(task).or_insert_with(Vec::new).push(yade_core::model::Job { cmd: yade_core::transcript::shorten(&format!("{}（ADE 重启前开的）", yade_core::transcript::shorten(&bare_cmd(&cmd), 560)), 600), secs, pid, service: false, who: consult_of(&cmd).unwrap_or_default().into(), orphan: true });
    }
    if res.values().flatten().any(|j| j.secs >= 60) {
        let ears = listening();
        for j in res.values_mut().flatten().filter(|j| j.secs >= 60) {
            j.service = serves(j.pid, &procs, &ears);
        }
    }
    *JOBS.lock().unwrap() = Some((now, res.clone()));
    res
}

/// 在等连接的进程（本机的 TCP 端口）；查一次要几十毫秒，20 秒查一次
fn listening() -> std::collections::HashSet<u32> {
    static CACHE: std::sync::Mutex<Option<(i64, std::collections::HashSet<u32>)>> = std::sync::Mutex::new(None);
    let now = yade_core::now_ms();
    let mut c = CACHE.lock().unwrap();
    if c.as_ref().is_none_or(|(at, _)| now - at > 20_000) {
        let out = std::process::Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-t"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        *c = Some((now, out.lines().filter_map(|l| l.trim().parse().ok()).collect()));
    }
    c.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
}

/// 从哪几个进程往下找命令：根是 shell 就从它的下一层，根已经是 CLI 就从根
fn cli_tops(root: u32, procs: &[(u32, u32, i64, String)], shell: bool) -> Vec<u32> {
    if shell { procs.iter().filter(|x| x.1 == root).map(|x| x.0).collect() } else { vec![root] }
}

/// 这条命令自己、或者它下面的进程在等连接
fn serves(pid: u32, procs: &[(u32, u32, i64, String)], ears: &std::collections::HashSet<u32>) -> bool {
    let mut chain = vec![pid];
    let mut i = 0;
    while i < chain.len() {
        if ears.contains(&chain[i]) {
            return true;
        }
        let p = chain[i];
        chain.extend(procs.iter().filter(|x| x.1 == p && x.0 != p).map(|x| x.0));
        i += 1;
    }
    false
}

/// ps 里那一行去掉外面的 shell，剩下它真正跑的命令
fn inner_cmd(line: &str) -> &str {
    // 「sh -c <命令>」取命令；「zsh 脚本 参数」去掉前面的 shell
    let cmd = line.split_once(" -c ").map(|(_, c)| c).or_else(|| line.split_once(' ').map(|(_, r)| r)).unwrap_or(line).trim().trim_matches(['"', '\'']);
    // 「exec 3<&0; "$@" & watcher=$!; …; kill $stopper sh <命令>」：CLI 包命令的壳，真正的命令在最后（去掉 $0）
    cmd.rsplit_once("kill $stopper ").map_or(cmd, |(_, r)| r.split_once(' ').map_or(r, |(_, c)| c)).trim()
}

#[derive(serde::Serialize)]
struct JobPeek {
    cmd: String,
    /// 最近的输出；None = 它的输出没有写到文件里，看不到
    out: Option<String>,
}

/// 点开一条后台命令：完整的命令（保留换行）和最近的输出。只认这个任务名下、此刻还在跑的那条
#[tauri::command]
async fn job_peek(app: State<'_, Shared>, id: String, pid: u32) -> Result<JobPeek, String> {
    let app = app.inner().clone();
    blocking(move || {
        if !terminal_jobs(&app).get(&id).is_some_and(|l| l.iter().any(|j| j.pid == pid)) {
            return Err("这条命令已经不在跑了".to_string());
        }
        let line = std::process::Command::new("/bin/ps").args(["-ww", "-o", "command=", "-p", &pid.to_string()]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        Ok(JobPeek { cmd: yade_core::transcript::shorten(&bare_lines(inner_cmd(line.trim())), 20_000), out: job_output(&process_tree(pid)) })
    })
    .await?
}

/// 这串进程的输出写在哪个文件里，读最后一段
fn job_output(pids: &[String]) -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/lsof").args(["-nP", "-a", "-p", &pids.join(","), "-d", "1", "-Ftn"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (mut reg, mut file) = (false, None);
    for l in text.lines() {
        match l.split_at_checked(1) {
            Some(("t", t)) => reg = t == "REG",
            Some(("n", n)) if reg => { file = Some(n.to_string()); break }
            _ => {}
        }
    }
    use std::io::{Read, Seek};
    let mut f = std::fs::File::open(file?).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(std::io::SeekFrom::Start(len.saturating_sub(16_384))).ok()?;
    let mut buf = vec![];
    f.take(16_384).read_to_end(&mut buf).ok()?;
    out_tail(&buf, len > 16_384)
}

/// 最后 60 行：去掉颜色代码，进度条只留最新的样子。不是文字（图片、压缩包）就不给
fn out_tail(buf: &[u8], cut: bool) -> Option<String> {
    if buf.contains(&0) {
        return None;
    }
    let raw = String::from_utf8_lossy(buf);
    let mut plain = String::new();
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            plain.push(c);
        } else if it.next_if_eq(&'[').is_some() {
            for x in it.by_ref() {
                if ('@'..='~').contains(&x) {
                    break;
                }
            }
        }
    }
    // 从中间开始读的，第一行多半不完整
    let mut lines: Vec<&str> = plain.lines().skip(cut as usize).map(|l| l.trim_end_matches('\r').rsplit('\r').next().unwrap_or("").trim_end()).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    Some(lines[lines.len().saturating_sub(60)..].join("\n"))
}

/// 停掉一条后台命令：只认这个任务名下、此刻还在跑的那条；从它往下整串一起结束，先好好说，2 秒还在就强停
pub(crate) fn stop_job(app: &App, id: &str, pid: u32) -> Result<(), String> {
    if !terminal_jobs(app).get(id).is_some_and(|l| l.iter().any(|j| j.pid == pid)) {
        // 点的时候它刚好自己跑完了：就是停了
        return if process_alive(&pid.to_string()) { Err("这条命令已经不归这个任务管了，刷新后再看".into()) } else { Ok(()) };
    }
    let stopped = end_processes(process_tree(pid));
    // 列表缓存着几秒前的样子：清掉，不然停掉的又冒出来
    *JOBS.lock().unwrap() = None;
    if stopped { Ok(()) } else { Err("没停掉，可以到终端里看看".into()) }
}

/// 结束这几个进程：先好好说，2 秒还在就强停。停了马上返回，不等满
fn end_processes(mut left: Vec<String>) -> bool {
    // 已经退出、只等父进程来收的（Z）算停了
    let running = |ids: &[String]| -> Vec<String> {
        let Ok(out) = std::process::Command::new("/bin/ps").args(["-o", "pid=,stat=", "-p", &ids.join(",")]).output() else { return ids.to_vec() };
        String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().split_once(' ')).filter(|(_, st)| !st.trim().starts_with('Z')).map(|(p, _)| p.to_string()).collect()
    };
    for (sig, times) in [("-TERM", 20), ("-KILL", 10)] {
        let _ = std::process::Command::new("/bin/kill").arg(sig).args(&left).stderr(std::process::Stdio::null()).status();
        for _ in 0..times {
            left = running(&left);
            if left.is_empty() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    false
}

pub(crate) fn process_alive(pid: &String) -> bool {
    std::process::Command::new("/bin/kill").args(["-0", pid]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// 一个进程和它下面的所有进程
pub(crate) fn process_tree(pid: u32) -> Vec<String> {
    let out = std::process::Command::new("/bin/ps").args(["-axo", "pid=,ppid="]).output().map(|o| o.stdout).unwrap_or_default();
    let all: Vec<(i32, i32)> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        })
        .collect();
    let mut chain = vec![pid as i32];
    let mut i = 0;
    while i < chain.len() {
        let p = chain[i];
        chain.extend(all.iter().filter(|x| x.1 == p).map(|x| x.0));
        i += 1;
    }
    chain.iter().map(|p| p.to_string()).collect()
}

#[tauri::command]
async fn stop_job_cmd(app: State<'_, Shared>, id: String, pid: u32) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || stop_job(&app, &id, pid)).await?
}

/// Python 多进程开的帮手，主程序已经不在了：命令早就结束了，它们只是没人收，不算还在跑
fn leftover(ppid: u32, cmd: &str) -> bool {
    ppid == 1 && ["multiprocessing.spawn", "multiprocessing.resource_tracker", "multiprocessing.forkserver"].iter().any(|m| cmd.contains(&format!("from {m} import")))
}

/// 带着 YADE_TASK、又不在任何一个开着的终端底下的进程：只报每条链最上面那个，CLI 自己和包它的 shell 不算
fn orphan_jobs(procs: &[(u32, u32, i64, String)], roots: &[u32]) -> Vec<(String, u32, i64, String)> {
    use std::collections::HashMap;
    static CACHE: std::sync::Mutex<Option<(i64, HashMap<u32, String>)>> = std::sync::Mutex::new(None);
    let now = yade_core::now_ms();
    // 带环境变量的 ps 输出很长：30 秒看一次
    let env: HashMap<u32, String> = {
        let mut c = CACHE.lock().unwrap();
        if c.as_ref().is_none_or(|(at, _)| now - at > 30_000) {
            let out = std::process::Command::new("/bin/ps").args(["-A", "-wwwE", "-o", "pid=,command="]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
            let m = out
                .lines()
                .filter_map(|l| {
                    let (pid, rest) = l.trim_start().split_once(' ')?;
                    let at = rest.find("YADE_TASK=")?;
                    let id: String = rest[at + 10..].chars().take_while(|c| c.is_ascii_hexdigit() || *c == '-').collect();
                    (id.len() >= 8).then(|| (pid.parse().ok(), id)).and_then(|(p, id)| Some((p?, id)))
                })
                .collect();
            *c = Some((now, m));
        }
        c.as_ref().map(|(_, m)| m.clone()).unwrap_or_default()
    };
    let parent: HashMap<u32, u32> = procs.iter().map(|x| (x.0, x.1)).collect();
    let under_terminal = |mut p: u32| {
        for _ in 0..64 {
            if roots.contains(&p) {
                return true;
            }
            match parent.get(&p) {
                Some(&pp) if pp > 1 => p = pp,
                _ => return false,
            }
        }
        false
    };
    let exe = |cmd: &str| cmd.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").trim_start_matches('-').to_string();
    let mut out = vec![];
    for (pid, ppid, secs, cmd) in procs {
        let Some(task) = env.get(pid) else { continue };
        if *secs < 5 || leftover(*ppid, cmd) || under_terminal(*pid) || cmd.contains(".yolo/ade/bin") || cmd.contains("YADE_") {
            continue;
        }
        // CLI 自己、插件和常驻服务（adb server 之类）不是它在等的命令
        if matches!(exe(cmd).as_str(), "claude" | "codex" | "agy" | "node" | "bun" | "ps" | "caffeinate") || cmd.contains("/.claude/plugins/") || cmd.contains("fork-server") || cmd.contains("daemon") || exe(cmd).contains("crashpad") {
            continue;
        }
        if out.iter().filter(|x: &&(String, u32, i64, String)| &x.0 == task).count() >= 2 {
            continue;
        }
        // 上一层也是同一个任务的孤儿：只报最上面那个
        if parent.get(pid).and_then(|pp| env.get(pp)).is_some_and(|t| t == task) && !parent.get(pid).is_some_and(|pp| under_terminal(*pp)) {
            let pp = parent[pid];
            let pcmd = procs.iter().find(|x| x.0 == pp).map(|x| x.3.as_str()).unwrap_or("");
            if !pcmd.contains(".yolo/ade/bin") && !matches!(exe(pcmd).as_str(), "claude" | "codex" | "agy" | "node") {
                continue;
            }
        }
        let shown = cmd.split_once(" -c ").map(|(_, c)| c).unwrap_or(cmd).trim().trim_matches(['"', '\'']).to_string();
        // 它外面还包着一层循环的 shell（「for … do adb …; done」）：停要停那层、跑了多久也按那层算，不然停掉一次它又开一次
        let (mut top, mut since) = (*pid, *secs);
        while let Some(up) = parent.get(&top).filter(|p| **p > 1).and_then(|p| procs.iter().find(|x| x.0 == *p)) {
            if !matches!(exe(&up.3).as_str(), "sh" | "zsh" | "bash" | "dash") || !up.3.contains(" -c ") || up.3.contains("YADE_") || up.3.contains(".yolo/ade/bin") || roots.contains(&up.0) {
                break;
            }
            (top, since) = (up.0, up.2);
        }
        if out.iter().any(|x: &(String, u32, i64, String)| x.1 == top) {
            continue;
        }
        out.push((task.clone(), top, since, shown));
    }
    out
}

/// 屏幕停在空输入框上（做完了在等下一句），不算卡住
fn status_idle_prompt(tail: &str) -> bool {
    // 看最后几行（各家输入框下面还有固定的底栏：模型、Ctx 剩余、用量…，不能只看最后一行）；有「在干活」那行就不算
    let lines: Vec<&str> = tail.lines().rev().map(str::trim).filter(|l| !l.is_empty()).take(6).collect();
    if lines.iter().any(|l| live::is_working_line(l)) {
        return false;
    }
    lines.iter().any(|l| {
        let low = l.to_lowercase();
        low.contains("type your message") || low.contains("? for shortcuts") || low.contains("ask codex to do anything") || matches!(*l, ">" | "❯" | "›")
    })
}

fn merge_terminals(app: &App, ov: &mut Overview) {
    let tasks = app.store.tasks();
    // Codex / Gemini 没有 Claude 那样的会话文件给 last_at：用它们自己的记录最后改动的时间（终端开着或者 3 天内开的才查，查要找文件）
    let now = yade_core::now_ms();
    for c in ov.conversations.iter_mut().filter(|c| matches!(c.cli.as_str(), "codex" | "agy") && c.host.is_none()) {
        let Some(t) = tasks.iter().find(|t| t.id == c.id) else { continue };
        let at = if now - t.created_at < 3 * 86_400_000 || app.terminals.activity(&t.id).is_some_and(|(alive, _)| alive) {
            record_mtime(app, t)
        } else {
            // 开了好几天的：已经对上了记录的照样看记录最后改的时间（几天前开、今天又聊过的，「要你定」、最近任务都要算上）
            let mt = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|x| x.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
            if t.cli == "agy" { yade_core::agy_log::known(&t.id).map(|p| yade_core::agy_log::last_at(&p)) } else { yade_core::codex_log::known(&t.id).and_then(|p| mt(&p)) }
        };
        if let Some(at) = at {
            c.last_at = c.last_at.max(at.min(now));
        }
    }
    let mut jobs = terminal_jobs(app);
    for t in app.terminals.list() {
        if let Some(c) = ov.conversations.iter_mut().find(|c| c.id == t.id) {
            c.attention = if t.alive { attention_of(app, &t.id) } else { None };
            c.jobs = jobs.remove(&t.id).unwrap_or_default();
            let quiet = app.terminals.activity(&t.id).map_or(i64::MAX, |(_, last)| yade_core::now_ms() - last);
            let idle_screen = quiet > 5000 && app.terminals.tail(&t.id, 14).is_some_and(|x| status_idle_prompt(&x));
            terminal_status(c, t.alive, quiet, &tasks, app.terminals.started(&t.id), idle_screen);
            // 说是在干活、其实卡住了：要你看一眼（文字里不带分钟数，不然每分钟都像新的一条，手机会反复提醒）
            if c.status == "busy" && c.attention.is_none() && live::is_stuck(&t.id) {
                c.attention = Some(if english(app) { "Stuck: no progress for a while. Tell it to continue".into() } else { "卡住了：好一会儿没动静，点进去让它继续".into() });
            }
            // 「屏幕定住」只对在干活的算：做完了停在输入框上也是定住的
            if c.status != "busy" && c.attention.as_deref().is_some_and(|a| a.starts_with("屏幕")) {
                c.attention = None;
            }
        }
    }
    // CLI 自己开的子代理：进程重开过（ADE 重启、终端关了又接回）之后就没再写过的，跟着旧进程一起没了，不算在跑；
    // 终端没开着的任务，子代理一个都不在跑（不然记录里没写完成，要等 10 分钟才不转圈）
    for c in ov.conversations.iter_mut().filter(|c| !c.subs.is_empty()) {
        let alive = app.terminals.activity(&c.id).is_some_and(|(a, _)| a);
        let started = app.terminals.started(&c.id);
        for sub in c.subs.iter_mut().filter(|x| x.running) {
            if !alive || started.is_some_and(|st| st > sub.last) {
                sub.running = false;
            }
        }
    }
    // 接待不开终端：写它眼下在做什么（在等消息 / 正在处理谁的消息 / 等你批），一直开着的监听本身不算在忙
    for c in ov.conversations.iter_mut().filter(|c| c.role.as_deref() == Some(reception::ROLE)) {
        let (status, note, approve) = reception::now_of(app, &c.id);
        c.status = status;
        if let Some((at, text)) = reception::newest_of(&c.id) {
            c.last_at = at;
            c.brief = Some(text);
        }
        if approve {
            c.attention = Some(note.clone());
        }
        c.note = Some(note);
    }
    // 派出去却起不来的：直接写为什么，别只显示「没在跑」
    for (id, why) in app.store.settings_with_prefix("cant-start:") {
        if why.is_empty() || app.terminals.activity(&id).is_some_and(|(a, _)| a) {
            continue;
        }
        if let Some(c) = ov.conversations.iter_mut().find(|c| c.id == id && c.note.is_none()) {
            c.note = Some(format!("没起来：{why}"));
        }
    }
    // 终端已经关了、命令还在跑的（ADE 重启前开的）
    for (id, j) in jobs {
        if let Some(c) = ov.conversations.iter_mut().find(|c| c.id == id) {
            c.jobs = j;
        }
    }
    for c in ov.conversations.iter_mut().filter(|c| !c.jobs.is_empty()) {
        c.jobs.retain(|j| !reception::is_listener(&j.cmd));
    }
    // Codex、agy 自己开的子代理（Claude 的在 core 里补过了）：最近 6 小时有动静的任务才看
    for c in ov.conversations.iter_mut().filter(|c| !c.archived && c.host.is_none() && yade_core::now_ms() - c.last_at < 6 * 3_600_000) {
        let p = match c.cli.as_str() {
            "codex" => yade_core::codex_log::known(&c.id),
            "agy" => yade_core::agy_log::known(&c.id),
            _ => None,
        };
        if let Some(p) = p {
            c.subs = yade_core::subagents::of(&c.cli, &p, yade_core::now_ms());
        }
    }
    for c in ov.conversations.iter_mut().filter(|c| c.parent.is_some()) {
        c.report = app.store.setting(&format!("report:{}", c.id)).and_then(|v| serde_json::from_str(&v).ok());
        c.lead = is_lead(app, &c.id);
    }
    // 停下来了、最后一句话里有「要你做的」：标成要你处理（列表、项目上都有提醒，用户回了话就消失）
    let now = yade_core::now_ms();
    for c in ov.conversations.iter_mut().filter(|c| c.parent.is_none() && c.status != "busy" && !c.archived && c.attention.is_none() && now - c.last_at < 3 * 86_400_000) {
        // 缓存按「最后动静」认：Codex / Gemini 的 last_at 一直是开任务的时间，再加上终端最后输出的时间，它回了新话就重算
        let seen = c.last_at.max(app.terminals.activity(&c.id).map_or(0, |(_, l)| l));
        if let Some(n) = decisions_pending(app, &c.id, seen) {
            c.attention = Some(if english(app) { format!("{n} decision(s) for you") } else { format!("要你定 {n} 件") });
        }
    }
    for c in ov.conversations.iter_mut().filter(|c| c.parent.is_none()) {
        c.doing = doing::of(&c.id, c.status == "busy");
    }
}

/// 它在等你回的事（「要你做的 / For you」这一节，或者没发的选择）有几件。按 (任务, 最后动静) 缓存，不每次都读记录
fn decisions_pending(app: &App, id: &str, last_at: i64) -> Option<usize> {
    use std::collections::HashMap;
    static CACHE: std::sync::Mutex<Option<HashMap<String, (i64, Option<usize>)>>> = std::sync::Mutex::new(None);
    if let Some((at, v)) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(id) {
        if *at == last_at {
            return *v;
        }
    }
    let v = app.scanner.detail(&app.store, id).and_then(|d| {
        let m = open_ask(id, &d.messages)?;
        decision_count(&yade_core::blocks::without(&m.text)).or_else(|| uiblocks::waiting(id, m).map(|_| 1))
    });
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), (last_at, v));
    v
}

/// 你还没回的那次提问：从你最后说的话往后，最新一条在问你的回复。它后来又说了别的（后台命令跑完、别人交回来了）
/// 不算你回了；后来又写了一节「要你做的」，就以新的为准（写的是「不用你操作」，等于收回）。页面和手机同一套规则（openAsk）
fn open_ask<'a>(id: &str, msgs: &'a [yade_core::model::Message]) -> Option<&'a yade_core::model::Message> {
    msgs.iter().rev().take_while(|m| !uiblocks::mine(m)).filter(|m| m.role == "assistant").find(|m| ask_head(&yade_core::blocks::without(&m.text)).is_some() || uiblocks::waiting(id, m).is_some())
}

/// 「**要你做的**」这类标题在第几行（代码块里的不算；写了几处取最后一处）
fn ask_head(text: &str) -> Option<usize> {
    let heads = ["要你做的", "需要你的", "需要你做的", "需要你定的", "要你定的", "for you", "your turn", "what i need from you"];
    let mut code = false;
    let mut at = None;
    for (i, l) in text.lines().enumerate() {
        if l.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        let t = l.trim().trim_start_matches(['*', '#', ' ']).to_lowercase();
        if !code && heads.iter().any(|h| t.strip_prefix(h).is_some_and(|r| { let r = r.trim_start_matches('*').trim(); r.is_empty() || r.starts_with([':', '：']) })) {
            at = Some(i);
        }
    }
    at
}

/// 这一节里的编号条数（只有标题没编号算 1）
fn decision_count(text: &str) -> Option<usize> {
    // 和页面上「要你做的」卡片同一套规则（app.js todoOf / isNotice）：标题后面到下一个标题为止；
    // 「不用你操作」这类只是告诉你一声的不算，但同一条里还在请你做事（请 / 确认 / 给我…）的照样算
    let at = ask_head(text)?;
    let lines: Vec<&str> = text.lines().collect();
    // 标题同一行冒号后面的话也算这一节的内容（「要你做的：看一下报告」）
    let inline = lines[at].split_once(['：', ':']).map(|(_, r)| r.trim_matches(['*', ' ']).to_string()).filter(|r| !r.is_empty());
    let is_head = |l: &str| { let t = l.trim(); t.starts_with('#') || (t.starts_with("**") && t.trim_end_matches([':', '：', ' ']).ends_with("**") && t.len() > 4) };
    let mut body: Vec<&str> = vec![];
    let mut code = false;
    for l in &lines[at + 1..] {
        if l.trim_start().starts_with("```") {
            code = !code;
        } else if !code && is_head(l) {
            break;
        }
        body.push(l);
    }
    let items: Vec<&&str> = body.iter().filter(|l| {
        let t = l.trim_start();
        let d = t.chars().take_while(|c| c.is_ascii_digit()).count();
        d > 0 && t[d..].starts_with(['.', '、', ')', '）'])
    }).collect();
    let n = items.iter().filter(|l| !is_notice(l)).count();
    if !items.is_empty() {
        return (n > 0).then_some(n);
    }
    // 没编号：整段就是「目前无需操作，等结果即可」这种，不算
    let whole = inline.unwrap_or_default() + &body.join("\n");
    if whole.trim().is_empty() && at + 1 >= lines.len() {
        return Some(1);
    }
    (!(is_notice(&whole) && !whole.contains(['?', '？']))).then_some(1)
}

/// 整条就一句「没有」「目前没有要你做的事」（和页面的 NONE_RE 一样）
fn says_none(low: &str) -> bool {
    let t = low.trim().trim_start_matches(|c: char| c.is_ascii_digit() || " .、)）-*".contains(c)).trim_end_matches(['。', '.', '！', '!', ' ', '*']);
    let t = ["目前", "现在", "暂时", "这次", "今天"].iter().fold(t, |t, p| t.strip_prefix(p).unwrap_or(t)).trim_start_matches(['都', '，']);
    let Some(rest) = ["没有", "没什么", "没", "暂无", "无"].iter().find_map(|p| t.strip_prefix(p)) else { return matches!(t, "none" | "nothing" | "nothing right now" | "nothing for now" | "nothing needed") };
    matches!(rest, "" | "了" | "事" | "事了" | "事情" | "要你做的" | "要你做的事" | "需要你做的" | "需要你做的事" | "要你处理的" | "需要你处理的" | "要你定的" | "需要你定的")
}

/// 只是告诉你一声、不用你做的一条（和页面的 isNotice 一样）
fn is_notice(l: &str) -> bool {
    let low = l.to_lowercase().replace("不用回滚", "").replace("不用回退", "");
    if says_none(&low) {
        return true;
    }
    let notice = ["不用做什么", "无需做什么", "不需要做什么", "不用再做", "无需操作", "无需你", "无需处理", "无需回复", "无需动手", "不用操作", "不用你", "不用处理", "不用管", "不用回", "不需要你", "只是提醒", "只是告知", "只是说一声", "仅供参考", "fyi", "no action"];
    let Some(k) = notice.iter().find(|k| low.contains(*k)) else { return false };
    let rest = low.replacen(k, "", 1);
    let ask = ["请", "麻烦", "确认", "提供", "给我", "给出", "告诉我", "选", "决定", "填", "回「", "please", "confirm", "provide", "choose", "decide", "let me know"];
    !ask.iter().any(|a| rest.contains(a))
}

/// 在 ADE 终端里开着的任务是什么状态。Claude 有自己的会话文件；Codex 看它的会话记录：这一轮做完了就是等你回复；
/// 其他读不到记录的，进程开着就当在干活
/// idle_screen：屏幕停在空输入框上、5 秒没输出（本机读不到记录时——远程任务、没有记录的 CLI——靠它认「做完了」）
fn terminal_status(c: &mut yade_core::model::Conversation, alive: bool, quiet_ms: i64, tasks: &[yade_core::store::Task], term_started: Option<i64>, idle_screen: bool) {
    c.terminal = alive;
    if alive && c.status == "ended" {
        // Codex：记录里这一轮结束了算闲着；被打断的那一轮不会再写结束，记录和终端都 10 分钟没动静也算闲着
        let stale = |p: &std::path::Path| {
            let age = std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(0, |d| d.as_millis() as i64);
            age > 600_000 && quiet_ms > 600_000
        };
        let task = tasks.iter().find(|x| x.id == c.id);
        let local = c.host.is_none();
        let rec: Option<bool> = match c.cli.as_str() {
            // 这一轮是在上一个终端里开始的（ADE 重启、终端关过）：早就被打断了，不会再接着跑
            "codex" if local => task.and_then(|x| yade_core::codex_log::find(&c.id, &c.cwd, x.created_at, &x.title)).map(|p| {
                yade_core::codex_log::turn_done(&p) || stale(&p) || term_started.is_some_and(|ts| yade_core::codex_log::steps_since_prompt(&p).started.is_some_and(|s| s < ts - 3000))
            }),
            // Gemini：会话库里这一轮回了话就是等你回复
            // 点过「打断」、之后会话再没动过：也算停了（agy 被打断、或者早就出错停了，不会再写「这一轮完了」）
            "agy" if local => task.and_then(|x| yade_core::agy_log::find(&c.id, &c.cwd, x.created_at, &x.title)).map(|p| {
                let t = yade_core::agy_log::steps_since_prompt(&p);
                // 断在上一个终端里的那一轮不会再接着跑（和 Codex 一样）；之后又有新步骤的不算
                let cut = term_started.is_some_and(|ts| t.started.is_some_and(|s| s < ts - 3000) && yade_core::agy_log::last_at(&p) < ts - 3000);
                t.ended.is_some() || cut || interrupted_turn(&c.id, &t).is_some()
            }),
            _ => None,
        };
        // 本机找不到它的记录（远程任务、没有记录的 CLI）：以前一律算在干活，做完了也一直转圈；现在看屏幕是不是停在输入框上
        // 记录说还在跑、但终端已经 5 秒没动、停在输入框上：是停了（在干活的屏幕一直在刷新，不会这么安静）。
        // 以前只看记录，Gemini 的会话库偶尔读到一半，会闪一下「在想…」、把「要你做的」卡收掉
        let done = rec.map_or(idle_screen, |r| r || idle_screen);
        c.status = if done { "idle" } else { "busy" }.into();
        c.live = true;
    }
}

#[derive(serde::Serialize)]
struct TaskTokens {
    id: String,
    title: String,
    cli: String,
    project: String,
    /// 子任务：它的主任务 id
    parent: Option<String>,
    all: yade_core::tokens::Tokens,
    today: yade_core::tokens::Tokens,
    week: yade_core::tokens::Tokens,
    d14: yade_core::tokens::Tokens,
}

/// 一组的用量：今天、近 7 天（老版手机端还在用）、近 14 天、全部
#[derive(serde::Serialize, Default)]
struct Span {
    today: yade_core::tokens::Tokens,
    week: yade_core::tokens::Tokens,
    d14: yade_core::tokens::Tokens,
    all: yade_core::tokens::Tokens,
}

#[derive(serde::Serialize, Default)]
pub(crate) struct AdeStats {
    total: Span,
    /// 最近 30 天每天的：[(这天零点的毫秒数, 用量)]
    days: Vec<(i64, yade_core::tokens::Tokens)>,
    /// 今天每小时的：[(这个小时开始的毫秒数, 用量)]
    hours: Vec<(i64, yade_core::tokens::Tokens)>,
    /// 最近 7 天每小时的（168 个点，老版手机端画折线用）
    week_hours: Vec<(i64, yade_core::tokens::Tokens)>,
    tools: Vec<(String, Span)>,
    /// 按模型：[(模型 id, 用量)]
    models: Vec<(String, Span)>,
    /// 按项目：[(项目名, 用量)]
    projects: Vec<(String, Span)>,
    /// 用得最多的任务
    top: Vec<TaskTokens>,
    counted: usize,
    /// 读不到记录的任务数（远程机器上的、Kimi/Gemini 这类还没接上的）
    missing: usize,
    /// 最近在 GitHub 上的提交次数、改动行数；没装 gh 是空的
    github: serde_json::Value,
}

/// 在 ADE 里开的任务一共用了多少 token（本机的 Claude、Codex 任务），给用量面板；tz_ms 是本地时区比 UTC 快多少毫秒
#[tauri::command]
async fn ade_stats(app: State<'_, Shared>, tz_ms: i64) -> Result<AdeStats, String> {
    let app = app.inner().clone();
    blocking(move || stats_of(&app, tz_ms)).await
}

/// 用量里点开一个仓库：最近几天的每次提交
#[tauri::command]
async fn github_commits(repo: String, days: i64, tz_ms: i64) -> Result<serde_json::Value, String> {
    blocking(move || github::commits(&repo, days, tz_ms)).await
}

/// 用量统计（电脑上的面板和手机都用这一份）
pub(crate) fn stats_of(app: &App, tz_ms: i64) -> AdeStats {
    use yade_core::tokens::{day_of, hour_of, Usage};
    {
        let today = day_of(yade_core::now_ms(), tz_ms);
        let span = |u: &Usage| Span { today: u.since(today), week: u.since(today - 6), d14: u.since(today - 13), all: u.all };
        let mut out = AdeStats::default();
        let (mut total, mut tools, mut projects, mut by_model) =
            (Usage::default(), std::collections::HashMap::<String, Usage>::new(), std::collections::HashMap::<String, Usage>::new(), std::collections::HashMap::<String, Usage>::new());
        // 按项目 id 记账；两个项目同名时名字后面带上目录名，分得开
        let rows = app.store.projects();
        let names: std::collections::HashMap<String, String> = rows
            .iter()
            .map(|p| {
                let dup = rows.iter().filter(|x| x.name == p.name).count() > 1;
                let dir = p.path.rsplit('/').next().unwrap_or("");
                (p.id.clone(), if dup { format!("{}（{dir}）", p.name) } else { p.name.clone() })
            })
            .collect();
        for t in app.store.tasks() {
            let cwd = app.store.dir_of(&t);
            let file = match t.cli.as_str() {
                _ if t.host.is_some() => None,
                "claude" => transcript_of(&t.id).map(|p| (p, false)),
                "codex" => yade_core::codex_log::find(&t.id, &cwd, t.created_at, &t.title).map(|p| (p, true)),
                "agy" => yade_core::agy_log::find(&t.id, &cwd, t.created_at, &t.title).map(|p| (p, false)),
                _ => None,
            };
            let Some((path, codex)) = file else {
                out.missing += 1;
                continue;
            };
            out.counted += 1;
            let per_model = if t.cli == "agy" { yade_core::agy_log::usage(&path, tz_ms) } else { yade_core::tokens::of_file(&path, codex, tz_ms) };
            for (m, mu) in &per_model {
                by_model.entry(m.clone()).or_default().add(mu);
            }
            let u = yade_core::tokens::total(&per_model);
            total.add(&u);
            tools.entry(t.cli.clone()).or_default().add(&u);
            let project = names.get(&t.project).cloned().unwrap_or_default();
            projects.entry(t.project.clone()).or_default().add(&u);
            out.top.push(TaskTokens { id: t.id, title: t.title, cli: t.cli, project, parent: t.parent, all: u.all, today: u.since(today), week: u.since(today - 6), d14: u.since(today - 13) });
        }
        yade_core::tokens::save();
        let sum = |t: &yade_core::tokens::Tokens| t.input + t.output + t.cache_read + t.cache_write;
        out.days = (today - 29..=today).map(|d| (d * 86_400_000 - tz_ms, total.days.get(&d).copied().unwrap_or_default())).collect();
        let h0 = hour_of(today * 86_400_000 - tz_ms, tz_ms);
        out.hours = (h0..h0 + 24).map(|h| (h * 3_600_000 - tz_ms, total.hours.get(&h).copied().unwrap_or_default())).collect();
        out.week_hours = (h0 - 6 * 24..h0 + 24).map(|h| (h * 3_600_000 - tz_ms, total.hours.get(&h).copied().unwrap_or_default())).collect();
        out.total = span(&total);
        out.top.sort_by_key(|x| std::cmp::Reverse(sum(&x.all)));
        out.tools = tools.iter().map(|(k, u)| (k.clone(), span(u))).collect();
        out.tools.sort_by_key(|(_, s)| std::cmp::Reverse(sum(&s.all)));
        out.models = by_model.iter().map(|(k, u)| (k.clone(), span(u))).collect();
        out.models.sort_by_key(|(_, s)| std::cmp::Reverse(sum(&s.all)));
        out.projects = projects.iter().map(|(k, u)| (names.get(k).cloned().unwrap_or_default(), span(u))).collect();
        out.projects.sort_by_key(|(_, s)| std::cmp::Reverse(sum(&s.all)));
        out.github = github::stats(tz_ms);
        out
    }
}

/// 输入框里粘贴的图片、文件：存到这个任务自己的目录，返回路径，发出去时把路径带上让模型自己打开
#[tauri::command(async)]
fn save_paste(id: Option<String>, name: String, data: String) -> Result<String, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|_| "文件读不出来".to_string())?;
    if bytes.len() > 50 * 1024 * 1024 {
        return Err("文件太大（超过 50MB）".into());
    }
    save_paste_bytes(id.as_deref().unwrap_or(""), name, bytes)
}

/// 粘贴的东西放哪个目录：一个任务一个。都放一起的话，agent 列目录找图会翻到贴给别的任务的。
/// 还没建的任务没有编号，每次给一个新目录
fn paste_dir(id: &str, now: i64) -> String {
    let id: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(80).collect();
    if id.is_empty() || id == "new" { format!("new-{now}") } else { id }
}

/// 存到 uploads/<任务>/ 下，名字只留安全的字符；同名的加时间
pub(crate) fn save_paste_bytes(id: &str, name: String, bytes: Vec<u8>) -> Result<String, String> {
    // 名字只留安全的字符；同名的加时间
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || ".-_".contains(c) { c } else { '_' }).collect();
    let clean = if clean.trim_matches(['.', '_']).is_empty() { "粘贴的文件".to_string() } else { clean };
    let now = yade_core::now_ms();
    let dir = yade_core::store::workspace_root().join("uploads").join(paste_dir(id, now));
    std::fs::create_dir_all(&dir).map_err(err)?;
    let mut path = dir.join(&clean);
    if path.exists() {
        path = dir.join(format!("{now}-{clean}"));
    }
    std::fs::write(&path, bytes).map_err(err)?;
    Ok(path.to_string_lossy().to_string())
}

/// 回复里提到的文件（比如交回的 .md）在 ADE 里打开看：只读文本文件，最大 2MB
#[derive(serde::Serialize)]
struct TextFile {
    path: String,
    text: String,
}

/// iframe 里的网页链接 WebKit 不会自己打开：点了告诉外面的 ADE，用浏览器打开
const FRAME_LINKS: &str = r#"
<script>addEventListener('click',e=>{const a=e.target.closest?.('a[href]');if(a&&/^https?:$/.test(a.protocol)&&!e.defaultPrevented&&parent!==window){e.preventDefault();parent.postMessage({ade:'open',url:a.href},'*')}})</script>
"#;

/// 本机文件给页面里的 iframe 用（adefile://localhost/<路径>）：HTML 汇报原样打开，里面的脚本、图片、相对路径都能用。
/// 只给家目录下的文件
fn serve_local_file(req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let raw = req.uri().path();
    let mut bytes = Vec::with_capacity(raw.len());
    let b = raw.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&raw[i + 1..i + 3], 16) {
                bytes.push(v);
                i += 3;
                continue;
            }
        }
        bytes.push(b[i]);
        i += 1;
    }
    let path = std::path::PathBuf::from(String::from_utf8_lossy(&bytes).to_string());
    let resp = |code: u16, mime: &str, body: Vec<u8>| tauri::http::Response::builder().status(code).header("Content-Type", mime).body(body).unwrap();
    let home = yade_core::home();
    let Ok(real) = path.canonicalize() else { return resp(404, "text/plain; charset=utf-8", "找不到这个文件".as_bytes().to_vec()) };
    if !real.starts_with(&home) && !real.starts_with("/private/tmp") && !real.starts_with("/tmp") {
        return resp(403, "text/plain; charset=utf-8", "只能打开家目录下的文件".as_bytes().to_vec());
    }
    let mime = match real.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("csv" | "txt" | "md") => "text/plain; charset=utf-8",
        Some("woff2") => "font/woff2",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        _ => "application/octet-stream",
    };
    // 视频要按段取（WebKit 播放器先要前几个字节、再跳着要）：带 Range 就回 206 那一段
    if let Some(range) = req.headers().get("range").and_then(|v| v.to_str().ok()).and_then(|r| r.strip_prefix("bytes=")) {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(&real) else { return resp(404, "text/plain; charset=utf-8", "读不了这个文件".as_bytes().to_vec()) };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let (a, b) = range.split_once('-').unwrap_or((range, ""));
        let start: u64 = a.trim().parse().unwrap_or(0);
        let end: u64 = b.trim().parse().unwrap_or(len.saturating_sub(1)).min(len.saturating_sub(1)).min(start + (8 << 20) - 1);
        if len == 0 || start >= len || end < start {
            return tauri::http::Response::builder().status(416).header("Content-Range", format!("bytes */{len}")).body(Vec::new()).unwrap();
        }
        let mut buf = vec![0u8; (end - start + 1) as usize];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
            return resp(500, "text/plain; charset=utf-8", "读不了这个文件".as_bytes().to_vec());
        }
        return tauri::http::Response::builder()
            .status(206)
            .header("Content-Type", mime)
            .header("Accept-Ranges", "bytes")
            .header("Content-Range", format!("bytes {start}-{end}/{len}"))
            .header("Content-Length", buf.len().to_string())
            .body(buf)
            .unwrap();
    }
    match std::fs::read(&real) {
        Ok(mut body) => {
            if mime.starts_with("text/html") {
                body.extend_from_slice(FRAME_LINKS.as_bytes());
            }
            tauri::http::Response::builder().status(200).header("Content-Type", mime).header("Accept-Ranges", "bytes").body(body).unwrap()
        }
        Err(_) => resp(404, "text/plain; charset=utf-8", "读不了这个文件".as_bytes().to_vec()),
    }
}

/// 文件在不在、几点改的（毫秒）：页面等 HTML 汇报生成用
#[tauri::command(async)]
fn file_mtime(path: String) -> Option<i64> {
    let p = match path.strip_prefix("~/") {
        Some(rest) => yade_core::home().join(rest),
        None => std::path::PathBuf::from(&path),
    };
    let m = std::fs::metadata(&p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

#[tauri::command(async)]
fn read_text_file(path: String) -> Result<TextFile, String> {
    let p = match path.strip_prefix("~/") {
        Some(rest) => yade_core::home().join(rest),
        None => std::path::PathBuf::from(&path),
    };
    let meta = std::fs::metadata(&p).map_err(|_| format!("找不到 {path}"))?;
    if !meta.is_file() {
        return Err(format!("{path} 不是文件"));
    }
    if meta.len() > 2 * 1024 * 1024 {
        return Err("文件太大（超过 2MB），用别的软件打开吧".into());
    }
    let bytes = std::fs::read(&p).map_err(err)?;
    if bytes.contains(&0) {
        return Err("这不是文本文件".into());
    }
    Ok(TextFile { path: p.to_string_lossy().to_string(), text: String::from_utf8_lossy(&bytes).to_string() })
}

/// 交叉评审用的模型：主任务里指定了就用指定的；没指定就用和被审的不一样的工具（Codex 做的 Claude 审，反过来也一样）
fn review_spec(app: &App, main: &str, target_cli: &str) -> ModelSpec {
    app.store
        .setting(&format!("review-spec:{main}"))
        .and_then(|v| serde_json::from_str::<ModelSpec>(&v).ok())
        .filter(valid_spec)
        .unwrap_or_else(|| ModelSpec { cli: if target_cli == "codex" { "claude" } else { "codex" }.into(), model: None, effort: Some("high".into()), host: None })
}

#[tauri::command]
fn set_review_spec(app: State<'_, Shared>, id: String, spec: Option<ModelSpec>) -> Result<(), String> {
    match spec {
        Some(s) if !valid_spec(&s) => Err("模型写得不对".into()),
        Some(s) => app.store.set_setting(&format!("review-spec:{id}"), &serde_json::to_string(&s).map_err(err)?).map_err(err),
        None => app.store.set_setting(&format!("review-spec:{id}"), "").map_err(err),
    }
}

/// 输入框打「/」时提示的命令
#[derive(serde::Serialize, Clone)]
struct SlashCmd {
    name: String,
    desc: String,
}

/// .md 的说明：frontmatter 的 name / description，没有 description 就取正文第一行有字的
fn md_about(p: &std::path::Path) -> (Option<String>, String) {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let (mut name, mut desc) = (None, None);
    let mut lines = text.lines();
    if text.starts_with("---") {
        lines.next();
        for l in lines.by_ref() {
            if l.trim() == "---" {
                break;
            }
            if let Some(v) = l.strip_prefix("name:") {
                name = Some(v.trim().trim_matches(['"', '\'']).to_string());
            }
            if let Some(v) = l.strip_prefix("description:") {
                desc = Some(v.trim().trim_matches(['"', '\'']).to_string());
            }
        }
    }
    let desc = desc.unwrap_or_else(|| lines.map(|l| l.trim_start_matches(['#', ' '])).find(|l| !l.trim().is_empty()).unwrap_or_default().to_string());
    (name, desc)
}

fn md_files(dir: std::path::PathBuf) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect()
}

/// 这个任务的工具能用的 / 命令：主要从磁盘读（自己写的命令、技能、插件带的），内置的只留几个常用的兜底
#[tauri::command(async)]
fn slash_commands(cli: String, cwd: Option<String>) -> Vec<SlashCmd> {
    let home = yade_core::home();
    let mut out: Vec<SlashCmd> = vec![];
    let mut add = |name: String, desc: String| {
        if !name.is_empty() && !out.iter().any(|c| c.name == name) {
            out.push(SlashCmd { name, desc: yade_core::transcript::shorten(desc.trim(), 80) });
        }
    };
    let skills = |dir: std::path::PathBuf, prefix: &str, add: &mut dyn FnMut(String, String)| {
        for d in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let f = d.path().join("SKILL.md");
            if f.is_file() {
                let (name, desc) = md_about(&f);
                add(format!("{prefix}{}", name.unwrap_or_else(|| d.file_name().to_string_lossy().to_string())), desc);
            }
        }
    };
    match cli.as_str() {
        "claude" => {
            for (n, d) in [("compact", "压缩上下文，接着聊"), ("clear", "清空这段对话，重新开始"), ("model", "换模型"), ("context", "看上下文用了多少"), ("init", "生成这个项目的 CLAUDE.md"), ("review", "审一下当前改动")] {
                add(n.into(), d.into());
            }
            let mut dirs = vec![home.join(".claude/commands")];
            if let Some(c) = &cwd {
                dirs.push(std::path::Path::new(c).join(".claude/commands"));
            }
            for f in dirs.into_iter().flat_map(md_files) {
                add(f.file_stem().unwrap_or_default().to_string_lossy().to_string(), md_about(&f).1);
            }
            skills(home.join(".claude/skills"), "", &mut add);
            if let Some(c) = &cwd {
                skills(std::path::Path::new(c).join(".claude/skills"), "", &mut add);
            }
            // 装的插件：命令和技能都是「插件名:名字」
            let reg: serde_json::Value = std::fs::read_to_string(home.join(".claude/plugins/installed_plugins.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            if let Some(m) = reg.get("plugins").and_then(|p| p.as_object()) {
                for (key, v) in m {
                    let plugin = key.split('@').next().unwrap_or(key);
                    let Some(path) = v.as_array().and_then(|a| a.last()).and_then(|x| x.get("installPath")).and_then(|x| x.as_str()) else { continue };
                    for f in md_files(std::path::Path::new(path).join("commands")) {
                        add(format!("{plugin}:{}", f.file_stem().unwrap_or_default().to_string_lossy()), md_about(&f).1);
                    }
                    skills(std::path::Path::new(path).join("skills"), &format!("{plugin}:"), &mut add);
                }
            }
        }
        "codex" => {
            for (n, d) in [("model", "换模型和档位"), ("compact", "压缩上下文"), ("review", "审一下当前改动"), ("new", "开一段新对话"), ("diff", "看改动"), ("status", "看当前设置和用量")] {
                add(n.into(), d.into());
            }
            for f in md_files(home.join(".codex/prompts")) {
                add(format!("prompts:{}", f.file_stem().unwrap_or_default().to_string_lossy()), md_about(&f).1);
            }
        }
        // Gemini（agy）：它自己的命令（技能由模型自己调，不用 / 打）
        "agy" => {
            for (n, d) in [("model", "换模型和档位"), ("btw", "顺口问一句，不打断它手上的活"), ("usage", "看额度用了多少"), ("clear", "清空这段对话，重新开始"), ("codesearch", "搜代码"), ("open", "打开一个文件"), ("credits", "看积分"), ("permissions", "看和改权限"), ("settings", "设置"), ("plugin", "插件")] {
                add(n.into(), d.into());
            }
        }
        _ => {}
    }
    out
}

/// macOS 的首选语言：中文开头的是 zh，其余都是 en（界面「跟随系统」用）
#[tauri::command(async)]
fn system_lang() -> String {
    let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let first = out.split(['"', '(', ',', '\n']).map(str::trim).find(|x| !x.is_empty() && *x != ")").unwrap_or("");
    if first.to_lowercase().starts_with("zh") { "zh" } else { "en" }.into()
}

/// 界面用的语言（zh / en）：发给 agent 的话、推给页面的状态句按它选
#[tauri::command]
fn set_ui_lang(app: State<'_, Shared>, lang: String) -> Result<(), String> {
    app.store.set_setting("ui-lang", if lang == "en" { "en" } else { "zh" }).map_err(err)
}

pub(crate) fn english(app: &App) -> bool {
    app.store.setting("ui-lang").as_deref() == Some("en")
}

/// 输入框里的常用的话：你最近 30 天最常发的几句
#[tauri::command]
async fn top_prompts() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(|| yade_core::prompts::top(5)).await.unwrap_or_default()
}

/// 各 CLI 的版本和最近一次检查 / 升级结果
#[tauri::command(async)]
fn cli_updates(app: State<'_, Shared>) -> (Vec<updater::CliUpd>, bool) {
    (updater::list(&app), updater::auto_on(&app))
}

/// 手动检查更新：cli 不填就是这台机器上全部
#[tauri::command(async)]
fn update_cli(handle: tauri::AppHandle, app: State<'_, Shared>, host: Option<String>, cli: Option<String>) {
    updater::update_now(handle, app.inner().clone(), host, cli);
}

#[tauri::command]
fn set_cli_autoupdate(app: State<'_, Shared>, on: bool) -> Result<(), String> {
    app.store.set_setting("cli-autoupdate", if on { "1" } else { "0" }).map_err(err)
}

#[tauri::command]
fn get_compact_at(app: State<'_, Shared>) -> Option<u8> {
    compact_at(&app)
}

fn set_compact_at_of(app: &App, pct: Option<u8>) -> Result<(), String> {
    let pct = pct.filter(|p| (30..=95).contains(p));
    app.store.set_setting("compact-at", &pct.map(|p| p.to_string()).unwrap_or_default()).map_err(err)?;
    apply_compact_env(pct);
    Ok(())
}

/// 上下文用到多少就压缩（所有任务一个设置；None = 各家默认，快满了才压）
#[tauri::command]
fn set_compact_at(app: State<'_, Shared>, pct: Option<u8>) -> Result<(), String> {
    set_compact_at_of(&app, pct)
}

fn compact_at(app: &App) -> Option<u8> {
    app.store.setting("compact-at").and_then(|v| v.parse().ok()).filter(|p| (30..=95).contains(p))
}

/// Claude 自己认这个环境变量（到多少百分比自动压缩）：设在 ADE 进程上，之后开的终端都带上
fn apply_compact_env(pct: Option<u8>) {
    match pct {
        Some(p) => std::env::set_var("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", p.to_string()),
        None => std::env::remove_var("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"),
    }
}

/// 上下文到了设定的比例、它又闲着：替它打 /compact（Claude、Codex、Gemini 都有这个命令）。
/// 已经开着的终端没带上环境变量、Codex 和 Gemini 没有按比例的开关，都靠这个；同一个任务 10 分钟内只压一次
/// 跑一句话（起任务名这种小事）：用这周剩得最多的那家最便宜的型号，没答上来换下一家
fn quick_model(app: &Shared, prompt: &str) -> Option<String> {
    suggest::by_room(app).into_iter().filter_map(|c| suggest::cheap_cmd(app, &c)).find_map(|cmd| one_line(&suggest::run(&cmd, prompt, std::time::Duration::from_secs(60))?))
}

/// 模型答的那一行名字
fn one_line(out: &str) -> Option<String> {
    let line = out.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let line = line.split_once(['：', ':']).filter(|(k, _)| k.chars().count() <= 4).map_or(line, |(_, v)| v.trim());
    let t = line.trim_matches(|c| matches!(c, '"' | '“' | '”' | '「' | '」' | '《' | '》' | '*' | '`')).trim().to_string();
    (!t.is_empty() && t.chars().count() <= 40).then_some(t)
}

/// 一句话去掉链接、文件路径后还剩不少字：值得让模型起个名字
fn has_substance(prompt: &str) -> bool {
    let text = yade_core::transcript::strip_brief(prompt);
    let left: String = text
        .split_whitespace()
        .filter(|w| !(w.contains("://") || w.starts_with('/') || w.starts_with("~/")))
        .collect::<Vec<_>>()
        .join("");
    left.chars().filter(|c| c.is_alphanumeric()).count() >= 12
}

/// 第一句话就是一个短名字（「登录改版数据跟踪」）：原样当任务名，不用再起
fn names_itself(prompt: &str) -> bool {
    let t = prompt.trim();
    !t.is_empty() && !t.contains('\n') && !t.contains("://") && !t.starts_with(['/', '~']) && t.chars().count() <= 20
}

/// 名字还是用户的原话（长句）、一串链接或「新任务」：开任务时那次起名没成（模型没回、ADE 刚好重启），要补起。
/// 原话本来就短的（「把项目代码拉到最新」）当名字正好，不用改
fn raw_title(title: &str, ask: Option<&str>) -> bool {
    if title.contains("://") || title.starts_with("新任务（") || title.ends_with('…') {
        return true;
    }
    let head = title.trim_end_matches('…').trim();
    title.chars().count() > 20 && ask.is_some_and(|a| title_line(yade_core::transcript::strip_brief(a)).starts_with(head))
}

/// 最近的对话（从后往前取 4000 字左右），起名字用
fn recent_talk(messages: &[yade_core::model::Message]) -> String {
    let mut recent = String::new();
    for m in messages.iter().rev().filter(|m| (m.role == "user" && !m.text.starts_with("[ADE · ")) || m.role == "assistant") {
        if recent.chars().count() > 4000 {
            break;
        }
        let who = if m.role == "user" { "用户" } else { "agent" };
        recent = format!("{who}：{}\n{recent}", yade_core::transcript::shorten(&m.text, 1200));
    }
    recent
}

fn log_retitle(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(yade_core::store::workspace_root().join("run/retitle.log")) {
        let _ = writeln!(f, "{} {line}", yade_core::now_ms());
    }
}

/// 上次看过名字以后又聊了不少（它回了一大段，且隔了 10 分钟；你说的、子任务交回来的都算）：可能已经换了事情，该再看一眼名字还对不对
fn talked_since(messages: &[yade_core::model::Message], since: i64, now: i64) -> bool {
    let said: usize = messages.iter().rev().take_while(|m| m.at > since).filter(|m| m.role == "assistant").map(|m| m.text.chars().count()).sum();
    said >= 400 && now - since >= 600_000
}

/// 主任务的名字跟着它在做的事走：名字还是原话的补起一个；之后压缩过上下文、或者又聊了不少，就按最近的对话看名字还对不对，
/// 换了事情才改。用户自己改过名的不动
fn start_retitler(app: Shared, handle: tauri::AppHandle) {
    // 补起没成的：隔 10 分钟再试
    let mut tried: std::collections::HashMap<String, i64> = Default::default();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
        let now = yade_core::now_ms();
        for t in app.store.tasks().into_iter().filter(|t| t.parent.is_none() && !t.archived) {
            if app.store.setting(&format!("named:{}", t.id)).is_some() || is_reviewer(&app, &t) {
                continue;
            }
            let Some(d) = app.scanner.detail(&app.store, &t.id) else { continue };
            let key = format!("retitled:{}", t.id);
            // 开任务那次起名还在跑的（两分钟内）先不管
            let raw = now - t.created_at > 130_000 && raw_title(&t.title, app.store.setting(&format!("ask:{}", t.id)).as_deref());
            if raw && tried.get(&t.id).is_none_or(|at| now - at > 600_000) {
                let recent = recent_talk(&d.messages);
                if has_substance(&recent) {
                    tried.insert(t.id.clone(), now);
                    retitle(&app, &handle, &t, &recent, "补起名字");
                }
                continue;
            }
            let done: i64 = app.store.setting(&key).and_then(|v| v.parse().ok()).unwrap_or(0);
            let compacted = d.messages.iter().rev().find(|m| m.role == "compact").is_some_and(|m| m.at > done);
            // 只管 6 小时内还在聊的，免得一开机把所有老任务都改一遍
            let live = d.messages.last().is_some_and(|m| now - m.at < 6 * 3_600_000);
            if !live || !(compacted || talked_since(&d.messages, done.max(t.created_at), now)) {
                continue;
            }
            let recent = recent_talk(&d.messages);
            if !has_substance(&recent) || tried.get(&t.id).is_some_and(|at| now - at < 600_000) {
                continue;
            }
            tried.insert(t.id.clone(), now);
            // 模型没答上来：这次不算看过，10 分钟后再看
            if retitle(&app, &handle, &t, &recent, "换了事情改名") {
                let _ = app.store.set_setting(&key, &now.to_string());
            }
        }
    });
}

/// 去掉名字末尾括号里的补充（多半是「待评审」这种状态，过一会儿就不对了）
fn without_note(name: &str) -> String {
    let cut = name.ends_with(['）', ')']).then(|| name.rfind(['（', '('])).flatten().map_or(name, |i| name[..i].trim());
    if cut.chars().count() >= 4 { cut } else { name }.to_string()
}

fn retitle_ask(en: bool, title: &str, recent: &str) -> String {
    if en {
        format!("Below are a task's current name and its recent conversation (newest last). If the latest part is still about what the name says, output the current name exactly as it is, even if you could word it better. If it has moved on to something else, output a new name: 3-8 English words, object + action, for what is being handled at the end. Never put progress or status in the name (done, waiting, in progress). Output only the name, no quotes or ending punctuation.\n\n<current name>\n{title}\n</current name>\n\n<conversation>\n{recent}</conversation>")
    } else {
        format!("下面是一个任务现在的名字和最近的对话（越靠后越新）。最后在处理的还是名字说的那件事，就一字不差地输出现在的名字（措辞能更好也不要改）；已经换成别的事了，就按最后在处理的事起个新名字：10~20 个字的简体中文，写清楚对象 + 事，比如「排查上线后仍有报警的原因」。名字里不写进度和状态（已完成、待审批、正在、收尾这类）。不要引号、不要句号，只输出名字。\n\n<现在的名字>\n{title}\n</现在的名字>\n\n<最近的对话>\n{recent}</最近的对话>")
    }
}

/// 看过了（改没改都算）是 true；模型没答上来是 false
fn retitle(app: &Shared, handle: &tauri::AppHandle, t: &Task, recent: &str, why: &str) -> bool {
    let ask = retitle_ask(english(app), &t.title, recent);
    let Some(name) = quick_model(app, &ask) else {
        log_retitle(&format!("{} {why}没成：模型没给出能用的名字", short(&t.id)));
        return false;
    };
    let name = without_note(&name);
    if name == t.title {
        return true;
    }
    // 起名字的这一会儿用户可能刚好自己改了名：那就不覆盖
    if app.store.setting(&format!("named:{}", t.id)).is_none() && app.store.rename_task(&t.id, &name).is_ok() {
        log_retitle(&format!("{} {why}：{} → {name}", short(&t.id), t.title));
        let _ = handle.emit("tasks-changed", ());
    }
    true
}

fn start_compactor(app: Shared) {
    std::thread::spawn(move || {
        let mut last: std::collections::HashMap<String, i64> = Default::default();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(30));
            let Some(pct) = compact_at(&app) else { continue };
            let now = yade_core::now_ms();
            let ov = merged_overview(&app);
            let jobs = terminal_jobs(&app);
            for c in ov.conversations.iter().filter(|c| c.host.is_none() && matches!(c.cli.as_str(), "claude" | "codex" | "agy") && c.status == "idle") {
                let quiet = app.terminals.activity(&c.id).is_some_and(|(alive, t)| alive && now - t > 10_000) && app.terminals.last_input(&c.id).is_none_or(|t| now - t > 30_000);
                if !quiet || in_menu(&app, &c.id) || jobs.get(&c.id).is_some_and(|j| !j.is_empty()) || last.get(&c.id).is_some_and(|t| now - t < 600_000) {
                    continue;
                }
                let Some(x) = app.scanner.context(&app.store, &c.id).filter(|x| x.window > 0) else { continue };
                if x.used * 100 >= x.window * pct as u64 {
                    last.insert(c.id.clone(), now);
                    let _ = app.terminals.write(&c.id, "/compact");
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    let _ = app.terminals.write(&c.id, "\r");
                }
            }
        }
    });
}

#[tauri::command]
fn get_review_off(app: State<'_, Shared>, id: String) -> bool {
    review_off(&app, &id)
}

/// 交叉评审默认关：用户在这个任务上点开过（存的是 0）才自动审
fn review_off(app: &App, id: &str) -> bool {
    app.store.setting(&format!("review-off:{id}")).as_deref() != Some("0")
}

/// 开着交叉评审的主任务：左栏里它们的评审那一行一直留着
#[tauri::command(async)]
fn reviews_on(app: State<'_, Shared>) -> Vec<String> {
    app.store.settings_with_prefix("review-off:").into_iter().filter(|(_, v)| v == "0").map(|(id, _)| id).collect()
}

/// 关掉 / 打开这个主任务的交叉评审：关了，方案、代码交回后 ADE 不再自动交给评审
#[tauri::command]
fn set_review_off(app: State<'_, Shared>, id: String, off: bool) -> Result<(), String> {
    app.store.set_setting(&format!("review-off:{id}"), if off { "1" } else { "0" }).map_err(err)
}

#[tauri::command]
fn get_review_spec(app: State<'_, Shared>, id: String) -> Option<ModelSpec> {
    app.store.setting(&format!("review-spec:{id}")).and_then(|v| serde_json::from_str(&v).ok()).filter(valid_spec)
}

/// 交叉评审要审的东西：审谁、他交回的话、用户最初和后来的要求、这段时间的改动
#[derive(serde::Serialize, Clone, Default)]
struct ReviewMaterial {
    /// 给评审的那段（英文说明 + 原文）
    #[serde(skip)]
    subject: String,
    /// 页面上写的：审的是什么
    label: String,
    excerpt: String,
    asked: String,
    latest: Vec<String>,
    dir: String,
    files: Vec<String>,
    commits: Vec<String>,
}

fn review_material(app: &App, tasks: &[Task], t: &Task, main: &str) -> ReviewMaterial {
    let done_of = |id: &str| -> Option<Report> { app.store.setting(&format!("report:{id}")).and_then(|v| serde_json::from_str::<Report>(&v).ok()).filter(|r| r.kind == "done") };
    let last_reply = |id: &str| app.scanner.detail(&app.store, id).and_then(|d| d.messages.iter().rev().find(|m| m.role == "assistant").map(|m| m.text.clone())).unwrap_or_default();
    let cut = |s: &str, n: usize| -> String { let c: String = s.chars().take(n).collect(); if c.len() < s.len() { format!("{c}…") } else { c } };
    let block = |label: &str, r: &Report| format!("{label} handed back:\n----\n{}\n----{}", cut(&r.text, 4000), r.html.as_ref().map(|h| format!("\nHTML report: {h}")).unwrap_or_default());
    let by = spec_label(&ModelSpec { cli: t.cli.clone(), model: t.model.clone(), effort: t.effort.clone(), host: None });
    let title = t.title.split_once('：').map_or(t.title.as_str(), |(_, x)| x).to_string();
    let (subject, label, excerpt) = if t.parent.is_none() {
        let done: Vec<(String, Report)> = tasks
            .iter()
            .filter(|x| x.parent.as_deref() == Some(t.id.as_str()) && x.role.is_some() && !is_reviewer(app, x))
            .filter_map(|x| done_of(&x.id).map(|r| (format!("{} ({})", x.role.clone().unwrap_or_default(), short(&x.id)), r)))
            .collect();
        if done.is_empty() {
            let last = last_reply(&t.id);
            (format!("Review the overall output of the main task \"{}\" (made with {by}). Its latest reply:\n----\n{}\n----", t.title, cut(&last, 4000)), "主任务最近的回复".to_string(), cut(&last, 600))
        } else {
            let names: Vec<String> = done.iter().map(|(n, _)| n.clone()).collect();
            (
                format!("Review the overall output of the main task \"{}\". Each role's hand-back is below; check the actual work for each.\n{}", t.title, done.iter().map(|(n, r)| block(n, r)).collect::<Vec<_>>().join("\n")),
                format!("各角色交回的：{}", names.join("、")),
                done.iter().map(|(n, r)| format!("{n}：{}", cut(&r.text, 200))).collect::<Vec<_>>().join("\n"),
            )
        }
    } else {
        let who = t.role.clone().map_or("the role".to_string(), |r| format!("role {r}"));
        let role = t.role.clone().unwrap_or_else(|| "子任务".into());
        match done_of(&t.id) {
            Some(r) => (format!("Review the output of {who} \"{title}\" (made with {by}). {}", block("It", &r)), format!("「{role}」交回的"), cut(&r.text, 600)),
            None => {
                let last = last_reply(&t.id);
                (format!("Review the output of {who} \"{title}\" (made with {by}). It hasn't handed back yet; its latest reply:\n----\n{}\n----", cut(&last, 4000)), format!("「{role}」还没交回，审它最近的回复"), cut(&last, 600))
            }
        }
    };
    // 用户的话：最初的要求（存过的，或者第一句不是 ADE 发的），和后来说的最近几句
    let said: Vec<String> = app
        .scanner
        .detail(&app.store, main)
        .map(|d| {
            d.messages
                .iter()
                .filter(|m| m.role == "user")
                .map(|m| ["User request:\n", "用户的需求：\n"].iter().find_map(|k| m.text.rsplit_once(k)).map_or(m.text.clone(), |(_, x)| x.to_string()))
                .map(|q| yade_core::transcript::own_words(&q))
                .filter(|q| { let q = q.trim_start(); !q.is_empty() && !q.starts_with("[ADE") && !q.starts_with("（ADE") && !q.starts_with("(ADE") })
                .collect()
        })
        .unwrap_or_default();
    let asked = app.store.setting(&format!("ask:{main}")).or_else(|| said.first().cloned()).or_else(|| tasks.iter().find(|x| x.id == main).map(|x| x.title.clone())).unwrap_or_default();
    let latest: Vec<String> = said.iter().skip(1).rev().take(4).rev().map(|q| cut(q, 400)).collect();
    // 这个任务开始以后的改动：还没提交的文件、提交过的
    // 任务没单独的目录就用项目的目录（项目 id 不是路径）
    let dir = t.cwd.clone().filter(|d| !d.is_empty()).or_else(|| app.store.project(&t.project).map(|p| p.path)).unwrap_or_default();
    let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let since = format!("@{}", t.created_at / 1000);
    let commits: Vec<String> = git(&["log", "--since", &since, "--pretty=%h %s", "-n", "12"]).lines().map(|l| cut(l, 80)).collect();
    let mut files: Vec<String> = git(&["status", "--porcelain"]).lines().map(|l| format!("未提交 {}", l.get(3..).unwrap_or(l).trim())).collect();
    for f in git(&["log", "--since", &since, "--name-only", "--pretty=format:"]).lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !files.iter().any(|x| x.ends_with(f)) {
            files.push(f.to_string());
        }
    }
    // 认得出哪些是它自己改的，就只列这些：目录里别人没提交的不拿去审
    let mut commits = commits;
    if matches!(t.cli.as_str(), "claude" | "codex") {
        let own = own_work(app, tasks, t, t.created_at, t.parent.is_none());
        files = own.keys().map(|p| p.strip_prefix(&format!("{dir}/")).unwrap_or(p).to_string()).collect();
        let mine: Vec<&str> = own.keys().filter(|p| p.starts_with(&format!("{dir}/"))).map(String::as_str).collect();
        commits = if mine.is_empty() { vec![] } else { git(&[&["log", "--since", &since, "--pretty=%h %s", "-n", "12", "--"][..], &mine[..mine.len().min(200)]].concat()).lines().map(|l| cut(l, 80)).collect() };
    }
    files.truncate(40);
    ReviewMaterial { subject, label, excerpt, asked: cut(&asked, 3000), latest, dir: dir.replace(&*yade_core::home().to_string_lossy(), "~"), files, commits }
}

/// 点「交叉评审」时先给用户看：审的是什么、对照哪些要求、这段时间改了哪些文件
#[tauri::command]
async fn review_preview(app: State<'_, Shared>, target: String) -> Result<ReviewMaterial, String> {
    let app = app.inner().clone();
    blocking(move || {
        let tasks = app.store.tasks();
        let t = tasks.iter().find(|x| x.id == target).ok_or("找不到这个任务")?.clone();
        let main = t.parent.clone().unwrap_or_else(|| t.id.clone());
        Ok(review_material(&app, &tasks, &t, &main))
    })
    .await?
}

/// 评审是谁开的：用户点的、主 agent 跑 ade review、ADE 自动开的
#[derive(PartialEq, Clone, Copy)]
pub(crate) enum ReviewBy {
    User,
    Agent,
    Auto,
}

/// `ade review` 的前两个参数：第一个不像编号就是重点（说明里教的就是 `ade review "<重点>"`，以前当成编号报「没有这个子任务」）
fn review_args(id: Option<String>, focus: Option<String>) -> (Option<String>, Option<String>) {
    let id = id.filter(|s| !s.trim().is_empty());
    let focus = focus.filter(|s| !s.trim().is_empty());
    match id {
        Some(x) if !(x.len() >= 4 && x.len() <= 36 && x.chars().all(|c| c.is_ascii_hexdigit() || c == '-')) => (None, Some(focus.map_or(x.clone(), |f| format!("{x}\n{f}")))),
        id => (id, focus),
    }
}

/// 交叉评审：用另一个模型独立审某个任务（主任务或某个人）的产出。交给主任务下面的「交叉评审」这个人（同一个工具的评审只开一个，之后的评审都交给他），审完交回给主 agent。
/// spec 不填：用主任务里指定的评审模型，没指定就用和被审的不一样的
fn start_review(handle: &tauri::AppHandle, app: &App, target: &str, spec: Option<ModelSpec>, focus: Option<String>, by: ReviewBy) -> Result<String, String> {
    let by_user = by == ReviewBy::User;
    let tasks = app.store.tasks();
    let t = tasks.iter().find(|x| x.id == target).ok_or("找不到这个任务")?;
    if t.host.is_some() {
        return Err("远程机器上的任务，暂时不能在这里交叉评审".into());
    }
    let main = t.parent.clone().unwrap_or_else(|| t.id.clone());
    // ADE 自动开的：同一件活最多审两轮，从派这件活起算。用户点的、主 agent 用 ade review 开的不卡
    // （以前也卡主 agent，用户明明说了要评审它却开不出来，只好在后台偷偷找别家看，用户看不见）
    if by == ReviewBy::Auto {
        // 主任务自己做的活：从你最后一次说话算一件活（不然一个主任务一辈子只能自动审两回）
        let job = if t.parent.is_none() {
            app.scanner.detail(&app.store, &t.id).and_then(|d| d.messages.iter().rev().find(|m| m.role == "user" && !m.text.starts_with("[ADE ·")).map(|m| m.at)).unwrap_or(t.created_at)
        } else {
            thread_of(app, &t.id).iter().rev().find(|x| x.kind == "dispatch").map_or(t.created_at, |x| x.at)
        };
        let key = format!("review-rounds:{}", t.id);
        let (at, n) = app.store.setting(&key).and_then(|v| v.split_once(':').and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<u32>().ok()?)))).unwrap_or((0, 0));
        let n = if at == job { n } else { 0 };
        if n >= 2 {
            return Err("Already reviewed twice for this job. Don't review again: fix what's clearly needed and take any remaining disagreement and your recommendation to the user.".into());
        }
        let _ = app.store.set_setting(&key, &format!("{job}:{}", n + 1));
    }
    let spec = spec.unwrap_or_else(|| review_spec(app, &main, &t.cli));
    let mark = || { let _ = app.store.set_setting(&format!("reviewed:{}", t.id), &yade_core::now_ms().to_string()); };
    if !valid_spec(&spec) {
        return Err("模型写得不对".to_string());
    }
    let m = review_material(app, &tasks, t, &main);
    let subject = m.subject.clone();
    let whole = t.parent.is_none();
    let cut = |s: &str, n: usize| -> String { let c: String = s.chars().take(n).collect(); if c.len() < s.len() { format!("{c}…") } else { c } };
    let asked = m.asked.clone();
    let latest = if m.latest.is_empty() { String::new() } else { format!("The user's later messages (newer ones override older ones):\n----\n{}\n----\n", m.latest.join("\n---\n")) };
    let changes = if m.files.is_empty() && m.commits.is_empty() {
        String::new()
    } else {
        format!("\nChanges in {} since the task started — review these, not the whole repo:\n{}{}", m.dir, if m.commits.is_empty() { String::new() } else { format!("commits: {}\n", m.commits.join("; ")) }, m.files.join("\n"))
    };
    let focus = match focus {
        Some(f) => format!("\nFocus: {f}"),
        None if whole => "\nNo focus given: check each role's hand-back against what the user asked (latest messages win).".to_string(),
        None => "\nNo focus given: check the hand-back against what the user asked (latest messages win).".to_string(),
    };
    let prompt = format!(
        "Cross-review: an independent check by a different model.\n\
         The user's original request:\n----\n{}\n----\n\
         {latest}{subject}{changes}{focus}\n\
         Check the real work, not the description: open images and drafts, read the diff for code and check its reported test results (run the affected tests only if they're missing or doubtful), verify documents against the data and sources.\n\
         List issues as must fix / should fix / optional, each with evidence (file:line, link or command output) and the concrete fix. \
         \"Must fix\" is only for real breakage: wrong results, lost money or data, crashes, security holes, clearly unmet requirements, wasted load on a path that runs often. \
         Don't hunt for problems, raise hypothetical edge cases or re-raise settled points; with no must-fix items, pass it.\n\
         {PERF_CHECK}\n\
         For code or a technical plan, once you've checked it is correct, check its design against the standards below. Search the codebase before calling something duplicated or missing. \
         A design problem is \"should fix\" and doesn't block: at most five, worst first, each naming the concrete cost and what to do instead (the existing code to use, the dependency to cut, the code to delete). Leave out anything a formatter or linter would catch.\n\
         {CODE_GUIDE}\n\
         Hand back as soon as you hit a blocker or a trade-off, with your recommendation; the lead decides, not you or the user directly. Aim to finish within 20 minutes.\n\
         End with a verdict (pass / pass after fixes / wrong direction) and one sentence why. Review only; don't edit anyone's files. Hand back with ade done.",
        cut(&asked, 3000)
    );
    let short_title: String = t.title.split_once('：').map_or(t.title.as_str(), |(_, x)| x).chars().take(20).collect();
    // 同一个工具的交叉评审已经有人了：交给他
    if let Some(lead) = tasks.iter().find(|x| x.parent.as_deref() == Some(main.as_str()) && is_reviewer(app, x) && x.cli == spec.cli && is_lead(app, &x.id)
        // 你点名换了型号 / 档位：不接着用原来那个评审（不然选了也白选）
        && spec.model.as_ref().is_none_or(|m| x.model.as_ref() == Some(m))
        && spec.effort.as_ref().is_none_or(|e| x.effort.as_ref() == Some(e)))
    {
        hand_to(handle, app, lead, &format!("审 {short_title}"), &prompt)?;
        mark();
        return Ok(lead.id.clone());
    }
    let started = start_task(
        handle,
        app,
        StartReq {
            ultra: false,
            project: t.project.clone(),
            prompt: prompt.clone(),
            cli: Some(spec.cli.clone()),
            model: spec.model.clone(),
            effort: spec.effort.clone(),
            role: Some("交叉评审".into()),
            host: None,
            remote_dir: None,
            parent: Some(main),
            coordinate: false,
            perm: None,
            lead: true,
            cwd: None,
        },
    )?;
    let _ = app.store.set_setting(&format!("lead:{}", started.id), "1");
    let _ = app.store.set_setting(&format!("reviewer:{}", started.id), "1");
    mark();
    thread_push(app, &started.id, if by_user { "user" } else { "main" }, "dispatch", &prompt);
    let _ = app.store.rename_task(&started.id, &format!("交叉评审：{}", models::display_name(&spec.cli)));
    let _ = handle.emit("tasks-changed", ());
    Ok(started.id)
}

#[tauri::command]
async fn cross_review(handle: tauri::AppHandle, app: State<'_, Shared>, target: String, spec: Option<ModelSpec>, focus: Option<String>) -> Result<String, String> {
    let app = app.inner().clone();
    let focus = focus.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    blocking(move || start_review(&handle, &app, &target, spec, focus, ReviewBy::User)).await?
}

/// 技能补齐：一边有一边没有的，链接过去，Claude Code 和 Codex 都能用
#[tauri::command(async)]
fn unify_skills() -> Result<usize, String> {
    yade_core::catalog::unify_skills().map_err(err)
}

/// 置顶的任务、项目（值是置顶的时间，新置顶的排前面）
#[tauri::command(async)]
fn pins(app: State<'_, Shared>) -> serde_json::Value {
    pins_of(app.inner())
}

pub(crate) fn pins_of(app: &App) -> serde_json::Value {
    let grab = |p: &str| app.store.settings_with_prefix(p).into_iter().filter_map(|(k, v)| Some((k.strip_prefix(p)?.to_string(), v.parse::<i64>().ok()?))).collect::<std::collections::BTreeMap<_, _>>();
    serde_json::json!({"tasks": grab("pin:"), "projects": grab("pinp:")})
}

/// 置顶 / 取消置顶（kind: task / project）
#[tauri::command]
fn set_pin(handle: tauri::AppHandle, app: State<'_, Shared>, kind: String, id: String, on: bool) -> Result<(), String> {
    set_pin_of(app.inner(), &kind, &id, on)?;
    let _ = handle.emit("tasks-changed", ());
    Ok(())
}

pub(crate) fn set_pin_of(app: &App, kind: &str, id: &str, on: bool) -> Result<(), String> {
    let key = match kind {
        "task" => format!("pin:{id}"),
        "project" => format!("pinp:{id}"),
        _ => return Err("只能置顶任务或项目".into()),
    };
    if on {
        app.store.set_setting(&key, &yade_core::now_ms().to_string()).map_err(err)
    } else {
        app.store.remove_setting(&key).map_err(err)
    }
}

/// 两台 Mac 同步：现在跟哪台同步、上次的结果
#[tauri::command(async)]
fn sync_status(app: State<'_, Shared>) -> serde_json::Value {
    let app = app.inner();
    serde_json::json!({
        "peer": app.store.setting("sync-peer").filter(|s| !s.is_empty()),
        "primary": if app.store.setting("sync-primary").as_deref() == Some("remote") { "remote" } else { "here" },
        "status": twomac::status(app),
    })
}

/// 打开 / 关掉跟某台远程机器的同步（peer 为空就关）
#[tauri::command(async)]
fn sync_set_peer(app: State<'_, Shared>, peer: Option<String>) -> Result<(), String> {
    let app = app.inner();
    if let Some(p) = &peer {
        app.store.host(p).ok_or("没有这台机器")?;
    }
    app.store.set_setting("sync-peer", peer.as_deref().unwrap_or("")).map_err(err)?;
    twomac::kick();
    Ok(())
}

/// 马上同步一次，等结果
#[tauri::command]
async fn sync_now(handle: tauri::AppHandle, app: State<'_, Shared>) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || serde_json::to_value(twomac::run_once(&handle, &app)).unwrap_or_default()).await
}

/// 技能体检：每个技能用了几次、该不该清理。用量缓存超过一天就后台重扫（扫完推 skill-health 事件）
#[tauri::command]
async fn skill_health(handle: tauri::AppHandle, rescan: Option<bool>) -> Result<serde_json::Value, String> {
    blocking(move || {
        let skills = catalog::skills();
        let scanned = yade_core::skill_health::cached_usage().map(|(t, _)| t);
        if rescan == Some(true) || scanned.is_none_or(|t| yade_core::now_ms() - t > 86_400_000) {
            let h = handle.clone();
            yade_core::skill_health::scan_in_background(move || {
                let _ = h.emit("skill-health", ());
            });
        }
        serde_json::json!({
            "items": yade_core::skill_health::check(&skills),
            "scannedAt": scanned,
            "scanning": yade_core::skill_health::scanning(),
            "trash": yade_core::skill_health::trashed(),
        })
    })
    .await
}

/// 技能的 AI 体检结果（{items: {名字: {verdict, reason, overlap}}, running, done, total}）
/// 说明文件（CLAUDE.md、AGENTS.md…）和 AI 给的修改建议
#[tauri::command]
async fn rules_status(app: State<'_, Shared>) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || rules_review::status(&app)).await
}
#[tauri::command(async)]
fn rules_check(handle: tauri::AppHandle, app: State<'_, Shared>, paths: Vec<String>) -> bool {
    let h = handle.clone();
    rules_review::start(app.inner().clone(), paths, move || {
        let _ = h.emit("rules-review", ());
    })
}
/// 接受。list：[[文件, [要改的几条]]]，空 = 整份删；一份没改成不影响别的。给出改好的记录号和没改成的原因
#[tauri::command]
async fn rules_apply(list: Vec<(String, Vec<String>)>) -> Result<serde_json::Value, String> {
    blocking(move || {
        let (mut ids, mut bad) = (vec![], vec![]);
        for (p, e) in list {
            match yade_core::rules::apply(&p, &e) {
                Ok(b) => ids.push(b.id),
                Err(e) => bad.push(format!("{}：{e}", yade_core::tilde(&p))),
            }
        }
        serde_json::json!({"ids": ids, "bad": bad})
    })
    .await
}
#[tauri::command(async)]
fn rules_skip(path: String, ids: Vec<String>) -> Result<(), String> {
    yade_core::rules::skip(&path, &ids).map_err(err)
}
#[tauri::command(async)]
fn rules_undo(id: String) -> Result<(), String> {
    yade_core::rules::undo(&id).map_err(err)
}
#[tauri::command(async)]
fn skill_review() -> serde_json::Value {
    skill_review::status()
}
/// 开始 AI 体检（后台；每做完一批推 skill-review）
#[tauri::command(async)]
fn skill_review_run(handle: tauri::AppHandle, app: State<'_, Shared>, force: Option<bool>) -> bool {
    let h = handle.clone();
    skill_review::start(app.inner().clone(), force.unwrap_or(false), move || {
        let _ = h.emit("skill-review", ());
    })
}

/// 把技能移到技能垃圾（~/.yolo/ade/skill-trash，能恢复）；各家目录里指向它的链接一起拿掉
#[tauri::command]
async fn skill_trash(dirs: Vec<String>) -> Result<usize, String> {
    blocking(move || {
        let mut n = 0;
        for d in &dirs {
            yade_core::skill_health::trash(d).map_err(err)?;
            n += 1;
        }
        Ok(n)
    })
    .await?
}

#[tauri::command]
async fn skill_restore(id: String) -> Result<(), String> {
    blocking(move || yade_core::skill_health::restore(&id).map_err(err)).await?
}

/// 网页文件用系统浏览器打开（汇报、回复里提到的 .html）
#[tauri::command(async)]
fn open_report(path: String) -> Result<(), String> {
    let p = match path.strip_prefix("~/") {
        Some(rest) => yade_core::home().join(rest),
        None => std::path::PathBuf::from(&path),
    };
    if !(p.is_absolute() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")) && p.is_file()) {
        return Err("这个网页文件不在了".into());
    }
    std::process::Command::new("open").arg(&p).spawn().map(|_| ()).map_err(err)
}

/// 回复里的链接用系统浏览器打开（只认 http/https）
#[tauri::command(async)]
fn open_link(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("只能打开网页链接".into());
    }
    std::process::Command::new("open").arg(&url).spawn().map(|_| ()).map_err(err)
}

/// 合上终端、Codex / Gemini 记录之后的真实状态（只看 Claude 会话文件的那份，Codex / Gemini 在干活时也是 ended）
pub(crate) fn merged_overview(app: &App) -> Overview {
    let mut ov = app.scanner.overview(&app.store);
    merge_terminals(app, &mut ov);
    ov
}

#[tauri::command]
async fn overview(app: State<'_, Shared>) -> Result<Overview, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut ov = app.scanner.overview(&app.store);
        merge_terminals(&app, &mut ov);
        ov
    })
    .await
}

/// 换过厂商的任务：旧任务 → 接手的新任务（列表里只显示新的那个）
#[tauri::command(async)]
fn moved_tasks(app: State<'_, Shared>) -> std::collections::HashMap<String, String> {
    app.store.settings_with_prefix("moved-to:").into_iter().collect()
}

/// 换厂商之前那几段的对话（从早到晚）：在新任务最上面折起来给人翻
#[derive(serde::Serialize)]
struct Earlier {
    id: String,
    cli: String,
    model: Option<String>,
    messages: Vec<yade_core::model::Message>,
}

#[tauri::command]
async fn earlier_parts(app: State<'_, Shared>, id: String) -> Result<Vec<Earlier>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut out = vec![];
        let mut cur = id;
        while let Some(prev) = app.store.setting(&format!("moved-from:{cur}")) {
            if out.len() >= 5 || out.iter().any(|e: &Earlier| e.id == prev) {
                break;
            }
            let Some(d) = app.scanner.detail(&app.store, &prev) else { break };
            out.push(Earlier { id: prev.clone(), cli: d.conversation.cli.clone(), model: d.model.clone(), messages: d.messages });
            cur = prev;
        }
        out.reverse();
        out
    })
    .await
}

/// 下一句的提示（一轮做完、输入框空着时界面来要；同一轮只算一次）
#[tauri::command]
async fn suggest_next(app: State<'_, Shared>, id: String) -> Result<Option<String>, String> {
    let app = app.inner().clone();
    blocking(move || suggest::next_for(&app, &id)).await
}

/// CLI 自己开的子代理的来往（只读）：路径只认三家各自存会话的目录
pub(crate) fn subagent_read(path: &str) -> Result<Vec<yade_core::model::Message>, String> {
    let home = yade_core::home();
    let canon = std::fs::canonicalize(path).map_err(|_| "找不到这个子代理的记录".to_string())?;
    let under = |d: &str| canon.starts_with(home.join(d));
    let (mut msgs, _, _) = if under(".claude/projects") && path.ends_with(".jsonl") {
        yade_core::transcript::read_tail(&canon, 5000)
    } else if under(".codex/sessions") && path.ends_with(".jsonl") {
        yade_core::codex_log::read(&canon, 5000)
    } else if under(".gemini/antigravity-cli/conversations") && path.ends_with(".db") {
        yade_core::agy_log::read(&canon, 5000)
    } else {
        return Err("不是子代理的记录".into());
    };
    // 聊得再长，头一条（交给它的任务）也留着
    let cut = msgs.len().saturating_sub(200);
    msgs.drain(1.min(cut)..cut);
    Ok(msgs)
}

#[tauri::command]
async fn subagent_messages(handle: tauri::AppHandle, app: State<'_, Shared>, path: String, id: Option<String>) -> Result<Vec<yade_core::model::Message>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut msgs = subagent_read(&path)?;
        if let Some(id) = &id {
            translate::attach_to(&app, &handle, id, &mut msgs);
        }
        Ok(msgs)
    })
    .await?
}

/// 个人习惯（run/habits.md）：看、改
#[tauri::command(async)]
fn habits_get() -> String {
    suggest::habits()
}
#[tauri::command(async)]
fn habits_set(text: String) -> Result<(), String> {
    suggest::set_habits(&text)
}
/// 习惯那一页（本地 HTML）在哪；没生成过是 None
#[tauri::command(async)]
fn habits_page() -> Option<String> {
    let p = suggest::habits_html_path();
    p.exists().then(|| p.to_string_lossy().into_owned())
}
/// 现在就重新总结一次（几分钟；完了推 habits-updated）
#[tauri::command]
fn habits_refresh(handle: tauri::AppHandle, app: State<'_, Shared>) {
    let app = app.inner().clone();
    std::thread::spawn(move || {
        let ok = suggest::habits_run(&app, true);
        let _ = handle.emit("habits-updated", ok);
    });
}

#[tauri::command]
async fn conversation(handle: tauri::AppHandle, app: State<'_, Shared>, id: String, limit: Option<usize>) -> Result<Option<ConversationDetail>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut d = app.scanner.detail_n(&app.store, &id, limit.unwrap_or(60))?;
        prefs::fill_swap(&app, &mut d);
        if let Some(t) = app.terminals.list().into_iter().find(|t| t.id == id) {
            let quiet = app.terminals.activity(&t.id).map_or(i64::MAX, |(_, last)| yade_core::now_ms() - last);
            let idle_screen = quiet > 5000 && app.terminals.tail(&t.id, 14).is_some_and(|x| status_idle_prompt(&x));
            terminal_status(&mut d.conversation, t.alive, quiet, &app.store.tasks(), app.terminals.started(&t.id), idle_screen);
        }
        // 只是取最后几条看一眼的，不总结
        if limit.is_none_or(|n| n >= 60) {
            stepsum::attach(&app, &handle, &mut d);
            uiblocks::attach(&id, &mut d.messages);
            translate::attach(&app, &handle, &mut d);
            askhelp::attach(&app, &handle, &mut d);
        }
        voiced::attach(&id, &mut d.messages);
        Some(d)
    })
    .await
}

/// 转翻译：这个任务的设置
#[tauri::command]
fn translate_get(app: State<'_, Shared>, id: String) -> translate::Conf {
    let c = translate::conf(&app, &id);
    // 开着的任务一打开就先把模型起好，发第一句不用等它启动
    if c.input {
        translate::warm(&app, &c);
    }
    c
}

#[tauri::command]
fn translate_set(app: State<'_, Shared>, id: String, conf: translate::Conf) -> Result<translate::Conf, String> {
    translate::set(&app, &id, conf)
}

/// 要发的话翻成英文（没开、不用翻的原样返回）
#[tauri::command]
async fn translate_in(app: State<'_, Shared>, id: String, text: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || translate::outgoing(&app, &id, &text, std::time::Duration::from_secs(40))).await?
}

/// 点开一步改过的文件：改了哪几行。steps 是同一个文件前后改过的几步
#[tauri::command]
async fn step_diff(app: State<'_, Shared>, id: String, steps: Vec<String>, path: Option<String>) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || diff_of(&app, &id, &steps, path.as_deref(), 6000, 2000)).await
}
/// 复制一步的命令 / 输出：页面上是截过的，这里给全文
#[tauri::command]
async fn step_text(app: State<'_, Shared>, id: String, step: String, out: bool, shown: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || app.scanner.step_text(&app.store, &id, &step, out, &shown)).await?.ok_or_else(|| "记录里找不到这一步".into())
}

/// 被自动权限检查拦下的命令，用户要自己跑：给出原命令全文和用「!」跑的那一行。
/// 「!」只认一行；多行的存成脚本再跑，内容一字不改
#[tauri::command]
async fn denied_cmd(app: State<'_, Shared>, id: String, step: String) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || -> Result<serde_json::Value, String> {
        let cmd = app.scanner.record_of(&app.store, &id).and_then(|p| yade_core::transcript::command_of(&p, &step)).ok_or("记录里找不到这条命令")?;
        let line = if !cmd.contains('\n') && cmd.len() <= 4000 {
            cmd.clone()
        } else {
            use std::os::unix::fs::OpenOptionsExt;
            if !step.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                return Err("记录里找不到这条命令".into());
            }
            let dir = yade_core::store::workspace_root().join("run/denied");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let f = dir.join(format!("{step}.sh"));
            let mut w = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&f).map_err(|e| e.to_string())?;
            std::io::Write::write_all(&mut w, format!("{cmd}\n").as_bytes()).map_err(|e| e.to_string())?;
            format!("zsh '{}'", f.display())
        };
        Ok(serde_json::json!({"cmd": cmd, "line": line}))
    })
    .await?
}
pub(crate) fn diff_of(app: &App, id: &str, steps: &[String], path: Option<&str>, lines: usize, width: usize) -> serde_json::Value {
    let record = app.scanner.record_of(&app.store, id);
    let mut files = record.as_ref().map(|p| yade_core::edits::of_steps(p, steps)).unwrap_or_default();
    // 点的是哪个文件就只给哪个；记录里只有名字、没有内容的去 git 里取（旧手机不说点了哪个，最多补 6 个）
    if let Some(p) = path {
        files.retain(|f| f.path == p);
    }
    if files.iter().any(|f| f.hunks.is_empty()) && (path.is_none() || files.iter().all(|f| f.hunks.is_empty())) {
        if let Some((a, b)) = record.and_then(|r| yade_core::edits::span_of(&r, steps)) {
            files.dedup_by(|x, y| x.path == y.path && x.hunks.is_empty() && y.hunks.is_empty());
            for f in files.iter_mut().filter(|f| f.hunks.is_empty()).take(if path.is_some() { 1 } else { 6 }) {
                if let Some(d) = yade_core::gitdiff::of_file(std::path::Path::new(&f.path), a, b) {
                    *f = d;
                }
            }
        }
    }
    let cut = yade_core::edits::clip(&mut files, lines, width);
    serde_json::json!({"files": files, "cut": cut})
}

/// 这条命令是不是在让另一家模型看一次（ade call --by …），是哪家
fn consult_of(cmd: &str) -> Option<&'static str> {
    let (before, after) = cmd.split_once("ade call ")?;
    // 得是真的在运行它，不是别的命令里提到这几个字
    if !(before.is_empty() || before.ends_with(['/', ' ', '\'', '"', ';', '(', '&'])) || before.contains("grep") {
        return None;
    }
    let mut it = after.split_whitespace().skip_while(|w| *w != "--by");
    match it.nth(1)? {
        "codex" => Some("Codex"),
        "claude" => Some("Claude Code"),
        "gemini" | "agy" => Some("Gemini"),
        _ => None,
    }
}

/// Claude 跑命令时套的壳（source 快照 && … && eval '命令' < /dev/null && pwd …）去掉，只留它真正跑的那条
fn bare_cmd(cmd: &str) -> String {
    if !cmd.contains("/shell-snapshots/") {
        return cmd.to_string();
    }
    bare_lines(cmd).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 同上，保留原来的换行
fn bare_lines(cmd: &str) -> String {
    let Some((_, r)) = cmd.split_once("/shell-snapshots/").and_then(|(_, r)| r.split_once("&& eval ")) else { return cmd.replace("\\012", "\n") };
    let r = r.rsplit_once(" && pwd -P >|").map_or(r, |(c, _)| c).trim_end();
    let r = r.strip_suffix("< /dev/null").unwrap_or(r).trim();
    let r = r.strip_prefix('\'').map_or(r, |x| x.strip_suffix('\'').unwrap_or(x));
    // ps 把换行写成 \012
    r.replace("'\"'\"'", "'").replace("'\\''", "'").replace("\\012", "\n").trim().to_string()
}

/// 在项目目录里用选中的模型开一个新对话，返回对话 id；
/// 不支持带着问题启动的模型（Kimi），返回 typed=true，由界面在它准备好后把问题输进去。
/// 按名字调用、不用 exec：.zshrc 里的函数（比如 codex 先检查 8001 代理再加载代理变量）照常生效。
#[derive(serde::Serialize)]
struct Started {
    id: String,
    typed: bool,
}

/// 开一个任务要的东西。界面开任务、协调者派活都走这里
#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartReq {
    /// 项目 id
    project: String,
    #[serde(default)]
    prompt: String,
    cli: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    role: Option<String>,
    /// 放到哪台远程机器上跑（本机项目）；不填就看项目在哪
    host: Option<String>,
    /// prepare_remote 准备好的那台机器上的目录
    remote_dir: Option<String>,
    /// 协调者派出来的子任务：上级任务 id
    parent: Option<String>,
    /// 新任务输入框开的：能用 ade 把活派给角色（模型没指定就用上次选的）
    #[serde(default)]
    coordinate: bool,
    /// 权限模式：auto / manual / acceptEdits / plan / bypassPermissions；不填跟上级任务，再没有就 auto
    #[serde(default)]
    perm: Option<String>,
    /// 开着 Claude 的 Ultracode 启动
    #[serde(default)]
    ultra: bool,
    /// 主 agent 派出的「人」：这个任务里这个角色的负责人，主 agent 的活都交给他，他自己决定要不要找帮手
    #[serde(default)]
    lead: bool,
    /// 在哪个目录里干；不填：上级任务移过项目就跟它一个目录，否则用项目的目录
    #[serde(default)]
    cwd: Option<String>,
}

/// 这个任务除了工作目录还能用哪些目录：项目关联的；移过项目的，再加上新项目的目录、原来关联的那些
fn task_dirs(app: &App, t: &Task) -> Vec<String> {
    let mut dirs = app.store.project_dirs(&t.project);
    if let (Some(cwd), None) = (&t.cwd, &t.host) {
        dirs.extend(app.store.project(&t.project).filter(|p| p.host.is_none()).map(|p| p.path));
        dirs.extend(app.store.setting(&format!("moved-dirs:{}", t.id)).and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok()).unwrap_or_default());
        dirs.retain(|d| d != cwd && std::path::Path::new(d).is_dir());
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

/// 移到另一个项目（电脑和手机都走这里）
pub(crate) fn move_task_of(app: &App, id: &str, to: &str) -> Result<(), String> {
    let tasks = app.store.tasks();
    let t = tasks.iter().find(|t| t.id == id).ok_or("没有这个任务")?;
    if t.parent.is_some() {
        return Err("子任务跟着主任务走，移主任务就行".into());
    }
    if t.project == to {
        return Ok(());
    }
    let row = app.store.project(to).ok_or("那个项目已经不在了")?;
    // 对话记录和代码在哪台电脑上，任务就只能归到那台电脑的项目下
    if app.store.project(&t.project).and_then(|p| p.host) != row.host {
        return Err("两个项目不在同一台电脑上，移不过去".into());
    }
    let dirs = serde_json::to_string(&task_dirs(app, t)).unwrap_or_default();
    for id in app.store.move_task(id, to).map_err(err)? {
        let _ = app.store.set_setting(&format!("moved-dirs:{id}"), &dirs);
    }
    Ok(())
}

fn hand_to(handle: &tauri::AppHandle, app: &App, lead: &Task, title: &str, prompt: &str) -> Result<(), String> {
    thread_push(app, &lead.id, "main", "dispatch", prompt);
    let _ = app.store.set_setting(&format!("report:{}", lead.id), "");
    let text = with_update(app, &lead.id, &format!("New job from the lead{}:\n{prompt}", if title.is_empty() { String::new() } else { format!(" \"{title}\"") }));
    if app.terminals.activity(&lead.id).is_some_and(|(alive, _)| alive) {
        progress::hand(&lead.id, text);
    } else {
        let cwd = lead.cwd.clone().or_else(|| app.store.project(&lead.project).map(|p| p.path)).ok_or("找不到他的目录")?;
        // 记下来：起来又关了会按退火的节奏再起，不会一次没起来就没人管
        resume_tracked(handle, app, &lead.id, cwd, Some(text), false)?;
    }
    let _ = handle.emit("tasks-changed", ());
    Ok(())
}

/// 任务标题：第一句像样的话。只贴了文件路径的行跳过（标题成了一串路径看不出是啥）；
/// 全是路径就用「看 文件名」
fn title_line(prompt: &str) -> String {
    let is_path = |l: &str| {
        let l = l.trim().trim_matches(|c| c == '`' || c == '"' || c == '\'');
        (l.starts_with('/') || l.starts_with("~/") || l.starts_with("./")) && !l.contains(char::is_whitespace)
    };
    let lines: Vec<&str> = prompt.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if let Some(l) = lines.iter().find(|l| !is_path(l)) {
        return l.to_string();
    }
    match lines.first() {
        Some(p) => format!("看 {}", p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)),
        None => String::new(),
    }
}

/// 用户点「打断」的时间。Gemini 被打断不写「这一轮完了」，点过打断、之后没开始新的一步就算停了。
/// 不看会话库的改动时间：SQLite 打断后还会落盘（WAL、检查点），按那个算会一直显示「在想」
static INTERRUPTED: std::sync::Mutex<Option<std::collections::HashMap<String, i64>>> = std::sync::Mutex::new(None);
/// 这一轮被打断了：返回打断的时间（打断后 3 秒内开始的步骤算收尾，不算接着干）
pub(crate) fn interrupted_turn(id: &str, turn: &yade_core::model::Turn) -> Option<i64> {
    let at = *INTERRUPTED.lock().unwrap().as_ref()?.get(id)?;
    let last = turn.steps.last().map(|s| s.at).into_iter().chain(turn.started).max().unwrap_or(0);
    (last < at + 3000).then_some(at)
}
/// 用户点「打断」的时间（还没作废的）
pub(crate) fn interrupted_at(id: &str) -> Option<i64> {
    INTERRUPTED.lock().unwrap().as_ref()?.get(id).copied()
}
/// 又跟它说话了：之前的打断作废
fn clear_interrupt(id: &str) {
    if let Some(m) = INTERRUPTED.lock().unwrap().as_mut() {
        m.remove(id);
    }
}

/// 子任务停下来、没交回的原因，说具体的：被 ADE 重启打断 / 报错 / 说完话就停了（带它最后那句）
pub(crate) fn stop_reason(app: &App, t: &Task) -> String {
    if let Some(e) = current_error(app, &t.id) {
        return format!("出错了：{e}");
    }
    // Gemini 的出错记在会话里（屏幕上不一定有）：这一轮最后一步是出错，就是出错停的
    if t.cli == "agy" {
        let last = yade_core::agy_log::find(&t.id, &app.store.dir_of(t), t.created_at, &t.title).and_then(|p| yade_core::agy_log::steps_since_prompt(&p).steps.last().map(|s| s.text.clone()));
        if let Some(e) = last.filter(|s| s.starts_with("出错：")) {
            return format!("出错了：{}，这一轮停在这里了（ade send 它让它接着做）", e.trim_start_matches("出错："));
        }
    }
    // ADE 刚启动时接回来的、之后没人往它的终端里打过字：是 ADE 重启把它那一轮打断了。
    // 新派的活是开终端时带着话进去的（也没「打过字」），不能算重启打断
    let resumed_at_boot = app.terminals.started(&t.id).is_some_and(|s| s - boot_ms() < 120_000);
    if app.terminals.last_input(&t.id).is_none() && resumed_at_boot {
        return "ADE 重启时它那一轮被打断了，接回来后还没收到新指令".into();
    }
    // 只看这一轮（最后一条派给它的话之后）它说的，别拿上一轮的话当理由
    let last = app.scanner.detail(&app.store, &t.id).and_then(|d| {
        let from = d.messages.iter().rposition(|m| m.is_input()).map_or(0, |i| i + 1);
        d.messages[from..].iter().rev().find(|m| m.role == "assistant").map(|m| yade_core::blocks::plain(&m.text))
    });
    match last {
        Some(s) => format!("这一轮说完「{}」就停了，没用 ade done 交回", yade_core::transcript::shorten(&s.replace('\n', " "), 60)),
        None => "这一轮停了，没交回，这一轮也没说话".into(),
    }
}

fn is_lead(app: &App, id: &str) -> bool {
    app.store.setting(&format!("lead:{id}")).as_deref() == Some("1")
}

/// 闲着关掉的子任务终端：它关了不算「终端关了」，不用告诉主 agent；再有活时接上对话
static REAPED: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
/// 终端又开起来了：之前「闲着被关」的记号作废，这次要是真关了得告诉主 agent
/// 这个终端是 ADE 自己关的，不是它崩了
pub(crate) fn mark_reaped(id: &str) {
    REAPED.lock().unwrap().get_or_insert_with(Default::default).insert(id.to_string());
}

pub(crate) fn unreap(id: &str) {
    if let Some(s) = REAPED.lock().unwrap().as_mut() {
        s.remove(id);
    }
}
/// ADE 这次启动的时间
pub(crate) fn boot_ms() -> i64 {
    static BOOT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *BOOT.get_or_init(yade_core::now_ms)
}
pub(crate) fn reaped(id: &str) -> bool {
    REAPED.lock().unwrap().as_ref().is_some_and(|s| s.contains(id))
}

/// 每分钟看一遍：子任务交回后闲了 10 分钟、或者闲了 30 分钟，关掉它的终端（对话都在，有活再接上）。
/// 主任务不关。不然几十个做完的子任务一直开着，内存吃掉十几 G
/// 模型连不上（接口报错、断流、限流、超时）停下来的：隔一会儿自动打「继续」，一直试，间隔从 1 分钟翻倍到最多 10 分钟。
/// 没登录、没权限（401 / 403）这种重试没用，不试
/// 模型出错后多久再探一次：像退火一样越来越稀，但一直探，不停。额度 / 容量这类从 5 分钟起，其他从 1 分钟起，翻倍，最多 30 分钟；带一点抖动，免得好几个任务同一刻一起撞
fn probe_wait(n: u32, slow: bool, salt: &str) -> i64 {
    let base: i64 = if slow { 300_000 } else { 60_000 };
    let w = (base << n.min(6)).min(1_800_000);
    let jitter = salt.bytes().fold(n as i64, |a, b| a.wrapping_mul(31).wrapping_add(b as i64)).rem_euclid(21) - 10;
    w + w * jitter / 100
}

/// 只有登录、授权、钥匙不对这类得人去处理的不自动重试；额度、限流、容量、网络、5xx 都一直探
pub(crate) fn needs_human(err: &str) -> bool {
    let low = err.to_lowercase();
    ["401", "403"].iter().any(|c| live::has_code(&low, c))
        || ["unauthorized", "forbidden", "not logged in", "please log in", "login required", "invalid api key", "api key not valid", "authentication", "oauth token", "run /login", "subscription access"].iter().any(|m| low.contains(m))
}

pub(crate) fn slow_error(err: &str) -> bool {
    let low = err.to_lowercase();
    live::has_code(&low, "429") || ["quota", "credit", "billing", "rate limit", "usage limit", "resource_exhausted", "capacity", "exhausted"].iter().any(|m| low.contains(m))
}

/// 停在网络报错上、网络还没恢复的任务
static DOWN: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);

fn retry_model_errors(app: &Shared, ov: &yade_core::model::Overview) {
    use std::collections::HashMap;
    static TRIES: std::sync::Mutex<Option<HashMap<String, (u32, i64)>>> = std::sync::Mutex::new(None);
    let now = yade_core::now_ms();
    let mut down = DOWN.lock().unwrap();
    let down = down.get_or_insert_with(Default::default);
    let mut tries = TRIES.lock().unwrap();
    let tries = tries.get_or_insert_with(HashMap::new);
    down.retain(|id| ov.conversations.iter().any(|c| c.terminal && &c.id == id));
    for c in ov.conversations.iter().filter(|c| c.terminal && c.host.is_none()) {
        // 屏幕上的报错；Gemini 的报错只记在它的会话库里（屏幕上不一定有），也看
        let logged = || {
            (c.cli == "agy")
                .then(|| app.store.tasks().into_iter().find(|t| t.id == c.id))
                .flatten()
                .and_then(|t| yade_core::agy_log::find(&t.id, &app.store.dir_of(&t), t.created_at, &t.title))
                .and_then(|p| yade_core::agy_log::steps_since_prompt(&p).steps.last().map(|s| s.text.clone()))
                .and_then(|s| s.strip_prefix("出错：").map(str::to_string))
        };
        // Claude 停在报错上会记在对话记录里：以它为准（太久以前的不翻出来接着做）
        let stopped = (c.cli == "claude").then(|| transcript_of(&c.id).and_then(|p| yade_core::transcript::stopped_by_error(&p))).flatten().filter(|(_, at, _)| now - at < 6 * 3_600_000);
        let err = match &stopped {
            Some((_, _, true)) => None,
            Some((e, _, _)) => Some(e.clone()),
            None => current_error(app, &c.id).or_else(logged),
        }
        .filter(|e| !needs_human(e));
        let Some(err) = err.filter(|_| c.status != "busy" && !in_menu(app, &c.id)) else {
            down.remove(&c.id);
            // 重试后它真的接着干起来、5 分钟没再出错，才从头算；刚打完「继续」那一会儿在忙不算好了
            if tries.get(&c.id).is_some_and(|(_, last)| now - last > 300_000) {
                tries.remove(&c.id);
            }
            continue;
        };
        let (n, last) = tries.get(&c.id).copied().unwrap_or((0, 0));
        // 断流、断网这种多半一下就好：第一次停下 2 秒就接着做，还不行才越隔越久
        let slow = slow_error(&err);
        let mut wait = if slow { probe_wait(n, true, &c.id) } else if n == 0 { 2_000 } else { probe_wait(n - 1, false, &c.id) };
        // 网络断着：发了也白发，盯着网络，一通就接着做，不等下一次的点
        if !slow && n > 0 && neterr::is_network(&err) {
            match neterr::online(app, &c.cli) {
                Some(false) => { down.insert(c.id.clone()); }
                Some(true) if down.contains(&c.id) => wait = 2_000,
                _ => {}
            }
        }
        let typed = app.terminals.last_input(&c.id).unwrap_or(0);
        let since = stopped.as_ref().map_or(0, |(_, at, _)| *at);
        // 你正在终端里打字：不往你的草稿里插话
        if now - last.max(typed).max(since) < wait || app.terminals.has_draft(&c.id) {
            continue;
        }
        if submit(app, &c.id, "继续（上一轮模型连不上中断了，接着做）") {
            tries.insert(c.id.clone(), (n + 1, now));
            down.remove(&c.id);
            log_retry(&c.id, n + 1, &err);
        }
    }
}

/// 有任务刚停在报错上，或者在等网络恢复：值得马上看一遍，不等 15 秒一轮的
fn stopped_just_now(app: &Shared) -> bool {
    if DOWN.lock().unwrap().as_ref().is_some_and(|d| !d.is_empty()) {
        return true;
    }
    let now = std::time::SystemTime::now();
    app.terminals.list().iter().filter(|t| t.alive).filter_map(|t| transcript_of(&t.id)).any(|p| {
        let fresh = std::fs::metadata(&p).and_then(|m| m.modified()).is_ok_and(|m| now.duration_since(m).is_ok_and(|d| d.as_secs() < 20));
        fresh && yade_core::transcript::stopped_by_error(&p).is_some_and(|(_, _, human)| !human)
    })
}

/// ADE 起的终端（重启接回、你发话接上）起来没多久又关了（多半是网络 / 代理一时不通，CLI 自己退了）：
/// 隔一会儿用同一句话再起，30 秒起翻倍，最多 5 次；起来撑过 2 分钟就算好了
struct Relaunch {
    cwd: String,
    prompt: Option<String>,
    started: i64,
    /// 第一次带着这句话开的时间（看这句话进没进对话记录用）
    first: i64,
    tries: u32,
    /// 上次没起来时屏幕上最后说的（多半是报错）
    why: Option<String>,
    /// 收下话没动静、重开再送的：why 就是整句说明
    hung: bool,
}
static RELAUNCH: std::sync::Mutex<Option<std::collections::HashMap<String, Relaunch>>> = std::sync::Mutex::new(None);

fn resume_tracked(handle: &tauri::AppHandle, app: &App, id: &str, cwd: String, prompt: Option<String>, fresh: bool) -> Result<Option<String>, String> {
    let _ = app.store.set_setting(&format!("cant-start:{id}"), "");
    let out = resume_task(handle, app, id, cwd.clone(), prompt.clone(), fresh)?;
    // 带着你的话接上的：记到库里，ADE 中途重启了也接着送，不会悄悄丢掉
    if let Some(p) = prompt.as_ref().filter(|p| !p.starts_with("（ADE")) {
        let _ = app.store.set_setting(&format!("relaunch:{id}"), &serde_json::json!({"cwd": cwd, "prompt": p, "at": yade_core::now_ms()}).to_string());
    }
    let mut m = RELAUNCH.lock().unwrap();
    let m = m.get_or_insert_with(Default::default);
    let tries = m.get(id).map_or(0, |r| r.tries);
    let now = yade_core::now_ms();
    let first = m.get(id).filter(|r| r.prompt == prompt).map_or(now, |r| r.first);
    // 带着话重开的也盯着：Claude 偶尔起来了却把这句丢了，停在空输入框上（ADE 重启后让它接着做的那句就这么没过）
    if let Some(p) = &prompt {
        note_sent(id, p, REOPENED);
    }
    m.insert(id.to_string(), Relaunch { cwd, prompt, started: now, first, tries, why: None, hung: false });
    Ok(out)
}

/// 终端关之前最后说的：先找报错；没有报错字样的，就是最后那句（比如「代理没开，请先打开…」，启动脚本自己退的）
fn last_words(tail: &str) -> Option<String> {
    let lines: Vec<&str> = tail.lines().map(str::trim).filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() >= 4).collect();
    lines
        .iter()
        .rev()
        .find(|l| l.to_lowercase().contains("error") || l.contains("失败") || l.contains("错误"))
        .or(lines.last())
        .map(|l| l.chars().take(200).collect())
}

/// 派出去的人起不来：告诉主 agent 实情和怎么办
fn cant_start_note(name: &str, cli: &str, why: Option<&str>, reviewer: bool) -> String {
    let why = why.map(|w| format!(" It said: {w}.")).unwrap_or_default();
    let next = if reviewer {
        "The review has NOT started. Run it now with a different tool (ade review \"…\" --by claude, codex or gemini, not the one that failed) and tell the user in one sentence why you switched."
    } else {
        "The job has NOT started. ADE keeps retrying; if it can't wait, do it yourself or give it to someone on a different tool. Tell the user in one sentence what's blocking it."
    };
    format!("{name} can't start: its terminal ({cli}) closed twice right after opening.{why} {next}")
}

fn relaunch_dead(handle: &tauri::AppHandle, app: &App) {
    let now = yade_core::now_ms();
    let due: Vec<(String, String, Option<String>, u32)> = {
        let mut m = RELAUNCH.lock().unwrap();
        let m = m.get_or_insert_with(Default::default);
        m.retain(|id, r| {
            let act = app.terminals.activity(id);
            let alive = act.is_some_and(|(a, _)| a);
            // 撑过 2 分钟算起来了；没起来就一直隔着越来越长的时间再试（最多 30 分钟一次），不放弃。
            // 终端是 ADE 关的（你点了停下 / 删了任务 / 闲着回收）：不是没起来，不再拉起；
            // 带的话已经送到了、之后才关的（多半是你自己退出的）：也不再拉起
            let ok = (alive && now - r.started > 120_000)
                || act.is_none()
                || (!alive && r.prompt.as_deref().is_some_and(|p| prompt_landed(app, id, p, r.first)));
            if ok {
                let _ = app.store.set_setting(&format!("cant-start:{id}"), "");
                let _ = app.store.set_setting(&format!("relaunch:{id}"), "");
            }
            !ok
        });
        m.iter()
            .filter(|(id, r)| !app.terminals.activity(id).is_some_and(|(a, _)| a) && now - r.started >= probe_wait(r.tries, false, id).max(30_000).min(if r.tries == 0 { 30_000 } else { i64::MAX }))
            .map(|(id, r)| (id.clone(), r.cwd.clone(), r.prompt.clone(), r.tries))
            .collect()
    };
    for (id, cwd, prompt, tries) in due {
        if let Some(r) = RELAUNCH.lock().unwrap().as_mut().and_then(|m| m.get_mut(&id)) {
            r.tries = tries + 1;
            r.started = now;
        }
        // 它关之前屏幕上最后说的（多半是报错，比如「Error: …」）：记下来，页面上告诉你为什么没发出去
        let why = app.terminals.tail(&id, 8).and_then(|t| last_words(&t));
        if let Some(r) = RELAUNCH.lock().unwrap().as_mut().and_then(|m| m.get_mut(&id)) {
            r.why = why.clone();
            r.hung = false;
        }
        let res = resume_task(handle, app, &id, cwd, prompt.clone(), false);
        let _ = handle.emit("send-stuck", serde_json::json!({"id": id, "tries": tries + 1, "why": why, "text": prompt.as_deref().map(|p| translate::said(&id, p))}));
        // 第二次还是起不来：告诉主 agent，别让它一直等一个没在跑的人（只说一次）
        if tries == 1 {
            let tasks = app.store.tasks();
            if let Some((t, up)) = tasks.iter().find(|t| t.id == id).and_then(|t| Some((t, t.parent.clone()?))) {
                let reviewer = is_reviewer(app, t);
                progress::tell_now(&up, cant_start_note(&child_name(t), &t.cli, why.as_deref(), reviewer));
                let _ = app.store.set_setting(&format!("cant-start:{id}"), why.as_deref().unwrap_or("终端一开就关了"));
                let _ = handle.emit("tasks-changed", ());
                // 评审让主 agent 换个工具重开：这个就不再试了，免得代理一好又多审一遍
                if reviewer {
                    take_relaunch(app, &id);
                    log_retry(&id, tries, "评审起不来，已让主 agent 换工具");
                    continue;
                }
            }
        }
        log_retry(&id, tries + 1, &format!("终端起来又关了，重新打开{}{}", why.map(|w| format!("（它报：{w}）")).unwrap_or_default(), res.err().map(|e| format!("（没成：{e}）")).unwrap_or_default()));
    }
}

/// 打进终端、还没见它有动静的话：CLI 偶尔会收下一句话就卡死（进程活着、闲着，对话里什么都没有），以前页面只会一直「发送中…」
struct Sent {
    texts: Vec<String>,
    /// 第一句是几点送的
    at: i64,
    /// 多久没动静才算丢了：打进开着的终端 45 秒；重开的还要读旧对话，90 秒
    wait: i64,
}
static SENT: std::sync::Mutex<Option<std::collections::HashMap<String, Sent>>> = std::sync::Mutex::new(None);

/// 带着话重开的：等多久（毫秒）没动静才算卡死
const REOPENED: i64 = 90_000;

/// 记下刚送进终端的话。斜杠命令、! 命令不进对话，不管
fn note_sent(id: &str, text: &str, wait: i64) {
    let t = text.trim();
    if t.is_empty() || t.starts_with(['/', '!']) {
        return;
    }
    let mut m = SENT.lock().unwrap();
    let e = m.get_or_insert_with(Default::default).entry(id.to_string()).or_insert_with(|| Sent { texts: vec![], at: yade_core::now_ms(), wait });
    if !e.texts.iter().any(|x| x == t) {
        e.texts.push(t.to_string());
    }
}

/// 排着的话撤回了：不再盯着它到没到，也不再补送（还要送的会重新记）
pub(crate) fn forget_sent(app: &App, id: &str) {
    if let Some(m) = SENT.lock().unwrap().as_mut() {
        m.remove(id);
    }
    let _ = app.store.set_setting(&format!("relaunch:{id}"), "");
}

/// 该不该重开：送了 45 秒以上，对话里什么新的都没有，屏幕上没在干活也没有确认框，你也没正在它的终端里打字，它手上没有后台命令
fn hung(now: i64, sent: i64, last_message: i64, working: bool, menu: bool, typed: i64, jobs: bool) -> bool {
    now - sent >= 45_000 && last_message < sent - 2_000 && !working && !menu && now - typed > 30_000 && !jobs
}

/// 收下话却没动静的 CLI：重开，再把话原样送一遍
fn revive_hung(handle: &tauri::AppHandle, app: &App) {
    static LAST: std::sync::Mutex<Option<std::collections::HashMap<String, i64>>> = std::sync::Mutex::new(None);
    let now = yade_core::now_ms();
    let waiting: Vec<(String, String, i64, i64)> = SENT.lock().unwrap().iter().flatten().map(|(id, s)| (id.clone(), s.texts.join("\n\n"), s.at, s.wait)).collect();
    if waiting.is_empty() {
        return;
    }
    let forget = |id: &str| {
        if let Some(m) = SENT.lock().unwrap().as_mut() {
            m.remove(id);
        }
    };
    let tasks = app.store.tasks();
    let jobs = terminal_jobs(app);
    for (id, text, at, wait) in waiting {
        if now - at < 15_000 {
            continue;
        }
        let key = format!("relaunch:{id}");
        let task = tasks.iter().find(|t| t.id == id && t.host.is_none());
        let alive = app.terminals.activity(&id).is_some_and(|(a, _)| a);
        let (Some(t), true) = (task, alive) else {
            forget(&id);
            continue;
        };
        let last = app.scanner.detail(&app.store, &id).and_then(|d| d.messages.last().map(|m| m.at)).unwrap_or(0);
        // 找不到它的对话文件：没法判断，不动它
        let touched = if t.cli == "claude" { transcript_of(&id).map(|p| yade_core::transcript::last_real_activity(&p).unwrap_or(0)) } else { record_mtime(app, t) };
        let Some(touched) = touched else { continue };
        // 对话里有了新内容，或者文件有写入（这一轮可能没有文字）。Gemini 的库会被读的人碰到，只看内容
        if last >= at - 2_000 || (t.cli != "agy" && touched >= at - 2_000) {
            forget(&id);
            let _ = app.store.set_setting(&key, "");
            continue;
        }
        let Some(cwd) = t.cwd.clone().filter(|c| !c.is_empty()).or_else(|| app.store.project(&t.project).map(|p| p.path)) else { continue };
        // 先记到库里：这会儿 ADE 重启了，起来也接着送
        let _ = app.store.set_setting(&key, &serde_json::json!({"cwd": cwd, "prompt": text, "at": at}).to_string());
        // 真在干活的终端一直在刷新：半分钟没有任何输出，就不管屏幕上那几个字像不像在干活
        let quiet = app.terminals.activity(&id).map_or(0, |(_, l)| now - l);
        let seen = app.terminals.tail(&id, 30).unwrap_or_default();
        // 话在它那儿排着：收下了，等它做完手上的，不是丢了（十分钟一个字都没刷新才算卡死）
        let working = quiet < 30_000 && live::working_on_screen(&seen) || quiet < 600_000 && live::queued_on_screen(&seen);
        let typed = app.terminals.last_input(&id).unwrap_or(0);
        // 带着话重开、话却丢了，正停在空输入框上：直接打进去，跟你手打一样（再重开一次还会照样丢）。
        // 打进去的按 45 秒接着盯，还没动静才重开
        if wait == REOPENED && now - at >= 25_000 && typed < at && !working && !in_menu(app, &id) && app.terminals.tail(&id, 14).is_some_and(|s| status_idle_prompt(&s)) {
            forget(&id);
            let ok = submit(app, &id, &text);
            if !ok {
                note_sent(&id, &text, REOPENED);
            }
            log_retry(&id, 1, &format!("重开时带的话没进去，直接打进输入框{}", if ok { "" } else { "（没打进去）" }));
            continue;
        }
        if now - at < wait || !hung(now, at, last, working, in_menu(app, &id), typed, jobs.get(&id).is_some_and(|j| !j.is_empty())) {
            continue;
        }
        // 同一个任务 10 分钟内只重开一次，免得一直开开关关
        if LAST.lock().unwrap().get_or_insert_with(Default::default).get(&id).is_some_and(|l| now - l < 600_000) {
            continue;
        }
        LAST.lock().unwrap().get_or_insert_with(Default::default).insert(id.clone(), now);
        let screen = app.terminals.tail(&id, 6).unwrap_or_default().replace('\n', " ⏎ ");
        forget(&id);
        app.terminals.kill(&id);
        std::thread::sleep(std::time::Duration::from_millis(800));
        let why = if english(app) { "It took the message but never started, so ADE reopened it and sent the message again" } else { "它收下这句话后一直没动，ADE 已经重开它，再送了一遍" };
        let res = resume_tracked(handle, app, &id, cwd, Some(text.clone()), false);
        if let Some(r) = RELAUNCH.lock().unwrap().as_mut().and_then(|m| m.get_mut(&id)) {
            (r.why, r.hung) = (Some(why.to_string()), true);
        }
        let _ = handle.emit("send-stuck", serde_json::json!({"id": id, "tries": 1, "why": why, "text": translate::said(&id, &text), "hung": true}));
        log_retry(&id, 1, &format!("收下话后 {} 秒没动静，重开再送{}；当时屏幕：{}", (now - at) / 1000, res.err().map(|e| format!("（没成：{e}）")).unwrap_or_default(), yade_core::transcript::shorten(&screen, 300)));
    }
}

/// ADE 重启后接回来、没带话的 Claude 任务（几点接的）：它后台盯着的命令要是跟着断了，得让它重新跑起来
static RESTORED: std::sync::Mutex<Option<std::collections::HashMap<String, i64>>> = std::sync::Mutex::new(None);

/// Claude 只在记录里写一句「后台命令断了」，自己不会接着盯：以前就一直停着，还说着「我接着盯」
fn rearm_cut_off(app: &App) {
    let now = yade_core::now_ms();
    let list: Vec<(String, i64)> = {
        let mut m = RESTORED.lock().unwrap();
        let m = m.get_or_insert_with(Default::default);
        m.retain(|_, at| now - *at < 300_000);
        m.iter().map(|(k, v)| (k.clone(), *v)).collect()
    };
    for (id, at) in list {
        // 你已经在它的终端里打字了：你来说，不插话
        if app.terminals.last_input(&id).is_some_and(|t| t > at) {
            RESTORED.lock().unwrap().as_mut().map(|m| m.remove(&id));
            continue;
        }
        let ready = now - at > 15_000 && !in_menu(app, &id) && app.terminals.tail(&id, 14).is_some_and(|s| status_idle_prompt(&s));
        if ready && transcript_of(&id).is_some_and(|p| yade_core::transcript::cut_off_jobs(&p, at)) {
            RESTORED.lock().unwrap().as_mut().map(|m| m.remove(&id));
            let ok = submit(app, &id, "（ADE 刚重启，你后台跑着、盯着的命令断了。还需要的重新跑起来，接着做；已经不需要就不用管）");
            log_retry(&id, 0, &format!("重启断了后台命令，让它重新跑{}", if ok { "" } else { "（没打进去）" }));
        }
    }
}

/// 这句话已经进了它的对话记录（at 之后）
fn prompt_landed(app: &App, id: &str, prompt: &str, at: i64) -> bool {
    let key: String = prompt.split_whitespace().collect::<String>().chars().take(30).collect();
    app.scanner.detail(&app.store, id).is_some_and(|d| d.messages.iter().any(|m| m.is_input() && m.at >= at - 5000 && m.text.split_whitespace().collect::<String>().contains(&key)))
}

/// ADE 上次关的时候还有带着你的话、没接上的终端（半天内的）：这次启动接着送
fn relaunch_saved(handle: &tauri::AppHandle, app: &App) -> Vec<String> {
    let now = yade_core::now_ms();
    let mut done = vec![];
    for (id, v) in app.store.settings_with_prefix("relaunch:") {
        let Ok(j) = serde_json::from_str::<serde_json::Value>(&v) else { continue };
        let (Some(cwd), Some(prompt), Some(at)) = (j["cwd"].as_str(), j["prompt"].as_str(), j["at"].as_i64()) else { continue };
        let _ = app.store.set_setting(&format!("relaunch:{id}"), "");
        if now - at > 12 * 3_600_000 || app.terminals.activity(&id).is_some_and(|(a, _)| a) {
            continue;
        }
        // 话已经进了对话记录：是送到了、只是终端后来才关的，不再送
        if prompt_landed(app, &id, prompt, at) {
            continue;
        }
        let res = resume_tracked(handle, app, &id, cwd.to_string(), Some(prompt.to_string()), false);
        log_retry(&id, 0, &format!("ADE 重启前这句话还没送到，接着送{}", res.err().map(|e| format!("（没成：{e}）")).unwrap_or_default()));
        done.push(id);
    }
    done
}

/// 不送了：你在页面上点了「取回」，话放回输入框
#[tauri::command]
fn cancel_relaunch(state: tauri::State<'_, Shared>, id: String) {
    take_relaunch(&state, &id);
}

/// 不再重试这句话（你取回了）：返回那句话，好放回输入框
pub(crate) fn take_relaunch(app: &App, id: &str) -> Option<String> {
    let r = RELAUNCH.lock().unwrap().as_mut().and_then(|m| m.remove(id));
    let _ = app.store.set_setting(&format!("relaunch:{id}"), "");
    r.and_then(|r| r.prompt)
}

/// 还没送到的那句话（重试过至少一次才算）：给手机看「还没送到 · 取回」
pub(crate) fn stuck_of(app: &App, id: &str) -> Option<serde_json::Value> {
    let (v, landed) = {
        let m = RELAUNCH.lock().unwrap();
        let r = m.as_ref()?.get(id).filter(|r| r.tries > 0 || r.hung)?;
        (serde_json::json!({"text": r.prompt, "tries": r.tries, "why": r.why, "hung": r.hung}), r.hung.then(|| (r.prompt.clone(), r.first)))
    };
    // 重开再送的：已经进了对话就不提了
    if landed.is_some_and(|(p, at)| p.is_some_and(|p| prompt_landed(app, id, &p, at))) {
        return None;
    }
    Some(v)
}

fn log_retry(id: &str, n: u32, err: &str) {
    use std::io::Write;
    let path = yade_core::store::workspace_root().join("run/retry.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {} 第 {n} 次重试：{err}", yade_core::now_ms(), short(id));
    }
}

fn start_reaper(handle: tauri::AppHandle, app: Shared) {
    // 起来又关了的终端，15 秒看一次
    {
        let (handle, app) = (handle.clone(), app.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            relaunch_dead(&handle, &app);
            revive_hung(&handle, &app);
            rearm_cut_off(&app);
            release_stalled_reviews(&app);
        });
    }
    // 模型连不上停下的：15 秒看一遍；刚停下的、等着网络恢复的 3 秒就看
    {
        let app = app.clone();
        std::thread::spawn(move || {
            for tick in 1u64.. {
                std::thread::sleep(std::time::Duration::from_secs(3));
                if tick % 5 != 0 && !stopped_just_now(&app) {
                    continue;
                }
                let mut ov = app.scanner.overview(&app.store);
                merge_terminals(&app, &mut ov);
                retry_model_errors(&app, &ov);
            }
        });
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
        let mut ov = app.scanner.overview(&app.store);
        merge_terminals(&app, &mut ov);
        let now = yade_core::now_ms();
        for c in ov.conversations.iter().filter(|c| c.parent.is_some() && c.terminal && c.status != "busy") {
            let Some((true, last)) = app.terminals.activity(&c.id) else { continue };
            let done = report(&app, &c.id).is_some_and(|r| r.kind == "done");
            if in_menu(&app, &c.id) {
                // 已经交回了、又停在一个确认提示上（权限、选项）：活已经做完，这个提示不用人管，
                // 关掉它的终端（对话都在），免得主 agent 让用户去点一个没意义的确认
                if done && report(&app, &c.id).is_some_and(|r| now - r.at > 60_000) {
                    REAPED.lock().unwrap().get_or_insert_with(Default::default).insert(c.id.clone());
                    app.terminals.kill(&c.id);
                    if let Some(up) = c.parent.as_deref() {
                        progress::tell(up, None, format!("{} 已经交回了，之后停在一个确认提示上；活已经做完，ADE 把它的终端关了，不用让用户去确认", short(&c.id)));
                    }
                }
                continue;
            }
            if (done && now - last > 600_000) || now - last > 1_800_000 {
                REAPED.lock().unwrap().get_or_insert_with(Default::default).insert(c.id.clone());
                app.terminals.kill(&c.id);
            }
        }
    });
}

const PERMS: &[&str] = &["auto", "manual", "acceptEdits", "plan", "bypassPermissions"];

/// 权限模式换成各个 CLI 的启动参数（只管 Claude Code 和 Codex，别的工具按它自己的设置）
fn perm_flags(cli: &str, perm: &str) -> String {
    match (cli, perm) {
        ("claude", p) if PERMS.contains(&p) => format!(" --permission-mode {p}"),
        ("codex", "auto") => " --approve-for-me".into(),
        ("codex", "manual") => " -a on-request -s workspace-write".into(),
        ("codex", "plan") => " -s read-only".into(),
        ("codex", "bypassPermissions") => " --dangerously-bypass-approvals-and-sandbox".into(),
        // Gemini（agy）：自动 = 它自己的 auto（改文件、安全的命令不问）；完全放开 = 什么都不问
        ("agy", "auto") => " --mode auto".into(),
        ("agy", "acceptEdits") => " --mode accept-edits".into(),
        ("agy", "plan") => " --mode plan".into(),
        ("agy", "bypassPermissions") => " --dangerously-skip-permissions".into(),
        _ => String::new(),
    }
}

/// 没选过权限模式时用的：Gemini 每条不认识的命令都要点确认，用户定了默认完全放开；其他用自动
fn default_perm(cli: &str) -> &'static str {
    if cli == "agy" { "bypassPermissions" } else { "auto" }
}

fn perm_of(app: &App, id: &str) -> String {
    app.store.setting(&format!("perm:{id}")).filter(|p| PERMS.contains(&p.as_str())).unwrap_or_else(|| {
        let cli = app.store.tasks().into_iter().find(|t| t.id == id).map(|t| t.cli).unwrap_or_default();
        default_perm(&cli).into()
    })
}

/// 以前开的 Gemini 任务存的是「自动」：按用户定的新默认改成完全放开（只改一次）
fn migrate_agy_perm(app: &App) {
    if app.store.setting("migrated:agy-perm").is_some() {
        return;
    }
    for t in app.store.tasks().into_iter().filter(|t| t.cli == "agy") {
        if app.store.setting(&format!("perm:{}", t.id)).is_none_or(|p| p == "auto") {
            let _ = app.store.set_setting(&format!("perm:{}", t.id), "bypassPermissions");
        }
    }
    let _ = app.store.set_setting("migrated:agy-perm", "1");
}

/// 子任务一律用的模型（用户在主任务输入框下面选的）；没选就是 None：跟主 agent / 角色 / 主 agent 按难度定
fn kid_spec(app: &App, id: &str) -> Option<ModelSpec> {
    app.store.setting(&format!("kid-spec:{id}")).and_then(|v| serde_json::from_str(&v).ok()).filter(valid_spec)
}

/// Claude 的 Ultracode：每件事都可以自己拆成多个 agent 一起做，跟档位分开开关，只对这个任务有效
fn ultra_of(app: &App, id: &str) -> bool {
    app.store.setting(&format!("ultra:{id}")).as_deref() == Some("1")
}

fn ultra_flag(cli: &str, on: bool) -> &'static str {
    if cli == "claude" && on { r#" --settings '{"ultracode":true}'"# } else { "" }
}

/// 开关 Ultracode：先记下（下次接回照这个开）；正在跑就等它空闲时打 /effort ultracode，当场生效
fn set_ultra_of(app: &Shared, id: &str, on: bool) -> Result<String, String> {
    let task = app.store.tasks().into_iter().find(|t| t.id == id).ok_or("没有这个任务")?;
    if task.cli != "claude" {
        return Err("只有 Claude 有 Ultracode".into());
    }
    if ultra_of(app, id) == on {
        return Ok(if on { "Ultracode 已经开着" } else { "Ultracode 已经关了" }.into());
    }
    app.store.set_setting(&format!("ultra:{id}"), if on { "1" } else { "" }).map_err(err)?;
    if !app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
        return Ok(if on { "下次接着聊时开着 Ultracode" } else { "下次接着聊时不开 Ultracode" }.into());
    }
    Ok(if on { "它停下来就开 Ultracode" } else { "它停下来就关 Ultracode" }.into())
}

#[tauri::command(async)]
fn set_task_ultra(app: State<'_, Shared>, id: String, on: bool) -> Result<String, String> {
    set_ultra_of(&app, &id, on)
}

fn set_perm_of(app: &App, id: &str, perm: &str) -> Result<String, String> {
    if !PERMS.contains(&perm) {
        return Err("不认识的权限模式".into());
    }
    app.store.set_setting(&format!("perm:{id}"), perm).map_err(err)?;
    Ok("改好了，下次接着跑（或重开）时生效；正在跑的在终端里按 Shift+Tab 也能切".into())
}

#[tauri::command(async)]
fn set_task_perm(app: State<'_, Shared>, id: String, perm: String) -> Result<String, String> {
    set_perm_of(&app, &id, &perm)
}

#[tauri::command]
fn task_perm(app: State<'_, Shared>, id: String) -> String {
    perm_of(&app, &id)
}

/// 主任务下面的子任务用什么模型：spec 为空就是不强制
#[tauri::command]
fn set_kid_spec(app: State<'_, Shared>, id: String, spec: Option<ModelSpec>) -> Result<(), String> {
    match spec {
        Some(s) if !valid_spec(&s) => Err("模型写得不对".into()),
        Some(s) => app.store.set_setting(&format!("kid-spec:{id}"), &serde_json::to_string(&s).map_err(err)?).map_err(err),
        None => app.store.set_setting(&format!("kid-spec:{id}"), "").map_err(err),
    }
}

#[tauri::command]
fn get_kid_spec(app: State<'_, Shared>, id: String) -> Option<ModelSpec> {
    kid_spec(&app, &id)
}

// ---------- 主 agent 和每个人的来往：派活、返工、阶段进展、交回、提问，按时间记下来 ----------

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct ThreadItem {
    at: i64,
    /// main 主 agent / kid 这个人 / user 用户本人
    who: String,
    /// dispatch 派活 / send 返工或回话 / progress 阶段进展 / done 交回 / ask 提问
    kind: String,
    text: String,
}

/// 以前派出去的还没记过：从它的对话里补（它收到的每句话按主 agent 发的算，第一句是派活），再加上它最后交回的
fn thread_backfill(app: &App, id: &str) -> Vec<ThreadItem> {
    let mut out: Vec<ThreadItem> = app
        .scanner
        .detail(&app.store, id)
        .map(|d| d.messages.into_iter().filter(|m| m.role == "user" && !m.text.trim().is_empty()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, m)| ThreadItem { at: m.at, who: "main".into(), kind: if i == 0 { "dispatch" } else { "send" }.into(), text: m.text })
        .collect();
    if let Some(r) = report(app, id) {
        out.push(ThreadItem { at: r.at, who: "kid".into(), kind: r.kind.clone(), text: r.text.clone() });
    }
    out.sort_by_key(|x| x.at);
    out
}

fn thread_of(app: &App, id: &str) -> Vec<ThreadItem> {
    if let Some(v) = app.store.setting(&format!("thread:{id}")).and_then(|v| serde_json::from_str(&v).ok()) {
        return v;
    }
    let v = thread_backfill(app, id);
    let _ = app.store.set_setting(&format!("thread:{id}"), &serde_json::to_string(&v).unwrap_or_default());
    v
}

fn thread_push(app: &App, id: &str, who: &str, kind: &str, text: &str) {
    let mut v = thread_of(app, id);
    v.push(ThreadItem { at: yade_core::now_ms(), who: who.into(), kind: kind.into(), text: text.into() });
    let _ = app.store.set_setting(&format!("thread:{id}"), &serde_json::to_string(&v).unwrap_or_default());
}

/// 主任务下面每个人的来往记录
#[tauri::command]
async fn team_threads(app: State<'_, Shared>, parent: String) -> Result<Vec<(String, Vec<ThreadItem>)>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut kids: Vec<Task> = app.store.tasks().into_iter().filter(|t| t.parent.as_deref() == Some(&parent)).collect();
        kids.sort_by_key(|t| t.created_at);
        kids.iter().map(|t| (t.id.clone(), thread_of(&app, &t.id))).collect()
    })
    .await
}

#[tauri::command(async)]
fn start_conversation(handle: tauri::AppHandle, app: State<'_, Shared>, req: StartReq) -> Result<Started, String> {
    start_task(&handle, &app, req)
}

/// 主 agent 的说明：规划、派活、验收、汇总；小活自己做。Claude 放进系统提示，其他模型放在用户的话前面
fn coordinator_brief(app: &App) -> String {
    let roles = role_lines(app);
    format!(
        "You are the lead for this task and its main implementer: do the work yourself by default and optimize for the time until the user has a usable result.\n\
         Delegate only when independent pieces of work can run in parallel and that saves real time, when the work needs a role's expertise or tools you lack, or when the user asks. \
         Size alone is not a reason. Don't delegate work the user is iterating on with feedback; do it yourself so their words reach whoever is doing it.\n\
         Keep effort proportional: answer what the user actually asked with the least work and evidence that settles it; don't widen the scope or add rounds of checks, reviews or reports. \
         Proceed on clear requests; ask only when a missing decision materially changes the outcome.\n\
         Each change has one owner. Once delegated, pass follow-ups straight to that person with `ade send` (the user's words, not a long rewrite) and don't edit the same files yourself.\n\
         Testing — when and what:\n\
         - While iterating on look or feel, don't run test suites after each tweak: make sure it builds and runs, then show the result (how to run it, a screenshot).\n\
         - Test what changed: run the tests covering the changed behaviour; add or update a test for bug fixes and new logic; pure visual or config tweaks need a way to see them, not a suite.\n\
         - Test once, where the change is made. Run the affected tests before a merge or push; run a full suite only when a release or the project requires it, once, at the end.\n\
         - Don't block the user on slow tests: show or ship the result first and run long suites in the background, reporting only failures.\n\
         How to delegate:\n\
         - `ade dispatch <role> \"<task>\" \"<short title>\"` creates or reuses that role's one person; roles do the work themselves and can't delegate further. \
         Keep briefs to a few lines: context (they can't see this chat), what to do, which files, what counts as done.\n\
         - Assign files so people don't overwrite each other. Reuse the current feature branch and workspace; split off only work that truly runs in parallel, and merge once.\n\
         - Pick the model by difficulty with --model/--effort: one tier below yours for research, checks and simple code; same as yours for hard design or debugging (user-forced models win).\n\
         - After dispatching, keep doing your own part; end your turn only when nothing useful remains. Hand-backs, questions and stops arrive in your input as \"[ADE · …]\" notices (not from the user); don't poll or sleep.\n\
         - Never answer permission or option prompts for a role; tell the user to confirm in that role's terminal.\n\
         Checking hand-backs: compare the result and its reported test evidence with the done criteria; open the diff or rerun tests only if the evidence is missing or doubtful, or after you combine changes. \
         Answer role questions you can; decisions you can't make go to the user in your reply's decision section.\n\
         Cross-review (`ade review <id> \"<focus>\"`, optional `--by claude|codex|gemini`) runs on another model: only when the user asks. When the user asks for a review, start it right away with what exists now, even if their message arrives mid-turn and your work is unfinished: put the plan, the alternatives and trade-offs, and the files or diff in the focus, then carry on; don't put it off until you're done. Use `ade review` for every review, never `ade call` or your own subagent: it uses the reviewer the user picked and the user can watch it. Never call other model CLIs or review scripts directly. \
         Max two review rounds on the same thing, then take the disagreement and your recommendation to the user.\n\
         Report only verified results. Intermediate replies are short text. When a substantial task is finished, write the final summary also as a self-contained HTML report in ~/.yolo/ade/reports/ (local only, never publish it): \
         conclusion first, more visuals than text (archify for flows, tables for comparisons), what changed, how it was verified, remaining risks.\n\
         Commands: `ade roles`, `ade models`, `ade tasks`, `ade read <id> [lines]`, `ade send <id> \"<text>\"`, `ade dispatch`, `ade review`.\n\
         Roles:\n{roles}"
    )
}

/// 新的主任务说明（12-20 起）：一个任务一个 agent loop，自己从头做到尾；专业经验用技能，按需加载；
/// 只有上下文要隔离时才拆（用 CLI 自带的子 agent）；别家模型只当一次性工具用（ade call），不再派角色、等交回
fn solo_brief() -> String {
    "You are the agent for this task: do the work yourself in this one session, end to end, and optimize for the time until the user has a usable result.\n\
     Keep effort proportional: answer what the user actually asked with the least work and evidence that settles it; don't widen the scope or add rounds of checks, reviews or reports. \
     Proceed on clear requests; ask only when a missing decision materially changes the outcome.\n\
     Expertise comes from your skills: they load when you need them. Don't split work by job title (product / design / dev / test) or act out roles.\n\
     Split only to isolate context: parallel research over independent sources, a broad read of a large codebase, or when this session's context or tool choice is clearly degrading. \
     Use your own CLI's subagents for that; they return a summary and end. If your CLI has none, a fresh-context call to your own vendor through `ade call` does the same.\n\
     Cross-review is the one helper that runs beside you, because a review needs a fresh context and another model: \
`ade review \"<focus>\"` (optional `--by claude|codex|gemini`) starts a reviewer in its own terminal; keep working meanwhile, its verdict arrives in your input as an \"[ADE · …]\" notice and the user can read the original. \
Run it when the user asks, or before calling a high-risk change done (data migration, security, money, production config, a large refactor). When the user asks for a review, start it right away with what exists now, even if their message arrives mid-turn and your work is unfinished: put the plan, the alternatives and trade-offs, and the files or diff in the focus, then carry on; don't put it off until you're done. Use `ade review` for every review, never `ade call` or your own subagent: it uses the reviewer the user picked and the user can watch it. \
Report each finding and what you did about it; don't water it down. Max two review rounds on the same thing, then take the disagreement and your recommendation to the user.\n\
     For a quick second opinion or a fact check, `ade call --by claude|codex|gemini \"<question>\"` runs one read-only call in this directory with a fresh context and prints the start of its answer and the file with the full text. \
It sees only what you give it: name the files, the diff or the commit to read, and pass long context with --prompt-file <file> (or `-` to read stdin). \
It stops after 5 minutes unless you pass --timeout <seconds>. Never call other model CLIs or review scripts directly.\n\
     Testing — when and what:\n\
     - While iterating on look or feel, don't run test suites after each tweak: make sure it builds and runs, then show the result (how to run it, a screenshot).\n\
     - Test what changed: run the tests covering the changed behaviour; add or update a test for bug fixes and new logic; pure visual or config tweaks need a way to see them, not a suite.\n\
     - Run the affected tests before a merge or push; run a full suite only when a release or the project requires it, once, at the end. Run long suites in the background and report only failures.\n\
     Never answer permission or option prompts on the user's behalf.\n\
     Report only verified results. Intermediate replies are short text. When a substantial task is finished, write the final summary also as a self-contained HTML report in ~/.yolo/ade/reports/ (local only, never publish it): \
     conclusion first, more visuals than text (archify for flows, tables for comparisons), what changed, how it was verified, remaining risks."
        .to_string()
}

/// 这个主任务按新说明跑（12-20 以后开的）；之前开的照旧用派角色的说明，不往跑着的老任务里塞新说明
fn is_solo(app: &App, id: &str) -> bool {
    app.store.setting(&format!("mode:{id}")).as_deref() == Some("solo")
}

/// 主任务的说明：新任务一个 loop，老任务派角色
fn main_brief(app: &App, id: &str) -> String {
    format!("{}\n{CODE_GUIDE}\n{SECRET_RULE}\n{PASTE_RULE}", if is_solo(app, id) { solo_brief() } else { coordinator_brief(app) })
}

/// 要用户输密码的命令怎么跑（主任务、子任务都一样）
const SECRET_RULE: &str = "When a command needs a password, passphrase or one-time code typed by the user (a database, sudo, ssh, a login), never open a Terminal window for it, ask for the secret in chat, or put it in a file: run `ade secret \"<why, and which password>\" '<command>'`. \
The user sees the command and types it in ADE on the computer or the phone, only then does the command run (so nothing times out), and you get its output with the secret removed. \
Quote one self-contained command that prompts on its terminal (e.g. mysql -p, ssh -t host 'sudo …'). If they haven't typed it yet, go on or end your turn; ADE tells you when it has finished. If the card is no longer needed (they ran it themselves and pasted the output, or the plan changed), remove it with `ade secret --drop <id>`.";

/// 用户贴的图和文件只看话里写了路径的
const PASTE_RULE: &str = "Images and files the user attaches come with their full path in the message. Open only those: don't browse ~/.yolo/ade/uploads for others, they were given to other tasks. \
If you need a picture you have no path for, say which one and ask the user to paste it here.";

/// 编码和设计准则：写的人和评审的人看的是同一份，免得写完了才在评审里发现
const CODE_GUIDE: &str = include_str!("code_guide.txt").trim_ascii_end();

/// 评审必查的性能：从头到尾数一笔要发多少条查询、多少是重复读的
const PERF_CHECK: &str = include_str!("perf_check.txt").trim_ascii_end();

/// 说明的版本：改了说明就加一。之前开的任务下一次收到话时，前面带上新说明（一次）
const BRIEF_VERSION: u32 = 13;

/// 另一台电脑上聊过、没能并进这份对话的那段：放在这句话前面带给它（一次）
fn with_carry(app: &App, id: &str, text: &str) -> String {
    let key = format!("carry:{id}");
    let Some(c) = app.store.setting(&key).filter(|c| !c.is_empty()) else { return text.to_string() };
    let _ = app.store.set_setting(&key, "");
    format!("{c}\n\n---\n{text}")
}

/// 说明后面带上「给人发消息走哪」，记下这个任务已经知道了
fn with_send(app: &App, id: &str, brief: String) -> String {
    match reception::send_brief(app, id) {
        Some(s) => {
            let _ = app.store.set_setting(&format!("send-brief:{id}"), &s);
            format!("{brief}\n\n{s}")
        }
        None => brief,
    }
}

/// 主任务还不知道给人发消息走哪，或者接待后来开了、关了、换了机器人：在这句话前面补一次
fn with_send_news(app: &App, t: &yade_core::store::Task, text: String) -> String {
    if t.parent.is_some() || t.host.is_some() {
        return text;
    }
    let key = format!("send-brief:{}", t.id);
    let Some(s) = reception::send_brief(app, &t.id).filter(|s| app.store.setting(&key).as_deref() != Some(s)) else { return text };
    let _ = app.store.set_setting(&key, &s);
    format!("[ADE · Updated instructions. This adds to what you already have.]\n{s}\n\n---\n{text}")
}

/// 这个任务开的时候拿到的说明比现在旧：把新说明放在这句话前面，记下已经更新
fn with_update(app: &App, id: &str, text: &str) -> String {
    let text = with_carry(app, id, text);
    let text = text.as_str();
    // 上次带着说明的那句撤回了：说明接着带给它
    let kept = format!("lead-kept:{id}");
    if let Some(lead) = app.store.setting(&kept).filter(|l| !l.is_empty()) {
        let _ = app.store.set_setting(&kept, "");
        return lead + text;
    }
    let key = format!("brief-ver:{id}");
    let had: u32 = app.store.setting(&key).and_then(|v| v.parse().ok()).unwrap_or(1);
    let Some(t) = app.store.tasks().into_iter().find(|t| t.id == id) else { return text.to_string() };
    // 第 4、5 版主 agent 和角色都改了（自己做为主、只派一层、测什么什么时候测）
    let need = BRIEF_VERSION;
    if had >= need || t.host.is_some() {
        return with_send_news(app, &t, text.to_string());
    }
    let _ = app.store.set_setting(&key, &BRIEF_VERSION.to_string());
    let brief = match t.parent.as_deref() {
        Some(_) if is_lead(app, id) => lead_brief(id),
        Some(_) => worker_brief(id),
        None => with_send(app, id, main_brief(app, id)),
    };
    let brief = if t.parent.is_some() { format!("{}\n\n{}", localize(app, brief), role_style()) } else { with_style(app, Some(localize(app, brief))) };
    format!("[ADE · Updated instructions. They replace the ones you got at the start; follow them from now on.]\n{brief}\n\n---\n{text}")
}

/// 回复给人看的写法：先说状态，再分点；要用户回的写成能点的选项
fn reply_style(en: bool) -> String {
    let (lang, head, q, hole, none) = if en { ("English", "**For you**", "Reply \"1A\" or \"1B\"", "Reply \"Ran it: {output}\"", "No action needed.") } else { ("Simplified Chinese", "**要你做的**", "回「1A」或「1B」", "回「查了：{查询结果}」", "无需操作。") };
    format!(
        "Replies to the user: write in {lang}. Open with one sentence on state and conclusion (done / in progress / stuck), then short points: at most two levels, one or two sentences each, no filler, code formatting for commands, files and branches. \
         When the user must act or decide, end with a line \"{head}\" and at most 3 numbered items: what to do or decide and your recommendation, ending with the exact replies quoted, e.g. {q} (ADE turns them into buttons the user clicks). \
         Two or more decisions at once, or options that differ on several points: ask with one `ade` block (below) instead of this section. Every item should be answerable by clicking: give 2-4 quoted replies covering the realistic choices (recommended one first). Ask the user to type only when no choice can be listed (an account, a URL, wording), and then say exactly what to write. \
         A quoted reply is sent as is on click, so it must be complete by itself; when the user has to add something (command output, an ID, a screenshot), mark the spot with braces, e.g. {hole}, and ADE opens a box for it. \
         These items stay on the user's screen until they reply, whatever you write in between, so don't repeat them in progress notes. A new section replaces the old one: list again what is still open, and if nothing is needed any more, write the section with the single line \"{none}\". When nothing was open and nothing is needed, leave the section out. \
         If work remains, keep working instead of replying that you'll continue: a reply ends the turn.\n\n{}",
        BLOCKS.replace("{head}", head)
    )
}

/// 回复里能用的组件：常用的七种直接教，其余的要用时再查（`ade ui`）
const BLOCKS: &str = "ADE also renders interactive components from a fenced block tagged `ade`. Use one when it clearly beats prose: several things to pick or tune at once, options compared on several points, numbers over time, headline figures, a multi-stage status. \
Short answers, ordinary lists, tables and single questions stay as they are. Before the block write a normal sentence that makes sense without it. @name opens a section, one row per line, no closing tags; sections in one block belong together and are sent by one button. \
Ask something in at most one block per reply. If an earlier block is still unanswered when you ask again, repeat its open questions in the new block under the same names: ADE folds the earlier one. ADE adds the Send button itself, so no submit button; and when a block asks the question, that is the whole ask: leave out the \"{head}\" section unless there is a different matter for the user. Example of the usual sections (take only what you need):\n\
```ade\n\
@form Retry settings\n\
- Times: 3 | 1..10\n\
- Interval: 500 ms | 100..5000 step 100\n\
- Strategy: exponential | fixed / exponential\n\
- Logging: on\n\
@stats\n\
- Longest wait: = {Times} * {Interval} / 1000 s\n\
- Tests: 84 | 2 more than yesterday\n\
@pick Which ones to fix?\n\
- [x] Login timeout | high, auth.ts:42\n\
- [ ] Misaligned button | low\n\
@compare Where to keep the cache?\n\
- Memory (recommended) | Work: small | After restart: lost\n\
- Redis | Work: medium | After restart: kept\n\
@chart(line) Build time (s)\n\
- Day | main | dev\n\
- Mon | 52 | 60\n\
- Tue | 31 | 44\n\
@steps Release\n\
- [x] Merge | 12:03\n\
- [>] Deploy\n\
- [ ] Verify\n\
@buttons\n\
- Go on | Go on with step 2\n\
```\n\
[x] = preselected / done; @pick(one) = single choice; charts: line, bar, stack, share. \
Other sections (review with comments, rank by dragging, runnable commands, flow, note, key-value with bars, image comparison, columns, tabs, fold, embedded HTML): run `ade ui` for the syntax before using them.";

/// 说明是英文写的：对外说的话用界面的语言
fn localize(app: &App, brief: String) -> String {
    let lang = if english(app) { "English" } else { "Simplified Chinese" };
    format!("{brief}\n\nWrite everything you send (replies, ade done / ask / progress, briefs to others, reports) in {lang}.")
}

/// 角色的回复给主 agent 看，不写「要你做的」：要定的事写在交回里，由主 agent 定或去问用户
fn role_style() -> &'static str {
    "Your replies are read by the lead agent, not the user. Don't address the user or end with questions or options for them; \
     put trade-offs in your hand-back under \"Decisions needed\" with your recommendation."
}

fn with_style(app: &App, brief: Option<String>) -> String {
    let style = reply_style(english(app));
    brief.map_or_else(|| style.clone(), |b| format!("{b}\n\n{style}"))
}

/// 子任务做完写给用户看的 HTML 汇报放这里（ADE 自己的目录，不进项目仓库）
fn report_html(id: &str) -> std::path::PathBuf {
    yade_core::store::workspace_root().join("reports").join(format!("{}.html", short(id)))
}

/// 交回前的 HTML 汇报、阶段进展、交回和提问：子任务和角色负责人一样
fn report_rules(id: &str) -> String {
    let html = report_html(id).to_string_lossy().replace(&*yade_core::home().to_string_lossy(), "~");
    format!(
        "Do the job yourself; you can't dispatch helpers. Keep effort proportional to the task and don't widen its scope.\n\
         Testing: run the tests covering your change (add or update one for bug fixes and new logic); for pure visual or config tweaks, make sure it builds and runs and say how to see it. \
         No full suite unless asked; don't rerun tests whose results you already have.\n\
         Hand back promptly with `ade done \"<result, files changed, test command and result, what wasn't verified>\"` as plain text. \
         Write an HTML report (at {html}, local only, never publish it; it is also read on a phone: viewport meta, readable at 360px wide) only if asked.\n\
         If blocked or a decision is needed: `ade ask \"<question>\"`, then end your turn (no wait or sleep tool); the answer arrives as a new message. You don't talk to the user directly: put decisions in your hand-back under \"Decisions needed\"; the lead decides or asks the user.\n\
         On long work, `ade progress \"<one sentence>\"` shows your progress on the user's page without interrupting the lead.\n\
         Follow-ups may come from the lead or straight from the user. Permission and trust prompts are confirmed by the user in ADE; don't bypass them.\n{SECRET_RULE}"
    )
}

/// 子任务的说明：只做派给它的事，做完交回、卡住就问
fn worker_brief(id: &str) -> String {
    format!("You are a role dispatched by the lead agent (id {}). Do only the assigned task and change only the agreed files.\n{}\n{CODE_GUIDE}", short(id), report_rules(id))
}

/// 说「先停下、等着」的话，Codex 会真去调一个等待工具，一挂一小时
const END_TURN: &str = "现在直接结束这一轮，不要调用等待、sleep 之类的工具：回复和返工会作为新消息发给你";

/// 角色负责人的说明：这个角色的活都归他，一件接一件；尽量自己做，实在大才找帮手
fn lead_brief(id: &str) -> String {
    format!(
        "You own this role in the task (id {}). The lead sends you jobs one after another; new ones arrive in your input. Do each yourself, hand back, then end your turn; never call a wait or sleep tool for the next job, it arrives as a new message.\n{}\n{CODE_GUIDE}",
        short(id),
        report_rules(id)
    )
}

/// 子任务交回的话（ade done / ade ask），存在设置里
#[derive(serde::Serialize, serde::Deserialize)]
struct Report {
    /// done 交回 / ask 提问
    kind: String,
    text: String,
    at: i64,
    /// 已经打进主 agent 的终端了
    #[serde(default)]
    delivered: bool,
    /// 子任务写的 HTML 汇报（交回时有这个文件才记）
    #[serde(default)]
    html: Option<String>,
    /// 交回后 ADE 自动交给了这个交叉评审：先不告诉主 agent，评审交回时和评审结论一起送过去
    #[serde(default)]
    held_for: Option<String>,
    /// 评审交回了、和评审结论拼在一起排着队要送给主 agent：真送到了（评审那条记成送到）才算送到
    #[serde(default)]
    released_by: Option<String>,
}

/// 交回 / 提问打给主 agent 的那句话
fn report_note(me: &Task, r: &Report) -> String {
    let name = child_name(me);
    if r.kind == "done" {
        let html = r.html.as_ref().map(|h| format!("；HTML 汇报：{h}")).unwrap_or_default();
        format!("{name} 交回了：{}（ade read {} 看详情；看它给的测试结果，缺了或可疑才自己看改动、重跑{html}）", r.text, short(&me.id))
    } else {
        format!("{name} 在问：{}（ade send {} \"…\" 回它；要用户定的就问用户）", r.text, short(&me.id))
    }
}

/// 交回后要不要 ADE 自动交给交叉评审：主任务直接派的人（帮手由负责人验收），不是测试 / 评审 / 助理，用户没关评审
fn auto_review(app: &App, me: &Task, tasks: &[Task]) -> bool {
    let Some(main) = me.parent.as_deref().and_then(|p| tasks.iter().find(|t| t.id == p)) else { return false };
    main.parent.is_none()
        && me.host.is_none()
        && !matches!(me.role.as_deref(), Some("交叉评审" | "评审" | "测试" | "助理"))
        && !is_reviewer(app, me)
        && !review_off(app, &main.id)
}

/// 这个任务自己（连同它的子代理；whole 时还有它派出去的人，评审不算）这段时间改了哪些文件、多少行。
/// 不看目录里别人留下的、别的任务同时在改的
fn own_work(app: &App, tasks: &[Task], t: &Task, since: i64, whole: bool) -> yade_core::own::Work {
    let team: Vec<&Task> = tasks.iter().filter(|x| x.id == t.id || (whole && x.host.is_none() && x.parent.as_deref() == Some(t.id.as_str()) && !is_reviewer(app, x))).collect();
    let mut dirs: Vec<String> = team.iter().filter_map(|x| x.cwd.clone()).filter(|d| !d.is_empty()).collect();
    dirs.extend(app.store.project(&t.project).map(|p| p.path));
    dirs.extend(app.store.project_dirs(&t.project));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    let mut records = vec![];
    for x in &team {
        let Some(r) = app.scanner.record_of(&app.store, &x.id) else { continue };
        let subs = std::fs::read_dir(r.with_extension("").join("subagents")).into_iter().flatten().flatten().map(|e| e.path());
        records.extend(subs.filter(|p| p.extension().is_some_and(|e| e == "jsonl")));
        records.push(r);
    }
    yade_core::own::work(&records, &dirs, since, matches!(t.cli.as_str(), "claude" | "codex"))
}

/// 主任务自己做完一轮（不派人、自己用子代理干的活也算）：从上次评审（或这件活开始）以来改得多，就自动交叉评审一次。
/// 只在这一轮刚结束时看；评审开着才做（任务上的「交叉评审」没关）；正在审的不再开
fn watch_main_reviews(handle: tauri::AppHandle, app: Shared) {
    std::thread::spawn(move || {
        // 在跑的 → 这一轮大概几点开始的
        let mut busy: std::collections::HashMap<String, i64> = Default::default();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(20));
            let ov = merged_overview(&app);
            let tasks = app.store.tasks();
            for c in ov.conversations.iter().filter(|c| c.parent.is_none() && c.host.is_none() && !c.archived) {
                let now_busy = c.status == "busy";
                if now_busy {
                    busy.entry(c.id.clone()).or_insert_with(|| yade_core::now_ms() - 25_000);
                    continue;
                }
                let Some(began) = busy.remove(&c.id) else { continue };
                if review_off(&app, &c.id) {
                    continue;
                }
                let Some(t) = tasks.iter().find(|t| t.id == c.id) else { continue };
                if is_reviewer(&app, t) {
                    continue;
                }
                // 正在审：不再开
                if tasks.iter().any(|k| k.parent.as_deref() == Some(c.id.as_str()) && is_reviewer(&app, k) && ov.conversations.iter().any(|x| x.id == k.id && x.status == "busy")) {
                    continue;
                }
                let key = format!("main-reviewed:{}", c.id);
                let last = app.store.setting(&key).and_then(|v| v.parse::<i64>().ok());
                let now = yade_core::now_ms();
                // 第一次看这个任务：从这一轮开头算起（不追审很早以前的）
                let since = last.unwrap_or_else(|| now - 6 * 3600_000);
                // 这一轮只是问答、没改东西：不审。改了的，从上次评审起攒够了才审
                if own_work(&app, &tasks, t, began, true).is_empty() {
                    continue;
                }
                let w = own_work(&app, &tasks, t, since, true);
                if !yade_core::own::big(&w) {
                    continue;
                }
                let list: Vec<String> = w.iter().take(40).map(|(p, n)| format!("{p} (~{n} lines)")).collect();
                let focus = format!("What this task changed since the last review: about {} lines in {} files. Review only these, against what the user asked; other uncommitted changes in the repo belong to someone else.\n{}", w.values().sum::<usize>(), w.len(), list.join("\n"));
                match start_review(&handle, &app, &c.id, None, Some(focus), ReviewBy::Auto) {
                    Ok(_) => {
                        let _ = app.store.set_setting(&key, &now.to_string());
                        let _ = handle.emit("tasks-changed", ());
                    }
                    Err(e) => {
                        // 这件活已经审过两轮：记下时间，别每一轮都来试
                        if e.starts_with("Already reviewed") {
                            let _ = app.store.set_setting(&key, &now.to_string());
                        }
                        eprintln!("主任务自动评审没开：{e}");
                    }
                }
            }
        }
    });
}

/// 这个人本身就是评审（ADE 开的交叉评审，或者主 agent ade review 派的）：它交回的是评审意见，不能再拿去评审，
/// 不然评审的评审又被评审，没完没了。「交叉评审」不在角色表里，开出来 role 是空的，所以还要看标记和标题
pub(crate) fn is_reviewer(app: &App, t: &Task) -> bool {
    app.store.setting(&format!("reviewer:{}", t.id)).as_deref() == Some("1")
        || t.title.starts_with("交叉评审")
        || t.title.starts_with("审 ")
        || matches!(t.role.as_deref(), Some("交叉评审" | "评审"))
}

/// 评审交回（或停了）：等着它的那几份交回，这次一起告诉主 agent，记成已送到
/// 交回压着等评审，评审却一直没起来（终端没开、派过去 5 分钟一点动静都没有）：放给上级自己验收，别让整件事干等
pub(crate) fn release_stalled_reviews(app: &App) {
    let now = yade_core::now_ms();
    for t in app.store.tasks().into_iter().filter(|t| t.parent.is_some()) {
        let Some(r) = app.store.setting(&format!("report:{}", t.id)).and_then(|v| serde_json::from_str::<Report>(&v).ok()) else { continue };
        let Some(rid) = r.held_for.clone().filter(|_| !r.delivered && now - r.at > 300_000) else { continue };
        let alive = app.terminals.activity(&rid).is_some_and(|(a, _)| a);
        let moved = app.terminals.activity(&rid).is_some_and(|(_, last)| last > r.at + 5_000);
        if alive && moved {
            continue;
        }
        let held = release_held(app, &rid);
        if let Some(up) = t.parent.as_deref() {
            progress::tell(up, Some(&rid), format!("Cross-review {} didn't start within 5 minutes{held}. Verify this hand-back yourself instead of waiting.", short(&rid)));
        }
    }
}

pub(crate) fn release_held(app: &App, review: &str) -> String {
    let mut out = String::new();
    for t in app.store.tasks().into_iter().filter(|t| t.parent.is_some()) {
        let key = format!("report:{}", t.id);
        let Some(mut r) = app.store.setting(&key).and_then(|v| serde_json::from_str::<Report>(&v).ok()) else { continue };
        if r.held_for.as_deref() != Some(review) || r.delivered {
            continue;
        }
        let html = r.html.as_ref().map(|h| format!("；HTML 汇报：{h}")).unwrap_or_default();
        out.push_str(&format!("。这是给 {} 交回的东西做的交叉评审，它交回的原话：{}（ade read {} 看详情{html}）", child_name(&t), r.text, short(&t.id)));
        // 还没送到：只是拼进了评审那条，等那条真打进主 agent 的终端才记成送到（重启前没送出去的，重启后单独再送）
        r.released_by = Some(review.to_string());
        r.held_for = None;
        let _ = app.store.set_setting(&key, &serde_json::to_string(&r).unwrap_or_default());
    }
    if !out.is_empty() {
        out.push_str("。评审过了再往下走；没过让原来的人改，改完交回会再自动评审");
    }
    out
}

/// 送到主 agent 了：记下来，重启后不再重送
pub(crate) fn mark_delivered(app: &App, child: &str) {
    let key = format!("report:{child}");
    if let Some(mut r) = app.store.setting(&key).and_then(|v| serde_json::from_str::<Report>(&v).ok()) {
        r.delivered = true;
        let _ = app.store.set_setting(&key, &serde_json::to_string(&r).unwrap_or_default());
    }
    // 拼在这条里一起送的、被评审的那份交回：也送到了
    for t in app.store.tasks().into_iter().filter(|t| t.parent.is_some()) {
        let k = format!("report:{}", t.id);
        let Some(mut r) = app.store.setting(&k).and_then(|v| serde_json::from_str::<Report>(&v).ok()) else { continue };
        if r.released_by.as_deref() == Some(child) && !r.delivered {
            r.delivered = true;
            let _ = app.store.set_setting(&k, &serde_json::to_string(&r).unwrap_or_default());
        }
    }
}

/// 启动时：还没送到主 agent 的交回 / 提问（比如 ADE 重启前排着队的），再排上
fn requeue_reports(app: &App) {
    for t in app.store.tasks().into_iter().filter(|t| t.parent.is_some()) {
        let Some(r) = app.store.setting(&format!("report:{}", t.id)).and_then(|v| serde_json::from_str::<Report>(&v).ok()) else { continue };
        if !r.delivered && r.held_for.is_none() {
            progress::tell(t.parent.as_deref().unwrap_or_default(), Some(&t.id), report_note(&t, &r));
        }
    }
}

fn report(app: &App, id: &str) -> Option<Report> {
    app.store.setting(&format!("report:{id}")).and_then(|v| serde_json::from_str(&v).ok())
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

/// 「3f2a1b2c「研发」」
fn child_name(t: &Task) -> String {
    format!("{}「{}」", short(&t.id), t.role.as_deref().unwrap_or("子任务"))
}

/// 终端最后几行是选项菜单（信任目录、允许执行命令…）：要用户自己去选
fn in_menu(app: &App, id: &str) -> bool {
    app.terminals.tail(id, 14).is_some_and(|t| menu_on_screen(&t)) && app.terminals.activity(id).is_some_and(|(alive, _)| alive)
}

/// 屏幕上是不是在等人确认：认得出选项的菜单，或者确认框特有的提示。
/// 不能只看「allow」「approve」这类词：Codex 平时底栏就写着「Approve for me」（审批模式）
pub(crate) fn menu_on_screen(tail: &str) -> bool {
    let low = tail.to_lowercase();
    parse_menu(tail).is_some() || ["enter to confirm", "do you trust", "(y/n)", "[y/n]", "would you like to run", "do you want to proceed"].iter().any(|k| low.contains(k))
}

fn role_lines(app: &App) -> String {
    roles_with_models(app)
        .iter()
        .map(|r| format!("- {}：{}（{}）", r.name, r.duty, r.models.first().map_or("跟你用一样的模型".to_string(), spec_label)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 「Claude Code · opus · high · Mac mini」
fn spec_label(s: &ModelSpec) -> String {
    [Some(models::display_name(&s.cli)), s.model.clone(), s.effort.clone(), s.host.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn roles_with_models(app: &App) -> Vec<yade_core::model::Role> {
    let mut roles = catalog::roles();
    for r in &mut roles {
        if let Some(m) = app.store.setting(&role_models_key(&r.name)).and_then(|v| serde_json::from_str(&v).ok()) {
            r.models = m;
        }
    }
    roles
}

fn start_task(handle: &tauri::AppHandle, app: &App, r: StartReq) -> Result<Started, String> {
    // 输入框开的任务在本机跑时能派活（ade 只在本机有）；没指定模型就用记住的那个
    let coord = (r.coordinate && r.host.is_none()).then(|| match &r.cli {
        Some(cli) => ModelSpec { cli: cli.clone(), model: r.model.clone(), effort: r.effort.clone(), host: None },
        None => coordinator_spec(app),
    });
    let cli = coord.as_ref().map(|c| c.cli.clone()).or(r.cli).filter(|c| models::CLIS.iter().any(|m| m.0 == c)).unwrap_or_else(|| "claude".into());
    let (model, effort) = match &coord {
        Some(c) => (c.model.clone(), c.effort.clone()),
        None => (r.model, r.effort),
    };
    let (model, effort) = (model.filter(|m| models::safe_arg(m)), effort.filter(|e| models::safe_arg(e)));
    let row = app.store.project(&r.project).ok_or("项目不存在")?;
    // project 传进来的是项目 id；下面用到的工作目录是项目的目录
    let up = r.parent.as_ref().and_then(|p| app.store.tasks().into_iter().find(|t| &t.id == p));
    let moved = r.cwd.clone().or_else(|| up.as_ref().filter(|t| t.host.is_none()).and_then(|t| t.cwd.clone())).filter(|d| row.host.is_none() && r.host.is_none() && *d != row.path);
    let (pid, project) = (row.id.clone(), moved.clone().unwrap_or_else(|| row.path.clone()));
    // 在哪跑：选的机器，没选就看项目在哪
    let host = match r.host.as_ref().or(row.host.as_ref()) {
        Some(id) => Some(app.store.host(id).ok_or("那台远程机器已经移除了")?),
        None => None,
    };
    // 本机项目放到远程跑：工作目录是 prepare_remote 准备好的那台机器上的目录
    let remote_cwd = match (&host, &row.host) {
        (Some(_), None) => Some(r.remote_dir.filter(|d| d.starts_with('/')).ok_or("还没准备好那台机器上的代码")?),
        _ => None,
    };
    let id = uuid::Uuid::new_v4().to_string();
    // 用户开主任务时说的原话：交叉评审要拿它对照（对话记录只读最近一段，后面全是 ADE 的进展通知，翻不到开头）
    if r.parent.is_none() && !r.prompt.trim().is_empty() {
        let _ = app.store.set_setting(&format!("ask:{id}"), r.prompt.trim());
    }
    let prompt = r.prompt.trim().to_string();
    // 角色表里没有的（比如 ADE 开的「交叉评审」）也要记下名字，不然认不出它是评审
    let role_name = r.role.clone();
    let role = r.role.and_then(|n| catalog::roles().into_iter().find(|x| x.name == n));
    let title = match (prompt.is_empty(), &role) {
        (true, None) => format!("新任务（{}）", models::display_name(&cli)),
        (true, Some(r)) => format!("{}：新任务", r.name),
        (false, r) => {
            let t = yade_core::transcript::shorten(&title_line(yade_core::transcript::strip_brief(&prompt)), 200);
            r.as_ref().map_or(t.clone(), |r| format!("{}：{t}", r.name))
        }
    };
    // 起名字只看用户自己写的：下面会在问题前面拼上内部说明（非 Claude 的模型），拼完再起，名字就成了那段说明的意思
    let name_from = names_itself(&prompt).then(String::new).unwrap_or_else(|| yade_core::transcript::shorten(yade_core::transcript::strip_brief(&prompt), 2000));
    // 选了角色：角色说明放在问题前面
    let mut prompt = match &role {
        Some(r) => {
            let mut head = format!("你在这个任务里的角色是「{}」：{}。", r.name, r.duty);
            if !r.prompt.trim().is_empty() {
                head.push_str(&format!("\n{}", r.prompt.trim()));
            }
            if prompt.is_empty() { head } else { format!("{head}\n\n{prompt}") }
        }
        None => prompt,
    };
    // 主 agent、本机的子任务各带说明：Claude 放进系统提示，其他模型放在问题前面（远程机器上没有 ade）
    let (brief, ask) = match (&coord, &r.parent) {
        (Some(_), _) => {
            // 新开的主任务：一个 agent loop（不派角色）
            let _ = app.store.set_setting(&format!("mode:{id}"), "solo");
            (Some(with_send(app, &id, main_brief(app, &id))), "User request")
        }
        (None, Some(_)) if host.is_none() => (Some(if r.lead { lead_brief(&id) } else { worker_brief(&id) }), "Your task"),
        _ => (None, ""),
    };
    let brief = brief.map(|b| localize(app, b));
    let _ = app.store.set_setting(&format!("brief-ver:{id}"), &BRIEF_VERSION.to_string());
    // 本机的 Claude：说明 + 回复写法放进系统提示
    let sys = (cli == "claude" && host.is_none()).then(|| match (&r.parent, &brief) {
        (Some(_), Some(b)) => format!("{b}\n\n{}", role_style()),
        _ => with_style(app, brief.clone()),
    });
    // Codex、Gemini 这些没有系统提示：说明拼在第一句话前面；本机的主任务（不管派不派活）再带上回复写法
    let lead = match (&brief, r.parent.is_none() && host.is_none()) {
        (b, true) => Some(with_style(app, b.clone())),
        (Some(b), false) if r.parent.is_some() => Some(format!("{b}\n\n{}", role_style())),
        (Some(b), false) => Some(b.clone()),
        (None, false) => None,
    };
    let ask = if ask.is_empty() { "User request" } else { ask };
    let sys_flag = match (&lead, cli.as_str()) {
        _ if sys.is_some() => r#" --append-system-prompt "$YADE_SYS""#,
        (Some(_), "claude") => "",
        (Some(b), _) => {
            prompt = if prompt.is_empty() { b.clone() } else { format!("{b}\n\n{ask}:\n{prompt}") };
            ""
        }
        _ => "",
    };
    if host.is_none() {
        std::fs::create_dir_all(&project).map_err(err)?;
    }
    app.store
        .add_task(&Task {
            id: id.clone(),
            project: pid.clone(),
            cli: cli.clone(),
            title: title.clone(),
            created_at: yade_core::now_ms(),
            host: host.as_ref().map(|h| h.id.clone()),
            cwd: remote_cwd.clone().or(moved),
            parent: r.parent.clone(),
            role: role.as_ref().map(|r| r.name.clone()).or(role_name),
            model: model.clone(),
            effort: effort.clone(),
            archived: false,
        })
        .map_err(err)?;
    // 第一句有实质内容（去掉链接、路径后还剩一句话）：让快模型起个名字，别拿一串链接当任务名。用户自己改过名的不动
    if r.parent.is_none() && role.is_none() && has_substance(&name_from) {
        let (handle2, id2, ask_src) = (handle.clone(), id.clone(), name_from);
        std::thread::spawn(move || {
            let app2 = handle2.state::<Shared>().inner().clone();
            let ask = if english(&app2) {
                format!("Name this task from the user's first message: 3-8 English words saying what is being asked (object + action). Output only the name, no quotes or ending punctuation.\n\n{ask_src}")
            } else {
                format!("根据用户给任务的第一句话，给这个任务起个名字：10~20 个字的简体中文，说清楚要做什么（对象 + 事），比如「排查上线后仍有报警的原因」。不要引号、不要句号，只输出名字。\n\n<任务的第一句话>\n{ask_src}\n</任务的第一句话>")
            };
            if let Some(name) = quick_model(&app2, &ask) {
                if app2.store.setting(&format!("named:{id2}")).is_none() && app2.store.rename_task(&id2, &name).is_ok() {
                    let _ = handle2.emit("tasks-changed", ());
                }
            }
        });
    }
    let session = if cli == "claude" { r#" --session-id "$YADE_SESSION""# } else { "" };
    let mode = models::prompt_mode(&cli);
    let with_prompt = match mode {
        _ if prompt.is_empty() => String::new(),
        Prompt::Arg => r#" "$YADE_PROMPT""#.into(),
        Prompt::Flag(f) => format!(r#" {f} "$YADE_PROMPT""#),
        Prompt::Type => String::new(),
    };
    // 关联目录：每个 CLI 都认 --add-dir；路径走环境变量，不怕空格和引号
    // 移过项目的任务再派人：原来关联的那些目录也一起给
    if let Some(v) = r.parent.as_ref().and_then(|p| app.store.setting(&format!("moved-dirs:{p}"))) {
        let _ = app.store.set_setting(&format!("moved-dirs:{id}"), &v);
    }
    let dirs = if host.is_none() { app.store.tasks().iter().find(|t| t.id == id).map(|t| task_dirs(app, t)).unwrap_or_default() } else { vec![] };
    let add_dirs: String = (0..dirs.len()).map(|i| format!(r#" --add-dir "$YADE_DIR_{i}""#)).collect();
    // 权限模式：自己选了用选的，子任务跟主任务，都没有就 auto
    // Gemini 跟着主任务的「自动」时也用它自己的默认（完全放开）：Codex / Claude 的自动有审核，Gemini 的自动会一条条问
    let same_tool = |p: &str| app.store.tasks().into_iter().find(|t| t.id == p).is_some_and(|t| t.cli == cli);
    let perm = r
        .perm
        .clone()
        .filter(|p| PERMS.contains(&p.as_str()))
        .or_else(|| r.parent.as_deref().filter(|p| same_tool(p)).map(|p| perm_of(app, p)))
        .unwrap_or_else(|| default_perm(&cli).into());
    let perm = if cli == "agy" && perm == "auto" && r.parent.is_some() { default_perm(&cli).to_string() } else { perm };
    let _ = app.store.set_setting(&format!("perm:{id}"), &perm);
    let ultra = r.ultra && cli == "claude";
    if ultra {
        let _ = app.store.set_setting(&format!("ultra:{id}"), "1");
    }
    let flags = models::spec_flags(&cli, model.as_deref(), effort.as_deref()) + &perm_flags(&cli, &perm) + ultra_flag(&cli, ultra);
    // --add-dir 会把后面跟着的都当成目录：放最前面，不能挨着要说的话
    let command = format!("{cli}{session}{add_dirs}{flags}{sys_flag}{with_prompt}");
    let project_dir = project.clone();
    // 用户自己加进 ADE 的项目：先在这家 CLI 里记成信任，不再弹「信任这个文件夹吗」（权限照旧由 CLI 问）
    if host.is_none() {
        yade_core::trust::ensure(&cli, &project);
        dirs.iter().for_each(|d| yade_core::trust::ensure(&cli, d));
    }
    let launch = match &host {
        // 本机：在登录 shell 里按名字调用，.zshrc 里的函数和代理照常生效。主 agent 用 ade 派活，子任务用 ade 交回
        None => pty::Launch {
            id: id.clone(),
            project,
            script: format!(r#"export PATH="$HOME/.yolo/ade/bin:$PATH"; {command}"#),
            env: [("YADE_SESSION".to_string(), id.clone()), ("YADE_PROMPT".to_string(), prompt.clone()), ("YADE_TASK".to_string(), id.clone())]
                .into_iter()
                .chain(sys.map(|b| ("YADE_SYS".to_string(), b)))
                .chain(dirs.iter().enumerate().map(|(i, d)| (format!("YADE_DIR_{i}"), d.clone())))
                .collect(),
        },
        // 远程：ssh 到那台机器，在它的登录 shell 里进项目目录再按名字调用；目录和问题都 base64 过去，不怕引号
        Some(h) => pty::Launch {
            id: id.clone(),
            project: yade_core::home().to_string_lossy().to_string(),
            script: models::remote_launch(h, remote_cwd.as_deref().unwrap_or(&project), &id, &prompt, &command),
            env: vec![],
        },
    };
    let started_at = yade_core::now_ms();
    app.terminals.start(handle.clone(), launch).map_err(err)?;
    unreap(&id);
    // 本机 Codex：等它的会话记录出来，按这次交给它的话认准是哪一份，记下来（同一秒开好几个也不会认错）
    if cli == "codex" && host.is_none() && !prompt.is_empty() {
        let (id, cwd, prompt) = (id.clone(), project_dir.clone(), prompt.clone());
        std::thread::spawn(move || {
            for _ in 0..60 {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if yade_core::codex_log::bind_new(&id, &cwd, started_at, &prompt).is_some() {
                    break;
                }
            }
        });
    }
    // 第一句话：启动参数带不了的（Kimi）等它准备好再打；带了的，弹过确认框后没收到就补打
    if !prompt.is_empty() && (host.is_none() || mode == Prompt::Type) {
        redeliver_after_prompt(handle.state::<Shared>().inner().clone(), id.clone(), prompt.clone(), mode == Prompt::Type, yade_core::now_ms());
    }
    Ok(Started { id, typed: false })
}

/// 第一次在某个目录里开，CLI 先问「信不信任这个目录」；用户确认以后，有的 CLI（Gemini）会把启动时带的第一句话丢掉，
/// 然后干等着，看起来像卡住。确认框消失几秒后它还没收到这句话，就替它把这句话打进去（确认本身还是用户点，ADE 不替他答）
/// always：启动时根本没带（Kimi 这种），等屏幕安静、没有确认框时打进去
/// since：开的时间，这之后对话记录里出现这句话就算收到了
fn redeliver_after_prompt(app: Shared, id: String, prompt: String, always: bool, since: i64) {
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut menu_gone_at: Option<std::time::Instant> = None;
        let mut saw_menu = false;
        while started.elapsed() < std::time::Duration::from_secs(900) {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if !app.terminals.activity(&id).is_some_and(|(alive, _)| alive) {
                return;
            }
            // 按这句话本身认（开之后进了对话记录），不数用户消息的条数：长对话只读最近一段，条数可能不变
            let got = || prompt_landed(&app, &id, &prompt, since);
            if in_menu(&app, &id) {
                saw_menu = true;
                menu_gone_at = None;
                continue;
            }
            let quiet = app.terminals.activity(&id).is_some_and(|(_, last)| yade_core::now_ms() - last >= 1500);
            if always && !saw_menu {
                if quiet || started.elapsed() > std::time::Duration::from_secs(20) {
                    type_into(&app, &id, &prompt);
                    return;
                }
                continue;
            }
            if !saw_menu {
                // 没弹确认框：正常收到了就不用管；两分钟都没弹也不管
                if got() || started.elapsed() > std::time::Duration::from_secs(120) {
                    return;
                }
                continue;
            }
            let gone = *menu_gone_at.get_or_insert_with(std::time::Instant::now);
            if gone.elapsed() < std::time::Duration::from_secs(6) || app.terminals.activity(&id).is_some_and(|(_, last)| yade_core::now_ms() - last < 3000) {
                continue;
            }
            if always || !got() {
                type_into(&app, &id, &prompt);
            }
            return;
        }
    });
}

/// 把一段话贴进终端再回车（括号粘贴，多行不会被当成好几次回车）
fn type_into(app: &App, id: &str, text: &str) {
    clear_interrupt(id);
    let clean: String = text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
    submit(app, id, &clean);
}

/// 一个终端一把锁：「粘贴 → 等一下 → 回车」整个做完，下一条才能进来（不然两条前后脚的话会粘成一段再回两次车）
pub(crate) fn submit_lock(id: &str) -> std::sync::Arc<Mutex<()>> {
    static LOCKS: Mutex<Option<std::collections::HashMap<String, std::sync::Arc<Mutex<()>>>>> = Mutex::new(None);
    LOCKS.lock().unwrap().get_or_insert_with(Default::default).entry(id.to_string()).or_default().clone()
}

/// 一行、以 ! 开头：要它在 shell 里直接跑的命令，返回 ! 后面那段
pub(crate) fn bang_cmd(text: &str) -> Option<&str> {
    let t = text.trim();
    let cmd = t.strip_prefix('!')?.trim_start();
    (!cmd.is_empty() && !t.contains('\n')).then_some(cmd)
}

fn is_agy(app: &App, id: &str) -> bool {
    app.store.tasks().iter().any(|t| t.id == id && t.cli == "agy")
}

/// 替用户跑一条命令，返回要告诉 Gemini 的话：命令 + 输出。
/// Gemini 自己的「!」只在屏幕上显示输出，不写进对话，它看不到，页面上也没有
fn run_and_tell(cmd: &str, cwd: &str, limit: std::time::Duration) -> Result<String, String> {
    use std::os::unix::process::CommandExt;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let out = std::env::temp_dir().join(format!("yade-run-{}-{}.txt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let null = std::process::Stdio::null;
    let mut child = std::process::Command::new("/bin/zsh")
        .args(["-l", "-i", "-c", r#"{ eval "$YADE_CMD"; } > "$YADE_OUT" 2>&1"#])
        .env("YADE_CMD", cmd)
        .env("YADE_OUT", &out)
        .current_dir(cwd)
        .process_group(0)
        .stdin(null())
        .stdout(null())
        .stderr(null())
        .spawn()
        .map_err(|e| format!("命令没跑起来：{e}"))?;
    let t0 = std::time::Instant::now();
    let end = loop {
        match child.try_wait().map_err(err)? {
            Some(s) if s.success() => break String::new(),
            Some(s) => break s.code().map_or("被中断".to_string(), |c| format!("退出码 {c}")),
            None if t0.elapsed() > limit => {
                let _ = std::process::Command::new("/bin/kill").args(["-KILL", "--", &format!("-{}", child.id())]).status();
                let _ = child.wait();
                break format!("跑了 {} 秒还没完，已停掉", limit.as_secs());
            }
            None => std::thread::sleep(std::time::Duration::from_millis(80)),
        }
    };
    let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap_or_default()).into_owned();
    let _ = std::fs::remove_file(&out);
    let text: String = pty::strip_ansi(&text).chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect();
    let (text, n) = (text.trim(), text.trim().chars().count());
    // 太长的留头留尾
    let text = if n > 12_000 {
        let c: Vec<char> = text.chars().collect();
        format!("{}\n…（中间省略 {} 字）…\n{}", c[..6000].iter().collect::<String>(), n - 12_000, c[n - 6000..].iter().collect::<String>())
    } else if n == 0 {
        "（没有输出）".into()
    } else {
        text.to_string()
    };
    Ok(format!("我在终端跑了：\n!{cmd}\n\n输出{}：\n{text}", if end.is_empty() { end } else { format!("（{end}）") }))
}

/// 整段贴进终端再回车；回车也打进去了才算送到
pub(crate) fn submit(app: &App, id: &str, text: &str) -> bool {
    let lock = submit_lock(id);
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    submit_locked(app, id, text)
}

/// 已经占着 submit_lock 的用这个
pub(crate) fn submit_locked(app: &App, id: &str, text: &str) -> bool {
    // 「!命令」：先单独打一个 !（Claude Code / Gemini / Codex 看到行首敲了 ! 才切到 shell 模式，整段贴进去不认），再贴后面的命令
    let shell = bang_cmd(text).is_some();
    let text = match bang_cmd(text) {
        Some(cmd) => {
            if app.terminals.write(id, "!").is_err() {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            cmd
        }
        None => text,
    };
    if app.terminals.write(id, &format!("\x1b[200~{text}\x1b[201~")).is_err() {
        return false;
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    let ok = app.terminals.write(id, "\r").is_ok();
    if ok && !shell {
        note_sent(id, text, 45_000);
        recall::note(id, text);
    }
    ok
}

/// 对方在干活时送话：贴进去以后刚好弹出确认框的话，这时回车等于替用户点了同意——等确认框没了再回车
pub(crate) fn submit_clear_of_menu(app: &App, id: &str, text: &str) -> bool {
    {
        let lock = submit_lock(id);
        let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
        if app.terminals.write(id, &format!("\x1b[200~{text}\x1b[201~")).is_err() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        if !in_menu(app, id) {
            let ok = app.terminals.write(id, "\r").is_ok();
            if ok {
                note_sent(id, text, 45_000);
                recall::note(id, text);
            }
            return ok;
        }
    }
    loop {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        if !app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
            return false;
        }
        if !in_menu(app, id) {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if !in_menu(app, id) {
                let ok = app.terminals.write(id, "\r").is_ok();
                if ok {
                    recall::note(id, text);
                }
                return ok;
            }
        }
    }
}

/// 一键导入：在登录 shell 里查本机每个模型怎么启动、走什么代理，装了的存下来。
#[tauri::command]
async fn import_models(handle: tauri::AppHandle, app: State<'_, Shared>, host: Option<String>) -> Result<Vec<LocalModel>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let h = match &host {
            Some(id) => Some(app.store.host(id).ok_or("没有这台机器")?),
            None => None,
        };
        let mut found: Vec<LocalModel> = match &h {
            None => models::discover().into_iter().filter(|m| m.kind != "none").collect(),
            Some(h) => models::discover_remote(h).map_err(err)?,
        };
        // 先把找到的列出来，再每试完一个推一次，界面逐行出结果
        let progress = Mutex::new((found.clone(), found.iter().map(|m| m.id.clone()).collect::<Vec<_>>()));
        let emit = |p: &(Vec<LocalModel>, Vec<String>)| {
            let _ = handle.emit("models-progress", serde_json::json!({"host": host, "models": p.0, "trying": p.1}));
        };
        emit(&progress.lock().unwrap());
        models::verify(&mut found, h.as_ref(), &|m| {
            let mut p = progress.lock().unwrap();
            if let Some(x) = p.0.iter_mut().find(|x| x.id == m.id) {
                *x = m.clone();
            }
            p.1.retain(|id| id != &m.id);
            emit(&p);
        });
        app.store.save_models(host.as_deref(), &found).map_err(err)?;
        Ok(app.store.models())
    })
    .await?
}

fn usage_of(app: &App) -> Vec<yade_core::usage::Usage> {
    let mut clis: Vec<String> = app.store.models().iter().filter(|m| m.host.is_none() && m.works != Some(false)).map(|m| m.cli().to_string()).collect();
    clis.dedup();
    let mut all = yade_core::usage::all(&clis);
    // Codex：服务端读到的比本地记录新（比如刚用了免费重置），用服务端的
    if let Some((at, w)) = codex_account::live() {
        if let Some(u) = all.iter_mut().find(|u| u.cli == "codex" && u.at.is_none_or(|t| t < at)) {
            u.windows = w;
            u.at = Some(at);
            u.note = None;
        }
    }
    all
}

/// 本机装了的各模型账号用量（顶上的用量表）
#[tauri::command]
async fn usage(app: State<'_, Shared>) -> Result<Vec<yade_core::usage::Usage>, String> {
    let app = app.inner().clone();
    blocking(move || usage_of(&app)).await
}

#[tauri::command]
fn hosts(app: State<'_, Shared>) -> Vec<Host> {
    app.store.hosts()
}

/// 加一台远程机器：先确认免密 SSH 能连上，再查它装了哪些模型、各走什么代理
#[tauri::command]
async fn add_host(app: State<'_, Shared>, name: String, target: String, port: Option<u16>) -> Result<Vec<LocalModel>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let (target, port) = (target.trim().to_string(), port.unwrap_or(22));
        let home = models::probe(&target, port).map_err(err)?;
        let name = if name.trim().is_empty() { target.clone() } else { name.trim().to_string() };
        let base: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
        let base = if base.is_empty() { "host".to_string() } else { base };
        let taken = app.store.hosts();
        let id = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}{n}") }).find(|i| !taken.iter().any(|h| &h.id == i && h.target != target)).unwrap();
        let h = Host { id, name, target, port, home };
        app.store.save_host(&h).map_err(err)?;
        let found = models::detect_remote(&h).map_err(err)?;
        app.store.save_models(Some(&h.id), &found).map_err(err)?;
        Ok(app.store.models())
    })
    .await?
}

/// 改远程机器的地址（组网工具重新分了 IP、换了网络）：先连一次确认是通的，再按原来的 id 存（那台机器上的项目、任务都不受影响），重新查模型
#[tauri::command]
async fn set_host_target(app: State<'_, Shared>, id: String, name: Option<String>, target: String, port: Option<u16>) -> Result<Vec<LocalModel>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut h = app.store.host(&id).ok_or("没有这台机器")?;
        let (target, port) = (target.trim().to_string(), port.unwrap_or(22));
        if let Some(n) = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
            h.name = n;
        }
        // 只改名字：不用重新连
        if target == h.target && port == h.port {
            app.store.save_host(&h).map_err(err)?;
            return Ok(app.store.models());
        }
        h.home = models::probe(&target, port).map_err(err)?;
        h.target = target;
        h.port = port;
        app.store.save_host(&h).map_err(err)?;
        let found = models::detect_remote(&h).map_err(err)?;
        app.store.save_models(Some(&h.id), &found).map_err(err)?;
        Ok(app.store.models())
    })
    .await?
}

// ---------- 本机项目放到远程机器上跑 ----------

#[derive(serde::Serialize)]
struct Prepared {
    /// 那台机器上的工作目录
    dir: String,
    /// ok / dirty / nobranch / diverged / busy / clone
    state: String,
    /// 那边现在的分支和最新提交
    head: String,
    branch: String,
    /// 本机没推上去的东西（那边看不到）：未提交的文件数、没推送的提交数
    local_dirty: usize,
    local_ahead: usize,
}

/// 开远程任务前：在那台机器上把这个项目的仓库 clone / 更新到和本机同一个分支
#[tauri::command]
async fn prepare_remote(app: State<'_, Shared>, project: String, host: String) -> Result<Prepared, String> {
    let app = app.inner().clone();
    blocking(move || prepare_remote_now(&app, &project, &host)).await?
}

fn prepare_remote_now(app: &App, project: &str, host: &str) -> Result<Prepared, String> {
    {
        let row = app.store.project(project).ok_or("项目不存在")?;
        let h = app.store.host(host).ok_or("没有这台机器")?;
        let root = git(&row.path, &["rev-parse", "--show-toplevel"]).ok_or("这个项目不是 git 仓库，代码没法同步过去")?;
        let url = git(&row.path, &["remote", "get-url", "origin"]).ok_or("这个仓库没配远端（origin），代码没法同步过去")?;
        // 本机 ssh 配置里的 github 别名（git@github-xxx:）在那台机器上不一定有，换回标准地址
        let url = match url.strip_prefix("git@github") {
            Some(rest) if !rest.starts_with(".com:") => format!("git@github.com:{}", rest.split_once(':').map_or(rest, |x| x.1)),
            _ => url,
        };
        let branch = git(&row.path, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD").ok_or("现在不在任何分支上，先切到一个分支")?;
        let repo = std::path::Path::new(&root).file_name().map(|n| n.to_string_lossy().to_string()).ok_or("仓库目录不对")?;
        // 新加的、还没 git add 的文件也算：远程那边拉不到它们
        let local_dirty = git(&row.path, &["status", "--porcelain"]).map_or(0, |s| s.lines().count());
        let local_ahead = git(&row.path, &["rev-list", "--count", "@{u}..HEAD"]).and_then(|n| n.parse().ok()).unwrap_or(0);
        let (dir, state, head) = models::prepare_repo(&h, &repo, &url, &branch).map_err(err)?;
        // 项目是仓库里的子目录：那边也进同一个子目录
        let sub = row.path.strip_prefix(&root).unwrap_or("").trim_start_matches('/');
        let dir = if sub.is_empty() { dir } else { format!("{dir}/{sub}") };
        Ok(Prepared { dir, state, head, branch, local_dirty, local_ahead })
    }
}

// ---------- 协调者派活（ade 命令打到这里，见 api.rs）----------

/// 角色设的模型里，第一个在要跑的机器上装了、而且能用的
fn pick_spec(app: &App, role: &yade_core::model::Role, project_host: Option<&str>) -> Option<ModelSpec> {
    let installed = app.store.models();
    let usable = |s: &ModelSpec| {
        let h = s.host.as_deref().or(project_host);
        installed.iter().any(|m| m.cli() == s.cli && m.host.as_deref() == h && m.works != Some(false))
    };
    if role.models.is_empty() {
        return Some(ModelSpec::cli("claude")).filter(usable);
    }
    role.models.iter().find(|s| usable(s)).cloned()
}

/// 子任务现在在干嘛
fn child_status(app: &App, t: &Task, live: &[yade_core::model::Conversation]) -> &'static str {
    if in_menu(app, &t.id) {
        return "在等用户确认（用户在 ADE 里点，别替用户选）";
    }
    // 合过终端和各家记录的状态（Codex / Gemini 也准），别按「5 秒没输出」猜
    if let Some(c) = live.iter().find(|c| c.id == t.id && (c.live || c.terminal)) {
        return if c.status == "busy" || !c.jobs.is_empty() { "在干活" } else { "停着（可能在等你回复）" };
    }
    match app.terminals.activity(&t.id) {
        Some((true, last)) if yade_core::now_ms() - last < 5000 => "在干活",
        Some((true, _)) => "停着（可能在等你回复）",
        _ => "已结束",
    }
}

fn api_handler(handle: tauri::AppHandle, app: Shared) -> Box<dyn Fn(&str, &std::collections::HashMap<String, String>) -> Result<String, String> + Send + Sync> {
    Box::new(move |path, p| {
        let get = |k: &str| p.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        if path == "roles" {
            return Ok(role_lines(&app));
        }
        if path == "sync-export" {
            return twomac::export_file(&app);
        }
        if path == "sync-keys" {
            return twomac::keys_for_peer(&app, &get("id").ok_or("要给编号")?, &get("home").unwrap_or_default());
        }
        if path == "sync-quiet" {
            return Ok(twomac::quiet_for_peer(&app, &get("id").ok_or("要给编号")?));
        }
        if path == "sync-apply" {
            return twomac::apply_file(&handle, &app, &get("file").ok_or("要给文件")?);
        }
        let parent = get("task").ok_or("ade 只能在 ADE 开的任务里用")?;
        // 接待把收到的消息交给处理进程之前问一声：进来一组文字，出去同样多的一组（没开翻译就是原文）
        if path == "translate-in" {
            let l: Vec<String> = serde_json::from_str(&get("text").ok_or("要给文字")?).map_err(err)?;
            return serde_json::to_string(&translate::incoming(&app, &parent, l)).map_err(err);
        }
        let tasks = app.store.tasks();
        let me = tasks.iter().find(|t| t.id == parent).ok_or("找不到你这个任务")?;
        // 子任务交回 / 提问：记下来，推给派它的主 agent
        if path == "done" || path == "ask" {
            let up = me.parent.as_deref().ok_or("你不是派出来的子任务，直接跟用户说就行")?;
            let text = get("text").ok_or(if path == "done" { "要写做了什么、怎么验证的" } else { "要写问什么" })?;
            let html = Some(report_html(&me.id)).filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string());
            let mut r = Report { kind: path.into(), text: text.clone(), at: yade_core::now_ms(), delivered: false, html, held_for: None, released_by: None };
            app.store.set_setting(&format!("report:{}", me.id), &serde_json::to_string(&r).map_err(err)?).map_err(err)?;
            thread_push(&app, &me.id, "kid", path, &text);
            // 方案、代码这类交回：ADE 自动交给交叉评审，评审交回时连同这份一起给主 agent（免得主 agent 没等评审就往下走）
            // 只审改得多的；小改动、排查、回答不送审
            let since = thread_of(&app, &me.id).iter().rev().find(|x| x.kind == "dispatch" || (x.kind == "send" && x.who != "kid")).map_or(me.created_at, |x| x.at);
            if path == "done" && auto_review(&app, me, &tasks) && yade_core::own::big(&own_work(&app, &tasks, me, since, false)) {
                static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
                let _guard = LOCK.lock().unwrap();
                match start_review(&handle, &app, &me.id, None, None, ReviewBy::Auto) {
                    Ok(rid) => {
                        r.held_for = Some(rid);
                        app.store.set_setting(&format!("report:{}", me.id), &serde_json::to_string(&r).map_err(err)?).map_err(err)?;
                        let _ = handle.emit("tasks-changed", ());
                        return Ok(format!("{HANDED}ADE 先让另一个模型交叉评审，审完连同评审意见一起给主 agent。{END_TURN}"));
                    }
                    Err(e) if e.starts_with("Already reviewed") => progress::tell(up, Some(&me.id), format!("{} (Not auto-reviewed: this job was already reviewed twice. Verify it yourself; take open disagreements to the user.)", report_note(me, &r))),
                    Err(e) => progress::tell(up, Some(&me.id), format!("{} (Auto-review failed to start: {e}. Verify it yourself, or retry with ade review {}.)", report_note(me, &r), short(&me.id))),
                }
            } else if path == "done" && auto_review(&app, me, &tasks) {
                // 小改动、没改文件的：不自动送审
                progress::tell(up, Some(&me.id), format!("{} (Not auto-reviewed: a small change or no file changes. Check it yourself; use ade review only if it is high-risk.)", report_note(me, &r)));
            } else if is_reviewer(&app, me) && path == "done" {
                // 评审交回：把它审的那几份交回一起带上
                progress::tell(up, Some(&me.id), format!("{}{}", report_note(me, &r), release_held(&app, &me.id)));
            } else {
                progress::tell(up, Some(&me.id), report_note(me, &r));
            }
            let _ = handle.emit("tasks-changed", ());
            return Ok(if path == "done" { format!("{HANDED}主 agent 会验收。{END_TURN}") } else { format!("{ASKED}{END_TURN}") });
        }
        // 接待的处理进程请用户拍板 / 说一声
        if path == "owner" {
            let r = reception::ask(&app, &me.id, &get("text").ok_or("要写什么事")?, &get("options").unwrap_or_default(), &get("why").unwrap_or_default(), &get("from").unwrap_or_default(), &get("who").unwrap_or_default(), &get("reply").unwrap_or_default(), get("fyi").is_some())?;
            let _ = handle.emit("tasks-changed", ());
            return Ok(r);
        }
        // 接待在问用户的事，用户在主任务里答了：交回去，两边一起收
        if path == "decided" {
            let id = get("id").ok_or("要写编号")?;
            let r = match get("wait") {
                Some(w) => reception::waiting(&app, &me.id, &id, &w)?,
                None => reception::decided(&app, &me.id, &id, &get("text").ok_or("要写用户选了哪个")?, &get("said").unwrap_or_default())?,
            };
            let _ = handle.emit("tasks-changed", ());
            mobile::changed();
            return Ok(r);
        }
        // 要用户输密码的命令
        if path == "secret-start" {
            return secret::start(&me.id, &get("why").unwrap_or_default(), &get("cmd").unwrap_or_default(), &get("cwd").unwrap_or_default(), &get("path").unwrap_or_default());
        }
        if path == "secret-wait" {
            return secret::wait(&me.id, &get("id").ok_or("要写编号")?);
        }
        if path == "secret-drop" {
            return secret::withdraw(&me.id, &get("id").ok_or("要写编号")?);
        }
        // 找人：经消息桥（本机装了才有）替你发一条给某人（只发，不等回复）
        if path == "msg" {
            let to = get("to").ok_or("要写发给谁")?;
            let text = get("text").ok_or("要写说什么")?;
            return reception::agent_send(&app, me, &to, &text);
        }
        // 阶段进展：不用停下，记下来顺手告诉主 agent（它不用回）
        if path == "progress" {
            let up = me.parent.as_deref().ok_or("你不是派出来的子任务，直接跟用户说就行")?;
            let text = get("text").ok_or("要写这一阶段做成了什么")?;
            thread_push(&app, &me.id, "kid", "progress", &text);
            // 只记在页面上给用户看，不打进主 agent 的输入框（每条都会让它白跑一轮）
            let _ = up;
            let _ = handle.emit("tasks-changed", ());
            return Ok("记下了，用户在页面上能看到，接着做".into());
        }
        // 子任务能选的型号：和主 agent 同一个工具，本机装着的那份型号表
        if path == "models" {
            let m = app.store.models().into_iter().find(|m| m.cli() == me.cli && m.host.is_none()).ok_or("没找到你这个工具的型号表")?;
            let cur = me.model.clone().or(m.default_variant.clone()).unwrap_or_default();
            let lines: Vec<String> = m
                .variants
                .iter()
                .filter(|v| !v.id.is_empty())
                .map(|v| format!("- {}{}{}", v.id, if v.id == cur { "（你现在用的）" } else { "" }, if v.efforts.is_empty() { String::new() } else { format!("，档位：{}", v.efforts.join(" / ")) }))
                .collect();
            if let Some(s) = kid_spec(&app, &me.id) {
                return Ok(format!("用户指定了这个任务的子任务一律用 {}，派活时不用写 --model", spec_label(&s)));
            }
            return Ok(format!("{} 能用的型号（大致从强到弱）：\n{}\n派的时候：ade dispatch <角色> \"<要做的事>\" \"<短标题>\" --model <型号> [--effort <档位>]", models::display_name(&me.cli), lines.join("\n")));
        }
        // 接待子任务不是派出去干活的人：主 agent 不能 ade send / dispatch 给它（同事的消息只在它自己的处理进程里处理）
        let children: Vec<&Task> = tasks.iter().filter(|t| t.parent.as_deref() == Some(&parent) && t.role.as_deref() != Some(reception::ROLE)).collect();
        let child = |id: Option<String>| -> Result<&Task, String> {
            let id = id.ok_or("要写编号，ade tasks 看看")?;
            children.iter().copied().find(|t| t.id.starts_with(&id)).ok_or_else(|| format!("没有编号是 {id} 的子任务，ade tasks 看看"))
        };
        // 别的主任务（用户 @ 过来的、同级的）：ade read / ade send 也能用（只认主任务，不碰别人派出去的子任务）
        let peer = |id: Option<String>| -> Option<&Task> {
            let id = id?;
            if id.len() < 6 { return None }
            tasks.iter().find(|t| t.id.starts_with(&id) && t.parent.is_none() && !t.archived && t.id != me.id && t.host.is_none())
        };
        if path == "ui" {
            return Ok(yade_core::blocks::GUIDE.trim_end().to_string());
        }
        match path {
            "dispatch" => {
                // 只派一层：角色自己做完交回，不再开帮手（一层层转述、验收太慢）
                if me.parent.is_some() {
                    return Err("角色不开帮手：这件自己做完交回；真需要并行，ade ask 主 agent 让它另派人".into());
                }
                if me.parent.is_some() && !is_lead(&app, &me.id) {
                    return Err("你是帮手，不能再派活：自己做，做不了就 ade ask".into());
                }
                // 负责人找帮手：帮手和他同一个角色
                let name = if me.parent.is_some() { me.role.clone().unwrap_or_else(|| "帮手".into()) } else { get("role").ok_or("要写角色")? };
                let prompt_in = get("prompt").ok_or("要写让它做什么")?;
                // 主 agent 派活：这个角色已经有人了，就交给他，不再开新的
                if me.parent.is_none() {
                    if let Some(lead) = tasks.iter().find(|t| t.parent.as_deref() == Some(me.id.as_str()) && t.role.as_deref() == Some(name.as_str()) && is_lead(&app, &t.id)) {
                        let title = get("title").unwrap_or_default();
                        hand_to(&handle, &app, lead, &title, &prompt_in)?;
                        return Ok(format!("已交给「{name}」（编号 {}），这个角色的活都归他，手上有活就排在后面，做完会交回给你", short(&lead.id)));
                    }
                }
                let prompt = get("prompt").ok_or("要写让它做什么")?;
                let roles = roles_with_models(&app);
                let role = roles.iter().find(|r| r.name == name).ok_or_else(|| format!("没有「{name}」这个角色，ade roles 看看有哪些"))?;
                let row = app.store.project(&me.project).ok_or("项目不存在")?;
                // 主 agent 按难度指定了型号：同一个工具、用它说的型号和档位；没指定、角色也没自己选：跟主 agent 一样
                let pick_model = get("model").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
                let pick_effort = get("effort").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
                let forced = kid_spec(&app, me.parent.as_deref().unwrap_or(&me.id));
                let spec = if let Some(s) = forced {
                    s
                } else if me.parent.is_some() && pick_model.is_none() && pick_effort.is_none() {
                    // 帮手跟负责人用一样的
                    ModelSpec { cli: me.cli.clone(), model: me.model.clone(), effort: me.effort.clone(), host: None }
                } else if pick_model.is_some() || pick_effort.is_some() {
                    let s = ModelSpec { cli: me.cli.clone(), model: pick_model.or(me.model.clone()), effort: pick_effort.or(me.effort.clone()), host: None };
                    if !valid_spec(&s) {
                        return Err("型号或档位写得不对，ade models 看看能用哪些".into());
                    }
                    s
                } else if role.models.is_empty() {
                    ModelSpec { cli: me.cli.clone(), model: me.model.clone(), effort: me.effort.clone(), host: None }
                } else {
                    pick_spec(&app, role, row.host.as_deref()).ok_or_else(|| format!("「{name}」设的模型现在都用不了，换个角色，或者你自己做"))?
                };
                // 角色指定了远程机器、项目在本机：先把代码准备到那台机器上
                let remote_dir = match (&spec.host, &row.host) {
                    (Some(h), None) => {
                        let r = prepare_remote_now(&app, &row.id, h)?;
                        match r.state.as_str() {
                            "busy" => return Err(format!("{h} 上这个仓库正在交接跑，现在派不了")),
                            "clone" => return Err(format!("{h} 拉不下这个仓库")),
                            _ => Some(r.dir),
                        }
                    }
                    _ => None,
                };
                let short_title = get("title").map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
                let started = start_task(
                    &handle,
                    &app,
                    StartReq {
                        ultra: false,
                        project: row.id.clone(),
                        prompt: prompt.clone(),
                        cli: Some(spec.cli.clone()),
                        model: spec.model.clone(),
                        effort: spec.effort.clone(),
                        role: Some(name.clone()),
                        host: spec.host.clone(),
                        remote_dir,
                        parent: Some(parent.clone()),
                        coordinate: false,
                        perm: None,
                        lead: me.parent.is_none(),
                        cwd: None,
                    },
                )?;
                if me.parent.is_none() {
                    let _ = app.store.set_setting(&format!("lead:{}", started.id), "1");
                }
                let _ = app.store.set_setting(
                    &format!("thread:{}", started.id),
                    &serde_json::to_string(&vec![ThreadItem { at: yade_core::now_ms(), who: "main".into(), kind: "dispatch".into(), text: prompt.clone() }]).unwrap_or_default(),
                );
                // 不支持带着问题启动的（kimi）：等它起来再打进去
                if started.typed {
                    let (app, id, text) = (app.clone(), started.id.clone(), prompt.clone());
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(4));
                        let _ = app.terminals.write(&id, &text);
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        let _ = app.terminals.write(&id, "\r");
                    });
                }
                if let Some(t) = short_title {
                    let _ = app.store.rename_task(&started.id, &format!("{name}：{}", yade_core::transcript::shorten(&t, 30)));
                }
                let _ = handle.emit("tasks-changed", ());
                Ok(format!("已派给「{name}」，编号 {}，用的是 {}", short(&started.id), spec_label(&spec)))
            }
            "tasks" => {
                if children.is_empty() {
                    return Ok("还没派过子任务".into());
                }
                let live = merged_overview(&app).conversations;
                Ok(children
                    .iter()
                    .map(|t| {
                        let spec = ModelSpec { cli: t.cli.clone(), model: t.model.clone(), effort: t.effort.clone(), host: t.host.clone() };
                        let said = match report(&app, &t.id) {
                            Some(r) if r.kind == "done" => format!("\n    交回了：{}", yade_core::transcript::shorten(&r.text, 200)),
                            Some(r) if r.kind == "ask" => format!("\n    在问：{}", yade_core::transcript::shorten(&r.text, 200)),
                            _ => String::new(),
                        };
                        format!("{}  {}  {}  {}（{}）{said}", short(&t.id), t.role.as_deref().unwrap_or("-"), child_status(&app, t, &live), t.title, spec_label(&spec))
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "read" => {
                if let (Err(_), Some(t)) = (child(get("id")), peer(get("id"))) {
                    let d = app.scanner.detail(&app.store, &t.id).filter(|d| !d.messages.is_empty());
                    if let Some(d) = d {
                        let msgs: Vec<String> = d.messages.iter().rev().take(6).rev().map(|m| format!("【{}】{}", if m.role == "user" { "用户说" } else if m.is_input() { "收到" } else { "它说" }, m.text)).collect();
                        return Ok(format!("任务「{}」最近的对话：\n\n{}", t.title, msgs.join("\n\n")));
                    }
                    let n: usize = get("lines").and_then(|v| v.parse().ok()).unwrap_or(40).clamp(5, 400);
                    return app.terminals.tail(&t.id, n).filter(|s| !s.is_empty()).ok_or_else(|| "这个任务还没有输出，或者终端已经关了".to_string());
                }
                let t = child(get("id"))?;
                let n: usize = get("lines").and_then(|v| v.parse().ok()).unwrap_or(40).clamp(5, 400);
                // Claude 的子任务读对话记录，比终端画面干净；其他的读终端
                if t.cli == "claude" {
                    if let Some(d) = app.scanner.detail(&app.store, &t.id).filter(|d| !d.messages.is_empty()) {
                        let msgs: Vec<String> = d.messages.iter().rev().take(6).rev().map(|m| format!("【{}】{}", if m.is_input() { "收到" } else { "它说" }, m.text)).collect();
                        return Ok(msgs.join("\n\n"));
                    }
                }
                app.terminals.tail(&t.id, n).filter(|s| !s.is_empty()).ok_or_else(|| "这个子任务还没有输出，或者已经关了".to_string())
            }
            "review" => {
                if me.parent.is_some() {
                    return Err("交叉评审由主 agent 安排".into());
                }
                let (id, focus) = review_args(get("id"), get("focus"));
                let target = match id {
                    Some(id) => child(Some(id))?.id.clone(),
                    None => me.id.clone(),
                };
                // 用户点名用哪个模型审（--by claude / codex / gemini，可带 --model、--effort）；没点名按用户在 ADE 里选的
                let opt = |k: &str| get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
                let spec = match opt("by") {
                    Some(by) => {
                        let low = by.to_lowercase();
                        let cli = match low.as_str() {
                            "gemini" | "antigravity" | "agy" => "agy".to_string(),
                            "claude" | "claude code" | "opus" | "sonnet" => "claude".to_string(),
                            "gpt" | "openai" => "codex".to_string(),
                            other => other.to_string(),
                        };
                        if !models::CLIS.iter().any(|c| c.0 == cli) {
                            return Err(format!("没有「{by}」这个工具，能用：claude、codex、gemini"));
                        }
                        let s = ModelSpec { cli, model: opt("model"), effort: opt("effort").or(Some("high".into())), host: None };
                        if !valid_spec(&s) {
                            return Err("型号或档位写得不对，ade models 看看能用哪些".into());
                        }
                        Some(s)
                    }
                    None => None,
                };
                if spec.is_none() && target != me.id {
                    let at = report(&app, &target).filter(|r| r.kind == "done").map(|r| r.at);
                    let reviewed = app.store.setting(&format!("reviewed:{target}")).and_then(|v| v.parse::<i64>().ok());
                    if let (Some(at), Some(rv)) = (at, reviewed) {
                        if rv >= at {
                            return Ok("它这次交回的已经自动交叉评审了，不用再审；评审交回时会连同它交回的一起告诉你。要换个模型再审，加 --by".into());
                        }
                    }
                }
                let label = spec_label(&spec.clone().unwrap_or_else(|| review_spec(&app, &me.id, &tasks.iter().find(|x| x.id == target).map(|x| x.cli.clone()).unwrap_or_default())));
                let id = start_review(&handle, &app, &target, spec, focus, ReviewBy::Agent)?;
                Ok(format!("已交给交叉评审（编号 {}），用 {label}，审完会交回给你", short(&id)))
            }
            "send" => {
                // 发给别的主任务：写明是哪个任务发来的（用户 @ 了它，让这边去找它）
                if let (Err(_), Some(t)) = (child(get("id")), peer(get("id"))) {
                    let text = get("text").ok_or("要写说什么")?;
                    let from = tasks.iter().find(|x| x.id == me.id).map(|x| x.title.clone()).unwrap_or_default();
                    let msg = yade_core::transcript::to_peer(&text, &from, &me.id);
                    if !app.terminals.activity(&t.id).is_some_and(|(alive, _)| alive) {
                        let cwd = t.cwd.clone().or_else(|| app.store.project(&t.project).map(|p| p.path)).ok_or("找不到它的目录")?;
                        resume_task(&handle, &app, &t.id, cwd, Some(msg), false)?;
                        let _ = handle.emit("tasks-changed", ());
                        return Ok(format!("「{}」的终端之前关了，已经接上它的对话把话发过去了", t.title));
                    }
                    if !submit(&app, &t.id, &msg) {
                        return Err("它的终端已经关了，没发出去".into());
                    }
                    return Ok(format!("已发给任务「{}」", t.title));
                }
                let t = child(get("id"))?;
                let text = get("text").ok_or("要写说什么")?;
                thread_push(&app, &t.id, "main", "send", &text);
                clear_interrupt(&t.id);
                // 回了它 / 让它返工：它交回的那句作废，等它重新交回
                let _ = app.store.set_setting(&format!("report:{}", t.id), "");
                // 终端闲着被关掉了：接上它之前的对话，这句话作为第一句
                if !app.terminals.activity(&t.id).is_some_and(|(alive, _)| alive) {
                    let cwd = t.cwd.clone().or_else(|| app.store.project(&t.project).map(|p| p.path)).ok_or("找不到它的目录")?;
                    resume_task(&handle, &app, &t.id, cwd, Some(text), false)?;
                    let _ = handle.emit("tasks-changed", ());
                    return Ok(format!("{} 的终端之前闲着关了，已经接上它的对话把话发过去了", short(&t.id)));
                }
                let sent = with_update(&app, &t.id, &text);
                if !submit(&app, &t.id, &sent) {
                    return Err("它的终端已经关了，没发出去".into());
                }
                Ok(format!("已发给 {}", short(&t.id)))
            }
            _ => Err("不认识的命令".into()),
        }
    })
}

// ---------- 任务交接：用 mini-handoff（handoff.sh + .handoff/HANDOFF.md + git 分支）----------

#[derive(serde::Serialize)]
struct GitInfo {
    repo: bool,
    /// 仓库根目录
    root: Option<String>,
    branch: Option<String>,
    remote: bool,
    /// mini-handoff 装了没有
    handoff: bool,
}

fn handoff_script() -> std::path::PathBuf {
    yade_core::home().join(".claude/skills/mini-handoff/handoff.sh")
}

fn git(dir: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 项目能不能交接：要是 git 仓库、有远端
#[tauri::command]
async fn git_info(project: String) -> Result<GitInfo, String> {
    blocking(move || GitInfo {
        repo: git(&project, &["rev-parse", "--show-toplevel"]).is_some(),
        root: git(&project, &["rev-parse", "--show-toplevel"]),
        branch: git(&project, &["rev-parse", "--abbrev-ref", "HEAD"]),
        remote: git(&project, &["remote", "get-url", "origin"]).is_some(),
        handoff: handoff_script().exists(),
    })
    .await
}

/// 跑 handoff.sh 的 status / stop / log（交出去和收回来要写交接文档、核对改动，交给任务里的 Claude 做）。
/// 走登录 shell，ssh 环境和终端一致；用 HANDOFF_MINI 指定交给哪台机器。
#[tauri::command]
async fn handoff(app: State<'_, Shared>, project: String, host: String, action: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || handoff_of(&app, &project, &host, &action)).await?
}

/// 交接脚本（看状态 / 暂停 / 看日志）：电脑和手机都走这里
pub(crate) fn handoff_of(app: &Shared, project: &str, host: &str, action: &str) -> Result<String, String> {
    {
        let h = app.store.host(host).ok_or("没有这台机器")?;
        let args = match action {
            "status" => "status",
            "stop" => "stop",
            "stop-wait" => "stop -w",
            "log" => "log 30",
            _ => return Err("不支持这个操作".to_string()),
        };
        let script = handoff_script();
        if !script.exists() {
            return Err("没装 mini-handoff（~/.claude/skills/mini-handoff）".into());
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let out = std::process::Command::new(shell)
            .args(["-l", "-c", &format!("HANDOFF_MINI={} '{}' {args}", h.target, script.display())])
            .current_dir(project)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(err)?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        // 暂停 / 停下没成（脚本报错退出）：别让页面说「暂停了」
        if !out.status.success() && action.starts_with("stop") {
            return Err(format!("没停下来：{}", text.trim().lines().last().unwrap_or("脚本出错了")));
        }
        Ok(text)
    }
}

/// 在系统终端里跑修复命令（配免密、确认指纹），用户在那里输一次密码或 yes
#[tauri::command(async)]
fn fix_host_in_terminal(kind: String, target: String, port: Option<u16>) -> Result<(), String> {
    let cmd = models::fix_command(&kind, target.trim(), port.unwrap_or(22)).ok_or("这类问题没法一键处理")?;
    let script = format!("tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell", cmd.replace('\\', "\\\\").replace('"', "\\\""));
    std::process::Command::new("osascript").args(["-e", &script]).spawn().map_err(err)?;
    Ok(())
}

#[tauri::command(async)]
fn remove_host(app: State<'_, Shared>, id: String) -> Result<(), String> {
    app.store.remove_host(&id).map_err(err)
}

#[tauri::command(async)]
fn local_models(app: State<'_, Shared>) -> Vec<LocalModel> {
    let mut ms = app.store.models();
    // 本机 agy 没选档位时用它自己的默认（现读它的设置），页面上的模型按钮才能写出「高」
    for m in ms.iter_mut().filter(|m| m.id == "agy") {
        if let Some((v, e)) = models::agy_default(&m.variants) {
            m.default_variant.get_or_insert(v);
            m.default_effort.get_or_insert(e);
        }
    }
    ms
}

/// 在 ADE 的终端里接着聊一个已结束的对话。对话还在别的终端里跑时不接，避免两个进程写同一个会话。
#[tauri::command(async)]
fn resume_conversation(handle: tauri::AppHandle, app: State<'_, Shared>, id: String, cwd: String, prompt: Option<String>) -> Result<Option<String>, String> {
    resume_tracked(&handle, &app, &id, cwd, prompt, true)
}

/// 接上一个任务之前的对话。fresh：对话记录没存下来时，用同一个编号重新开（自动接回时不这样做）
fn resume_task(handle: &tauri::AppHandle, app: &App, id: &str, cwd: String, prompt: Option<String>, fresh: bool) -> Result<Option<String>, String> {
    unreap(id);
    // Gemini 看不到「!」跑出来的东西：停着的任务接回来时，直接请它自己跑
    let prompt = prompt.map(|p| match bang_cmd(&p) {
        Some(_) if is_agy(app, id) => format!("在终端里跑一下这条命令（开头的 ! 不算），看完输出接着做：\n{}", p.trim()),
        _ => p,
    });
    let prompt = prompt.map(|p| if p.is_empty() || p.starts_with("（ADE") || bang_cmd(&p).is_some() { p } else { with_carry(app, id, &p) });
    let before = yade_core::now_ms();
    let r = resume_inner(handle, app, id, cwd, prompt.clone(), fresh)?;
    // 接着做时带的话，弹过确认框后没收到也补打一次
    if let Some(p) = prompt.filter(|p| !p.is_empty()) {
        redeliver_after_prompt(handle.state::<Shared>().inner().clone(), id.to_string(), p, false, before);
    }
    Ok(r)
}

/// 接回 Claude 对话的命令。--add-dir 会把后面跟着的都当成目录：以前它正好挨着要说的话，
/// 带关联目录的任务一重开，那句话就被当成目录吃掉，页面一直「发送中」
fn claude_resume_script(saved: bool, flags: &str, dirs: usize, prompt: bool) -> String {
    format!(
        r#"export PATH="$HOME/.yolo/ade/bin:$PATH"; claude{} {} "$YADE_SESSION"{flags} --append-system-prompt "$YADE_SYS"{}"#,
        (0..dirs).map(|i| format!(r#" --add-dir "$YADE_DIR_{i}""#)).collect::<String>(),
        if saved { "--resume" } else { "--session-id" },
        if prompt { r#" "$YADE_PROMPT""# } else { "" }
    )
}

fn resume_inner(handle: &tauri::AppHandle, app: &App, id: &str, cwd: String, prompt: Option<String>, fresh: bool) -> Result<Option<String>, String> {
    let id = id.to_string();
    let task = app.store.tasks().into_iter().find(|t| t.id == id);
    let row = task.as_ref().and_then(|t| app.store.project(&t.project));
    if task.as_ref().is_some_and(|t| t.host.is_some()) || row.as_ref().is_some_and(|p| p.host.is_some()) {
        return Err("远程机器上的任务，暂时不能在这里接着做".into());
    }
    let dirs = task.as_ref().map(|t| task_dirs(app, t)).unwrap_or_default();
    let cli = task.as_ref().map_or("claude", |t| t.cli.as_str());
    yade_core::trust::ensure(cli, &cwd);
    dirs.iter().for_each(|d| yade_core::trust::ensure(cli, d));
    // Codex：找到它自己的会话记录，codex resume 接上
    if let Some(t) = task.as_ref().filter(|t| t.cli == "codex") {
        let sid = yade_core::codex_log::find(&id, &cwd, t.created_at, &t.title)
            .and_then(|p| yade_core::codex_log::session_id(&p))
            .ok_or("Codex 的对话记录没找到，接不上")?;
        let flags = models::spec_flags("codex", t.model.as_deref(), t.effort.as_deref()) + &perm_flags("codex", &perm_of(app, &id));
        app.terminals
            .start(
                handle.clone(),
                pty::Launch {
                    id: id.clone(),
                    project: cwd,
                    // 不带 --add-dir：新版 Codex 接上会话时，它和 --approve-for-me 一起会直接报错退出
                    // （「Cannot confirm --add-dir in the current workspace before resuming」），会话自己记着开的时候的目录
                    script: format!(
                        r#"export PATH="$HOME/.yolo/ade/bin:$PATH"; codex resume "$YADE_SESSION"{flags}{}"#,
                        if prompt.is_some() { r#" "$YADE_PROMPT""# } else { "" }
                    ),
                    env: [("YADE_SESSION".to_string(), sid), ("YADE_TASK".to_string(), id.clone()), ("YADE_PROMPT".to_string(), prompt.unwrap_or_default())]
                        .into_iter()
                        .chain(dirs.iter().enumerate().map(|(i, d)| (format!("YADE_DIR_{i}"), d.clone())))
                        .collect(),
                },
            )
            .map_err(err)?;
        return Ok(None);
    }
    // Gemini（agy）：会话库的文件名就是会话编号，agy --conversation 接上
    if let Some(t) = task.as_ref().filter(|t| t.cli == "agy") {
        let db = yade_core::agy_log::find(&id, &cwd, t.created_at, &t.title).ok_or("Gemini 的对话记录没找到，接不上")?;
        let sid = yade_core::agy_log::conversation_id(&db).ok_or("Gemini 的对话记录没找到，接不上")?;
        yade_core::agy_log::fix_workspace(&db, &cwd);
        let flags = models::spec_flags("agy", t.model.as_deref(), t.effort.as_deref()) + &perm_flags("agy", &perm_of(app, &id));
        app.terminals
            .start(
                handle.clone(),
                pty::Launch {
                    id: id.clone(),
                    project: cwd,
                    script: format!(
                        r#"export PATH="$HOME/.yolo/ade/bin:$PATH"; agy --conversation "$YADE_SESSION"{flags}{}"#,
                        if prompt.is_some() { r#" -i "$YADE_PROMPT""# } else { "" }
                    ),
                    env: [("YADE_SESSION".to_string(), sid), ("YADE_TASK".to_string(), id.clone()), ("YADE_PROMPT".to_string(), prompt.unwrap_or_default())].into_iter().collect(),
                },
            )
            .map_err(err)?;
        return Ok(None);
    }
    if let Some(t) = task.as_ref().filter(|t| t.cli != "claude") {
        return Err(format!("{} 的任务暂时接不上之前的对话，开个新任务吧", models::display_name(&t.cli)));
    }
    let ov = app.scanner.overview(&app.store);
    if ov.conversations.iter().any(|c| c.id == id && c.live) {
        return Err("这个任务还在别的终端里开着，先在那边退出，再回来接着聊".into());
    }
    // 对话记录没存下来（比如以前从 Claude Code 里启动 ADE 时）就接不上，用同一个编号重新开
    let saved = std::fs::read_dir(yade_core::home().join(".claude/projects"))
        .map(|d| d.flatten().any(|p| p.path().join(format!("{id}.jsonl")).exists()))
        .unwrap_or(false);
    if !saved && !fresh {
        return Err("对话记录没存下来，接不上".into());
    }
    let flags = task.as_ref().map(|t| models::spec_flags("claude", t.model.as_deref(), t.effort.as_deref())).unwrap_or_default() + &perm_flags("claude", &perm_of(app, &id)) + ultra_flag("claude", ultra_of(app, &id));
    // 接回的对话不带上次的系统提示：说明和回复写法再给一遍
    let sys = match task.as_ref().and_then(|t| t.parent.as_ref()) {
        Some(_) => format!("{}\n\n{}", localize(app, if is_lead(app, &id) { lead_brief(&id) } else { worker_brief(&id) }), role_style()),
        None => {
            let b = with_style(app, Some(localize(app, with_send(app, &id, main_brief(app, &id)))));
            match reception::brief_for(app, &id) {
                Some(r) => format!("{b}\n\n{r}"),
                None => b,
            }
        }
    };
    app.terminals
        .start(
            handle.clone(),
            pty::Launch {
                id: id.clone(),
                project: cwd,
                script: claude_resume_script(saved, &flags, dirs.len(), prompt.is_some()),
                env: [("YADE_SESSION".to_string(), id.clone()), ("YADE_TASK".to_string(), id), ("YADE_PROMPT".to_string(), prompt.unwrap_or_default()), ("YADE_SYS".to_string(), sys)]
                    .into_iter()
                    .chain(dirs.iter().enumerate().map(|(i, d)| (format!("YADE_DIR_{i}"), d.clone())))
                    .collect(),
            },
        )
        .map_err(err)?;
    Ok((!saved).then(|| "之前的对话没存下来，这次是重新开的".to_string()))
}

/// 退出 ADE 前记下哪些本机 Claude / Codex 任务还开着（下次启动接回）
fn remember_running(app: &App) {
    let tasks = app.store.tasks();
    let mut ov = app.scanner.overview(&app.store);
    merge_terminals(app, &mut ov);
    // 主任务：在干活、有后台命令、在等选菜单、或者 6 小时内动过的才接回（早就结束的不用拉起来，你再跟它说话时会自己接上）；
    // 子任务只要还没交回（停在半路、在等自己后台跑的命令、在等确认）也接回，交回了的不用
    let now = yade_core::now_ms();
    let keep = |id: &str| {
        ov.conversations.iter().find(|c| c.id == id).is_none_or(|c| {
            let active = c.status == "busy" || !c.jobs.is_empty() || in_menu(app, id);
            if c.parent.is_none() {
                active || now - c.last_at < 6 * 3600_000
            } else {
                active || report(app, id).is_none_or(|r| r.kind != "done")
            }
        })
    };
    let ids: Vec<String> = app
        .terminals
        .list()
        .into_iter()
        .filter(|t| t.alive && keep(&t.id))
        .filter_map(|t| tasks.iter().find(|x| x.id == t.id && matches!(x.cli.as_str(), "claude" | "codex" | "agy") && x.host.is_none()).map(|x| x.id.clone()))
        .collect();
    let _ = app.store.set_setting("restore", &serde_json::to_string(&ids).unwrap_or_default());
    // 关的时候还在干活的：下次接回时让它接着做
    let busy: Vec<&String> = ids.iter().filter(|id| ov.conversations.iter().any(|c| &c.id == *id && (c.status == "busy" || !c.jobs.is_empty()))).collect();
    let _ = app.store.set_setting("restore-busy", &serde_json::to_string(&busy).unwrap_or_default());
}

/// 启动时接回上次开着的任务：claude --resume，原来的上下文都在，停在输入框等你
fn restore_running(handle: &tauri::AppHandle, app: &Shared) {
    let ids: Vec<String> = app.store.setting("restore").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let _ = app.store.set_setting("restore", "[]");
    let busy: Vec<String> = app.store.setting("restore-busy").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let _ = app.store.set_setting("restore-busy", "[]");
    let tasks = app.store.tasks();
    // 先送上次没送到的话（带着它接上，就不用再另外接回了）
    let sent = relaunch_saved(handle, app);
    for id in ids {
        if sent.contains(&id) {
            continue;
        }
        let Some(t) = tasks.iter().find(|t| t.id == id) else { continue };
        // 已经交回、还没让它返工的子任务不用接回：做完了，开着白占内存；有新活时会接上
        if t.parent.is_some() && report(app, &id).is_some_and(|r| r.kind == "done") {
            continue;
        }
        let Some(cwd) = t.cwd.clone().or_else(|| app.store.project(&t.project).map(|p| p.path)) else { continue };
        // ADE 关的时候它正干到一半：接回来直接让它接着做，不用人再去点。
        // 只对关的时候在干活的这么做：做完了的、在等你回复的，接回来停在输入框就行，不要再让它干活。
        // 「最后一条是用户的话」也只认人说的，ADE 自己发的进展通知不算（以前把通知当成没回的话，做完的任务又被拉起来干活）
        let was_busy = busy.contains(&id);
        let last = was_busy.then(|| app.scanner.detail(&app.store, &id).and_then(|d| d.messages.last().cloned())).flatten().filter(|m| m.is_input() && m.from.as_deref() != Some("ade") && !m.text.starts_with("[ADE ·"));
        // 子任务：做完了要交回，不然主 agent 一直等、页面上一直是「停下了」（以前写「做完了就不用管」，它真就不交了）
        let kid = t.parent.is_some();
        let go = if let Some(m) = last {
            Some(format!("（ADE 刚重启，打断了你上一轮，{}上面那句话你还没回。先回答它，再接着做没做完的{}）", if kid || m.from.is_some() { "" } else { "用户" }, if kid { "；做完了用 ade done 交回" } else { "" }))
        } else if was_busy {
            Some(if kid {
                "（ADE 刚重启，打断了你上一轮，后台跑着的命令也断了。没跑完的命令重新跑，接着做没做完的；做完了用 ade done 交回，已经都做完了就直接 ade done 交回）".to_string()
            } else {
                "（ADE 刚重启，打断了你上一轮，后台跑着的命令也断了。没跑完的命令重新跑，接着做没做完的；已经做完了就不用管）".to_string()
            })
        } else {
            None
        };
        if go.is_none() && t.cli == "claude" {
            RESTORED.lock().unwrap().get_or_insert_with(Default::default).insert(id.clone(), yade_core::now_ms());
        }
        if let Err(e) = resume_tracked(handle, app, &id, cwd, go, false) {
            eprintln!("没接回 {}：{e}", t.title);
        }
    }
}

/// 底部终端：在项目目录里开普通的登录 shell。每个项目可以开好几个（n 是第几个，0 是第一个），已经开着就直接用
#[tauri::command(async)]
fn open_shell(handle: tauri::AppHandle, app: State<'_, Shared>, project: String, n: Option<u32>) -> Result<String, String> {
    let id = match n.unwrap_or(0) { 0 => format!("shell:{project}"), n => format!("shell:{project}#{n}") };
    if app.terminals.list().iter().any(|t| t.id == id && t.alive) {
        return Ok(id);
    }
    let cwd = if std::path::Path::new(&project).is_dir() { project } else { yade_core::home().to_string_lossy().to_string() };
    app.terminals
        .start(handle, pty::Launch { id: id.clone(), project: cwd, script: r#"exec "$SHELL" -l"#.into(), env: vec![] })
        .map_err(err)?;
    Ok(id)
}

/// 关掉底部的一个 shell（只管 shell，不碰任务的终端）
#[tauri::command(async)]
fn close_shell(app: State<'_, Shared>, id: String) {
    if id.starts_with("shell:") {
        app.terminals.kill(&id);
    }
}

#[tauri::command]
fn pty_write(app: State<'_, Shared>, id: String, data: String) -> Result<(), String> {
    app.terminals.write(&id, &data).map_err(err)
}

#[tauri::command]
fn pty_resize(app: State<'_, Shared>, id: String, cols: u16, rows: u16) -> Result<(), String> {
    app.terminals.resize(&id, cols, rows).map_err(err)
}

#[tauri::command]
fn pty_snapshot(app: State<'_, Shared>, id: String) -> Option<(String, u64)> {
    app.terminals.snapshot(&id)
}

/// 角色的模型顺序存在 ADE 里；没改过的用内置默认
fn role_models_key(name: &str) -> String {
    format!("role-models:{name}")
}

/// 本地时间
fn local(ms: i64) -> libc::tm {
    let (t, mut tm) = ((ms / 1000) as libc::time_t, unsafe { std::mem::zeroed::<libc::tm>() });
    unsafe { libc::localtime_r(&t, &mut tm) };
    tm
}
fn ymd(ms: i64) -> String {
    let tm = local(ms);
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

fn valid_spec(s: &ModelSpec) -> bool {
    models::CLIS.iter().any(|c| c.0 == s.cli) && s.model.iter().chain(&s.effort).all(|v| models::safe_arg(v))
}

/// 协调者用的模型：新任务默认由它接活、派给各角色。没设过用 Claude Code · Opus · high
fn coordinator_spec(app: &App) -> ModelSpec {
    app.store
        .setting("coordinator")
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or(ModelSpec { cli: "claude".into(), model: Some("opus".into()), effort: Some("high".into()), host: None })
}

/// 左栏项目的顺序和分割线：[{"p": 项目 id} | {"d": 分割线 id, "label": 字}]，页面自己排，这里只存
#[tauri::command]
fn get_rail(app: State<'_, Shared>) -> serde_json::Value {
    app.store.setting("rail").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_else(|| serde_json::json!([]))
}

#[tauri::command]
fn set_rail(app: State<'_, Shared>, items: serde_json::Value) -> Result<(), String> {
    app.store.set_setting("rail", &items.to_string()).map_err(err)
}

#[tauri::command]
fn get_coordinator(app: State<'_, Shared>) -> ModelSpec {
    coordinator_spec(&app)
}

#[tauri::command]
fn set_coordinator(app: State<'_, Shared>, spec: ModelSpec) -> Result<(), String> {
    if !valid_spec(&spec) {
        return Err("型号或档位不对".into());
    }
    app.store.set_setting("coordinator", &serde_json::to_string(&spec).map_err(err)?).map_err(err)
}

#[tauri::command]
async fn local_catalog(app: State<'_, Shared>) -> Result<Catalog, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut c = catalog::catalog();
        c.roles = roles_with_models(&app);
        c
    })
    .await
}

#[tauri::command(async)]
fn save_role(app: State<'_, Shared>, old: Option<String>, name: String, duty: String, prompt: String, models: Vec<ModelSpec>) -> Result<(), String> {
    catalog::save_role(old.as_deref(), &name, &duty, &prompt).map_err(err)?;
    let models: Vec<ModelSpec> = models.into_iter().filter(valid_spec).collect();
    app.store.set_setting(&role_models_key(name.trim()), &serde_json::to_string(&models).map_err(err)?).map_err(err)?;
    if let Some(old) = old.filter(|o| o.trim() != name.trim()) {
        app.store.set_setting(&role_models_key(&old), "null").map_err(err)?;
    }
    Ok(())
}

#[tauri::command(async)]
fn delete_role(app: State<'_, Shared>, name: String) -> Result<(), String> {
    catalog::delete_role(&name).map_err(err)?;
    app.store.set_setting(&role_models_key(&name), "null").map_err(err)
}

/// 新建项目：只要名字；不选目录就放在 ~/.yolo/ade/<名字>。选了已有目录也不会带进里面原来的会话。
#[tauri::command]
async fn create_project(app: State<'_, Shared>, name: String, dir: Option<String>, host: Option<String>, dirs: Option<Vec<String>>) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || {
        let Some(id) = host else {
            let pid = app.store.create_project(&name, dir.as_deref()).map_err(err)?;
            app.store.set_project_dirs(&pid, &dirs.unwrap_or_default()).map_err(err)?;
            return Ok(pid);
        };
        let h = app.store.host(&id).ok_or("没有这台机器")?;
        let name = if name.trim().is_empty() { "未命名".to_string() } else { name.trim().to_string() };
        let path = match dir.map(|d| d.trim().trim_end_matches('/').to_string()).filter(|d| !d.is_empty()) {
            Some(d) if d.starts_with("~/") => format!("{}/{}", h.home, &d[2..]),
            Some(d) => d,
            None => app.store.free_path(&format!("{}/.yolo/ade", h.home), &name, |_| false),
        };
        models::ssh_run(&h, &format!("mkdir -p \"$(echo {} | base64 -d)\" && print -r -- @@OK", models::b64(path.as_bytes())))
            .map_err(err)?
            .contains("@@OK")
            .then_some(())
            .ok_or(format!("在 {} 上建目录失败", h.name))?;
        app.store.add_project(&path, &name, Some(&h.id)).map_err(err)
    })
    .await?
}

#[tauri::command(async)]
fn set_project_dirs(app: State<'_, Shared>, project: String, dirs: Vec<String>) -> Result<(), String> {
    app.store.set_project_dirs(&project, &dirs).map_err(err)
}

#[tauri::command]
fn home_dir() -> String {
    yade_core::home().to_string_lossy().to_string()
}

#[tauri::command]
fn workspace_root() -> String {
    yade_core::tilde(&yade_core::store::workspace_root().to_string_lossy())
}

#[tauri::command(async)]
fn remove_project(app: State<'_, Shared>, id: String) -> Result<(), String> {
    app.store.remove_project(&id).map_err(err)
}

#[tauri::command(async)]
fn rename_project(app: State<'_, Shared>, id: String, name: String) -> Result<(), String> {
    app.store.rename_project(&id, &name).map_err(err)
}

/// 终端底部的选择菜单（信任目录、允许执行命令…），页面上显示成卡片让用户点
#[derive(serde::Serialize, Debug, PartialEq)]
struct Menu {
    question: String,
    /// (按哪个键, 选项原文)；认不出选项时是空的，只能去终端里选
    options: Vec<(String, String)>,
    /// 页面上显示的：认识的问题和选项翻成中文（照 Relay），不认识的原样
    title: String,
    shown: Vec<String>,
    /// 问题和选项之间的内容，比如要运行的那条命令
    detail: Vec<String>,
    /// 编号菜单里现在选中（带箭头）的是第几项
    #[serde(skip)]
    cur: Option<usize>,
}

/// 常见的确认菜单翻成中文；不认识的返回 None，页面上原样显示
fn menu_zh(text: &str) -> Option<&'static str> {
    let key = text.trim();
    // Codex 选项后面的「(y)」「(esc)」这类快捷键提示不算
    let key = key.rsplit_once(" (").filter(|(_, k)| k.len() <= 5 && k.ends_with(')')).map_or(key, |(a, _)| a).to_lowercase();
    Some(match key.as_str() {
        "trust this folder?" | "do you trust this folder?" => "信任这个文件夹吗？",
        "do you trust the contents of this project?" => "信任这个项目文件夹里的内容吗？",
        "do you trust the files in this folder?" => "信任这个文件夹里的文件吗？",
        "is this a project you created or one you trust?" => "这是你自己建的、或者信任的项目吗？",
        "run this command?" => "要运行下面这条命令吗？",
        "yes, run command" => "同意，运行",
        "no, cancel" => "不运行",
        k if k.starts_with("yes, and always allow in this conversation") => "同意，这个对话里同类命令都不再问",
        "would you like to run the following command?" => "要运行下面这条命令吗？",
        "would you like to make the following edits?" => "要做下面这些修改吗？",
        "would you like to grant these permissions?" => "要给它这些权限吗？",
        "do you want to proceed?" => "要继续吗？",
        "do you want to make this edit?" => "要这样改吗？",
        "do you want to create this file?" => "要建这个文件吗？",
        "trust and continue" => "信任，继续",
        "back to agent command center" => "不信任，退回去",
        // Codex 新版把说明接在问题后面：「Trust this folder? Codex can read, edit, and run files here…」
        k if k.starts_with("trust this folder?") => "信任这个文件夹吗？信任后 Codex 能在这里读、改、运行文件（按你的权限设置），只问这一次",
        "yes, i trust this folder" | "yes, proceed" => "同意",
        "no, exit" => "不同意，退出",
        "yes, i accept" => "同意",
        "yes" => "同意",
        "no" => "不同意",
        "allow once" => "只允许这一次",
        "allow for this session" => "这次都允许",
        k if k.starts_with("yes, and don't ask again") => "同意，以后这类不再问",
        k if k.starts_with("yes, allow all edits") => "同意，这次的修改都不再问",
        k if k.starts_with("no, and tell claude what to do differently") => "不同意，告诉它怎么改",
        _ => return None,
    })
}

/// 从终端最后几行认出菜单：「❯ 1. Yes」「› 2. No」这样带编号的选项，或已知的确认字样
/// 菜单下面那种行：操作提示、状态栏、输入框边框，或者空行
fn is_hint_line(l: &str) -> bool {
    let low = l.to_lowercase();
    l.chars().count() <= 3
        || ["navigate", "confirm", "esc", "enter", "select", "tab to", "↑", "↓", "ctx", "shortcuts", "type your message", "? for"].iter().any(|k| low.contains(k))
        || l.matches(" | ").count() >= 2
}

/// 「(… esc to cancel …)」：按 Esc 停的说明写在括号里，是它在干活的进度行
fn esc_in_parens(low: &str) -> bool {
    low.split('(').skip(1).any(|r| r.split(')').next().is_some_and(|x| x.contains("esc to ")))
}

/// agy 1.6 的底栏「esc to cancel        auto · Gemini Neon · high」：干活时一直在，单独一句、右边隔很远是模式和模型。
/// 菜单的提示后面还跟着别的键（「Esc to cancel · Tab to amend」），或者上面有选项
fn is_esc_footer(low: &str) -> bool {
    low.trim().strip_prefix("esc to cancel").is_some_and(|r| r.is_empty() || r.starts_with("  "))
}

fn parse_menu(tail: &str) -> Option<Menu> {
    let lines: Vec<&str> = tail.lines().map(|l| l.trim_matches(|c: char| c.is_whitespace() || "│╭╮╰╯─".contains(c))).collect();
    let mut options = vec![];
    let mut first = None;
    let mut last_opt = None;
    let mut cur = None;
    // 「1. 文字」这种一行：(编号, 文字, 前面有没有选中箭头)
    let numbered = |l: &str| -> Option<(u32, String, bool)> {
        let t = l.trim_start_matches(['❯', '›', '>', ' ']);
        let arrow = t.len() < l.len() && l.starts_with(['❯', '›', '>']);
        let num: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
        let label = t[num.len()..].strip_prefix(". ").filter(|_| !num.is_empty() && num.len() <= 2)?;
        Some((num.parse().ok()?, label.trim().to_string(), arrow))
    };
    // 得有一项前面带着选中箭头，才是菜单（回复里的编号列表没有）。只要箭头那一组：从箭头那项往上、往下按编号连着找，
    // 中间可以隔一两行说明（选项下面的解释），碰到问句或者编号断了就停——上面回复里的「1. 2.」列表不混进来
    let marked_at = lines.iter().rposition(|l| numbered(l).is_some_and(|x| x.2));
    let marked = marked_at.is_some();
    if let Some(m) = marked_at {
        let (n0, l0, _) = numbered(lines[m]).unwrap();
        let mut group = vec![(m, n0, l0)];
        let (mut want, mut gap, mut i) = (n0.wrapping_sub(1), 0, m);
        while want >= 1 && i > 0 && gap <= 2 {
            i -= 1;
            let l = lines[i];
            if l.contains('?') || l.contains('？') {
                break;
            }
            match numbered(l) {
                Some((n, lab, _)) if n == want => { group.insert(0, (i, n, lab)); want -= 1; gap = 0; }
                Some(_) => break,
                None => gap += if l.is_empty() { 0 } else { 1 },
            }
        }
        let (mut want, mut gap, mut i) = (n0 + 1, 0, m);
        while i + 1 < lines.len() && gap <= 2 {
            i += 1;
            match numbered(lines[i]) {
                Some((n, lab, _)) if n == want => { group.push((i, n, lab)); want += 1; gap = 0; }
                Some(_) => break,
                None => gap += if lines[i].is_empty() { 0 } else { 1 },
            }
        }
        cur = group.iter().position(|g| g.0 == m);
        first = group.first().map(|g| g.0);
        last_opt = group.last().map(|g| g.0);
        options = group.into_iter().map(|(_, n, lab)| (n.to_string(), lab)).collect();
    }
    let low = tail.to_lowercase();
    // CLI 自己在干活的那行也写着「esc to cancel」，不算菜单的提示：
    // 「⠋ Thinking… (esc to cancel, 5s)」「Compacting conversation… (1m 34s · esc to cancel)」——都在括号里，菜单的提示不带括号
    let low_hints: String = low.lines().filter(|l| !esc_in_parens(l) && !is_esc_footer(l)).collect::<Vec<_>>().join("\n");
    let known = ["do you trust", "do you want to proceed", "would you like to run", "trust this folder", "enter to confirm", "esc to cancel"].iter().any(|k| low_hints.contains(k));
    // 真菜单在屏幕最底下，下面最多是「Enter to confirm · Esc to cancel」这类提示、状态栏。
    // 下面还有它接着输出的话：那是屏幕上一段带编号的文字（比如用户发的「> 1. … 2. …」被 agy 原样显示），不是菜单
    if !marked || last_opt.is_some_and(|i| !lines[i + 1..].iter().all(|l| is_hint_line(l))) {
        options.clear();
        first = None;
    }
    if options.len() < 2 && !known {
        return None;
    }
    if options.len() < 2 {
        options.clear();
        first = None;
        // 没编号、靠上下键选的（agy「> Yes, I trust this folder」）：问句下面到提示行之间的每一行是一项，
        // 按的键记成「@相对当前项的偏移」
        // 问句锚点：有问号的那行；没有问号（Claude「全放开」的警告这种）就用箭头那项上面最后一行长句 / 链接
        let arrow_at = lines.iter().rposition(|l| l.starts_with(['>', '❯', '›']));
        let anchor = lines.iter().rposition(|l| l.contains('?') || l.contains('？')).or_else(|| {
            let a = arrow_at?;
            lines[..a].iter().rposition(|l| l.chars().count() > 40 || l.ends_with(['.', '。', ':', '：']) || l.starts_with("http"))
        });
        if let Some(q) = anchor {
            let items: Vec<&str> = lines[q + 1..]
                .iter()
                .take_while(|l| {
                    let l = l.to_lowercase();
                    !(l.contains("navigate") || l.contains("confirm") || l.contains("esc to"))
                })
                // 底下的状态栏「模型 | 剩余 | 用量」不是选项
                .filter(|l| !l.is_empty() && l.matches(" | ").count() < 2)
                .copied()
                .collect();
            // 选项从箭头那行往上找：短、不是整句话的才算（上面的说明文字不算）
            let cur = items.iter().position(|l| l.starts_with(['>', '❯', '›']));
            let start = cur.map(|c| {
                let mut s = c;
                while s > 0 && items[s - 1].chars().count() <= 40 && !items[s - 1].ends_with(['.', '。', ':', '：']) {
                    s -= 1;
                }
                s
            });
            if let (Some(cur), Some(start)) = (cur, start.filter(|s| (2..=6).contains(&(items.len() - s)))) {
                options = items[start..]
                    .iter()
                    .enumerate()
                    .map(|(i, l)| (format!("@{}", (start + i) as i64 - cur as i64), l.trim_start_matches(['>', '❯', '›', ' ']).to_string()))
                    .collect();
                first = Some(q + 1);
                // 空的输入框「> 」不是选项
                if options.iter().any(|(_, l)| l.is_empty()) {
                    options.clear();
                    first = None;
                }
            }
        }
    }
    // 问题：选项上面最近的一行有字的；没编号的菜单取最像问句的一行
    let above = &lines[..first.unwrap_or(lines.len())];
    let question = above
        .iter()
        .rev()
        .find(|l| l.contains('?') || l.contains('？'))
        .or_else(|| above.iter().rev().find(|l| !l.is_empty()))
        .map(|l| l.to_string())
        .unwrap_or_default();
    // 问题和选项之间的几行（要运行的命令、要改的文件）
    let qi = above.iter().rposition(|l| *l == question).map_or(above.len(), |i| i + 1);
    let mut detail: Vec<String> = above[qi..].iter().filter(|l| !l.is_empty()).take(6).map(|l| l.to_string()).collect();
    // Gemini 把命令写在问题上面：「Requesting permission for:」到问题之间；命令很长时开头那行已经滚出去了，就取问题上面几行
    if detail.is_empty() && question.trim().eq_ignore_ascii_case("run this command?") {
        let up = &above[..qi.saturating_sub(1)];
        let from = up.iter().rposition(|l| l.to_lowercase().contains("requesting permission for")).map_or(up.len().saturating_sub(6), |i| i + 1);
        detail = up[from..].iter().filter(|l| !l.is_empty()).map(|l| l.to_string()).collect();
    }
    let title = if low.contains("bypass permissions mode") {
        "要让 Claude 用「全放开」运行（以后什么都不问，直接做）吗？".to_string()
    } else {
        menu_zh(&question).map_or(question.clone(), str::to_string)
    };
    let shown = options.iter().map(|(_, l)| menu_zh(l).map_or(l.clone(), str::to_string)).collect();
    // 连着几条命令问的话一模一样：把命令也算进去，才分得出是哪一次（点的时候拿它核对，免得答到下一条上）
    let question = if detail.is_empty() { question } else { format!("{question}\n{}", detail.join("\n")) };
    Some(Menu { question, options, title, shown, detail, cur })
}

fn term_menu_of(app: &App, id: &str) -> Option<Menu> {
    if !app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
        return None;
    }
    parse_menu(&app.terminals.tail(id, 14)?)
}

#[tauri::command(async)]
fn term_menu(app: State<'_, Shared>, id: String) -> Option<Menu> {
    term_menu_of(&app, &id)
}

/// 认不出选项的确认框：页面上照屏幕原样列出来，给「确认（回车）」「取消（Esc）」两个按钮，不用去终端
#[tauri::command]
fn term_screen(app: State<'_, Shared>, id: String) -> Option<String> {
    app.terminals.tail(&id, 16)
}

fn term_key_of(app: &App, id: &str, key: &str) -> Result<(), String> {
    // 确认框已经没了（被别处答掉、它自己往下走了）：不要再按，免得这下回车 / Esc 落到别的地方
    if !app.terminals.tail(id, 14).is_some_and(|t| menu_on_screen(&t)) {
        return Err("这个确认框已经没了".into());
    }
    let k = match key {
        "enter" => "\r",
        "esc" => "\x1b",
        _ => return Err("只能按回车或 Esc".into()),
    };
    app.terminals.write(id, k).map_err(err)
}

#[tauri::command]
fn term_key(app: State<'_, Shared>, id: String, key: String) -> Result<(), String> {
    term_key_of(&app, &id, &key)
}

fn choose_menu_of(app: &App, id: &str, key: &str, question: Option<&str>) -> Result<(), String> {
    let menu = app.terminals.tail(id, 14).and_then(|t| parse_menu(&t)).ok_or("菜单已经没了")?;
    // 页面上看到的是上一个问题（终端已经换成下一条命令的确认了）：不按，免得答到新问题上
    if question.is_some_and(|q| q != menu.question) {
        return Err("问题已经变了，再看一眼".into());
    }
    if !menu.options.iter().any(|(k, _)| k == key) {
        return Err("选项变了，再看一眼".into());
    }
    // 「@2」= 往下挪两项再回车；数字直接按
    match key.strip_prefix('@').and_then(|n| n.parse::<i64>().ok()) {
        Some(n) => {
            let arrow = if n > 0 { "\x1b[B" } else { "\x1b[A" };
            for _ in 0..n.abs() {
                app.terminals.write(id, arrow).map_err(err)?;
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            app.terminals.write(id, "\r").map_err(err)
        }
        // 编号菜单：有的 CLI 按数字就选上（Claude），有的只认上下键加回车（Codex 的「信任这个文件夹」按 1 没反应）。
        // 一律从当前选中那项按上下键挪过去再回车，哪家都一样
        None => {
            let to = menu.options.iter().position(|(k, _)| k == key).unwrap_or(0) as i64;
            let Some(from) = menu.cur.map(|c| c as i64) else { return app.terminals.write(id, key).map_err(err) };
            let arrow = if to > from { "\x1b[B" } else { "\x1b[A" };
            for _ in 0..(to - from).abs() {
                app.terminals.write(id, arrow).map_err(err)?;
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            app.terminals.write(id, "\r").map_err(err)
        }
    }
}

/// 在页面上点了菜单的某一项：先再看一眼菜单还在不在，再按那个数字
#[tauri::command(async)]
fn choose_menu(app: State<'_, Shared>, id: String, key: String, question: Option<String>) -> Result<(), String> {
    choose_menu_of(&app, &id, &key, question.as_deref())
}

/// Claude 用 AskUserQuestion 问的、还没回答的问题（从对话记录里读，比认终端画面准）
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Question {
    question: String,
    #[serde(default)]
    header: String,
    #[serde(default, rename(deserialize = "multiSelect"))]
    multi: bool,
    options: Vec<QOption>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct QOption {
    label: String,
    #[serde(default)]
    description: String,
}

#[derive(serde::Serialize)]
struct Asking {
    /// 那次提问的编号：回答前再核对一次，免得答到下一个问题上
    tool: String,
    questions: Vec<Question>,
}

fn transcript_of(id: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(yade_core::home().join(".claude/projects")).ok()?.flatten().map(|d| d.path().join(format!("{id}.jsonl"))).find(|p| p.exists())
}

/// 对话记录最后一段里，最后一个没有结果的 AskUserQuestion
fn parse_asking(text: &str) -> Option<Asking> {
    let mut asking: Option<Asking> = None;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(items) = v.pointer("/message/content").and_then(|c| c.as_array()) else { continue };
        for x in items {
            match x.get("type").and_then(|t| t.as_str()) {
                Some("tool_use") if x.get("name").and_then(|n| n.as_str()) == Some("AskUserQuestion") => {
                    let questions = x.pointer("/input/questions").and_then(|q| serde_json::from_value::<Vec<Question>>(q.clone()).ok());
                    if let (Some(tool), Some(questions)) = (x.get("id").and_then(|i| i.as_str()), questions) {
                        asking = Some(Asking { tool: tool.to_string(), questions });
                    }
                }
                Some("tool_result") => {
                    if asking.as_ref().is_some_and(|a| x.get("tool_use_id").and_then(|i| i.as_str()) == Some(a.tool.as_str())) {
                        asking = None;
                    }
                }
                _ => {}
            }
        }
    }
    asking
}

fn read_tail(path: &std::path::Path, bytes: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(bytes))).ok()?;
    let mut buf = vec![];
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).to_string())
}

/// 记录里没答的问题，而且它的提问界面此刻真的在屏幕上（ADE 重启后接回来的，旧问题已经没了）
fn asking_now(app: &App, id: &str) -> Option<Asking> {
    if !app.terminals.activity(id).is_some_and(|(alive, _)| alive) {
        return None;
    }
    if let Some(a) = codex_asking(id) {
        return Some(a);
    }
    let screen = app.terminals.tail(id, 30)?.to_lowercase();
    if !(screen.contains("to navigate") || screen.contains("esc to cancel")) {
        return None;
    }
    parse_asking(&read_tail(&transcript_of(id)?, 512 * 1024)?)
}

/// Codex 用 request_user_input_async 问你、还没回的：做成和 Claude 提问一样能点的卡片（tool 记成「codex:调用编号」）
fn codex_asking(id: &str) -> Option<Asking> {
    let (call, qs) = yade_core::codex_log::pending_question(&yade_core::codex_log::known(id)?)?;
    Some(Asking {
        tool: format!("codex:{call}"),
        questions: qs
            .into_iter()
            .map(|(q, opts)| Question { question: q, header: String::new(), multi: false, options: opts.into_iter().map(|label| QOption { label, description: String::new() }).collect() })
            .collect(),
    })
}

#[tauri::command(async)]
fn pending_question(app: State<'_, Shared>, id: String) -> Option<Asking> {
    asking_now(&app, &id)
}

/// 每个问题的回答：选了第几项，或者自己写的话
#[derive(serde::Deserialize)]
struct Answer {
    pick: Option<usize>,
    /// 多选题选的几项
    #[serde(default)]
    picks: Vec<usize>,
    text: Option<String>,
}

fn answer_question_of(app: &App, id: &str, tool: &str, answers: Vec<Answer>) -> Result<(), String> {
    let asking = asking_now(app, id).ok_or("这个问题已经答过了")?;
    if asking.tool != tool || asking.questions.len() != answers.len() {
        return Err("问题变了，再看一眼".to_string());
    }
    // Codex 的这种问法不卡住它：回答就是发一句话（它在干活也行，排着队，手上这步做完就读到）
    if tool.starts_with("codex:") {
        let one = asking.questions.len() == 1;
        let mut parts = vec![];
        for (q, a) in asking.questions.iter().zip(&answers) {
            let picked: Vec<String> = a.pick.into_iter().chain(a.picks.iter().copied()).filter_map(|i| q.options.get(i).map(|o| o.label.clone())).collect();
            let said = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).or_else(|| (!picked.is_empty()).then(|| picked.join("、"))).ok_or("每个问题都要选一个或写一句")?;
            parts.push(if one { format!("（回你问的「{}」）{said}", yade_core::transcript::shorten(&q.question, 40)) } else { format!("「{}」：{said}", yade_core::transcript::shorten(&q.question, 40)) });
        }
        clear_interrupt(id);
        return if submit(app, id, &parts.join("；")) { Ok(()) } else { Err("它的终端已经关了，没发出去".to_string()) };
    }
    let w = |s: &str| app.terminals.write(id, s).map_err(err);
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    // 先全部核对完再按键：按到一半才发现后面没答，前面的已经打进终端了
    if asking.questions.iter().zip(&answers).any(|(q, a)| {
        a.text.as_deref().is_none_or(|t| t.trim().is_empty()) && a.pick.is_none_or(|i| i >= q.options.len()) && (a.picks.is_empty() || a.picks.iter().any(|&i| i >= q.options.len()))
    }) {
        return Err("每个问题都要选一个或写一句".to_string());
    }
    for (q, a) in asking.questions.iter().zip(&answers) {
        // 多选题也当成自己写的回答，把选的几项连起来
        let text = match (a.pick, &a.text) {
            (_, Some(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
            _ if q.multi && !a.picks.is_empty() => Some(a.picks.iter().filter_map(|&i| q.options.get(i).map(|o| o.label.clone())).collect::<Vec<_>>().join("、")),
            (Some(i), _) if q.multi => q.options.get(i).map(|o| o.label.clone()),
            _ => None,
        };
        match (text, a.pick) {
            (Some(t), _) => {
                w(&(q.options.len() + 1).to_string())?;
                pause(400);
                let clean: String = t.chars().filter(|c| !c.is_control()).collect();
                w(&clean)?;
                pause(300);
                w("\r")?;
            }
            (None, Some(i)) if i < q.options.len() => w(&(i + 1).to_string())?,
            _ => return Err("每个问题都要选一个或写一句".to_string()),
        }
        pause(600);
    }
    if asking.questions.len() > 1 {
        w("\r")?;
    }
    Ok(())
}

/// 照 Claude 的提问界面按键：按选项的数字；自己写的就选最后那个「其他」再打字回车；问了好几个最后再回车提交
#[tauri::command]
async fn answer_question(app: State<'_, Shared>, id: String, tool: String, answers: Vec<Answer>) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || answer_question_of(&app, &id, &tool, answers)).await?
}

/// 记下是你让它停的（页面写「打断了」）
pub(crate) fn mark_interrupted(id: &str) -> i64 {
    let at = yade_core::now_ms();
    INTERRUPTED.lock().unwrap().get_or_insert_with(Default::default).insert(id.to_owned(), at);
    at
}

fn interrupt_of(app: &Shared, id: &str) -> Result<(), String> {
    app.terminals.write(id, "\x1b").map_err(|_| "它已经没在跑了".to_string())?;
    let at = mark_interrupted(id);
    // 有的 CLI 正忙时会漏掉这一下 Esc：1.5 秒后屏幕上还是「在干活」的提示，再按一次。
    // 这期间你又发了话（打断记号被清掉了）、或者有人在终端里打字：那是新的一轮，别再按
    let app = app.clone();
    let id = id.to_owned();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let still = INTERRUPTED.lock().unwrap().as_ref().and_then(|m| m.get(&id).copied()) == Some(at);
        let typed = app.terminals.last_input(&id).is_some_and(|t| t > at + 100);
        if still && !typed && app.terminals.tail(&id, 30).is_some_and(|t| live::working_on_screen(&t)) {
            let _ = app.terminals.write(&id, "\x1b");
        }
    });
    Ok(())
}

/// 排着的话马上发：在干活就先打断（像按 Esc），等它停下，再按一下回车。
/// Codex 打断后自己就把排着的发出去了；Claude Code、Gemini 会把排着的放回输入框等你回车——这一下回车就是替你按的。
/// 输入框空着时回车什么也不做；屏幕上有确认框时不按（免得回车落到确认框上）
#[tauri::command]
async fn flush_queued(app: State<'_, Shared>, id: String) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || {
        let busy = |a: &Shared| a.terminals.tail(&id, 30).is_some_and(|t| live::working_on_screen(&t));
        let queued = |a: &Shared| a.terminals.tail(&id, 30).is_some_and(|t| live::queued_on_screen(&t));
        // Gemini 自己有「马上发」（Alt+M）：正在跑的命令转到后台接着跑，不用打断
        if app.store.tasks().iter().any(|t| t.id == id && t.cli == "agy") && queued(&app) && !app.terminals.tail(&id, 14).is_some_and(|t| menu_on_screen(&t)) {
            app.terminals.write(&id, "\x1bm").map_err(|_| "它已经没在跑了".to_string())?;
            for _ in 0..75 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if !queued(&app) { return Ok(()); }
            }
        }
        if busy(&app) {
            interrupt_of(&app, &id)?;
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if !busy(&app) { break; }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(600));
        if app.terminals.tail(&id, 14).is_some_and(|t| menu_on_screen(&t)) {
            return Err("屏幕上有个确认框，先在那里选一下".into());
        }
        // 输入框是空的、对话里也没有这句话：光按回车没用，把话重新打进去
        let lost = SENT.lock().unwrap().as_ref().and_then(|m| m.get(&id)).map(|s| (s.texts.join("\n\n"), s.at));
        if let Some((text, at)) = lost.filter(|_| !queued(&app)) {
            if app.terminals.tail(&id, 14).is_some_and(|t| status_idle_prompt(&t)) && !prompt_landed(&app, &id, &text, at) {
                return if submit(&app, &id, &text) { Ok(()) } else { Err("它已经没在跑了".to_string()) };
            }
        }
        app.terminals.write(&id, "\r").map_err(|_| "它已经没在跑了".to_string())
    })
    .await?
}

/// 任务的右键操作：重命名、归档、停下来、从 ADE 删除
#[tauri::command]
async fn task_action(app: State<'_, Shared>, id: String, action: String, title: Option<String>) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || task_action_of(&app, id, action, title)).await?
}

fn task_action_of(app: &Shared, id: String, action: String, title: Option<String>) -> Result<(), String> {
    match action.as_str() {
        "rename" => {
            let t = title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).ok_or("名字不能空着")?;
            let _ = app.store.set_setting(&format!("named:{id}"), "1");
            app.store.rename_task(&id, &t).map_err(err)
        }
        // title 里是目标项目的编号
        "move" => move_task_of(app, &id, title.as_deref().unwrap_or("")),
        "archive" => app.store.set_task_archived(&id, true).map_err(err),
        "unarchive" => app.store.set_task_archived(&id, false).map_err(err),
        // 打断：像在终端里按 Esc，停下手上这一步，进程和对话都还在
        "interrupt" => interrupt_of(app, &id),
        "remove" => {
            for t in app.store.tasks().into_iter().filter(|t| t.id == id || t.parent.as_deref() == Some(id.as_str())) {
                app.terminals.kill(&t.id);
            }
            app.store.remove_task(&id).map_err(err)
        }
        _ => Err("不认识的操作".into()),
    }
}

/// 中途换厂商（比如 Codex 换成 Claude 接着做）：各家的对话记录接不上，只能交接——
/// 先停掉原任务，ADE 用手上的东西写交接说明（最初的要求、最早几句和最近 20 条对话、派出去的人、代码现状），
/// 用新厂商在同一个项目开主任务读交接接着做；原任务派出去的人改挂过去，原任务归档（对话都在）。
/// 只在大家都闲着时换（原任务和派出去的人都没在干活），免得换到一半有人交回丢了
#[tauri::command]
async fn switch_vendor(handle: tauri::AppHandle, app: State<'_, Shared>, id: String, spec: ModelSpec) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || switch_vendor_of(&handle, &app, id, spec)).await?
}

/// 换厂商的实际工作（电脑和手机都走这里）
pub(crate) fn switch_vendor_of(handle: &tauri::AppHandle, app: &Shared, id: String, spec: ModelSpec) -> Result<String, String> {
    let handle = handle.clone();
    let app = app.clone();
    {
        if !valid_spec(&spec) {
            return Err("模型写得不对".to_string());
        }
        let tasks = app.store.tasks();
        let old = tasks.iter().find(|t| t.id == id).ok_or("没有这个任务")?.clone();
        if old.parent.is_some() || old.host.is_some() {
            return Err("只有本机的主任务能换厂商".into());
        }
        if old.cli == spec.cli {
            return Err("同一家的换型号不用交接，直接选就行".into());
        }
        let ov = merged_overview(&app);
        let st = |tid: &str| ov.conversations.iter().find(|c| c.id == tid).map(|c| c.status.clone()).unwrap_or_default();
        let kids: Vec<&Task> = tasks.iter().filter(|t| t.parent.as_deref() == Some(id.as_str())).collect();
        if st(&id) == "busy" || terminal_jobs(&app).get(&id).is_some_and(|j| !j.is_empty()) {
            return Err("它还在干活，等这一轮停下来再换（或者先点打断）".into());
        }
        let busy: Vec<String> = kids.iter().filter(|k| st(&k.id) == "busy").map(|k| child_name(k)).collect();
        if !busy.is_empty() {
            return Err(format!("{} 还在干活，等交回了再换", busy.join("、")));
        }
        // 1. 先停原任务（终端关掉，对话记录都在），再拍现状
        app.terminals.kill(&id);
        let cwd = old.cwd.clone().or_else(|| app.store.project(&old.project).map(|p| p.path)).unwrap_or_default();
        let msgs = app.scanner.detail(&app.store, &id).map(|d| d.messages).unwrap_or_default();
        let cut = |s: &str, n: usize| -> String { let c: String = s.chars().take(n).collect(); if c.len() < s.len() { format!("{c}…") } else { c } };
        let line = |m: &yade_core::model::Message| format!("【{}】{}", if m.role == "user" { "用户" } else if m.role == "assistant" { "之前的 agent" } else { m.role.as_str() }, cut(&m.text, 800));
        let real: Vec<&yade_core::model::Message> = msgs.iter().filter(|m| matches!(m.role.as_str(), "user" | "assistant") && !m.text.starts_with("[ADE ·")).collect();
        let early: Vec<String> = real.iter().filter(|m| m.role == "user").take(3).map(|m| line(m)).collect();
        let recent: Vec<String> = real.iter().rev().take(20).rev().map(|m| line(m)).collect();
        let asked = app.store.setting(&format!("ask:{id}")).unwrap_or_else(|| old.title.clone());
        let team: Vec<String> = kids
            .iter()
            .map(|k| {
                let r = report(&app, &k.id);
                let said = r.as_ref().map(|r| format!("；{}：{}", if r.kind == "done" { "交回了" } else { "在问" }, cut(&r.text, 300))).unwrap_or_default();
                let html = r.and_then(|r| r.html).map(|h| format!("；汇报 {h}")).unwrap_or_default();
                format!("- {}（编号 {}）「{}」{said}{html}", k.role.clone().unwrap_or_else(|| "子任务".into()), short(&k.id), k.title)
            })
            .collect();
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&cwd).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let status: String = git(&["status", "-sb"]).lines().take(30).collect::<Vec<_>>().join("\n");
        let last = git(&["log", "-3", "--oneline"]);
        let note = format!(
            "# 交接说明（{} → {}）\n\n## 用户最初的要求\n{}\n\n## 用户最早说的几句\n{}\n\n## 最近的对话（旧的在上）\n{}\n\n## 派出去的人（已经改挂到你下面，ade tasks 能看到，ade send 能派活）\n{}\n\n## 代码现状（{}）\n```\n{}\n```\n最近提交：\n```\n{}\n```\n",
            models::display_name(&old.cli),
            models::display_name(&spec.cli),
            cut(&asked, 3000),
            if early.is_empty() { "（无）".into() } else { early.join("\n\n") },
            if recent.is_empty() { "（无）".into() } else { recent.join("\n\n") },
            if team.is_empty() { "（没有）".into() } else { team.join("\n") },
            cwd,
            if status.is_empty() { "（不是 git 仓库或没改动）".to_string() } else { status },
            if last.is_empty() { "（无）".to_string() } else { last },
        );
        let dir = yade_core::store::workspace_root().join("handoff");
        std::fs::create_dir_all(&dir).map_err(err)?;
        let path = dir.join(format!("{}-to-{}.md", short(&id), spec.cli));
        std::fs::write(&path, &note).map_err(err)?;
        // 2. 新厂商开主任务，读交接接着做
        let prompt = format!(
            "You're taking over a task in progress from {}. Read the handover note at {}, check the actual state of the code and files (the note is auto-generated; reality wins), then continue the unfinished work. Ask the user when unsure.",
            models::display_name(&old.cli),
            path.display()
        );
        let started = start_task(
            &handle,
            &app,
            StartReq {
                ultra: false,
                project: old.project.clone(),
                prompt,
                cli: Some(spec.cli.clone()),
                model: spec.model.clone(),
                effort: spec.effort.clone(),
                role: None,
                host: None,
                remote_dir: None,
                parent: None,
                coordinate: true,
                perm: None,
                lead: false,
                cwd: old.cwd.clone(),
            },
        )?;
        let _ = app.store.set_setting(&format!("moved-dirs:{}", started.id), &app.store.setting(&format!("moved-dirs:{id}")).unwrap_or_default());
        let _ = app.store.set_setting(&format!("ask:{}", started.id), &asked);
        let _ = app.store.rename_task(&started.id, &old.title);
        if app.store.setting(&format!("named:{id}")).is_some() {
            let _ = app.store.set_setting(&format!("named:{}", started.id), "1");
        }
        // 3. 派出去的人改挂过去，原任务归档，互相记一笔
        app.store.move_children(&id, &started.id).map_err(err)?;
        let _ = app.store.set_task_archived(&id, true);
        let _ = app.store.set_setting(&format!("moved-to:{id}"), &started.id);
        let _ = app.store.set_setting(&format!("moved-from:{}", started.id), &id);
        let _ = handle.emit("tasks-changed", ());
        Ok(started.id)
    }
}

fn set_task_model_of(handle: &tauri::AppHandle, app: Shared, id: String, model: Option<String>, effort: Option<String>) -> Result<String, String> {
    let (model, effort) = (model.filter(|m| models::safe_arg(m)), effort.filter(|e| models::safe_arg(e)));
    let task = app.store.tasks().into_iter().find(|t| t.id == id).ok_or("没有这个任务")?;
    app.store.set_task_spec(&id, model.as_deref(), effort.as_deref()).map_err(err)?;
    // CLI 自己换过型号，用户又选回原来那个：设置没变，得单独说一声要换
    if (&task.model, &task.effort) == (&model, &effort) {
        if let Ok(note) = prefs::swap_back(handle, &app, &id) {
            return Ok(note);
        }
    }
    // 正开着的由 prefs 等它空下来换
    Ok(prefs::note(&app, &id, &task.cli))
}

/// 任务中途换型号、档位：先存下来（下次接回用）；Claude 正在跑就等它空闲时打 /model、/effort，当场生效
/// （照 Relay：Claude 这两个命令带参数直接生效；Codex、agy 没有这种命令：等它停下来，ADE 关掉终端用新型号接上同一段对话）
#[tauri::command(async)]
fn set_task_model(handle: tauri::AppHandle, app: State<'_, Shared>, id: String, model: Option<String>, effort: Option<String>) -> Result<String, String> {
    set_task_model_of(&handle, app.inner().clone(), id, model, effort)
}

/// 多设备：允许 / 移除一部手机。只有界面上的按钮走得到这里
#[tauri::command(async)]
fn phone_decide(fp: String, ok: bool) -> Result<(), String> {
    phones::decide(&fp, ok)?;
    twomac::kick();
    Ok(())
}

/// 语音输入：开始录 / 说完了 / 不要了 / 改错字
/// 要等旧的录音退出、起新进程：不能占着窗口的主线程
#[tauri::command(async)]
fn asr_start(handle: tauri::AppHandle, app: State<'_, Shared>, id: String) -> Result<(), String> {
    asr::start(handle, app.inner(), &id)
}
/// 说完一句：它判断是要打的字（改好的）、指令（发送 / 打断 / 清空 / 点某个按钮）、还是给谁发消息
#[tauri::command]
async fn asr_read(app: State<'_, Shared>, id: String, text: String, ctx: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let app = app.inner().clone();
    blocking(move || Ok(asr::read_for(&app, &id, &text, &ctx))).await?
}
/// 说着话：把听到的改对错字（见 hearfix::fix）
#[tauri::command]
async fn asr_live(done: String, text: String, shown: String, also: String) -> Result<hearfix::Fixed, String> {
    blocking(move || hearfix::fix(&done, &text, &shown, &also)).await
}
/// 后台帮忙的模型：语音用哪个、各个用处用了多少
#[tauri::command]
async fn helpers(app: State<'_, Shared>, id: String) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || helper::info(&app, &id)).await
}
#[tauri::command]
async fn helper_choose(app: State<'_, Shared>, spec: Option<ModelSpec>) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || helper::choose(&app, spec)).await?
}
/// 一次说话结束（发了、取消了、你接手了）：换个干净的模型会话备着
#[tauri::command]
fn asr_session_end(app: State<'_, Shared>) {
    asr::session_end(app.inner());
}
/// 语音模式：一直听着 / 换一段 / 想下一步（look：先拍一张自己的窗口给它看）
#[tauri::command(async)]
fn pilot_start(handle: tauri::AppHandle, app: State<'_, Shared>, id: String) -> Result<(), String> {
    pilot::warm(&app);
    voice_out::warm();
    asr::start_long(handle, app.inner(), &id)
}
/// 刚发的这句是语音说的
#[tauri::command]
fn voiced(id: String, text: String) {
    voiced::add(&id, &text);
}
#[tauri::command]
fn pilot_next(keep: bool) {
    asr::next(keep)
}
/// 念一句 / 别念了
#[tauri::command(async)]
fn pilot_say(app: State<'_, Shared>, text: String) {
    voice_out::say(&app, &text)
}
#[tauri::command(async)]
fn pilot_hush() {
    voice_out::hush()
}
/// 念话用哪个声音：看、选、下载
#[tauri::command(async)]
fn voice_out(app: State<'_, Shared>) -> serde_json::Value {
    voice_out::info(&app)
}
#[tauri::command(async)]
fn voice_out_choose(app: State<'_, Shared>, voice: String) -> Result<(), String> {
    voice_out::choose(&app, &voice)
}
#[tauri::command(async)]
fn voice_out_get(handle: tauri::AppHandle, app: State<'_, Shared>) {
    voice_out::get(handle, app.inner().clone())
}
#[tauri::command]
fn ask_help_warm(app: State<'_, Shared>, id: String) {
    askhelp::warm(&app, &id);
}
#[tauri::command]
async fn ask_help(app: State<'_, Shared>, id: String, text: String, not: Vec<String>) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || askhelp::ask(&app, &id, &text, &not)).await?
}
#[tauri::command]
fn pilot_warm(app: State<'_, Shared>) {
    pilot::warm(&app);
}
#[tauri::command]
async fn pilot_read(window: tauri::WebviewWindow, app: State<'_, Shared>, id: String, screen: String, said: String, typed: bool, did: String, look: bool, end: bool) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || {
        let shot = if look { Some(shot::take(&window, 720.0)?) } else { None };
        pilot::read(&app, &id, &screen, &said, typed, &did, shot.as_ref().map(|s| s.0.as_path()), end)
    })
    .await?
}
#[tauri::command]
fn asr_stop() {
    asr::stop()
}
#[tauri::command]
fn asr_cancel() {
    asr::cancel_soon()
}
#[tauri::command]
async fn asr_polish(app: State<'_, Shared>, id: String, text: String) -> Result<Option<String>, String> {
    let app = app.inner().clone();
    blocking(move || asr::polish(&app, &id, &text)).await
}

/// 回收站：删掉的主任务（7 天后自动真删）
#[tauri::command(async)]
fn trash_list(app: State<'_, Shared>) -> Vec<serde_json::Value> {
    trash_of(&app)
}
pub(crate) fn trash_of(app: &Shared) -> Vec<serde_json::Value> {
    let projects = app.store.projects();
    app.store
        .trash()
        .into_iter()
        .map(|(t, at)| serde_json::json!({"id": t.id, "title": t.title, "project": t.project, "project_name": projects.iter().find(|p| p.id == t.project).map(|p| p.name.clone()), "cli": t.cli, "deleted_at": at}))
        .collect()
}
#[tauri::command(async)]
fn trash_restore(handle: tauri::AppHandle, app: State<'_, Shared>, id: String) -> Result<(), String> {
    app.store.restore_task(&id).map_err(err)?;
    let _ = handle.emit("tasks-changed", ());
    Ok(())
}
#[tauri::command(async)]
fn trash_purge(app: State<'_, Shared>, id: String) -> Result<(), String> {
    app.store.purge_task(&id).map_err(err)
}
pub(crate) const TRASH_KEEP_MS: i64 = 7 * 24 * 3600_000;

/// 技能自动更新：现在的情况（本机没有这个能力就是 None）；开启、检查、对比、更新、保留
#[tauri::command]
async fn skill_updates() -> Result<Option<serde_json::Value>, String> {
    blocking(skill_update::state).await
}
#[tauri::command]
async fn skill_update_do(op: String, name: String, version: Option<i64>) -> Result<serde_json::Value, String> {
    blocking(move || skill_update::run(&op, &name, version)).await?
}
/// 消息桥（本机装了才有）：名字、默认接待名
#[tauri::command]
async fn bridge_info() -> Result<Option<serde_json::Value>, String> {
    blocking(reception::info).await
}
/// 接待的说明页（Uno 上的那一份）：装过接入工具就在本机，没装过现取
#[tauri::command]
async fn bridge_guide() -> Result<String, String> {
    blocking(reception::guide).await?
}
/// 输入框里 @@「某人」：替你把这句话发给他（不经过 agent）
#[tauri::command]
async fn bridge_send(app: State<'_, Shared>, task: String, to: String, text: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || {
        let t = app.store.tasks().into_iter().find(|t| t.id == task).ok_or("找不到这个任务")?;
        reception::send(&app, &t, &to, &text)
    })
    .await?
}
#[tauri::command]
async fn bridge_people(q: String) -> Result<Vec<serde_json::Value>, String> {
    blocking(move || reception::people(&q)).await?
}
/// 接待子任务
#[tauri::command]
async fn reception_reply(app: State<'_, Shared>, sub: String, message_id: String, text: String) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || reception::reply(&app, &sub, &message_id, &text)).await?
}
/// 分错了，转给另一个接待：能转给谁、转过去
#[tauri::command]
async fn reception_targets(app: State<'_, Shared>, sub: String) -> Result<Vec<serde_json::Value>, String> {
    let app = app.inner().clone();
    blocking(move || reception::targets(&app, &sub)).await
}
#[tauri::command]
async fn reception_move(app: State<'_, Shared>, sub: String, message_id: String, target: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || reception::move_to(&app, &sub, &message_id, &target)).await?
}
/// 接待页输入框里的一句：AI 看是回给对方、定一件事，还是让它去办
#[tauri::command]
async fn reception_say(app: State<'_, Shared>, handle: tauri::AppHandle, sub: String, chat: serde_json::Value, text: String, force: Option<String>) -> Result<serde_json::Value, String> {
    let (app, h) = (app.inner().clone(), handle.clone());
    let r = blocking(move || rcsay::say(&app, &h, &sub, &chat, &text, force.as_deref())).await?;
    let _ = handle.emit("tasks-changed", ());
    r
}
/// 打开接待页：先把判断的小模型起好
#[tauri::command]
fn reception_warm(app: State<'_, Shared>) {
    rcsay::warm(&app);
}
/// 接待请你定的事：选一个 / 写一句 / 知道了（answer 为空）
#[tauri::command]
async fn reception_answer(app: State<'_, Shared>, handle: tauri::AppHandle, sub: String, id: String, answer: String) -> Result<String, String> {
    let app = app.inner().clone();
    let r = blocking(move || reception::answer(&app, &sub, &id, &answer)).await?;
    let _ = handle.emit("tasks-changed", ());
    r
}
/// 看过了这个会话：消息渠道那边的未读数跟着减
#[tauri::command]
async fn reception_read(sub: String, id: String) -> Result<(), String> {
    blocking(move || reception::read(&sub, &id)).await
}
/// 交给主任务的事停着没人办：让它接着办
#[tauri::command]
async fn reception_push(app: State<'_, Shared>, handle: tauri::AppHandle, sub: String, id: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || reception::push(&handle, &app, &sub, &id)).await?
}
/// 审批：你在接待页点「同意 / 不同意」，就用你在消息渠道那边的登录把决定发出去，不弹窗也不跳页面。
/// 只有界面上的按钮走得到这里，`ade` 命令没有这个入口：处理进程和 ADE 用同一把 Key，凭 Key 能批的话它就能自己批自己。
/// 没登录过（或登录过期）才显示一次登录窗，登录完接着把刚才那个决定发出去。
#[tauri::command]
async fn decide_approval(handle: tauri::AppHandle, how: Decide, approve: bool) -> Result<(), String> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await; // 连着点几条时一条一条发
    let page: tauri::Url = how.page.parse().map_err(|_| "审批地址不对")?;
    let post: tauri::Url = how.post.parse().map_err(|_| "审批地址不对")?;
    if page.scheme() != "https" || page.origin() != post.origin() {
        return Err("审批地址不对".into());
    }
    let js = decide_js(&how, &page.origin().ascii_serialization(), approve, &uuid::Uuid::new_v4().to_string());
    let w = match handle.get_webview_window("approval") {
        Some(w) => w,
        None => {
            let (w, h) = (1080.0, 780.0);
            let mut b = tauri::WebviewWindowBuilder::new(&handle, "approval", tauri::WebviewUrl::External(page.clone())).title("登录").inner_size(w, h).visible(false);
            // 盖在主窗口正中，别开到另一块屏上
            if let Some(m) = handle.get_webview_window("main") {
                let f = m.scale_factor().unwrap_or(1.0);
                if let (Ok(p), Ok(s)) = (m.outer_position(), m.outer_size()) {
                    let (p, s) = (p.to_logical::<f64>(f), s.to_logical::<f64>(f));
                    b = b.position(p.x + (s.width - w) / 2.0, p.y + ((s.height - h) / 2.0).max(0.0));
                }
            }
            b.build().map_err(err)?
        }
    };
    let r = decide_run(&handle, &w, &js, &how).await;
    let _ = w.destroy();
    r
}
/// 消息渠道的脚本给的：在哪个页面、往哪发、登录凭证存在页面的哪个键里、同意和不同意各发什么
#[derive(serde::Deserialize)]
struct Decide {
    page: String,
    login: String,
    post: String,
    token: String,
    yes: serde_json::Value,
    no: serde_json::Value,
    /// 返回里哪些 code 表示登录过期
    #[serde(default)]
    relogin: Vec<i64>,
}
/// 在页面里跑的那段：反复跑只会发一次。返回 load 还没打开 / login 要登录 / wait 发出去了在等 / {"s":状态码,"b":返回}
fn decide_js(how: &Decide, origin: &str, approve: bool, once: &str) -> String {
    let q = |v: &str| serde_json::Value::from(v).to_string();
    let body = if approve { &how.yes } else { &how.no };
    format!(
        "(()=>{{if(location.origin!=={o})return 'load';const k={k};if(window[k])return window[k];let t=null;try{{const v=JSON.parse(localStorage.getItem({t}));if(v&&!(v.expiresTime&&v.expiresTime<Date.now()))t=v.value}}catch(e){{}}\
if(!t)return 'login';window[k]='wait';fetch({p},{{method:'POST',headers:{{'Content-Type':'application/json',Authorization:'Bearer '+t}},body:{b}}}).then(async r=>{{const b=await r.text();window[k]=JSON.stringify({{s:r.status,b:b.slice(0,2000)}})}}).catch(()=>{{window[k]=JSON.stringify({{s:0,b:''}})}});return 'wait'}})()",
        o = q(origin), k = q(&format!("ade-{once}")), t = q(&how.token), p = q(&how.post), b = q(&body.to_string())
    )
}
/// 对方的回答：Ok(true) 办成了；Ok(false) 登录过期要重新登录；Err 是对方给的原因
fn decide_result(raw: &str, relogin: &[i64]) -> Result<bool, String> {
    let v: serde_json::Value = serde_json::from_str(raw).map_err(|_| "没看懂对方的回答")?;
    let b: serde_json::Value = serde_json::from_str(v["b"].as_str().unwrap_or("")).unwrap_or_default();
    let (s, code) = (v["s"].as_u64().unwrap_or(0), b["code"].as_i64());
    if s == 401 || code.is_some_and(|c| relogin.contains(&c)) {
        return Ok(false);
    }
    if s == 200 && code == Some(200) {
        return Ok(true);
    }
    let msg = b["msg"].as_str().or(b["message"].as_str()).unwrap_or("");
    Err(if s == 0 { "没连上，没批成，再点一次".into() } else if msg.is_empty() { format!("没批成（{s}）") } else { msg.to_string() })
}
async fn decide_run(handle: &tauri::AppHandle, w: &tauri::WebviewWindow, js: &str, how: &Decide) -> Result<(), String> {
    let (began, mut asked) = (std::time::Instant::now(), false);
    loop {
        if handle.get_webview_window("approval").is_none() {
            return Err("登录窗关了，这条还没批".into());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tx = std::sync::Mutex::new(Some(tx));
        w.eval_with_callback(js, move |s| {
            if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(s);
            }
        })
        .map_err(err)?;
        let got = tokio::time::timeout(std::time::Duration::from_secs(3), rx).await.ok().and_then(|r| r.ok()).unwrap_or_default();
        let got: String = serde_json::from_str(&got).unwrap_or_default();
        let need = match got.as_str() {
            "login" => true,
            "load" | "wait" | "" => false,
            raw => {
                if decide_result(raw, &how.relogin)? {
                    return Ok(());
                }
                true
            }
        };
        if need && !asked {
            asked = true;
            w.navigate(how.login.parse().map_err(|_| "登录地址不对")?).map_err(err)?;
            let _ = w.show();
            let _ = w.set_focus();
        }
        if began.elapsed().as_secs() > if asked { 300 } else { 20 } {
            return Err(if asked { "一直没登录，这条还没批".into() } else { "没连上，没批成，再点一次".to_string() });
        }
        tokio::time::sleep(std::time::Duration::from_millis(if need { 1500 } else { 150 })).await;
    }
}
#[tauri::command]
async fn reception_bots() -> Result<Vec<String>, String> {
    blocking(reception::bots).await
}
#[tauri::command]
async fn reception_create(app: State<'_, Shared>, handle: tauri::AppHandle, main: String, name: String, bot: String, duty: String) -> Result<reception::Conf, String> {
    let app = app.inner().clone();
    let r = blocking(move || reception::create(&app, &main, &name, &bot, &duty)).await?;
    let _ = handle.emit("tasks-changed", ());
    r
}
#[tauri::command]
async fn reception_get(app: State<'_, Shared>, sub: String) -> Result<Option<serde_json::Value>, String> {
    // 要读对话记录：不能占着界面那条线程
    let app = app.inner().clone();
    blocking(move || {
        let c = reception::get(&app, &sub)?;
        let (model, effort) = reception::model_of(&app, &c);
        Some(serde_json::json!({"conf": c, "spec": {"cli": "claude", "model": model, "effort": effort, "host": null, "own": c.model.is_some() || c.effort.is_some()}, "running": reception::running(&sub), "asks": reception::asks_shown(&app, &sub), "context": reception::context_text(&app, &c)}))
    })
    .await
}
#[tauri::command]
async fn reception_model(app: State<'_, Shared>, sub: String, model: Option<String>, effort: Option<String>) -> Result<reception::Conf, String> {
    let app = app.inner().clone();
    blocking(move || reception::set_model(&app, &sub, model, effort)).await?
}
#[tauri::command]
async fn reception_update(app: State<'_, Shared>, sub: String, patch: serde_json::Value) -> Result<reception::Conf, String> {
    let app = app.inner().clone();
    blocking(move || reception::update(&app, &sub, &patch)).await?
}
#[tauri::command]
async fn reception_stop(app: State<'_, Shared>, sub: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || reception::stop(&app, &sub)).await?
}
#[tauri::command]
async fn reception_start(app: State<'_, Shared>, sub: String) -> Result<String, String> {
    let app = app.inner().clone();
    blocking(move || reception::open(&app, &sub)).await?
}
#[tauri::command]
async fn reception_approvals(app: State<'_, Shared>, main: String) -> Result<Vec<serde_json::Value>, String> {
    Ok(reception::approvals(app.inner(), &main))
}
#[tauri::command]
async fn reception_feed(handle: tauri::AppHandle, app: State<'_, Shared>, sub: String) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut l = reception::feed_all(&app, &sub);
        translate::feed(&app, &handle, &sub, &mut l);
        l
    })
    .await
}

/// 处理某条消息的那个会话都做了什么（说的话、跑的步骤）：from 到 to 之间的
fn steps_between(handler: &str, from: i64, to: Option<i64>) -> Vec<yade_core::model::Message> {
    if !handler.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return vec![];
    }
    let Some(p) = transcript_of(handler) else { return vec![] };
    let mut l = yade_core::transcript::read_tail(&p, 400).0;
    l.retain(|m| m.role == "assistant" || !m.ran.is_empty());
    l.iter_mut().for_each(|m| {
        m.ran.retain(|s| s.at >= from && to.is_none_or(|t| s.at <= t));
        if m.role != "assistant" || m.at < from || to.is_some_and(|t| m.at > t + 60_000) {
            m.text.clear();
        }
    });
    l.retain(|m| !m.ran.is_empty() || !m.text.is_empty());
    l
}
#[tauri::command]
async fn reception_steps(handle: tauri::AppHandle, app: State<'_, Shared>, sub: Option<String>, handler: String, from: i64, to: Option<i64>) -> Result<Vec<yade_core::model::Message>, String> {
    let app = app.inner().clone();
    blocking(move || {
        let mut l = steps_between(&handler, from, to);
        if let Some(sub) = &sub {
            translate::attach_to(&app, &handle, sub, &mut l);
        }
        l
    })
    .await
}

/// 处理消息的那个进程还在不在：一步跑很久时，好分清是慢还是死了
#[tauri::command]
async fn reception_alive(handler: String) -> Result<bool, String> {
    blocking(move || {
        let ok = handler.len() > 8 && handler.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        ok && std::process::Command::new("/usr/bin/pgrep").args(["-f", &format!("session-id {handler}")]).output().is_ok_and(|o| o.status.success())
    })
    .await
}

/// 页面输入框发的话：用括号粘贴打进它的终端（换行不会提前提交），再按回车
#[tauri::command]
async fn send_to_task(app: State<'_, Shared>, id: String, text: String) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || send_to_live_task(&app, id, text)).await?
}

fn send_to_live_task(app: &App, id: String, text: String) -> Result<(), String> {
    if !app.terminals.activity(&id).is_some_and(|(alive, _)| alive) {
        return Err("它的终端已经关了".to_string());
    }
    if app.terminals.tail(&id, 14).and_then(|t| parse_menu(&t)).is_some() {
        return Err("它在等你确认，先在上面选一下".to_string());
    }
    clear_interrupt(&id);
    let clean: String = text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect();
    let sent = match bang_cmd(&clean) {
        Some(cmd) if is_agy(app, &id) => {
            let cwd = app.store.tasks().into_iter().find(|t| t.id == id).and_then(|t| t.cwd.filter(|d| !d.is_empty()).or_else(|| app.store.project(&t.project).map(|p| p.path))).unwrap_or_default();
            run_and_tell(cmd, &cwd, std::time::Duration::from_secs(120))?
        }
        Some(_) => clean.clone(),
        None => with_update(app, &id, &clean),
    };
    // 命令跑的这会儿可能弹出了确认框：等它没了再回车
    let ran = bang_cmd(&clean).is_some() && bang_cmd(&sent).is_none();
    if !(if ran { submit_clear_of_menu(app, &id, &sent) } else { submit(app, &id, &sent) }) {
        return Err("它的终端已经关了，没发出去".to_string());
    }
    if app.store.tasks().iter().any(|t| t.id == id && t.parent.is_some()) {
        thread_push(app, &id, "user", "send", &clean);
        // 你直接给它派了新话：它之前交回的那句作废（不然它这次停下没交回，页面还写着「交回了」）
        let _ = app.store.set_setting(&format!("report:{id}"), "");
    }
    Ok(())
}

/// 系统的选择文件夹窗口，按住 ⌘ 能一次选多个；取消时返回空。
#[tauri::command]
async fn pick_folders(handle: tauri::AppHandle) -> Result<Vec<String>, String> {
    blocking(move || {
        handle
            .dialog()
            .file()
            .set_title("选择文件夹（按住 ⌘ 可以多选）")
            .blocking_pick_folders()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    })
    .await
}

#[tauri::command]
async fn set_tags(app: State<'_, Shared>, id: String, tags: Vec<String>) -> Result<(), String> {
    let app = app.inner().clone();
    blocking(move || {
        app.store.set_tags(&id, &tags).map_err(err)?;
        mobile::changed();
        Ok(())
    })
    .await?
}

fn window_theme(theme: &str) -> Option<Theme> {
    match theme {
        "light" | "mist" | "paper" | "green" => Some(Theme::Light),
        "dark" | "night" | "coffee" | "black" | "dracula" | "nord" | "tokyo" | "gruvbox" => Some(Theme::Dark),
        _ => None, // 跟随系统
    }
}

#[tauri::command]
fn get_theme(app: State<'_, Shared>) -> String {
    // 默认深色：写代码、看终端更专注
    app.store.setting("theme").unwrap_or_else(|| "dark".into())
}

/// 记住选择，同时让窗口标题栏跟着变。
#[tauri::command]
fn set_theme(app: State<'_, Shared>, window: WebviewWindow, theme: String) -> Result<(), String> {
    window.set_theme(window_theme(&theme)).map_err(err)?;
    app.store.set_setting("theme", &theme).map_err(err)
}

/// 界面第一次拿到数据后报一声；设置了 YADE_SELFTEST 时报完就退出，用于自动检查打包后的应用。
#[tauri::command]
fn ui_ready(handle: tauri::AppHandle, projects: usize, conversations: usize) {
    println!("ui_ready projects={projects} conversations={conversations}");
    // 页面刚（重新）加载：它手上没有各任务眼下的进展 / 报错，让后台把现在的样子全推一遍
    live::RESYNC.store(true, std::sync::atomic::Ordering::Relaxed);
    if std::env::var_os("YADE_SELFTEST").is_some() {
        handle.exit(0);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 从 Claude Code 里启动 ADE 时会带上它的环境变量（CLAUDE_CODE_CHILD_SESSION 等），
    // 任务里的 Claude 看到就当自己是子会话、不存对话记录。清掉，任务里的模型都按全新的开
    for (k, _) in std::env::vars() {
        if k.starts_with("CLAUDE_CODE") || k == "CLAUDECODE" {
            std::env::remove_var(k);
        }
    }
    let store = Store::open(yade_core::store::default_path()).expect("打不开本地数据库");
    let state: Shared = Arc::new(App { store, scanner: Scanner::default(), terminals: pty::Terminals::default() });
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol("adefile", |_ctx, req| serve_local_file(&req))
        .setup(|app| {
            boot_ms();
            tauri::Listener::listen(app, "tasks-changed", |_| { mobile::changed(); twomac::kick(); });
            prefs::watch(app.handle().clone());
            prefs::watch_swaps(app.handle().clone());
            secret::boot(app.handle().clone());
            // 两台 Mac 同步：设置里选了同步哪台才跑；任务有改动就叫醒它
            // 个人习惯：开机 5 分钟后看一次，之后每小时看一次（一天才真算一次）
            {
                let app = app.state::<Shared>().inner().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(300));
                    loop {
                        suggest::habits_tick(&app);
                        std::thread::sleep(std::time::Duration::from_secs(3600));
                    }
                });
            }
            twomac::start(app.handle().clone(), app.state::<Shared>().inner().clone());
            tauri::Listener::listen(app, "task-live", |_| mobile::changed());
            // 手机联动要读钥匙串：换了签名的第一次会弹框等人点，放到后台，别让整个 ADE 卡在启动这一步
            // （没人看着的那台电脑上，派活接口、两台同步、任务重开都要先起来）
            {
                let h = app.handle().clone();
                std::thread::spawn(move || {
                    if let Err(e) = mobile::mobile_access(h.clone(), h.state::<Shared>(), "boot".into()) {
                        eprintln!("手机中转未启动：{e}");
                    }
                });
            }
            // 给协调者的派活接口和 ade 命令
            if let Err(e) = api::serve(api_handler(app.handle().clone(), app.state::<Shared>().inner().clone())) {
                eprintln!("派活接口没起来：{e}");
            }
            // 子任务的进展推给主 agent；任务的实时进展推给页面
            progress::start(app.state::<Shared>().inner().clone());
            let h = app.handle().clone();
            reception::watch_now(app.state::<Shared>().inner().clone(), move || { let _ = h.emit("tasks-changed", ()); });
            start_reaper(app.handle().clone(), app.state::<Shared>().inner().clone());
            // ADE 重启前没送到主 agent 的交回 / 提问，再排上
            requeue_reports(app.state::<Shared>().inner());
            live::start(app.handle().clone(), app.state::<Shared>().inner().clone());
            // 上下文到了设定比例就压缩
            apply_compact_env(compact_at(app.state::<Shared>().inner()));
            start_compactor(app.state::<Shared>().inner().clone());
            translate::start_reaper();
            yade_core::rules::seed(english(app.state::<Shared>().inner()));
            {
                let h = app.handle().clone();
                doing::start(app.state::<Shared>().inner().clone(), move || {
                    let _ = h.emit("tasks-changed", ());
                    mobile::changed();
                });
            }
            start_retitler(app.state::<Shared>().inner().clone(), app.handle().clone());
            // 各台机器上的 CLI 自动升级，升了就刷新型号、把空闲的 Claude 任务换到新版本
            updater::start(app.handle().clone(), app.state::<Shared>().inner().clone());
            selfup::start(app.handle().clone());
            skill_update::start(app.handle().clone());
            reception::supervise(app.state::<Shared>().inner().clone());
            watch_main_reviews(app.handle().clone(), app.state::<Shared>().inner().clone());
            // 语音用的快模型先在后台起好（第一句不用等七八秒）
            asr::warm(app.state::<Shared>().inner());
            {
                // 回收站里放满 7 天的真删：起来时一次，之后每小时看一次
                let st = app.state::<Shared>().inner().clone();
                std::thread::spawn(move || loop {
                    st.store.purge_trash(TRASH_KEEP_MS);
                    std::thread::sleep(std::time::Duration::from_secs(3600));
                });
            }
            // 上次退出时还开着的 Claude 任务，接着原来的对话重新开起来
            migrate_agy_perm(app.state::<Shared>().inner());
            restore_running(app.handle(), app.state::<Shared>().inner());
            let theme = app.state::<Shared>().store.setting("theme").unwrap_or_else(|| "dark".into());
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_theme(window_theme(&theme));
            }
            Ok(())
        })
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            overview, uiblocks::ade_sent, uiblocks::ade_page, selfup::ade_update, selfup::ade_update_check, selfup::ade_update_install, conversation, translate_get, translate_set, translate_in, step_diff, step_text, denied_cmd, get_rail, set_rail, save_paste, open_report, file_mtime, codex_account::codex_resets, codex_account::codex_reset_use, codex_account::codex_login, review_preview, cancel_relaunch, moved_tasks, earlier_parts, cross_review, set_review_spec, get_review_off,
            set_review_off, reviews_on,
            slash_commands,
            switch_vendor,
            get_compact_at,
            cli_updates,
            top_prompts,
            system_lang,
            set_ui_lang,
            update_cli,
            set_cli_autoupdate,
            set_compact_at,
            schedules::schedules_list, schedules::schedule_set, schedules::schedule_delete, schedules::schedule_undo,
            stop_job_cmd, job_peek, get_review_spec, unify_skills, skill_health, skill_trash, skill_restore, skill_review, skill_review_run, skill_updates, skill_update_do, rules_status, rules_check, rules_apply, rules_skip, rules_undo, phone_decide, voiced, ask_help, ask_help_warm, pilot_start, pilot_next, pilot_warm, pilot_say, pilot_hush, voice_out, voice_out_choose, voice_out_get, pilot_read, asr_start, asr_read,
            asr_live, helpers, helper_choose, asr_session_end, asr_stop, asr_cancel, asr_polish, trash_list, trash_restore, trash_purge, bridge_info, bridge_guide, bridge_people, bridge_send, reception_bots,
            reception_reply, reception_targets, reception_move, reception_say, reception_warm, reception_answer, reception_push, reception_read, decide_approval, reception_create, reception_get, reception_model, reception_update, reception_stop, reception_start, reception_feed, reception_approvals, reception_steps, reception_alive, flush_queued, recall::recall_queued, sync_status, sync_set_peer, sync_now,
            suggest_next,
            subagent_messages,
            habits_get, habits_page, habits_refresh,
            habits_set, pins, set_pin, team_threads, set_task_perm, task_perm, set_task_ultra, prefs::task_prefs, prefs::model_swap_back, secret::secret_cards, secret::secret_answer, secret::secret_cancel, set_kid_spec, get_kid_spec, open_link, read_text_file, ade_stats, github_commits, local_catalog, create_project, workspace_root, remove_project, rename_project,
            mobile::mobile_login, mobile::mobile_access, pick_folders, term_menu, choose_menu, term_screen, term_key, send_to_task, pending_question, answer_question, set_task_model, task_action, set_tags, get_theme, set_theme, ui_ready, start_conversation, resume_conversation, import_models, local_models, hosts, add_host, set_host_target, remove_host, fix_host_in_terminal, save_role, delete_role, get_coordinator, set_coordinator, usage, git_info, handoff, prepare_remote, set_project_dirs, home_dir, open_shell, close_shell, pty_write, pty_resize, pty_snapshot
        ])
        .build(tauri::generate_context!())
        .expect("YOLO ADE 启动失败")
        .run(|app, event| {
            // 退出 ADE 时结束它启动的 CLI；终端里原本就有的会话不受影响
            if let RunEvent::Exit = event {
                let state = app.state::<Shared>();
                remember_running(&state);
                state.terminals.kill_all();
                reception::shutdown();
            }
        });
}

#[cfg(test)]
mod tops_test {
    #[test]
    fn commands_are_found_whether_or_not_the_login_shell_is_still_there() {
        let p = |pid, up, cmd: &str| (pid, up, 9, cmd.to_string());
        let direct = [p(10, 1, "claude --resume x"), p(11, 10, "/bin/zsh -c python3 wait.py"), p(12, 11, "python3 wait.py")];
        assert_eq!(super::cli_tops(10, &direct, false), [10], "登录 shell 已经变成 CLI：从它自己开始找，它下一层才是命令");
        let wrapped = [p(9, 1, "/bin/zsh -l -i -c codex"), p(10, 9, "codex"), p(11, 10, "/bin/zsh -c ls")];
        assert_eq!(super::cli_tops(9, &wrapped, true), [10]);
    }
}

#[cfg(test)]
mod paste_test {
    use super::*;

    #[test]
    fn pasted_files_of_different_tasks_never_share_a_folder() {
        assert_eq!(paste_dir("0a1b-22", 5), "0a1b-22");
        assert_ne!(paste_dir("0a1b-22", 5), paste_dir("0a1b-23", 5));
        // 还没建的任务：每次一个新目录
        assert_eq!(paste_dir("", 5), "new-5");
        assert_ne!(paste_dir("new", 5), paste_dir("new", 6));
        // 编号里的符号不能走出 uploads
        assert_eq!(paste_dir("../../x", 5), "______x");
    }
}

#[cfg(test)]
mod start_tests {
    #[test]
    fn stopping_a_command_ends_everything_under_it() {
        let run = |cmd: &str| std::process::Command::new("/bin/sh").args(["-c", cmd]).spawn().unwrap();
        // 听话的：很快就停；不理 TERM 的：强停。底下的 sleep 也一起停
        for (cmd, most) in [("sleep 61 & wait", 1500), ("trap '' TERM; while :; do sleep 0.2; done", 4000)] {
            let mut c = run(cmd);
            // 机器忙的时候，底下的 sleep 要过一会儿才起来
            let ids = (0..100).find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                Some(super::process_tree(c.id())).filter(|l| l.len() > 1)
            }).expect("底下的进程没起来");
            let t = std::time::Instant::now();
            assert!(super::end_processes(ids));
            assert!(t.elapsed().as_millis() < most, "{cmd} {:?}", t.elapsed());
            let _ = c.wait();
        }
    }

    use super::*;

    #[test]
    fn says_why_a_terminal_closed_even_without_the_word_error() {
        assert_eq!(last_words("\n代理没开：127.0.0.1:9 (请先打开代理)\n\n").as_deref(), Some("代理没开：127.0.0.1:9 (请先打开代理)"));
        assert_eq!(last_words("Error: no such model\nbye bye\n").as_deref(), Some("Error: no such model"));
        assert_eq!(last_words("──────\n >\n"), None);
        let n = cant_start_note("ab12「交叉评审」", "agy", Some("代理没开"), true);
        assert!(n.contains("NOT started") && n.contains("--by") && n.contains("代理没开"));
        assert!(!cant_start_note("ab12「研发」", "agy", None, false).contains("--by"));
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn approval_answers_are_told_apart() {
        let r = |s: u16, b: &str| super::decide_result(&serde_json::json!({"s": s, "b": b}).to_string(), &[21022]);
        assert_eq!(r(200, r#"{"code":200}"#), Ok(true));
        assert_eq!(r(401, ""), Ok(false));
        assert_eq!(r(200, r#"{"code":21022,"msg":"x"}"#), Ok(false));
        assert_eq!(r(200, r#"{"code":30100,"msg":"这条审批已经过期"}"#), Err("这条审批已经过期".into()));
        assert!(r(0, "").is_err() && r(502, "<html>").is_err());
        assert!(super::decide_result("x", &[]).is_err());
    }
    #[test]
    fn retries_back_off_but_never_stop() {
        // 普通出错：1 分钟起翻倍，封顶 30 分钟（±10% 抖动）
        let w: Vec<i64> = (0..10).map(|n| probe_wait(n, false, "t")).collect();
        assert!((54_000..=66_000).contains(&w[0]));
        assert!(w.windows(2).take(5).all(|p| p[1] > p[0]));
        assert!(w[9] <= 1_980_000 && w[9] >= 1_620_000);
        // 额度 / 限流：5 分钟起
        assert!(probe_wait(0, true, "t") >= 270_000);
        assert!(slow_error("RESOURCE_EXHAUSTED: check quota") && !needs_human("RESOURCE_EXHAUSTED: check quota"));
        assert!(needs_human("API Error: 401 unauthorized") && !needs_human("$ cd /tmp/s/401678645126/work"));
        assert!(!needs_human("API Error: 529 overloaded") && !slow_error("API Error: 529 overloaded"));
    }

    #[test]
    fn a_question_stays_open_until_the_user_answers() {
        let m = |role: &str, text: &str| yade_core::model::Message { role: role.into(), text: text.into(), ..Default::default() };
        let open = |l: &[yade_core::model::Message]| open_ask("no-such-task", l).map(|m| m.text.clone());
        let ask = "好了。\n\n**要你做的**\n1. 选颜色。回「1A：蓝」或「1B：棕」";
        let mut l = vec![m("user", "做个深色"), m("assistant", ask), m("user", "[ADE · 通知] 交回了"), m("assistant", "后台任务结束了，没有新情况。")];
        assert_eq!(open(&l).as_deref(), Some(ask), "后来说的进展不算你回了");
        let mut taken = l.clone();
        taken.push(m("assistant", "**要你做的**\n目前无需操作。"));
        assert_eq!(open(&taken).and_then(|t| decision_count(&t)), None, "它收回了");
        let mut form = l.clone();
        form.push(m("assistant", "看看：\n```ade\n@pick 修哪些\n- 甲\n```"));
        assert!(open(&form).unwrap().contains("@pick"), "换成能点的组件了");
        l.push(m("user", "1A：蓝"));
        l.push(m("assistant", "好，用蓝色。"));
        assert_eq!(open(&l), None);
    }

    #[test]
    fn counts_pending_decisions() {
        assert_eq!(decision_count("**要你做的**\n1. 继续等段 4 跑完（期间无需操作）。\n2. 跑完告诉我选「A」还是「B」。"), Some(1));
        assert_eq!(decision_count("**要你做的**\n1. 继续等，期间无需操作。"), None);
        assert_eq!(decision_count("做完了。\n\n**要你做的**\n\n1. 选 A 还是 B\n2. 回「2 带」\n3. 回「3 同意」"), Some(3));
        assert_eq!(decision_count("Done.\n\n**For you**\n1. Reply \"1A\""), Some(1));
        assert_eq!(decision_count("要你做的：看一下报告"), Some(1));
        assert_eq!(decision_count("都做完了，没有要你做的事。"), None);
        // 代码块里的示例不算
        assert_eq!(decision_count("以后按这个格式：\n```markdown\n**要你做的**\n1. 选择版本\n2. 确认日期\n```"), None);
        // 到下一个标题为止
        assert_eq!(decision_count("**要你做的**\n1. 确认版本\n\n## 我已经完成的\n1. 修改代码\n2. 跑完测试"), Some(1));
        // 没编号的纯提醒
        assert_eq!(decision_count("**要你做的**\n目前无需操作，等结果即可。"), None);
        for t in ["现在不用做什么，等对方改完找你看。", "暂时没有。", "无", "1. 没有", "目前没有要你做的事。", "No action needed."] {
            assert_eq!(decision_count(&format!("**要你做的**\n{t}")), None, "{t}");
        }
        assert_eq!(decision_count("**要你做的**\n没有权限，去后台开一下。"), Some(1));
        // 「不用回滚」不是「不用回」；「无需…，请…」还是要你做
        assert_eq!(decision_count("**要你做的**\n1. 不用回滚，请确认上线时间。"), Some(1));
        assert_eq!(decision_count("**要你做的**\n1. 不需要你改代码，只需要提供测试账号。"), Some(1));
        assert_eq!(decision_count("**要你做的**\n1. 只是告知结果。"), None);
    }

    #[test]
    fn idle_prompt_sees_past_footer() {
        assert!(super::status_idle_prompt(" >   Type your message or @path/to/file\n\nGemini 4 Neon (High) | Ctx剩余: 95% | 用量剩余 80%"));
        assert!(super::status_idle_prompt("› Ask Codex to do anything\n  Context 96% left · GPT-6.3-Astra\n  ← for agents · ? for shortcuts"));
        assert!(!super::status_idle_prompt("✻ Pondering… (12s · esc to interrupt)\n> \n? for shortcuts"));
        assert!(!super::status_idle_prompt("正在改 app.js\nGemini 4 Neon (High) | Ctx剩余: 95%"));
    }

    #[test]
    fn title_skips_bare_paths() {
        assert_eq!(super::title_line("~/code/nx/nx-riskcontrol/docs/handover.md\n看一下交接文档，开始干活"), "看一下交接文档，开始干活");
        assert_eq!(super::title_line("~/code/nx/nx-riskcontrol/docs/handover.md"), "看 handover.md");
        assert_eq!(super::title_line("修一下 /tmp/a 的问题"), "修一下 /tmp/a 的问题");
    }

    #[test]
    fn echoed_numbered_list_is_not_a_menu() {
        // agy 把用户发的编号列表原样显示（第一行带 >），下面接着是它在干的活：不是菜单
        let screen = "它在问：有哪些需要避雷？\n> 1. 手机已经连接\n  2. 你自己下载安装注册\n  3. 你自己来确定\n  4. 理工男，工程男，IT男，AI男\n\n✦ 好的，我先检查手机连接状态，然后去应用商店下载安装。\n  运行 adb devices -l\n\nGemini 4 Neon (High) | Ctx剩余: 95% | 用量剩余 80%";
        assert!(parse_menu(screen).is_none());
        // 真菜单：选项下面只有提示
        let real = "Do you want to proceed?\n❯ 1. Yes\n  2. No, and tell Claude what to do differently\n\nEsc to cancel · Tab to amend";
        assert_eq!(parse_menu(real).map(|m| m.options.len()), Some(2));
    }

    #[test]
    fn extra_dirs_never_swallow_the_message() {
        let s = claude_resume_script(true, " --model x", 2, true);
        assert!(s.ends_with(r#"--append-system-prompt "$YADE_SYS" "$YADE_PROMPT""#), "{s}");
        assert!(s.contains(r#"--add-dir "$YADE_DIR_1" --resume "$YADE_SESSION" --model x"#), "{s}");
    }

    #[test]
    fn a_local_server_is_not_a_stuck_command() {
        let procs = [(10, 1, 99, "sh -c dev".to_string()), (11, 10, 99, "db".into()), (20, 1, 99, "sleep 9999".into())];
        let ears = std::collections::HashSet::from([11u32]);
        assert!(serves(10, &procs, &ears) && serves(11, &procs, &ears) && !serves(20, &procs, &ears));
    }

    #[test]
    fn codex_idle_footer_is_not_a_menu() {
        let idle = "› Ask Codex to do anything\n  Context 96% left · GPT-6.3-Astra\n  xhigh · ~/code/PacMan · Ready · Approve for me\n  ← for agents · ? for shortcuts";
        assert!(!menu_on_screen(idle));
        assert!(menu_on_screen("Do you trust the files in this folder?\n› 1. Yes, proceed\n  2. No, exit\nPress enter to confirm"));
        let m = parse_menu("WARNING: Claude Code running in Bypass Permissions mode\nIn Bypass Permissions mode, Claude Code will not ask for your approval before running potentially\ndangerous commands.\nhttps://code.claude.com/docs/en/security\n❯ No, exit\n  Yes, I accept\nenter to confirm · esc to cancel").unwrap();
        assert_eq!(m.options.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), vec!["@0", "@1"]);
        assert_eq!(m.shown, vec!["不同意，退出", "同意"]);
    }

    #[test]
    fn a_command_run_for_gemini_comes_back_with_its_output() {
        let s = std::time::Duration::from_secs(20);
        let t = run_and_tell("echo hi_$((40+2)); echo bad >&2; exit 3", "/tmp", s).unwrap();
        assert!(t.contains("\n!echo hi_") && t.contains("（退出码 3）") && t.ends_with("hi_42\nbad"), "{t}");
        assert!(bang_cmd(&t).is_none());
        assert!(run_and_tell("true # 没输出", "/tmp", s).unwrap().ends_with("（没有输出）"));
        assert!(run_and_tell("sleep 60", "/tmp", std::time::Duration::from_secs(3)).unwrap().contains("已停掉"));
    }

    #[test]
    fn reads_terminal_menus() {
        let claude = "Do you want to proceed?\n❯ 1. Yes\n  2. Yes, and don't ask again\n  3. No, and tell Claude what to do differently (esc)";
        let m = parse_menu(claude).unwrap();
        assert_eq!(m.question, "Do you want to proceed?");
        assert_eq!(m.options[0], ("1".to_string(), "Yes".to_string()));
        assert_eq!(m.options.len(), 3);
        assert_eq!(parse_menu("两个仓库都已经是最新的\n- 后端 main\n❯ "), None);
        // 回复里出现的编号列表不算（没有选中箭头）
        assert_eq!(parse_menu("步骤：\n1. 拉代码\n2. 跑测试\n❯ "), None);
        // Gemini 在想的那行不是菜单
        assert_eq!(parse_menu("✦ 正在看代码\n⠋ Thinking… (esc to cancel, 5s)\nGemini 4 Neon (High) | Ctx剩余: 95%"), None);
        assert!(!menu_on_screen("⠋ Thinking… (esc to cancel, 5s)\n"));
        // agy 1.6.3 没装状态栏时的真实画面：干活时底栏就是这句，不是在问
        let busy = "> 先看一下怎么弄？\n● Running (sleep 4) (ctrl+o to expand)\n⣷ Running command... 4s\n────\n>\n────\nesc to cancel                                        auto · Gemini Neon · high\n";
        assert_eq!(parse_menu(busy), None);
        assert!(!menu_on_screen(busy));
        // 同一个底栏，上面真有确认框的照样认得出
        let ask = "Requesting permission for:\n   touch a.txt\nRun this command?\n> 1. Yes, run command\n  2. Yes, and always allow in this conversation for commands that start with 'touch'\n  3. No, cancel\n  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command\nesc to cancel                                        Gemini Neon · high\n";
        let m = parse_menu(ask).unwrap();
        assert_eq!((m.options.len(), m.detail.clone(), m.title.as_str()), (3, vec!["touch a.txt".to_string()], "要运行下面这条命令吗？"));
        assert_eq!(m.shown, vec!["同意，运行", "同意，这个对话里同类命令都不再问", "不运行"]);
        // 下一条命令问的话一样，也要分得出不是同一次
        assert_ne!(m.question, parse_menu(&ask.replace("touch a.txt", "touch b.txt")).unwrap().question);
        let trust = "Do you trust the contents of this project?\nAntigravity CLI requires permission to read, edit, and execute files here.\n> Yes, I trust this folder\n  No, exit\n  ↑/↓ Navigate · enter Confirm\n                                        auto · Gemini Neon · high\n";
        assert!(menu_on_screen(trust));
        // Gemini 压缩上下文：时间写在前面；下面是空输入框和状态栏
        let compact = "结论：pass？没有 Must Fix。\n> /compact\n⣽ Compacting conversation… (1m 34s · esc to cancel)\n────\n>\n────\nGemini Neon (High) | Ctx剩余: 5% | 用量剩余: 3p-5h: 100% | gemini-5h: 87.4% (30m) |\n";
        assert_eq!(parse_menu(compact), None);
        assert!(!menu_on_screen(compact) && live::working_on_screen(compact));
        // 真的确认框旁边还有进度行：照样认得出
        assert!(menu_on_screen("⣽ Running… (3s · esc to cancel)\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n\nEsc to cancel · Tab to amend\n"));
        // 上面回复里的编号列表不混进菜单
        let m = parse_menu("1. 检查配置\n2. 运行测试\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n  3. No, and tell Claude what to do differently\n\nEsc to cancel").unwrap();
        assert_eq!(m.options.iter().map(|(k, l)| format!("{k}{l}")).collect::<Vec<_>>(), vec!["1Yes", "2No", "3No, and tell Claude what to do differently"]);
        let agy2 = "Accessing workspace:\n/tmp\nDo you trust the contents of this project?\nAntigravity CLI requires permission to read, edit, and execute files here.\n> Yes, I trust this folder\nNo, exit\n↑/↓ Navigate · enter Confirm";
        let m = parse_menu(agy2).unwrap();
        assert_eq!(m.options, vec![("@0".to_string(), "Yes, I trust this folder".to_string()), ("@1".to_string(), "No, exit".to_string())]);
        let codex = "Would you like to run the following command?\n$ git pull\n› 1. Yes, proceed (y)\n  2. No (esc)";
        let m = parse_menu(codex).unwrap();
        assert_eq!((m.title.as_str(), m.shown.clone(), m.detail.clone()), ("要运行下面这条命令吗？", vec!["同意".to_string(), "不同意".to_string()], vec!["$ git pull".to_string()]));
    }
}

#[cfg(test)]
mod ask_tests {
    use super::*;

    #[test]
    fn finds_unanswered_question() {
        let ask = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{"questions":[{"question":"哪两个？","header":"项目","multiSelect":false,"options":[{"label":"A","description":"a"},{"label":"B"}]}]}}]}}"#;
        let a = parse_asking(ask).unwrap();
        assert_eq!((a.tool.as_str(), a.questions[0].options.len(), a.questions[0].options[1].label.as_str()), ("t1", 2, "B"));
        let done = format!("{ask}\n{}", r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#);
        assert!(parse_asking(&done).is_none());
    }
}

#[cfg(test)]
mod slash_tests {
    #[test]
    fn lists_real_commands() {
        let c = super::slash_commands("claude".into(), None);
        assert!(c.iter().any(|x| x.name == "compact"));
        eprintln!("SLASH claude {} 条，例如 {:?}", c.len(), c.iter().skip(6).take(3).map(|x| (&x.name, &x.desc)).collect::<Vec<_>>());
        let x = super::slash_commands("codex".into(), None);
        eprintln!("SLASH codex {} 条，例如 {:?}", x.len(), x.iter().skip(6).take(2).map(|x| (&x.name, &x.desc)).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod title_tests {
    #[test]
    fn names_tasks_whose_first_message_has_content() {
        assert!(super::has_substance("file:///Users/x/.yolo/ade/reports/wiggle-112.html 这个分析太浅了，需要加上今天的1.1.1和1.1.0版本的比较"));
        assert!(!super::has_substance("https://ganbalu.feishu.cn/wiki/FZa3wKumui8XJ6kkEn6cgCUB"));
        assert!(!super::has_substance("看一下"));
        assert!(super::names_itself("登录改版数据跟踪"));
        assert!(!super::names_itself("看下这个\n里面的报错"));
        assert!(!super::names_itself("/Users/x/a.md"));
        assert!(!super::names_itself("对比一下新旧两个版本的留存和收入，看看哪里变差了，再给出改进建议"));
        assert_eq!(super::without_note("Uno 查数改造（待安全评审）"), "Uno 查数改造");
        assert_eq!(super::without_note("修复 md(text) 的缩进"), "修复 md(text) 的缩进");
        assert_eq!(super::without_note("（待评审）"), "（待评审）");
        // 又聊了不少才再看一眼名字：光有 ADE 的通知、刚看过、它还没说几句，都不看
        let m = |role: &str, text: &str, at: i64| yade_core::model::Message { role: role.into(), text: text.into(), at, ..Default::default() };
        let long = "改好了".repeat(200);
        let talk = vec![m("compact", "", 100), m("user", "1A 你来改", 200), m("assistant", &long, 300)];
        assert!(super::talked_since(&talk, 100, 700_000));
        // 它自己接着说了一大段也算
        assert!(super::talked_since(&talk, 250, 700_000));
        assert!(!super::talked_since(&talk, 100, 500_000));
        assert!(!super::talked_since(&talk[..2], 100, 700_000));
        // 子任务、接待交回来以后聊的也算
        assert!(super::talked_since(&[m("user", "[ADE · 子任务进展] x", 200), m("assistant", &long, 300)], 100, 700_000));
        // 收下话没动静：45 秒后重开；在干活、有确认框、你在打字、有后台命令、对话里有了新内容的都不动
        assert!(super::hung(100_000, 50_000, 0, false, false, 0, false));
        assert!(!super::hung(80_000, 50_000, 0, false, false, 0, false));
        assert!(!super::hung(100_000, 50_000, 50_500, false, false, 0, false));
        assert!(!super::hung(100_000, 50_000, 0, true, false, 0, false));
        assert!(!super::hung(100_000, 50_000, 0, false, true, 0, false));
        assert!(!super::hung(100_000, 50_000, 0, false, false, 90_000, false));
        assert!(!super::hung(100_000, 50_000, 0, false, false, 0, true));
        // 名字还是原话 / 链接 / 新任务：要补起；起过的、短原话不动
        let ask = "刚才执行了一半的promotion_revenue_record 的清理任务，被我不小心把任务关了，你看看重新启动一下";
        assert!(super::raw_title(ask, Some(ask)));
        assert!(super::raw_title("刚才执行了一半的promotion_revenue_record 的清理任务…", Some(ask)));
        assert!(super::raw_title("https://a.cn/wiki/x", None));
        assert!(super::raw_title("新任务（Claude）", None));
        assert!(!super::raw_title("重新启动promotion_revenue_record清理任务", Some(ask)));
        assert!(!super::raw_title("把项目代码拉到最新", Some("把项目代码拉到最新")));
        assert!(!super::has_substance("/Users/x/code/a.md ~/b.md"));
    }
}

#[cfg(test)]
mod bare_cmd_tests {
    #[test]
    fn workers_whose_program_is_gone_are_not_running_commands() {
        let w = "/opt/bin/python3 -c from multiprocessing.spawn import spawn_main; spawn_main(tracker_fd=9, pipe_handle=17) --multiprocessing-fork";
        assert!(super::leftover(1, w) && super::leftover(1, "python3 -c from multiprocessing.resource_tracker import main;main(8)"));
        // 主程序还在、或者是别的脚本：照常列出来
        assert!(!super::leftover(4321, w));
        assert!(!super::leftover(1, "python3 train.py --multiprocessing") && !super::leftover(1, "python3 -c import time; time.sleep(600)"));
    }

    #[test]
    fn claude_wrapper_is_removed() {
        let w = |c: &str| format!("source /Users/a/.claude/shell-snapshots/snapshot-zsh-x.sh 2>/dev/null || true && \\builtin setopt X && eval {c} < /dev/null && pwd -P >| /tmp/claude-1-cwd");
        assert_eq!(super::bare_cmd(&w("'for i in 1 2; do\\012  echo '\"'\"'a'\"'\"'; done'")), "for i in 1 2; do echo 'a'; done");
        assert_eq!(super::bare_cmd(&w("ls")), "ls");
        // 等别家模型看的：脚本直接跑的（Gemini）、套了壳的（Claude）都认得；只是提到、别的 ade 命令不算
        assert_eq!(super::consult_of("/bin/bash /Users/me/.yolo/ade/bin/ade call --by codex --timeout 180 看下方案"), Some("Codex"));
        assert_eq!(super::consult_of(&w("'cd /tmp && ade call --timeout 60 --by gemini \"看下\"'")), Some("Gemini"));
        assert_eq!(super::consult_of(&w("'grep -n \"ade call --by codex\" a.md'")), None);
        assert_eq!(super::consult_of("/bin/bash /Users/me/.yolo/ade/bin/ade review --by codex"), None);
        assert_eq!(super::bare_cmd("npm run dev && eval x"), "npm run dev && eval x");
    }
}

#[cfg(test)]
mod review_args_test {
    use super::review_args;
    #[test]
    fn focus_first() {
        let s = |x: &str| Some(x.to_string());
        assert_eq!(review_args(s("评审方案 /a/b.md"), None), (None, s("评审方案 /a/b.md")));
        assert_eq!(review_args(s("check the plan"), s("more")), (None, s("check the plan\nmore")));
        assert_eq!(review_args(s("d8883182"), s("重点")), (s("d8883182"), s("重点")));
        assert_eq!(review_args(s(""), s("重点")), (None, s("重点")));
        assert_eq!(review_args(None, None), (None, None));
    }
}

#[cfg(test)]
mod job_peek_tests {
    use super::*;

    #[test]
    fn output_tail_is_readable_text() {
        assert_eq!(out_tail(b"\x1b[32mok\x1b[0m a\n10%\r50%\r90%\nend\r\n\n", false).as_deref(), Some("ok a\n90%\nend"));
        assert_eq!(out_tail(b"lf line\nwhole\n", true).as_deref(), Some("whole"));
        assert_eq!(out_tail(b"PNG\0\0", false), None);
        assert_eq!(out_tail(b"", false).as_deref(), Some(""));
        let many = (0..100).map(|i| i.to_string()).collect::<Vec<_>>().join("\n");
        assert!(out_tail(many.as_bytes(), false).unwrap().starts_with("40\n"));
    }

    #[test]
    fn full_command_keeps_its_lines() {
        let l = "/bin/zsh -c source /u/.claude/shell-snapshots/snap.sh 2>/dev/null || true && eval 'for i in 1 2; do\\012  echo '\"'\"'a'\"'\"'\\012done' < /dev/null && pwd -P >| /tmp/x";
        assert_eq!(bare_lines(inner_cmd(l)), "for i in 1 2; do\n  echo 'a'\ndone");
        assert_eq!(bare_cmd(inner_cmd(l)), "for i in 1 2; do echo 'a' done");
        assert_eq!(bare_lines(inner_cmd("sh -c a\\012b")), "a\nb");
    }

    #[test]
    fn reads_what_a_running_command_printed() {
        let f = std::env::temp_dir().join(format!("yade-peek-{}", std::process::id()));
        let mut c = std::process::Command::new("/bin/sh").args(["-c", "echo hello; sleep 20 | cat"]).stdout(std::fs::File::create(&f).unwrap()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        let tree = process_tree(c.id());
        let out = job_output(&tree);
        let _ = std::process::Command::new("/bin/kill").args(&tree).status();
        let _ = c.wait();
        let _ = std::fs::remove_file(&f);
        assert_eq!(out.as_deref(), Some("hello"));
    }
}
