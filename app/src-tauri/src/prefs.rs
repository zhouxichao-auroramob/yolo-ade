//! 任务设置的同步：型号、档位、Ultracode、权限、子任务用谁、评审用谁、转翻译。
//!
//! 这些设置电脑窗口、手机、另一台 Mac、agent 自己都能改，存的只有数据库里这一份。以前改完各自通知，漏一处就对不上。
//! 现在改的地方只管写数据库，这里盯着：哪个任务的设置真的变了，就
//!   1. 告诉电脑窗口（`prefs-changed`，窗口拿整份重画，见 ui/prefs.js）；
//!   2. 马上推给手机；
//!   3. 叫醒两台 Mac 的同步；
//!   4. 这个任务正开着的话，等它空下来换成新的型号、档位。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::{models, App, Shared};

/// 每个任务一份的设置（键的前缀）；加新设置就加在这里，其他地方不用动
const KEYS: [&str; 7] = ["perm", "kid-spec", "review-spec", "review-off", "translate", "ultra", "reception"];

/// 换型号要用到的三样
#[derive(Debug, Clone, PartialEq, Default)]
struct Run {
    model: Option<String>,
    effort: Option<String>,
    ultra: bool,
}

/// 一个任务原样存着的设置，只用来比有没有变
#[derive(Debug, Clone, PartialEq, Default)]
struct Raw {
    run: Run,
    rest: HashMap<&'static str, String>,
}

/// 一个任务现在的整份设置，电脑窗口、手机都用这一份
pub fn of(app: &Shared, id: &str) -> Value {
    let task = app.store.tasks().into_iter().find(|t| t.id == id);
    let spec = |k: &str| {
        app.store.setting(&format!("{k}:{id}")).and_then(|v| serde_json::from_str::<yade_core::model::ModelSpec>(&v).ok()).filter(crate::valid_spec)
    };
    json!({
        "id": id,
        "cli": task.as_ref().map(|t| t.cli.clone()),
        "model": task.as_ref().and_then(|t| t.model.clone()),
        "effort": task.as_ref().and_then(|t| t.effort.clone()),
        "host": task.as_ref().and_then(|t| t.host.clone()),
        "ultra": crate::ultra_of(app, id),
        "perm": crate::perm_of(app, id),
        "kidSpec": spec("kid-spec"),
        "reviewSpec": spec("review-spec"),
        "reviewOff": crate::review_off(app, id),
        "translate": crate::translate::conf(app, id),
    })
}

fn all(store: &yade_core::store::Store) -> HashMap<String, Raw> {
    let mut m: HashMap<String, Raw> = store
        .tasks()
        .into_iter()
        .map(|t| (t.id, Raw { run: Run { model: t.model, effort: t.effort, ultra: false }, rest: HashMap::new() }))
        .collect();
    for k in KEYS {
        for (id, v) in store.settings_with_prefix(&format!("{k}:")) {
            // 空的和没存过是一回事
            let Some(r) = m.get_mut(&id).filter(|_| !v.is_empty()) else { continue };
            if k == "ultra" { r.run.ultra = v == "1" } else { r.rest.insert(k, v); }
        }
    }
    m
}

/// 设置变了的任务（刚建的不算）；第二项是换型号之前的样子，没换为空
fn changed(old: &HashMap<String, Raw>, new: &HashMap<String, Raw>) -> Vec<(String, Option<Run>)> {
    new.iter()
        .filter_map(|(id, n)| {
            let o = old.get(id).filter(|o| *o != n)?;
            Some((id.clone(), (o.run != n.run).then(|| o.run.clone())))
        })
        .collect()
}

pub fn watch(handle: tauri::AppHandle) {
    std::thread::spawn(move || {
        let app = handle.state::<Shared>().inner().clone();
        let (mut rows, mut seen) = (app.store.writes(), all(&app.store));
        let mut compact = crate::compact_at(&app);
        loop {
            std::thread::sleep(Duration::from_millis(150));
            // 数据库没人写过就不用看
            let now = app.store.writes();
            if now == rows {
                continue;
            }
            rows = now;
            let next = all(&app.store);
            let diff = changed(&seen, &next);
            seen = next;
            // 对话到多满就压缩：所有任务共用一个，编号留空
            let at = crate::compact_at(&app);
            let shared = at != compact;
            compact = at;
            if shared {
                let _ = handle.emit("prefs-changed", "");
            }
            if diff.is_empty() && !shared {
                continue;
            }
            for (id, before) in diff {
                let _ = handle.emit("prefs-changed", &id);
                if let Some(b) = before {
                    apply(&handle, &app, &id, b, false);
                }
            }
            crate::mobile::changed();
            crate::twomac::kick();
        }
    });
}

