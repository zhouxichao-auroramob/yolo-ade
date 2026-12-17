//! 各台机器上的 CLI 自动升级、自动生效（用户 12-15 要的）：ADE 开起来 1 分钟后、之后每 6 小时，
//! 对本机和每台远程机器上装了的 CLI 跑它自己的升级命令；版本变了就刷新那台机器的型号表（新型号马上能选），
//! 本机空闲的 Claude 任务接着原对话重开到新版本，在干活的等它空下来；其他 CLI 下次开任务就是新版本。

use std::time::Duration;

use tauri::Emitter;
use yade_core::models;

use crate::Shared;

const FIRST_DELAY: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// 任务这么久没输出、没人打字，算空闲，可以换新版本重开
const IDLE_MS: i64 = 60_000;

pub fn start(handle: tauri::AppHandle, app: Shared) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_DELAY);
        refresh_missing_variants(&handle, &app);
        loop {
            run_once(&handle, &app);
            std::thread::sleep(EVERY);
        }
    });
}

/// 本机型号表是空的、或者只有「默认型号」占位的（比如以前 agy 的列表没认出来）：启动时重新读一遍
fn refresh_missing_variants(handle: &tauri::AppHandle, app: &Shared) {
    let mut list: Vec<models::LocalModel> = app.store.models().into_iter().filter(|m| m.host.is_none()).collect();
    let mut changed = false;
    for m in list.iter_mut().filter(|m| m.kind != "none" && m.variants.iter().all(|v| v.id.is_empty())) {
        models::refresh_variants(std::slice::from_mut(m), None);
        changed |= m.variants.iter().any(|v| !v.id.is_empty());
    }
    if changed {
        let _ = app.store.save_models(None, &list);
        let _ = handle.emit("models-progress", serde_json::json!({"host": null, "models": list, "trying": []}));
    }
}

fn run_once(handle: &tauri::AppHandle, app: &Shared) {
    let mut machines: Vec<Option<models::Host>> = vec![None];
    machines.extend(app.store.hosts().into_iter().map(Some));
    // 每台机器、每个 CLI 同时升；哪个升完哪个马上生效，不等慢的
    std::thread::scope(|s| {
        for h in &machines {
            let host_id = h.as_ref().map(|x| x.id.clone());
            let clis: Vec<String> = app.store.models().into_iter().filter(|m| m.host == host_id && m.kind != "none").map(|m| m.cli().to_string()).collect();
            for cli in clis {
                let (h, host_id) = (h.clone(), host_id.clone());
                s.spawn(move || update_one(handle, app, h.as_ref(), host_id, &cli));
            }
        }
    });
}

/// 升一个 CLI；版本变了就刷新它的型号、告诉页面，Claude 还要把本机空闲的任务换到新版本
fn update_one(handle: &tauri::AppHandle, app: &Shared, h: Option<&models::Host>, host_id: Option<String>, cli: &str) {
    let Some(cmd) = models::update_command(cli) else { return };
    let version = || models::run_on(h, &format!("{cli} --version 2>&1 | head -1"), 30).and_then(|o| models::pick_version(&o));
    let before = version();
    if before.is_none() {
        return;
    }
    // 本机的 Codex 用 npm 升级，升的那几十秒里文件会被换掉，正在跑的 Codex 跑命令会报「host executable was not found」：
    // 等本机的 Codex 任务都闲下来（最多等 1 小时）再升
    if cli == "codex" && h.is_none() {
        let deadline = std::time::Instant::now() + Duration::from_secs(3600);
        while std::time::Instant::now() < deadline && codex_busy(app) {
            std::thread::sleep(Duration::from_secs(30));
        }
    }
    models::run_on(h, &format!("{cmd} 2>&1 | tail -3"), 900);
    let after = version();
    if after.is_none() || after == before {
        return;
    }
    // 同一台机器上几个 CLI 可能同时升完：改存储时排个队
    static SAVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SAVE.lock().unwrap();
    let mut list: Vec<models::LocalModel> = app.store.models().into_iter().filter(|m| m.host == host_id).collect();
    if let Some(m) = list.iter_mut().find(|m| m.cli() == cli) {
        m.version = after.clone();
        models::refresh_variants(std::slice::from_mut(m), h);
    }
    let _ = app.store.save_models(host_id.as_deref(), &list);
    let _ = handle.emit("models-progress", serde_json::json!({"host": host_id, "models": list, "trying": []}));
    let place = h.map_or("本机".to_string(), |x| x.name.clone());
    let _ = handle.emit("notice", format!("{place}：{} 升到了 {}", models::display_name(cli), after.unwrap_or_default()));
    if (cli == "claude" || cli == "codex") && h.is_none() {
        restart_cli_tasks(handle.clone(), app.clone(), cli.to_string());
    }
}

/// 本机在跑的 Claude 任务换到新版本：空闲的马上接着原对话重开，在干活的等它空下来（最多等 2 小时）
/// 本机有没有 Codex 任务在干活（终端一分钟内还在输出）
fn codex_busy(app: &Shared) -> bool {
    let now = yade_core::now_ms();
    app.store.tasks().iter().filter(|t| t.cli == "codex" && t.host.is_none()).any(|t| app.terminals.activity(&t.id).is_some_and(|(alive, last)| alive && now - last < 60_000))
}

fn restart_cli_tasks(handle: tauri::AppHandle, app: Shared, cli: String) {
    std::thread::spawn(move || {
        let mut pending: Vec<String> = app
            .store
            .tasks()
            .into_iter()
            .filter(|t| t.cli == cli && t.host.is_none() && app.terminals.activity(&t.id).is_some_and(|(alive, _)| alive))
            .map(|t| t.id)
            .collect();
        let deadline = std::time::Instant::now() + Duration::from_secs(2 * 3600);
        while !pending.is_empty() && std::time::Instant::now() < deadline {
            let now = yade_core::now_ms();
            pending.retain(|id| {
                let Some((alive, last)) = app.terminals.activity(id) else { return false };
                if !alive {
                    return false;
                }
                let idle = now - last > IDLE_MS && app.terminals.last_input(id).is_none_or(|t| now - t > IDLE_MS) && !crate::in_menu(&app, id);
                if !idle {
                    return true;
                }
                let Some(t) = app.store.tasks().into_iter().find(|t| &t.id == id) else { return false };
                let Some(cwd) = t.cwd.clone().or_else(|| app.store.project(&t.project).map(|p| p.path)) else { return false };
                app.terminals.kill(id);
                // 旧的 Claude 收到挂断还要存一下才退：等它真退了再接回，不然会当成「还在别处开着」
                for _ in 0..60 {
                    if !app.scanner.overview(&app.store).conversations.iter().any(|c| &c.id == id && c.live) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                if crate::resume_task(&handle, &app, id, cwd, None, false).is_ok() {
                    let _ = handle.emit("tasks-changed", ());
                }
                false
            });
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}
