//! 给 ADE 里建的任务补上实时状态：读 Claude 的会话文件，不导入任何已有会话。
//! 来源：~/.claude/sessions/<pid>.json（正在运行的）和 ~/.claude/projects/*/*.jsonl（最近的记录）。
//! 每次刷新只做 stat；记录开头按「路径 + 修改时间」缓存，文件没变就不重读。
//! bot-listen 在后台起的处理进程（claude -p）不单列成对话，挂到它服务的主会话下面。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use crate::model::{BackgroundRun, Conversation, ConversationDetail, Overview, Project};
use crate::transcript::{self, Head};
use crate::{home, now_ms, relay, store::Store, tilde};

const RECENT_DAYS: i64 = 7;

struct Live {
    name: Option<String>,
    status: String,
    /// 最近一次收到话的时间
    prompted: i64,
}

impl Live {
    /// 真在干活：闲着时压缩上下文也写 busy，不算。刚收到话的那一会儿还没写进记录（要先跑 hook），照它说的算
    fn working(&self, record: Option<&Path>) -> bool {
        self.status == "busy" && (now_ms() - self.prompted < 20_000 || !record.is_some_and(transcript::at_rest))
    }
}

/// 会话发现器：持有记录开头的缓存，供界面反复刷新。
#[derive(Default)]
pub struct Scanner {
    heads: Mutex<HashMap<PathBuf, (i64, Head)>>,
}

fn pid_alive(pid: i64) -> bool {
    // kill(pid, 0) 只检查进程在不在，不发信号；僵尸进程（已经退出、父进程还没收走）kill 也会成功，要另外排除
    pid > 0 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 && !zombie(pid)
}

#[cfg(target_os = "macos")]
fn zombie(pid: i64) -> bool {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) };
    // macOS 上僵尸进程查不到信息（ESRCH），kill(pid, 0) 却成功；查得到就看状态（SZOMB = 5）
    if n <= 0 {
        return std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    }
    info.pbi_status == 5
}

#[cfg(not(target_os = "macos"))]
fn zombie(pid: i64) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.rsplit_once(") ").is_some_and(|(_, r)| r.starts_with('Z')))
}

/// 会话 id → 正在运行的会话
fn live_sessions() -> HashMap<String, Live> {
    let mut out = HashMap::new();
    let Ok(entries) = fs::read_dir(home().join(".claude/sessions")) else { return out };
    for e in entries.flatten() {
        let Ok(text) = fs::read_to_string(e.path()) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(id) = v.get("sessionId").and_then(Value::as_str) else { continue };
        if !pid_alive(v.get("pid").and_then(Value::as_i64).unwrap_or(0)) {
            continue;
        }
        out.insert(
            id.to_string(),
            Live {
                name: v.get("name").and_then(Value::as_str).map(str::to_string),
                status: v.get("status").and_then(Value::as_str).unwrap_or("idle").to_string(),
                prompted: v.get("promptedAt").and_then(Value::as_i64).unwrap_or(0),
            },
        );
    }
    out
}

fn modified_ms(p: &Path) -> i64 {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 会话 id → (记录文件, 修改时间)
type Files = std::sync::Arc<HashMap<String, (PathBuf, i64)>>;

/// 有几千个文件，刚打开时十几处同时要：一秒内的共用一次，不各扫各的
fn transcripts() -> Files {
    static LAST: Mutex<Option<(std::time::Instant, Files)>> = Mutex::new(None);
    let mut g = LAST.lock().unwrap();
    if let Some((at, f)) = g.as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(1) {
            return f.clone();
        }
    }
    let f = std::sync::Arc::new(scan_transcripts());
    *g = Some((std::time::Instant::now(), f.clone()));
    f
}

fn scan_transcripts() -> HashMap<String, (PathBuf, i64)> {
    let mut out = HashMap::new();
    let Ok(dirs) = fs::read_dir(home().join(".claude/projects")) else { return out };
    for d in dirs.flatten() {
        let Ok(files) = fs::read_dir(d.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()).map(str::to_string) {
                let m = modified_ms(&p);
                out.insert(stem, (p, m));
            }
        }
    }
    out
}

pub fn project_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

impl Scanner {
    fn head(&self, path: &Path, mtime: i64) -> Head {
        let mut cache = self.heads.lock().unwrap();
        if let Some((m, h)) = cache.get(path) {
            // 开头一旦拿到标题就不会再变，只有还没标题的新会话才在文件变化时重读
            if h.title.is_some() || *m == mtime {
                return h.clone();
            }
        }
        let h = transcript::read_head(path);
        cache.insert(path.to_path_buf(), (mtime, h.clone()));
        h
    }