fn alive(app: &App, id: &str) -> bool {
    app.terminals.activity(id).is_some_and(|(alive, _)| alive)
}

/// 开着的任务换成新设置。拖一下滑杆会连着变好几次：一个任务只排一个，等它空下来时按最后的样子换一次
fn apply(handle: &tauri::AppHandle, app: &Shared, id: &str, before: Run, swapped: bool) {
    static WAITING: Mutex<Option<HashMap<String, Run>>> = Mutex::new(None);
    if !alive(app, id) {
        return; // 没开着：下次接回时自然用新的
    }
    let mut g = WAITING.lock().unwrap();
    let w = g.get_or_insert_with(HashMap::new);
    if let Some(w) = w.get_mut(id) {
        // 已经排着：它现在真用的是哪个，以这次说的为准
        if swapped {
            w.model = before.model;
        }
        return;
    }
    w.insert(id.to_string(), before);
    drop(g);
    let (handle, app, id) = (handle.clone(), app.clone(), id.to_string());
    // 要关掉终端重接的那几家，后台还有活在跑也得等
    let reopen = app.store.tasks().iter().any(|t| t.id == id && t.cli != "claude");
    std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(3600);
        let free = || {
            let now = yade_core::now_ms();
            app.terminals.activity(&id).is_some_and(|(_, last)| now - last > 3000)
                && app.terminals.last_input(&id).is_none_or(|t| now - t > 5000)
                && !app.terminals.has_draft(&id)
                && !crate::in_menu(&app, &id)
                && crate::merged_overview(&app).conversations.iter().find(|c| c.id == id).is_some_and(|c| c.status != "busy")
                && !(reopen && crate::terminal_jobs(&app).get(&id).is_some_and(|j| !j.is_empty()))
        };
        while Instant::now() < until && alive(&app, &id) && !free() {
            std::thread::sleep(Duration::from_millis(500));
        }
        // 从这里起再改的，算下一次
        let Some(before) = WAITING.lock().unwrap().as_mut().and_then(|w| w.remove(&id)) else { return };
        let Some(t) = app.store.tasks().into_iter().find(|t| t.id == id).filter(|_| alive(&app, &id) && Instant::now() < until) else { return };
        let now = Run { model: t.model.clone(), effort: t.effort.clone(), ultra: crate::ultra_of(&app, &id) };
        if t.cli == "claude" {
            let swap = app.scanner.record_of(&app.store, &id).and_then(|p| yade_core::transcript::swap_of(&p));
            for c in commands(&really(before, &now, swap.map(|s| s.to)), &now) {
                let _ = app.terminals.write(&id, &c);
                std::thread::sleep(Duration::from_millis(300));
                let _ = app.terminals.write(&id, "\r");
                std::thread::sleep(Duration::from_millis(1500));
            }
        } else if (&before.model, &before.effort) != (&now.model, &now.effort) {
            restart(&handle, &app, &t);
        }
    });
}

/// CLI 自己换了型号：换回设置里的那个。设置没变过，光看设置不知道要换，所以直接排一次
pub fn swap_back(handle: &tauri::AppHandle, app: &Shared, id: &str) -> Result<String, String> {
    let t = app.store.tasks().into_iter().find(|t| t.id == id).ok_or("没有这个任务")?;
    let swap = app.scanner.record_of(&app.store, id).and_then(|p| yade_core::transcript::swap_of(&p)).ok_or("现在用的就是你选的型号")?;
    if t.cli != "claude" || !alive(app, id) {
        return Err("这个任务没开着，先接着聊一句再换".into());
    }
    apply(handle, app, id, Run { model: Some(swap.to), effort: t.effort, ultra: crate::ultra_of(app, id) }, true);
    Ok(note(app, id, &t.cli))
}

/// CLI 自己换型号的次数：六小时内第几次（最后那次的时间一起记着）
fn swap_count(old: Option<(i64, u32)>, at: i64) -> (i64, u32) {
    match old {
        Some((last, n)) if last == at => (at, n),
        Some((last, n)) if at - last < 6 * 3600_000 => (at, n + 1),
        _ => (at, 1),
    }
}

