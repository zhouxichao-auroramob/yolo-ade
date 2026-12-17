//! 飞书分身（uno-relay）的本机队列：~/.config/uno-relay/spool/<会话 id>/started
//! started 一行：分身<TAB>会话显示名<TAB>Uno 地址<TAB>项目目录

use std::collections::HashMap;
use std::fs;

use crate::home;

pub struct Listener {
    pub name: String,
}

/// 会话 id → 监听信息
pub fn listeners() -> HashMap<String, Listener> {
    let mut out = HashMap::new();
    let Ok(entries) = fs::read_dir(home().join(".config/uno-relay/spool")) else { return out };
    for e in entries.flatten() {
        let Ok(started) = fs::read_to_string(e.path().join("started")) else { continue };
        let cols: Vec<&str> = started.trim_end().split('\t').collect();
        if cols.len() >= 2 {
            out.insert(e.file_name().to_string_lossy().to_string(), Listener { name: cols[1].to_string() });
        }
    }
    out
}
