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
        loop {
            refresh_local_variants(&handle, &app);
            run_once(&handle, &app);
            std::thread::sleep(EVERY);
        }
    });
}

/// 本机各个 CLI 的型号表：启动 1 分钟后、之后每 6 小时重新读一遍（CLI 在 ADE 外面升级了、或者那家上了新型号，都能马上选到）。
/// 读不出来（没联网、没登录）就留着原来的，不清空
fn refresh_local_variants(handle: &tauri::AppHandle, app: &Shared) {
    let mut list: Vec<models::LocalModel> = app.store.models().into_iter().filter(|m| m.host.is_none()).collect();
    let mut changed = false;
    for m in list.iter_mut().filter(|m| m.kind != "none") {
        let before = m.variants.clone();
        models::refresh_variants(std::slice::from_mut(m), None);
        if m.variants.iter().all(|v| v.id.is_empty()) && before.iter().any(|v| !v.id.is_empty()) {
            m.variants = before;
            continue;
        }
        changed |= serde_json::to_string(&m.variants).ok() != serde_json::to_string(&before).ok();
    }
    if changed {
        let _ = app.store.save_models(None, &list);
        // 推给页面的跟 local_models 一样：本机 agy 没选型号时补上它自己的默认型号和档位（不然模型按钮上的「高」没了）
        for m in list.iter_mut().filter(|m| m.id == "agy") {
            if let Some((v, e)) = models::agy_default(&m.variants) {
                m.default_variant.get_or_insert(v);
                m.default_effort.get_or_insert(e);
            }
        }
        let _ = handle.emit("models-progress", serde_json::json!({"host": null, "models": list, "trying": []}));
    }
}

/// 每台机器每个 CLI 最近一次检查 / 升级的情况：页面「CLI 版本」一节显示，也能手动点
#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct CliUpd {
    pub host: Option<String>,
    pub cli: String,
    pub name: String,
    pub version: Option<String>,
    /// idle / running（在升）/ waiting（Codex 等本机任务闲下来）
    pub state: String,
    /// latest（已是最新）/ upgraded / failed；没检查过是 None
    pub result: Option<String>,
    pub from: Option<String>,
    /// 失败时命令输出的最后几行
    pub detail: Option<String>,
    pub checked_at: Option<i64>,
}

fn key(host: &Option<String>, cli: &str) -> String {
    format!("{}|{cli}", host.as_deref().unwrap_or("local"))
}

fn load_all(app: &Shared) -> std::collections::HashMap<String, CliUpd> {
    app.store.setting("cli-upd").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

fn save(handle: &tauri::AppHandle, app: &Shared, u: &CliUpd) {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap();
    let mut all = load_all(app);
    all.insert(key(&u.host, &u.cli), u.clone());
    let _ = app.store.set_setting("cli-upd", &serde_json::to_string(&all).unwrap_or_default());
    let _ = handle.emit("cli-update", u);
}

/// 正在升的（同一个 CLI 不重复跑）
static RUNNING: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);

/// 页面要的列表：每台机器上装了的每个 CLI，带最近一次的结果
pub fn list(app: &Shared) -> Vec<CliUpd> {
    let all = load_all(app);
    let running = RUNNING.lock().unwrap().clone().unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    app.store
        .models()
        .into_iter()
        .filter(|m| m.kind != "none" && models::update_command(m.cli()).is_some())
        .filter(|m| seen.insert(key(&m.host, m.cli())))
        .map(|m| {
            let k = key(&m.host, m.cli());
            let mut u = all.get(&k).cloned().unwrap_or_default();
            u.host = m.host.clone();
            u.cli = m.cli().to_string();
            u.name = models::display_name(m.cli()).to_string();
            u.version = u.version.or(m.version.clone());
            if !running.contains(&k) && u.state != "idle" {
                u.state = "idle".into(); // 上次升到一半 ADE 关了
            }
            u
        })
        .collect()
}

pub fn auto_on(app: &Shared) -> bool {
    app.store.setting("cli-autoupdate").as_deref() != Some("0")
}

/// 手动点「检查更新」：一个或全部（host 为 None 是本机）
pub fn update_now(handle: tauri::AppHandle, app: Shared, host: Option<String>, cli: Option<String>) {
    std::thread::spawn(move || {
        let h = host.as_deref().and_then(|id| app.store.host(id));
        if host.is_some() && h.is_none() {
            return;
        }
        let clis: Vec<String> = match cli {
            Some(c) => vec![c],
            None => app.store.models().into_iter().filter(|m| m.host == host && m.kind != "none").map(|m| m.cli().to_string()).collect(),
        };
        std::thread::scope(|s| {
            for c in clis {
                let (h, host, handle, app) = (h.clone(), host.clone(), &handle, &app);
                s.spawn(move || update_one(handle, app, h.as_ref(), host, &c));
            }
        });
    });
}

