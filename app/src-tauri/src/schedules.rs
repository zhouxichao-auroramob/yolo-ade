//! 定时任务页：列出来、开关、删除、撤销。真正的读写在 yade_core::schedules。
use crate::{err, App, Shared};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tauri::{Emitter, State};
use yade_core::schedules::{self, Index, Sched};

static INDEX: std::sync::Mutex<Option<Index>> = std::sync::Mutex::new(None);
static SCANNING: AtomicBool = AtomicBool::new(false);
static SCANNED: AtomicI64 = AtomicI64::new(0);

fn base() -> PathBuf {
    yade_core::home().join(".yolo/ade")
}
fn index_file() -> PathBuf {
    base().join("run/schedules-2.json")
}
fn backup() -> PathBuf {
    base().join("schedules-backup")
}

fn list(app: &App) -> Vec<Sched> {
    let mut dirs: Vec<String> = app.store.projects().into_iter().flat_map(|p| std::iter::once(p.path.clone()).chain(app.store.project_dirs(&p.id))).chain(app.store.tasks().into_iter().filter(|t| t.host.is_none()).filter_map(|t| t.cwd)).collect();
    dirs.sort();
    dirs.dedup();
    let mut g = INDEX.lock().unwrap();
    let ix = g.get_or_insert_with(|| Index::load(&index_file()));
    schedules::all(ix, &dirs, yade_core::now_ms(), |id| app.terminals.activity(id).is_some_and(|(alive, _)| alive))
}

/// 这个任务在会话里定的（终端一关就没了的那种）
pub(crate) fn in_session(app: &App, id: &str) -> Vec<Sched> {
    list(app).into_iter().filter(|s| s.task.as_deref() == Some(id) && s.on && matches!(s.kind.as_str(), "claude" | "wake")).collect()
}

/// 各任务的对话记录在哪：Claude 的（含 ADE 之外开的）和 ADE 开的 Codex
fn records(app: &App) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(yade_core::home().join(".claude/projects"))
        .into_iter()
        .flatten()
        .flatten()
        // claude-mem 自己开的旁听会话不是你的对话
        .filter(|d| !d.file_name().to_string_lossy().contains("observer-sessions"))
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .filter_map(|f| {
            let p = f.path();
            let id = p.file_name()?.to_str()?.strip_suffix(".jsonl")?.to_string();
            Some((id, p))
        })
        .collect();
    out.extend(app.store.tasks().into_iter().filter(|t| t.cli == "codex" && t.host.is_none()).filter_map(|t| yade_core::codex_log::known(&t.id).map(|p| (t.id, p))));
    out
}

/// 马上给出现有的；对话记录在后面接着扫，扫完有变化页面再刷
#[tauri::command]
pub async fn schedules_list(handle: tauri::AppHandle, app: State<'_, Shared>) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    crate::blocking(move || fetch(handle, app)).await
}

pub(crate) fn fetch(handle: tauri::AppHandle, app: Shared) -> serde_json::Value {
    let out = list(&app);
    let first = SCANNED.load(Ordering::Relaxed) == 0 && !index_file().exists();
    if yade_core::now_ms() - SCANNED.load(Ordering::Relaxed) > 30_000 && !SCANNING.swap(true, Ordering::SeqCst) {
        std::thread::spawn(move || {
            // 出错提前退出也要把「在扫」放开
            struct Done;
            impl Drop for Done {
                fn drop(&mut self) {
                    SCANNED.store(yade_core::now_ms(), Ordering::Relaxed);
                    SCANNING.store(false, Ordering::SeqCst);
                }
            }
            {
                let _done = Done;
                let mut ix = Index::load(&index_file());
                ix.scan_many(records(&app));
                ix.save(&index_file());
                *INDEX.lock().unwrap() = Some(ix);
            }
            let _ = handle.emit("schedules-changed", ());
        });
    }
    serde_json::json!({"list": out, "scanning": first})
}

/// 手机要的：命令、长话截短；带上电脑的时区（定时按电脑的钟走）
pub(crate) fn for_phone(handle: tauri::AppHandle, app: Shared) -> serde_json::Value {
    let mut v = fetch(handle, app);
    for s in v["list"].as_array_mut().into_iter().flatten() {
        let d: String = s["detail"].as_str().unwrap_or("").chars().take(500).collect();
        s["detail"] = d.into();
    }
    let zone = std::fs::read_link("/etc/localtime").ok().and_then(|p| p.to_string_lossy().split_once("zoneinfo/").map(|(_, z)| z.to_string()));
    v["zone"] = zone.into();
    v
}

/// 手机上停 / 开、删、撤销、取消
pub(crate) fn phone_do(app: &App, action: &str, req: &serde_json::Value) -> Result<serde_json::Value, String> {
    let sid = req["target"].as_str().unwrap_or("");
    let on = req["on"].as_bool().unwrap_or(true);
    match action {
        "schedule_set" => schedules::set_on(sid, on, &backup())?,
        "schedule_delete" => return Ok(serde_json::json!({"ok": true, "token": schedules::delete(sid, on, &backup())?})),
        "schedule_undo" => schedules::undo(&req["token"], &backup())?,
        // 会话里的定时在 Claude 进程里，只有它自己取消得了（话跟电脑页面上点的一样）
        _ => {
            let mut p = sid.split(':');
            let (kind, task, job) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
            let text = match kind {
                "wake" => "（用户在 ADE 里点了取消）取消你定的自动醒来：调用 ScheduleWakeup，参数 stop: true。只做这一件事，不用多说。".to_string(),
                "claude" if job.chars().all(|c| c.is_ascii_alphanumeric() || c == '+') && !job.is_empty() => format!("（用户在 ADE 里点了取消）用 CronDelete 取消定时 {}（已经没有的跳过）。只做这一件事，不用多说。", job.replace('+', "、")),
                _ => return Err("这一条不是任务里的定时".into()),
            };
            crate::send_to_live_task(app, task.to_string(), text)?;
        }
    }
    Ok(serde_json::json!({"ok": true}))
}

#[tauri::command]
pub async fn schedule_set(id: String, on: bool) -> Result<(), String> {
    crate::blocking(move || schedules::set_on(&id, on, &backup())).await?
}

#[tauri::command]
pub async fn schedule_delete(id: String, on: bool) -> Result<serde_json::Value, String> {
    crate::blocking(move || schedules::delete(&id, on, &backup())).await?
}

#[tauri::command]
pub async fn schedule_undo(token: serde_json::Value) -> Result<(), String> {
    crate::blocking(move || schedules::undo(&token, &backup())).await?.map_err(err)
}