/// 六小时内头两次自动换回；再被拦，换回去多半还是一样，来回换白费额度，留给用户决定
const AUTO_TIMES: u32 = 2;

fn swap_seen(app: &App, id: &str) -> Option<(i64, u32)> {
    serde_json::from_str(&app.store.setting(&format!("swap:{id}"))?).ok()
}

/// 给页面看的：换走的这次会不会自动换回
pub fn fill_swap(app: &App, d: &mut yade_core::model::ConversationDetail) {
    let id = &d.conversation.id;
    if let Some(s) = d.swap.as_mut() {
        s.auto = alive(app, id) && swap_count(swap_seen(app, id), s.at).1 <= AUTO_TIMES;
    }
}

/// 盯着开着的 Claude 任务：CLI 自己换了型号就告诉用户，等这一轮停下来换回他选的那个
pub fn watch_swaps(handle: tauri::AppHandle) {
    std::thread::spawn(move || {
        let app = handle.state::<Shared>().inner().clone();
        let mut done: HashMap<String, i64> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_secs(5));
            for t in app.store.tasks().into_iter().filter(|t| t.cli == "claude" && t.host.is_none() && alive(&app, &t.id)) {
                let Some(s) = app.scanner.record_of(&app.store, &t.id).and_then(|p| yade_core::transcript::swap_of(&p)) else { continue };
                // 用户后来选的就是它换成的那个，不用换；同一次只办一回
                if t.model.as_deref() == Some(s.to.as_str()) || done.insert(t.id.clone(), s.at) == Some(s.at) {
                    continue;
                }
                let old = swap_seen(&app, &t.id);
                let now = swap_count(old, s.at);
                let auto = now.1 <= AUTO_TIMES;
                if old != Some(now) {
                    let _ = app.store.set_setting(&format!("swap:{}", t.id), &json!(now).to_string());
                    let _ = handle.emit("model-swapped", json!({"id": t.id, "from": s.from, "to": s.to, "auto": auto}));
                    crate::mobile::changed();
                }
                // 没换成（那一刻终端正好没了）：下一趟再试
                if auto && swap_back(&handle, &app, &t.id).is_err() {
                    done.remove(&t.id);
                }
            }
        }
    });
}

/// 要换型号时，拿它真在用的那个去比：CLI 自己换过的话，设置里记的不是真的。没动型号（只调了档位）就不碰
fn really(before: Run, now: &Run, swapped_to: Option<String>) -> Run {
    match swapped_to {
        Some(to) if before.model != now.model => Run { model: Some(to), ..before },
        _ => before,
    }
}

/// Claude 当场生效的命令：只打真的变了的
fn commands(before: &Run, now: &Run) -> Vec<String> {
    let mut c = vec![];
    if before.model != now.model {
        c.push(format!("/model {}", now.model.as_deref().unwrap_or("default")));
    }
    if before.effort != now.effort {
        c.push(format!("/effort {}", now.effort.as_deref().unwrap_or("auto")));
    }
    if before.ultra != now.ultra {
        c.push(format!("/effort ultracode {}", if now.ultra { "on" } else { "off" }));
    }
    c
}

/// Codex、Gemini 没有当场换型号的命令：关掉终端，用新型号接上同一段对话（对话都在）
fn restart(handle: &tauri::AppHandle, app: &Shared, t: &yade_core::store::Task) {
    let Some(cwd) = t.cwd.clone().or_else(|| app.store.project(&t.project).map(|p| p.path)) else { return };
    app.terminals.kill(&t.id);
    std::thread::sleep(Duration::from_millis(500));
    if let Err(e) = crate::resume_task(handle, app, &t.id, cwd, None, false) {
        eprintln!("换型号后没接上 {}：{e}", t.id);
    }
    let _ = handle.emit("tasks-changed", ());
}

/// 改完马上回给用户的那句话
pub fn note(app: &App, id: &str, cli: &str) -> String {
    match (alive(app, id), cli) {
        (false, _) => "下次接着聊时用新的".into(),
        (true, "claude") => "它停下来就换".into(),
        (true, c) => format!("{} 这一轮停下来就用新型号接着聊（对话不会丢）", models::display_name(c)),
    }
}

