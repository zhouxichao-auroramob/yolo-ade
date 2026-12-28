//! YOLO ADE 核心：只读接入本机已有的 Claude 会话、飞书分身监听和本机能力。
//! M0 不启动、不接管任何进程，只读文件。

pub mod agy_log;
pub mod blocks;
pub mod own;
pub mod subagents;
pub mod catalog;
pub mod codex_log;
pub mod edits;
pub mod gitdiff;
pub mod grow;
pub mod model;
pub mod models;
pub mod prompts;
pub mod relay;
pub mod rules;
pub mod schedules;
pub mod sessions;
pub mod skill_health;
pub mod store;
pub mod sync;
pub mod sync_talk;
pub mod tokens;
pub mod transcript;
pub mod trust;
pub mod usage;

use std::path::PathBuf;

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// 把绝对路径里的主目录换成 ~，用于界面显示。
pub fn tilde(path: &str) -> String {
    let h = home();
    let h = h.to_string_lossy();
    match path.strip_prefix(h.as_ref()) {
        Some(rest) => format!("~{rest}"),
        None => path.to_string(),
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
