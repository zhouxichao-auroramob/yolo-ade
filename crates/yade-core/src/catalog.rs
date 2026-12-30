//! 本机能力盘点：装了哪些 CLI、有哪些技能、定义了哪些角色。
//! 从 Finder 打开的 App 拿不到终端里的 PATH，所以除了 PATH 还要查常见安装目录。

use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{Catalog, Cli, Role, Skill};
use crate::{home, tilde};

const CLIS: [(&str, &str); 6] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("agy", "Gemini（Antigravity）"),
    ("gemini", "Gemini CLI"),
    ("kimi", "Kimi"),
    ("cursor-agent", "Cursor Agent"),
];

/// 内置的通用角色：名字、职责、默认模型顺序。改过的存在 ~/.yolo/ade/roles/ 里，以文件为准。
/// 测试、评审默认和研发用不同厂商的模型，交叉看问题。
const BUILTIN_ROLES: [(&str, &str); 7] = [
    ("产品", "把一句话需求理成 PRD，拆任务，写验收标准"),
    ("美术", "出界面图和图标，自己先按规范查一遍再给你挑"),
    ("研发", "按 PRD 写代码、修 bug，大活拆开同时干"),
    ("测试", "看代码、跑测试、列问题，不动代码"),
    ("文档", "写发版说明，整理方案和会议记录"),
    ("评审", "审方案：挑毛病、唱反调"),
    ("助理", "跨项目派活、汇总进度、到点提醒"),
];

/// ADE 自己的角色目录，不往 ~/.claude/agents 里写（那里的名字有格式要求，也免得影响终端里的 Claude）
pub fn roles_dir() -> PathBuf {
    crate::store::workspace_root().join("roles")
}

/// 内置角色不定模型：派活时跟主 agent 用一样的（用户 12-15 定的）；用户在角色里自己选了才用选的
pub fn default_models(_name: &str) -> Vec<crate::model::ModelSpec> {
    vec![]
}

/// front matter 之后的正文
fn body(text: &str) -> String {
    text.strip_prefix("---").and_then(|t| t.split_once("\n---")).map(|(_, b)| b.trim().to_string()).unwrap_or_else(|| text.trim().to_string())
}

fn role_file(name: &str) -> PathBuf {
    roles_dir().join(format!("{}.md", crate::store::dir_name(name)))
}

/// 新建或修改角色；改了名字就把旧文件去掉
pub fn save_role(old: Option<&str>, name: &str, duty: &str, prompt: &str) -> anyhow::Result<()> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "角色名不能空");
    fs::create_dir_all(roles_dir())?;
    let one_line = |s: &str| s.replace(['\n', '\r'], " ");
    fs::write(role_file(name), format!("---\nname: {}\ndescription: {}\n---\n\n{}\n", one_line(name), one_line(duty.trim()), prompt.trim()))?;
    if let Some(old) = old.filter(|o| o.trim() != name) {
        let _ = fs::remove_file(role_file(old));
    }
    Ok(())
}

/// 删掉自建角色；内置角色删文件就是恢复默认
pub fn delete_role(name: &str) -> anyhow::Result<()> {
    let f = role_file(name);
    if f.exists() {
        fs::remove_file(f)?;
    }
    Ok(())
}

fn search_dirs() -> Vec<PathBuf> {
    let h = home();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for extra in [".npm-global/bin", ".local/bin", ".kimi-code/bin", ".cargo/bin", ".bun/bin"] {
        dirs.push(h.join(extra));
    }
    dirs.push("/opt/homebrew/bin".into());
    dirs.push("/usr/local/bin".into());
    dirs
}

/// 找一个命令行程序：从 Finder 打开的 App 的 PATH 很短，常见的安装目录也看
pub fn which(name: &str) -> Option<String> {
    find_cli(name, &search_dirs()).map(|p| p.to_string_lossy().into_owned())
}

