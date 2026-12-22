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
    base().join("run/schedules.json")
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

/// 各任务的对话记录在哪：Claude 的（含 ADE 之外开的）和 ADE 开的 Codex
fn records(app: &App) -> Vec<(String, PathBuf)> {
    let known: std::collections::HashSet<String> = app.scanner.overview(&app.store).conversations.into_iter().map(|c| c.id).chain(app.store.tasks().into_iter().map(|t| t.id)).collect();
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(yade_core::home().join(".claude/projects"))
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .filter_map(|f| {
            let p = f.path();
            let id = p.file_name()?.to_str()?.strip_suffix(".jsonl")?.to_string();
            known.contains(&id).then_some((id, p))
        })
        .collect();
    out.extend(app.store.tasks().into_iter().filter(|t| t.cli == "codex" && t.host.is_none()).filter_map(|t| yade_core::codex_log::known(&t.id).map(|p| (t.id, p))));
    out
}

/// 马上给出现有的；对话记录在后面接着扫，扫完有变化页面再刷
#[tauri::command]
pub async fn schedules_list(handle: tauri::AppHandle, app: State<'_, Shared>) -> Result<serde_json::Value, String> {
    let app = app.inner().clone();
    let a = app.clone();
    let out = crate::blocking(move || list(&a)).await?;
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
    Ok(serde_json::json!({"list": out, "scanning": first}))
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
