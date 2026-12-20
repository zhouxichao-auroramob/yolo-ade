//! 技能体检：哪些技能过期了、没人用、坏了、说明太长（每次对话都占上下文），标出来，一键移到技能垃圾（能恢复）。
//!
//! 用了几次：扫最近 90 天的对话记录——Claude Code 的 `"skill":"名字"`（Skill 工具）和
//! 「Base directory for this skill: …/名字」，Codex 读 `…/skills/名字/SKILL.md`。记录有好几个 GB，
//! 按文件（路径 + 修改时间 + 大小）缓存每个文件里的次数，下次只读新的、改过的。
//!
//! 技能垃圾：~/.yolo/ade/skill-trash/<时间>-<目录名>/，旁边 manifest.json 记着原来在哪、哪些链接指向它，恢复时原样放回。

use crate::model::Skill;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const DAYS: i64 = 90;

#[derive(Debug, Clone, Serialize)]
pub struct SkillHealth {
    pub name: String,
    /// 真正的目录（链接解开后）
    pub dir: String,
    /// 装在哪几家（claude / codex / agents / gemini）
    pub installed: Vec<String>,
    /// 最近 90 天用了几次；还没扫完是 None
    pub uses: Option<u32>,
    /// 最后一次用的时间（毫秒，按记录文件的修改时间算）
    pub last_used: Option<i64>,
    /// 装了多久（目录的创建 / 修改时间，毫秒）
    pub since: Option<i64>,
    pub size: u64,
    pub desc_len: usize,
    /// 建议清理的原因：unused / deprecated / backup / broken / long_desc / big
    pub flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trashed {
    pub id: String,
    pub name: String,
    /// 原来的目录
    pub from: String,
    /// 原来指向它的链接
    pub links: Vec<String>,
    pub at: i64,
}

fn skill_roots() -> Vec<(&'static str, PathBuf)> {
    let h = crate::home();
    vec![
        ("claude", h.join(".claude/skills")),
        ("codex", h.join(".codex/skills")),
        ("agents", h.join(".agents/skills")),
        ("gemini", h.join(".gemini/skills")),
    ]
}

fn trash_dir() -> PathBuf {
    crate::store::workspace_root().join("skill-trash")
}

fn dir_size(p: &Path) -> u64 {
    let mut n = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                n += m.len();
            }
        }
    }
    n
}

fn mtime_ms(p: &Path) -> Option<i64> {
    let m = fs::metadata(p).ok()?;
    let t = m.created().or_else(|_| m.modified()).ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

// ---------- 用了几次：按文件缓存 ----------

#[derive(Default, Serialize, Deserialize)]
struct UsageCache {
    /// 路径 → (修改时间秒, 大小, 技能名 → 次数)
    files: HashMap<String, (i64, u64, BTreeMap<String, u32>)>,
    scanned_at: i64,
}

fn cache_path() -> PathBuf {
    crate::store::workspace_root().join("run/skill-usage.json")
}

/// 一个文件里真正用到的技能（名字 → 次数）。只认真用了的：
/// Claude Code 调 Skill 工具（`"name":"Skill","input":{"skill":"x"`）、用户敲 `/x`；
/// Codex 用工具去读 `…/skills/x/SKILL.md`。Codex 每次开场的说明里会列出所有技能的路径，那些不算
fn count_in(text: &str, out: &mut BTreeMap<String, u32>) {
    let mut add = |k: &str| {
        let k = k.trim().trim_end_matches('/');
        if !k.is_empty() && k.len() < 80 && !k.contains(' ') {
            *out.entry(k.to_string()).or_default() += 1;
        }
    };
    let each = |text: &str, pat: &str, end: char, f: &mut dyn FnMut(&str)| {
        let mut rest = text;
        while let Some(i) = rest.find(pat) {
            let s = &rest[i + pat.len()..];
            let j = s.find(end).unwrap_or(0);
            f(&s[..j]);
            rest = &s[j..];
        }
    };
    for line in text.lines() {
        each(line, r#""name":"Skill","input":{"skill":""#, '"', &mut add);
        each(line, "<command-name>/", '<', &mut add);
        if line.contains("\"custom_tool_call\"") || line.contains("\"function_call\"") {
            // 一次调用里同一个技能只算一次
            let mut seen = std::collections::BTreeSet::new();
            let mut rest = line;
            while let Some(i) = rest.find("/SKILL.md") {
                if let Some(j) = rest[..i].rfind("/skills/") {
                    let name = &rest[j + 8..i];
                    if !name.contains('/') {
                        seen.insert(name.to_string());
                    }
                }
                rest = &rest[i + 9..];
            }
            seen.iter().for_each(|n| add(n));
        }
    }
}

fn recent_logs() -> Vec<PathBuf> {
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs((DAYS * 86_400) as u64);
    let mut out = vec![];
    let h = crate::home();
    for root in [h.join(".claude/projects"), h.join(".codex/sessions")] {
        let mut stack = vec![root];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() {
                    stack.push(p);
                } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") && m.modified().is_ok_and(|t| t >= cutoff) {
                    out.push(p);
                }
            }
        }
    }
    out
}

static SCANNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 扫一遍（只读新的 / 改过的文件），返回 名字 → (次数, 最后一次用的时间)
pub fn scan_usage() -> HashMap<String, (u32, i64)> {
    let mut cache: UsageCache = fs::read_to_string(cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let logs = recent_logs();
    let keep: std::collections::HashSet<String> = logs.iter().map(|p| p.to_string_lossy().to_string()).collect();
    cache.files.retain(|k, _| keep.contains(k));
    for p in &logs {
        let key = p.to_string_lossy().to_string();
        let Ok(m) = fs::metadata(p) else { continue };
        let mt = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        if cache.files.get(&key).is_some_and(|(t, n, _)| *t == mt && *n == m.len()) {
            continue;
        }
        let mut counts = BTreeMap::new();
        if let Ok(bytes) = fs::read(p) {
            count_in(&String::from_utf8_lossy(&bytes), &mut counts);
        }
        cache.files.insert(key, (mt, m.len(), counts));
    }
    cache.scanned_at = crate::now_ms();
    if let Some(dir) = cache_path().parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(cache_path(), serde_json::to_string(&cache).unwrap_or_default());
    let mut out: HashMap<String, (u32, i64)> = HashMap::new();
    for (mt, _, counts) in cache.files.values() {
        for (k, n) in counts {
            let e = out.entry(k.clone()).or_insert((0, 0));
            e.0 += n;
            e.1 = e.1.max(mt * 1000);
        }
    }
    out
}

/// 上次扫的结果（不扫）；没扫过返回 None
pub fn cached_usage() -> Option<(i64, HashMap<String, (u32, i64)>)> {
    let cache: UsageCache = serde_json::from_str(&fs::read_to_string(cache_path()).ok()?).ok()?;
    let mut out: HashMap<String, (u32, i64)> = HashMap::new();
    for (mt, _, counts) in cache.files.values() {
        for (k, n) in counts {
            let e = out.entry(k.clone()).or_insert((0, 0));
            e.0 += n;
            e.1 = e.1.max(mt * 1000);
        }
    }
    Some((cache.scanned_at, out))
}

/// 后台扫一遍（已经在扫就不重复）
pub fn scan_in_background(done: impl FnOnce() + Send + 'static) {
    use std::sync::atomic::Ordering;
    if SCANNING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let _ = scan_usage();
        SCANNING.store(false, Ordering::SeqCst);
        done();
    });
}

pub fn scanning() -> bool {
    SCANNING.load(std::sync::atomic::Ordering::SeqCst)
}

// ---------- 体检 ----------

/// 每个技能的体检结果（用到的次数用上次扫的缓存）
pub fn check(skills: &[Skill]) -> Vec<SkillHealth> {
    let usage = cached_usage().map(|(_, u)| u);
    let now = crate::now_ms();
    // 按真正的目录合并（各家的链接指到同一个）
    let mut by_dir: BTreeMap<String, (Skill, Vec<String>)> = BTreeMap::new();
    for s in skills {
        let real = fs::canonicalize(&s.dir).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| s.dir.clone());
        let e = by_dir.entry(real).or_insert_with(|| (s.clone(), vec![]));
        if !e.1.contains(&s.source) {
            e.1.push(s.source.clone());
        }
    }
    // 别的目录（.agents、.gemini）里装了的也记上
    for (who, root) in skill_roots() {
        for e in fs::read_dir(&root).into_iter().flatten().flatten() {
            if let Ok(real) = fs::canonicalize(e.path()) {
                if let Some(x) = by_dir.get_mut(&real.to_string_lossy().to_string()) {
                    if !x.1.iter().any(|w| w == who) {
                        x.1.push(who.to_string());
                    }
                }
            }
        }
    }
    by_dir
        .into_iter()
        .map(|(dir, (s, installed))| {
            let p = Path::new(&dir);
            let base = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let text = fs::read_to_string(p.join("SKILL.md")).unwrap_or_default();
            let desc = crate::catalog::front_matter_pub(&text, "description").unwrap_or_default();
            let (uses, last_used) = match &usage {
                Some(u) => {
                    let a = u.get(&s.name).copied().unwrap_or((0, 0));
                    let b = if base != s.name { u.get(&base).copied().unwrap_or((0, 0)) } else { (0, 0) };
                    (Some(a.0 + b.0), Some(a.1.max(b.1)).filter(|t| *t > 0))
                }
                None => (None, None),
            };
            let since = mtime_ms(p);
            let size = dir_size(p);
            let mut flags = vec![];
            if text.is_empty() || desc.trim().is_empty() {
                flags.push("broken".into());
            }
            if base.contains(".bak") || s.name.contains(".bak") || base.ends_with(" copy") {
                flags.push("backup".into());
            }
            let low = desc.to_lowercase();
            if ["已并入", "已废弃", "废弃", "不再使用", "已合并", "已弃用"].iter().any(|k| desc.contains(k)) || low.contains("deprecated") {
                flags.push("deprecated".into());
            }
            if uses == Some(0) && since.is_some_and(|t| now - t > 30 * 86_400_000) {
                flags.push("unused".into());
            }
            if desc.chars().count() > 400 {
                flags.push("long_desc".into());
            }
            if size > 50 << 20 {
                flags.push("big".into());
            }
            SkillHealth { name: s.name, dir, installed, uses, last_used, since, size, desc_len: desc.chars().count(), flags }
        })
        .collect()
}