    /// 最近 7 天的后台处理记录：主会话 id → [(记录 id, 时间)]
    fn background_runs(&self, files: &HashMap<String, (PathBuf, i64)>, cutoff: i64) -> HashMap<String, Vec<(String, i64)>> {
        let mut out: HashMap<String, Vec<(String, i64)>> = HashMap::new();
        for (id, (p, m)) in files.iter().filter(|(_, (_, m))| *m >= cutoff) {
            let h = self.head(p, *m);
            if let (true, Some(parent)) = (h.background, h.parent) {
                out.entry(parent).or_default().push((id.clone(), *m));
            }
        }
        out
    }

    /// 只显示 ADE 里建的项目和任务。任务的状态、标题、飞书分身从 Claude 的会话文件里补。
    pub fn overview(&self, store: &Store) -> Overview {
        let live = live_sessions();
        let files = transcripts();
        let listeners = relay::listeners();
        let cutoff = now_ms() - RECENT_DAYS * 86_400_000;
        let runs = self.background_runs(&files, cutoff);
        let rows = store.projects();
        let convs: Vec<Conversation> = store
            .tasks()
            .into_iter()
            .map(|t| {
                let lv = live.get(&t.id);
                let file = files.get(&t.id);
                let head = file.map(|(p, m)| self.head(p, *m)).unwrap_or_default();
                let status = match lv {
                    Some(l) if l.working(file.map(|(p, _)| p.as_path())) => "busy",
                    Some(_) => "idle",
                    None => "ended",
                };
                Conversation {
                    // 没带问题直接打开的，用它第一句话当标题
                    title: if t.title.starts_with("新任务") { head.title.unwrap_or(t.title) } else { t.title },
                    name: lv.and_then(|l| l.name.clone()),
                    status: status.into(),
                    live: lv.is_some(),
                    last_at: file.map_or(t.created_at, |f| f.1.max(t.created_at)),
                    created_at: t.created_at,
                    lead: false,
                    attention: None,
                    note: None,
                    brief: None,
                    doing: None,
                    jobs: vec![],
                    // Claude 开的子代理：最近 6 小时有动静的任务才看（Codex、agy 的在 ADE 那边按它们的记录补）
                    subs: match file {
                        Some((p, m)) if t.cli == "claude" && now_ms() - *m < 6 * 3_600_000 => crate::subagents::of("claude", p, now_ms()),
                        _ => vec![],
                    },
                    tags: store.tags(&t.id),
                    feishu: listeners.get(&t.id).map(|l| l.name.clone()),
                    background_runs: runs.get(&t.id).map_or(0, Vec::len),
                    terminal: false,
                    cwd: t.cwd.clone().unwrap_or_else(|| rows.iter().find(|p| p.id == t.project).map_or_else(|| t.project.clone(), |p| p.path.clone())),
                    parent: t.parent.clone(),
                    role: t.role.clone(),
                    model: t.model.clone(),
                    effort: t.effort.clone(),
                    archived: t.archived,
                    report: None,
                    host: t.host.clone().or_else(|| rows.iter().find(|p| p.id == t.project).and_then(|p| p.host.clone())),
                    project: t.project,
                    cli: t.cli,
                    id: t.id,
                }
            })
            .collect();

        let hosts = store.hosts();
        let projects = rows
            .into_iter()
            .map(|row| {
                let (pid, path, name) = (row.id, row.path, row.name);
                let cs: Vec<&Conversation> = convs.iter().filter(|c| c.project == pid).collect();
                let live = cs.iter().filter(|c| c.live).count();
                let status = if cs.iter().any(|c| c.status == "busy") { "run" } else if live > 0 { "idle" } else { "done" };
                Project {
                    host: row.host.clone(),
                    dirs: store.project_dirs(&pid).iter().map(|d| tilde(d)).collect(),
                    name,
                    path_display: match hosts.iter().find(|h| Some(&h.id) == row.host.as_ref()) {
                        Some(h) if path.starts_with(&h.home) => format!("~{}", &path[h.home.len()..]),
                        Some(_) => path.clone(),
                        None => tilde(&path),
                    },
                    status: status.into(),
                    live,
                    conversations: cs.len(),
                    feishu: cs.iter().filter(|c| c.feishu.is_some()).count(),
                    added_at: row.added_at,
                    path,
                    id: pid,
                }
            })
            .collect();
        Overview { projects, conversations: convs, generated_at: now_ms() }
    }

    /// 只看上下文用了多少（不读消息），ADE 定时看要不要替它压缩
    pub fn context(&self, store: &Store, id: &str) -> Option<crate::model::ContextUse> {
        let task = store.tasks().into_iter().find(|t| t.id == id)?;
        match task.cli.as_str() {
            "claude" => transcripts().get(id).and_then(|(p, _)| transcript::context_of(p, claude_default_model().as_deref(), task.model.as_deref())),
            "codex" => {
                let cwd = task.cwd.clone().or_else(|| store.project(&task.project).map(|p| p.path))?;
                crate::codex_log::find(id, &cwd, task.created_at, &task.title).and_then(|p| crate::codex_log::context_of(&p))
            }
            "agy" => crate::agy_log::find(id, &store.dir_of(&task), task.created_at, &task.title).and_then(|p| crate::agy_log::context_of(&p)),
            _ => None,
        }
    }