fn run_once(handle: &tauri::AppHandle, app: &Shared) {
    if !auto_on(app) {
        return;
    }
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
    let k = key(&host_id, cli);
    if !RUNNING.lock().unwrap().get_or_insert_with(Default::default).insert(k.clone()) {
        return; // 已经在升了
    }
    struct Done(String);
    impl Drop for Done {
        fn drop(&mut self) {
            if let Some(s) = RUNNING.lock().unwrap().as_mut() {
                s.remove(&self.0);
            }
        }
    }
    let _done = Done(k);
    let version = || models::run_on(h, &format!("{cli} --version 2>&1 | head -1"), 30).and_then(|o| models::pick_version(&o));
    let mut u = CliUpd { host: host_id.clone(), cli: cli.into(), name: models::display_name(cli).into(), state: "running".into(), ..Default::default() };
    // 远程机器连不上：直接说连不上，不要说成 CLI 坏了
    if let Some(h) = h {
        if let Err(e) = models::probe(&h.target, h.port) {
            u.state = "idle".into();
            u.result = Some("failed".into());
            let e = e.to_string();
            u.detail = Some(format!("连不上 {}：{}", h.target, e.split_once('|').map(|x| x.1).unwrap_or(&e)));
            u.checked_at = Some(yade_core::now_ms());
            save(handle, app, &u);
            return;
        }
    }
    let before = version();
    u.version = before.clone();
    if before.is_none() {
        u.state = "idle".into();
        u.result = Some("failed".into());
        u.detail = Some(format!("读不到 {cli} 的版本（{cli} --version 没反应），可能没装好或者登录 shell 里找不到"));
        u.checked_at = Some(yade_core::now_ms());
        save(handle, app, &u);
        return;
    }
    // 本机的 Codex 用 npm 升级，升的那几十秒里文件会被换掉，正在跑的 Codex 跑命令会报「host executable was not found」：
    // 等本机的 Codex 任务都闲下来（最多等 1 小时）再升
    if cli == "codex" && h.is_none() && codex_busy(app) {
        u.state = "waiting".into();
        save(handle, app, &u);
        let deadline = std::time::Instant::now() + Duration::from_secs(3600);
        while std::time::Instant::now() < deadline && codex_busy(app) {
            std::thread::sleep(Duration::from_secs(30));
        }
    }
    u.state = "running".into();
    save(handle, app, &u);
    // 退出码和输出都留下：失败了页面上能看到原因。stdin 是空的，要确认的升级命令会直接拿到 EOF 结束
    let out = models::run_on(h, &format!("out=$({cmd} 2>&1); rc=$?; printf '%s\\n' \"$out\" | tail -8; echo \"@@EXIT|$rc\""), 900);
    let after = version();
    u.state = "idle".into();
    u.checked_at = Some(yade_core::now_ms());
    u.version = after.clone().or(before.clone());
    let rc = out.as_deref().and_then(|o| o.lines().rev().find_map(|l| l.strip_prefix("@@EXIT|"))).and_then(|x| x.trim().parse::<i32>().ok());
    let tail = || out.as_deref().map(|o| o.lines().filter(|l| !l.starts_with("@@EXIT|")).collect::<Vec<_>>().join("\n").trim().to_string()).filter(|t| !t.is_empty());
    if after.is_some() && after != before {
        u.result = Some("upgraded".into());
        u.from = before.clone();
    } else if out.is_none() {
        u.result = Some("failed".into());
        u.detail = Some(match h {
            Some(x) => format!("连不上 {}，或者升级命令 15 分钟没跑完", x.name),
            None => "升级命令 15 分钟没跑完，被停掉了".into(),
        });
    } else if rc != Some(0) || after.is_none() {
        u.result = Some("failed".into());
        u.detail = tail().or(Some(format!("升级命令退出码 {}", rc.map_or("未知".into(), |r| r.to_string()))));
    } else {
        u.result = Some("latest".into());
    }
    save(handle, app, &u);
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
    let ov = crate::merged_overview(app);
    let busy = |id: &str| ov.conversations.iter().any(|c| c.id == id && (c.status == "busy" || !c.jobs.is_empty()));
    app.store.tasks().iter().filter(|t| t.cli == "codex" && t.host.is_none()).any(|t| busy(&t.id) || app.terminals.activity(&t.id).is_some_and(|(alive, last)| alive && now - last < 60_000))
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
                // 安静不等于闲着：还在想、在跑命令的不能重启
                let idle = now - last > IDLE_MS
                    && app.terminals.last_input(id).is_none_or(|t| now - t > IDLE_MS)
                    && !crate::in_menu(&app, id)
                    && crate::merged_overview(&app).conversations.iter().find(|c| &c.id == id).is_some_and(|c| c.status != "busy" && c.jobs.is_empty());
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