// ---------- 技能垃圾 ----------

/// 移到技能垃圾：真正的目录搬进 ~/.yolo/ade/skill-trash，各家目录里指向它的链接拿掉（记下来，恢复时放回）
pub fn trash(dir: &str) -> anyhow::Result<Trashed> {
    let real = fs::canonicalize(dir)?;
    let roots: Vec<PathBuf> = skill_roots().into_iter().filter_map(|(_, r)| fs::canonicalize(r).ok()).collect();
    anyhow::ensure!(real.parent().is_some_and(|p| roots.iter().any(|r| r == p)), "只能清理技能目录里的技能");
    let name = real.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut links = vec![];
    for (_, root) in skill_roots() {
        for e in fs::read_dir(&root).into_iter().flatten().flatten() {
            let p = e.path();
            if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) && fs::canonicalize(&p).ok().as_ref() == Some(&real) {
                links.push(p.to_string_lossy().to_string());
            }
        }
    }
    let at = crate::now_ms();
    let id = format!("{at}-{name}");
    let dst = trash_dir().join(&id);
    fs::create_dir_all(trash_dir())?;
    if fs::rename(&real, &dst).is_err() {
        // 跨盘：复制再删
        copy_dir(&real, &dst)?;
        fs::remove_dir_all(&real)?;
    }
    for l in &links {
        let _ = fs::remove_file(l);
    }
    let t = Trashed { id, name, from: real.to_string_lossy().to_string(), links, at };
    fs::write(dst.join(".ade-trash.json"), serde_json::to_string(&t)?)?;
    Ok(t)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let m = fs::symlink_metadata(&src)?;
        if m.file_type().is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&src)?, &dst)?;
        } else if m.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

pub fn trashed() -> Vec<Trashed> {
    let mut v: Vec<Trashed> = fs::read_dir(trash_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_str(&fs::read_to_string(e.path().join(".ade-trash.json")).ok()?).ok())
        .collect();
    v.sort_by(|a, b| b.at.cmp(&a.at));
    v
}

/// 从技能垃圾放回原处（原处已经有同名的就不放，免得盖掉）
pub fn restore(id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!id.contains('/') && !id.contains(".."), "编号不对");
    let src = trash_dir().join(id);
    let t: Trashed = serde_json::from_str(&fs::read_to_string(src.join(".ade-trash.json"))?)?;
    let to = PathBuf::from(&t.from);
    anyhow::ensure!(!to.exists(), "原来的位置已经有同名技能了");
    let _ = fs::remove_file(src.join(".ade-trash.json"));
    if fs::rename(&src, &to).is_err() {
        copy_dir(&src, &to)?;
        fs::remove_dir_all(&src)?;
    }
    for l in &t.links {
        let lp = Path::new(l);
        if fs::symlink_metadata(lp).is_err() {
            let _ = std::os::unix::fs::symlink(&to, lp);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_skill_uses_from_claude_and_codex_logs() {
        let mut m = BTreeMap::new();
        count_in(r#"{"type":"tool_use","name":"Skill","input":{"skill":"archify"}}
{"type":"tool_use","name":"Skill","input":{"skill":"uno"}} {"type":"tool_use","name":"Skill","input":{"skill":"archify","args":"x"}}
{"message":{"content":"<command-name>/lark-im</command-name>"}}
{"type":"response_item","payload":{"type":"custom_tool_call","input":"cat ~/.codex/skills/gpt-image/SKILL.md; cat ~/.codex/skills/gpt-image/SKILL.md"}}
{"type":"response_item","payload":{"type":"message","role":"developer","content":"- uno: (file: /u/.codex/skills/uno/SKILL.md) - cross-review (file: /u/.codex/skills/cross-review/SKILL.md)"}}"#, &mut m);
        assert_eq!(m.get("archify"), Some(&2));
        assert_eq!(m.get("uno"), Some(&1));
        assert_eq!(m.get("lark-im"), Some(&1));
        assert_eq!(m.get("gpt-image"), Some(&1));
        // Codex 开场列出来的不算
        assert_eq!(m.get("cross-review"), None);
    }
}