    pub fn detail(&self, store: &Store, id: &str) -> Option<ConversationDetail> {
        self.detail_n(store, id, 60)
    }

    /// 末尾 limit 条消息（页面点「往前看」时要更多）
    /// 这个任务的对话记录文件（Claude、Codex）
    pub fn record_of(&self, store: &Store, id: &str) -> Option<std::path::PathBuf> {
        if let Some((p, _)) = transcripts().get(id) {
            return Some(p.clone());
        }
        let t = store.tasks().into_iter().find(|t| t.id == id && t.cli == "codex")?;
        let c = self.overview(store).conversations.into_iter().find(|c| c.id == id)?;
        crate::codex_log::find(id, &c.cwd, t.created_at, &t.title)
    }

    /// 一步的命令 / 输出全文，给「复制」用；shown 是页面上那段（截过的）
    pub fn step_text(&self, store: &Store, id: &str, step: &str, out: bool, shown: &str) -> Option<String> {
        if step.starts_with("agy-") {
            let t = store.tasks().into_iter().find(|t| t.id == id)?;
            return crate::agy_log::command_of(&crate::agy_log::find(id, &store.dir_of(&t), t.created_at, &t.title)?, step, shown).filter(|_| !out);
        }
        crate::transcript::step_text(&self.record_of(store, id)?, step, out)
    }

    pub fn detail_n(&self, store: &Store, id: &str, limit: usize) -> Option<ConversationDetail> {
        let limit = limit.clamp(1, 5000);
        let conversation = self.overview(store).conversations.into_iter().find(|c| c.id == id)?;
        let files = transcripts();
        let task = store.tasks().into_iter().find(|t| t.id == id);
        // Claude 读它的对话记录；Codex 读它自己的会话记录（按工作目录和开始时间对上）；Gemini（agy）读它自己的会话库
        let ((messages, activity, model), context) = match files.get(id) {
            Some((p, _)) => (transcript::read_tail(p, limit), transcript::context_of(p, claude_default_model().as_deref(), task.as_ref().and_then(|t| t.model.as_deref()))),
            None if conversation.cli == "codex" => task
                .as_ref()
                .and_then(|t| crate::codex_log::find(id, &conversation.cwd, t.created_at, &t.title))
                .map(|p| (crate::codex_log::read(&p, limit), crate::codex_log::context_of(&p)))
                .unwrap_or_default(),
            None if conversation.cli == "agy" => task
                .as_ref()
                .and_then(|t| crate::agy_log::find(id, &conversation.cwd, t.created_at, &t.title))
                .map(|p| (crate::agy_log::read(&p, limit), crate::agy_log::context_of(&p)))
                .unwrap_or_default(),
            None => Default::default(),
        };
        let cutoff = now_ms() - RECENT_DAYS * 86_400_000;
        let mut background: Vec<BackgroundRun> = self
            .background_runs(&files, cutoff)
            .remove(id)
            .unwrap_or_default()
            .into_iter()
            .map(|(run, at)| {
                let said = files.get(&run).and_then(|(p, _)| transcript::read_tail(p, 1).1.said);
                BackgroundRun { id: run, at, said }
            })
            .collect();
        background.sort_by(|a, b| b.at.cmp(&a.at));
        background.truncate(20);
        let more = messages.len() >= limit;
        let swap = files.get(id).and_then(|(p, _)| transcript::swap_of(p))
            // 用户后来选的就是它换成的那个：不算换走
            .filter(|s| task.as_ref().and_then(|t| t.model.as_deref()) != Some(s.to.as_str()));
        Some(ConversationDetail { conversation, messages, activity, model, background, context, more, swap, nudge: None })
    }
}

/// Claude Code 默认用的模型（~/.claude/settings.json 的 model，比如 opus[1m]）：看上下文上限用
fn claude_default_model() -> Option<String> {
    let text = std::fs::read_to_string(crate::home().join(".claude/settings.json")).ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()?.get("model")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod zombie_tests {
    #[test]
    fn zombie_is_not_alive() {
        // 起一个立刻退出的子进程、不 wait：它就是僵尸
        let child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id() as i64;
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(unsafe { libc::kill(pid as libc::pid_t, 0) } == 0, "僵尸进程 kill(0) 也成功");
        assert!(super::zombie(pid));
        assert!(!super::pid_alive(pid));
        assert!(super::pid_alive(std::process::id() as i64));
        drop(child);
    }
}
