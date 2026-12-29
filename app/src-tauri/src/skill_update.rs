//! 技能自动更新：从技能库装的技能，线上出了新版就换上；你改过的不动，列出来让你对比后决定。
//! 查版本、下载、备份都由本机的消息桥做（通用协议 skills…，没装桥或桥不支持就没有这个入口），这里只管什么时候去查

use crate::reception;
use serde_json::Value;
use std::time::Duration;
use tauri::Emitter;

/// 现在的情况：开没开、哪些有新版、最近更新过什么。不联网
pub fn state() -> Option<Value> {
    reception::call_json(&["skills"]).filter(|v| v["skills"].is_array())
}

/// 开启 / 关掉 / 现在就查 / 换成新版 / 保留我的，做完返回最新情况；diff 返回两边内容
pub fn run(op: &str, name: &str, version: Option<i64>) -> Result<Value, String> {
    let v = version.map(|v| v.to_string()).unwrap_or_default();
    let args: Vec<&str> = match op {
        "enable" => vec!["skills-enable"],
        "off" => vec!["skills-off"],
        "check" => vec!["skills-check"],
        "diff" if named(name) => vec!["skills-diff", name],
        "keep" if named(name) => vec!["skills-keep", name],
        // 一定带上你对比时看到的版本：线上又变了就不换
        "update" if named(name) && version.is_some() => vec!["skills-update", name, &v],
        _ => return Err("参数不对".into()),
    };
    serde_json::from_str(&reception::call(&args)?).map_err(|_| "返回的内容看不懂".into())
}

/// 名字会当命令行参数传：空的、像选项的不收
fn named(n: &str) -> bool {
    !n.trim().is_empty() && !n.starts_with('-')
}

/// 开着的话：启动一分钟后查一次，之后每小时一次。没开就不联网
pub fn start(handle: tauri::AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            if state().is_some_and(|s| s["on"] == true) {
                if let Ok(v) = run("check", "", None) {
                    let _ = handle.emit("skill-updates", v);
                }
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_bad_requests_before_calling_out() {
        for (op, name, v) in [("update", "demo", None), ("update", "", Some(2)), ("keep", "--all", None), ("diff", " ", None), ("rm", "demo", None)] {
            assert_eq!(run(op, name, v).unwrap_err(), "参数不对", "{op} {name}");
        }
    }
}