#[tauri::command(async)]
pub fn model_swap_back(handle: tauri::AppHandle, app: tauri::State<'_, Shared>, id: String) -> Result<String, String> {
    swap_back(&handle, app.inner(), &id)
}

#[tauri::command(async)]
pub fn task_prefs(app: tauri::State<'_, Shared>, id: String) -> Value {
    of(&app, &id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yade_core::store::{Store, Task};

    fn run(m: Option<&str>, e: Option<&str>, ultra: bool) -> Run {
        Run { model: m.map(str::to_string), effort: e.map(str::to_string), ultra }
    }

    #[test]
    fn swaps_are_counted_so_going_back_stops_after_a_few_times() {
        let h = 3600_000;
        let a = swap_count(None, 10 * h);
        assert_eq!(a.1, 1);
        assert_eq!(swap_count(Some(a), 10 * h), a, "同一次不重复算");
        let c = swap_count(Some(swap_count(Some(a), 11 * h)), 12 * h);
        assert!(c.1 > AUTO_TIMES);
        assert_eq!(swap_count(Some(c), 19 * h).1, 1, "隔久了重新算");
    }

    #[test]
    fn picking_a_model_compares_with_the_one_really_in_use() {
        let set = run(Some("big"), Some("high"), false);
        let old = || Some("old".to_string());
        // 被换成 old 以后，重选 big：排队时记的就是 old，要真的发出去
        assert_eq!(commands(&really(run(Some("old"), Some("high"), false), &set, old()), &set), ["/model big"]);
        // 就选 old：已经在用，不用再发
        let to_old = run(Some("old"), Some("high"), false);
        assert!(commands(&really(set.clone(), &to_old, old()), &to_old).is_empty());
        // 只调档位：不顺手把型号换回去
        assert_eq!(commands(&really(run(Some("big"), Some("low"), false), &set, old()), &set), ["/effort high"]);
    }

    #[test]
    fn any_write_to_a_task_setting_is_noticed_whoever_made_it() {
        let s = Store::in_memory().unwrap();
        for id in ["a", "b"] {
            s.add_task(&Task { id: id.into(), project: "p".into(), cli: "claude".into(), title: id.into(), created_at: 1, ..Default::default() }).unwrap();
        }
        let ids = |s: &Store, old: &mut HashMap<String, Raw>| {
            let new = all(s);
            let mut c = changed(old, &new);
            c.sort_by(|a, b| a.0.cmp(&b.0));
            *old = new;
            c
        };
        let mut old = all(&s);
        let rows = s.writes();
        assert!(ids(&s, &mut old).is_empty() && s.writes() == rows, "没人写就没动静");

        s.set_task_spec("a", None, Some("max")).unwrap();
        assert!(s.writes() != rows);
        assert_eq!(ids(&s, &mut old), vec![("a".into(), Some(run(None, None, false)))]);

        // 每一种设置都看得到；不换型号的不去动正开着的任务
        for k in KEYS.iter().filter(|k| **k != "ultra") {
            s.set_setting(&format!("{k}:b"), "x").unwrap();
            assert_eq!(ids(&s, &mut old), vec![("b".into(), None)], "{k}");
        }
        s.set_setting("ultra:b", "1").unwrap();
        assert_eq!(ids(&s, &mut old), vec![("b".into(), Some(run(None, None, false)))]);

        // 跟设置无关的写、写回一样的、存个空的：都不算变
        s.set_setting("thread:a", "聊天").unwrap();
        s.set_task_spec("a", None, Some("max")).unwrap();
        s.set_setting("perm:a", "").unwrap();
        assert!(ids(&s, &mut old).is_empty());
        // 刚建的任务不算变
        s.add_task(&Task { id: "c".into(), project: "p".into(), cli: "claude".into(), title: "c".into(), created_at: 1, effort: Some("high".into()), ..Default::default() }).unwrap();
        assert!(ids(&s, &mut old).is_empty());
    }

    #[test]
    fn claude_gets_only_the_commands_that_changed() {
        let a = run(Some("claude-opus-5-6"), Some("high"), false);
        assert!(commands(&a, &a).is_empty());
        assert_eq!(commands(&a, &run(Some("claude-opus-5-6"), Some("max"), true)), ["/effort max", "/effort ultracode on"]);
        assert_eq!(commands(&a, &run(None, None, false)), ["/model default", "/effort auto"]);
    }
}
