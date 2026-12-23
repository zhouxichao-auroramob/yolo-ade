//! 技能的 AI 体检：除了「90 天没用」这种看记录就知道的，再让模型读每个技能的说明和正文开头，
//! 判断它是不是真有用：写得清不清楚、能不能照着做、跟别的技能是不是重了、是不是过时了。
//! 只给建议（留着 / 要改 / 可合并 / 建议删），删不删还是用户点。结果存 run/skill-review.json，
//! 技能没改过（SKILL.md 修改时间没变）就不再重看。先用这周剩得最多的那家模型，它没答上来就换下一家；都不行把原因写到页面上。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::Shared;

static RUNNING: AtomicBool = AtomicBool::new(false);
static DONE: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);
static ERR: Mutex<String> = Mutex::new(String::new());

fn path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/skill-review.json")
}

fn load() -> Value {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({"items": {}}))
}

fn mtime(p: &std::path::Path) -> i64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

/// 现在的结果 + 在不在跑
pub fn status() -> Value {
    let mut v = load();
    v["running"] = json!(RUNNING.load(Ordering::Relaxed));
    v["done"] = json!(DONE.load(Ordering::Relaxed));
    v["total"] = json!(TOTAL.load(Ordering::Relaxed));
    v["err"] = json!(*ERR.lock().unwrap());
    v
}

/// 在后台体检（force：没改过的也重看）；每批做完调 progress
pub fn start(app: Shared, force: bool, progress: impl Fn() + Send + Sync + 'static) -> bool {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return false;
    }
    std::thread::spawn(move || {
        ERR.lock().unwrap().clear();
        run_all(&app, force, &progress);
        RUNNING.store(false, Ordering::SeqCst);
        progress();
    });
    true
}

#[cfg(test)]
pub(crate) fn run_now(app: &Shared) {
    run_all(app, false, &|| ());
}

fn run_all(app: &Shared, force: bool, progress: &(dyn Fn() + Sync)) {
    let skills = yade_core::catalog::skills();
    let usage = yade_core::skill_health::cached_usage().map(|x| x.1).unwrap_or_default();
    let store = Mutex::new(load());
    // 同名的（Claude、Codex 各一份）只看一份
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut todo = vec![];
    for k in &skills {
        if seen.insert(k.name.clone(), ()).is_some() {
            continue;
        }
        let md = std::path::Path::new(&k.dir).join("SKILL.md");
        let m = mtime(&md);
        if !force && store.lock().unwrap()["items"][&k.name]["mtime"].as_i64() == Some(m) {
            continue;
        }
        let body = std::fs::read_to_string(&md).unwrap_or_default();
        let body = body.split("\n---\n").nth(1).unwrap_or(&body);
        let head: String = body.chars().take(700).collect();
        let uses = usage.get(&k.name).map_or(0, |x| x.0);
        todo.push((k.name.clone(), m, format!("### {}\n说明：{}\n近 90 天用了 {} 次\n正文开头：\n{}", k.name, k.description.chars().take(300).collect::<String>(), uses, head.trim())));
    }
    // 给模型看全部技能的名字和一句话说明，判断重复时用
    let index: String = skills.iter().map(|k| format!("- {}：{}", k.name, k.description.chars().take(60).collect::<String>())).collect::<Vec<_>>().join("\n");
    let batches: Vec<_> = todo.chunks(12).collect();
    TOTAL.store(batches.len(), Ordering::Relaxed);
    DONE.store(0, Ordering::Relaxed);
    progress();
    crate::suggest::each(&batches, 4, |b| {
        let list = b.iter().map(|x| x.2.as_str()).collect::<Vec<_>>().join("\n\n");
        let prompt = format!(
            "你在帮一个用户清理他给 AI 编程助手（Claude Code / Codex）装的技能（skills）。技能太多会拖慢、互相干扰。\n\
             下面是要评估的几个技能（名字、说明、最近 90 天用了几次、正文开头）。对每一个判断它是不是真的有用：\n\
             - 说明写没写清楚什么时候用（助手靠说明决定用不用）；正文能不能照着做（有具体步骤、命令、规则，而不是空话）；\n\
             - 跟别的技能是不是重了（看后面的全部技能列表）；是不是过时了（提到已废弃、已并入别处）；\n\
             - 用得少不等于没用（有的就是偶尔用一次的专门技能），不要只因为次数少就建议删。\n\
             verdict 只能是：keep（有用，留着）、improve（有用但说明或正文要改）、merge（跟别的重了，建议合并）、remove（没用或过时，建议删）。\n\
             只输出一个 JSON 数组，不要别的：[{{\"name\":\"技能名\",\"verdict\":\"keep|improve|merge|remove\",\"reason\":\"一句中文理由，30 字以内\",\"overlap\":\"重了的那个技能名，没有就空\"}}]\n\n\
             要评估的：\n\n{list}\n\n全部技能（判断重复用）：\n{index}"
        );
        match crate::suggest::ask(app, &prompt, std::time::Duration::from_secs(300), |out| crate::rules_review::parse(out).filter(|a| !a.is_empty())) {
            Ok((cli, arr)) => {
                let mut store = store.lock().unwrap();
                for r in arr {
                    let Some(name) = r["name"].as_str() else { continue };
                    let Some((_, m, _)) = b.iter().find(|x| x.0 == name) else { continue };
                    let verdict = r["verdict"].as_str().filter(|v| ["keep", "improve", "merge", "remove"].contains(v)).unwrap_or("keep");
                    store["items"][name] = json!({"verdict": verdict, "reason": r["reason"].as_str().unwrap_or(""), "overlap": r["overlap"].as_str().unwrap_or(""), "mtime": m, "at": yade_core::now_ms()});
                }
                store["at"] = json!(yade_core::now_ms());
                store["by"] = json!(cli);
                if let Err(e) = std::fs::write(path(), store.to_string()) {
                    *ERR.lock().unwrap() = e.to_string();
                }
            }
            Err(e) => *ERR.lock().unwrap() = e,
        }
        DONE.fetch_add(1, Ordering::Relaxed);
        progress();
    });
}
