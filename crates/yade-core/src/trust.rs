//! 用户在 ADE 里建的项目目录，开 CLI 前先在它自己的配置里记成「信任」，不再弹「信任这个文件夹吗？」。
//! 用户 2026-12-18 定的：项目是自己加进 ADE 的，默认信任；各家 CLI 一样处理。只加目录的信任，权限（能不能跑命令）照旧由 CLI 问。
//! - Codex：~/.codex/config.toml 里 [projects."<目录>"] trust_level = "trusted"
//! - Claude Code：~/.claude.json 里 projects.<目录>.hasTrustDialogAccepted = true
//! - Gemini（agy）：~/.gemini/antigravity-cli/settings.json 的 trustedWorkspaces 列表

use std::path::Path;

use serde_json::Value;

/// 这个目录在这家 CLI 里记成信任（已经信任就什么都不动）
pub fn ensure(cli: &str, dir: &str) {
    let dir = dir.trim_end_matches('/');
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return;
    }
    let _ = match cli {
        "codex" => codex(dir),
        "claude" => claude(dir),
        "agy" => agy(dir),
        _ => Ok(()),
    };
}

/// 先写临时文件再换过去：写到一半 CLI 读到半个文件的情况不会有
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("ade-tmp-{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

fn codex(dir: &str) -> std::io::Result<()> {
    let path = crate::home().join(".codex/config.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let key = format!("[projects.\"{}\"]", dir.replace('\\', "\\\\").replace('"', "\\\""));
    if text.lines().any(|l| l.trim() == key) {
        return Ok(());
    }
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    write_atomic(&path, &format!("{text}{sep}\n{key}\ntrust_level = \"trusted\"\n"))
}

fn claude(dir: &str) -> std::io::Result<()> {
    let path = crate::home().join(".claude.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
    let Ok(mut v) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    let Some(projects) = v.as_object_mut().map(|o| o.entry("projects").or_insert_with(|| Value::Object(Default::default()))).and_then(Value::as_object_mut) else { return Ok(()) };
    let p = projects.entry(dir.to_string()).or_insert_with(|| Value::Object(Default::default()));
    if p.get("hasTrustDialogAccepted").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    if let Some(o) = p.as_object_mut() {
        o.insert("hasTrustDialogAccepted".into(), Value::Bool(true));
    }
    write_atomic(&path, &serde_json::to_string_pretty(&v).unwrap_or(text))
}

fn agy(dir: &str) -> std::io::Result<()> {
    let path = crate::home().join(".gemini/antigravity-cli/settings.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
    let Ok(mut v) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    let Some(o) = v.as_object_mut() else { return Ok(()) };
    let list = o.entry("trustedWorkspaces").or_insert_with(|| Value::Array(vec![]));
    let Some(arr) = list.as_array_mut() else { return Ok(()) };
    if arr.iter().any(|x| x.as_str().map(|s| s.trim_end_matches('/')) == Some(dir)) {
        return Ok(());
    }
    arr.push(Value::String(dir.to_string()));
    write_atomic(&path, &serde_json::to_string_pretty(&v).unwrap_or(text))
}