fn find_cli(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let hit = dirs.iter().map(|d| d.join(name)).find(|p| p.is_file());
    if hit.is_some() || name != "codex" {
        return hit;
    }
    // codex 常常只以 shell 函数存在，真正的程序在 ChatGPT 应用或 ~/.codex/packages 里
    let packages = home().join(".codex/packages/app-server-daemon/releases");
    fs::read_dir(packages)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("bin/codex"))
        .find(|p| p.is_file())
        .or_else(|| Some(PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex")).filter(|p| p.is_file()))
}

pub fn clis() -> Vec<Cli> {
    let dirs = search_dirs();
    CLIS.iter()
        .map(|(id, name)| {
            let path = find_cli(id, &dirs);
            Cli {
                id: (*id).into(),
                name: (*name).into(),
                installed: path.is_some(),
                path: path.map(|p| tilde(&p.to_string_lossy())),
            }
        })
        .collect()
}

/// 读 Markdown 开头的 --- 头信息里某个字段：单行 key: value，或者 YAML 的多行写法（key: >- / | 后面缩进的几行）
pub fn front_matter_pub(text: &str, key: &str) -> Option<String> {
    front_matter(text, key)
}

fn front_matter(text: &str, key: &str) -> Option<String> {
    let body = text.strip_prefix("---")?;
    let end = body.find("\n---")?;
    let lines: Vec<&str> = body[..end].lines().collect();
    let i = lines.iter().position(|l| !l.starts_with([' ', '\t']) && l.split_once(':').is_some_and(|(k, _)| k.trim() == key))?;
    let v = lines[i].split_once(':')?.1.trim();
    if matches!(v, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
        let folded = v.starts_with('>');
        let more: Vec<&str> = lines[i + 1..].iter().take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t'])).map(|l| l.trim()).collect();
        return Some(more.join(if folded { " " } else { "\n" }).trim().to_string()).filter(|t| !t.is_empty());
    }
    Some(v.trim_matches('"').trim_matches('\'').to_string())
}

fn skills_in(dir: &Path, source: &str) -> Vec<Skill> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Skill> = entries
        .flatten()
        .filter_map(|e| {
            let text = fs::read_to_string(e.path().join("SKILL.md")).ok()?;
            let name = front_matter(&text, "name").unwrap_or_else(|| e.file_name().to_string_lossy().to_string());
            let description = front_matter(&text, "description").unwrap_or_default();
            Some(Skill { name, description: crate::transcript::shorten(&description, 160), source: source.into(), dir: e.path().to_string_lossy().to_string() })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 技能补齐：Claude Code 有、Codex 没有的（或反过来），在另一边建个链接指过去，两边都能用。
/// 两边都有的（哪怕内容不一样）不动；返回补了几个
pub fn unify_skills() -> anyhow::Result<usize> {
    let h = home();
    let (cl, cx) = (h.join(".claude/skills"), h.join(".codex/skills"));
    let names = |v: &[Skill]| v.iter().map(|s| s.name.clone()).collect::<std::collections::HashSet<_>>();
    let (a, b) = (skills_in(&cl, "claude"), skills_in(&cx, "codex"));
    let (na, nb) = (names(&a), names(&b));
    let mut n = 0;
    for (from, to_dir, other) in [(&a, &cx, &nb), (&b, &cl, &na)] {
        fs::create_dir_all(to_dir)?;
        for s in from.iter().filter(|s| !other.contains(&s.name)) {
            let src = Path::new(&s.dir);
            let Some(base) = src.file_name() else { continue };
            let dst = to_dir.join(base);
            if dst.exists() || fs::symlink_metadata(&dst).is_ok() {
                continue;
            }
            std::os::unix::fs::symlink(src, &dst)?;
            n += 1;
        }
    }
    Ok(n)
}

pub fn skills() -> Vec<Skill> {
    let h = home();
    let mut out = skills_in(&h.join(".claude/skills"), "claude");
    out.extend(skills_in(&h.join(".codex/skills"), "codex"));
    out
}

pub fn roles() -> Vec<Role> {
    let on_disk: Vec<(String, String, String, String)> = fs::read_dir(roles_dir())
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("md"))
        .filter_map(|e| {
            let text = fs::read_to_string(e.path()).ok()?;
            let stem = e.path().file_stem()?.to_string_lossy().to_string();
            let name = front_matter(&text, "name").unwrap_or(stem);
            Some((name, front_matter(&text, "description").unwrap_or_default(), body(&text), tilde(&e.path().to_string_lossy())))
        })
        .collect();
    let mut out: Vec<Role> = BUILTIN_ROLES
        .iter()
        .map(|(name, duty)| {
            let file = on_disk.iter().find(|r| r.0 == *name);
            Role {
                name: (*name).into(),
                duty: file.map(|f| f.1.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| (*duty).into()),
                models: default_models(name),
                prompt: file.map(|f| f.2.clone()).unwrap_or_default(),
                file: file.map(|f| f.3.clone()),
                builtin: true,
            }
        })
        .collect();
    for (name, duty, prompt, file) in on_disk.into_iter().filter(|r| !BUILTIN_ROLES.iter().any(|b| b.0 == r.0)) {
        out.push(Role { name, duty, models: vec![], prompt, file: Some(file), builtin: false });
    }
    out
}

pub fn catalog() -> Catalog {
    Catalog { clis: clis(), skills: skills(), roles: roles() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_front_matter() {
        let t = "---\nname: cross-review\ndescription: \"交叉审\"\n---\n正文";
        assert_eq!(front_matter(t, "name").as_deref(), Some("cross-review"));
        assert_eq!(front_matter(t, "description").as_deref(), Some("交叉审"));
        assert_eq!(front_matter("没有头信息", "name"), None);
        let y = "---\nname: radar\ndescription: >-\n  第一行\n  第二行\nother: x\n---\n正文";
        assert_eq!(front_matter(y, "description").as_deref(), Some("第一行 第二行"));
        assert_eq!(front_matter(y, "other").as_deref(), Some("x"));
    }
}
