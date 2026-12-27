//! 给 AI 看的说明文件（CLAUDE.md、AGENTS.md、GEMINI.md…）：找出来、存 AI 给的修改建议、一条条接受 / 忽略 / 撤销。
//! 建议按行存（from + 原文 + 新文）。接受时先看原文还在不在原来的行上，不在就全文找唯一的一处，找不到就算文件变过了。
//! 改之前整份存到 ~/.yolo/ade/rules-backup/，随时能撤销（文件之后又被别人改过的不撤，免得盖掉新内容）。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};

const NAMES: [&str; 9] = ["claude.md", "claude.local.md", "agents.md", "agent.md", "agents.override.md", "gemini.md", ".cursorrules", ".windsurfrules", "copilot-instructions.md"];
const SKIP_DIRS: [&str; 12] = ["node_modules", "target", "build", "dist", "Pods", "vendor", "venv", "Library", "DerivedData", "out", "Applications", "site-packages"];

#[derive(Clone, Debug, Serialize)]
pub struct RuleFile {
    pub path: String,
    /// global = 每个项目都带上的；parent = 项目上级目录的；project = 项目里的
    pub scope: &'static str,
    /// 指向它的软链接（几个名字共用一份）
    pub links: Vec<String>,
    pub bytes: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Edit {
    pub id: String,
    /// 从第几行开始（1 起）
    pub from: usize,
    pub old: Vec<String>,
    pub new: Vec<String>,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Review {
    pub hash: String,
    pub at: i64,
    pub by: String,
    /// 建议整份删掉的理由；空 = 不用整份删
    #[serde(default)]
    pub drop: String,
    #[serde(default)]
    pub edits: Vec<Edit>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub files: BTreeMap<String, Review>,
    /// 点过忽略的：原文的指纹，重新检查时不再提
    #[serde(default)]
    pub skip: HashSet<String>,
}

/// 一次改动：存着改之前的整份内容，撤销用
#[derive(Clone, Serialize, Deserialize)]
pub struct Batch {
    pub id: String,
    pub path: String,
    pub at: i64,
    /// 改了几条；0 = 整份删掉
    pub n: usize,
    /// 改完之后的指纹；空 = 文件移走了
    pub after: String,
    pub review: Review,
}

static LOCK: Mutex<()> = Mutex::new(());

pub fn hash(b: &[u8]) -> String {
    let h = b.iter().fold(0xcbf29ce484222325u64, |h, x| (h ^ *x as u64).wrapping_mul(0x100000001b3));
    format!("{h:016x}{:x}", b.len())
}

fn root() -> PathBuf {
    crate::store::workspace_root()
}

fn load(root: &Path) -> State {
    std::fs::read_to_string(root.join("run/rules-review.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write_atomic(p: &Path, data: &[u8]) -> Result<()> {
    let dir = p.parent().ok_or_else(|| anyhow!("没有上级目录"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".ade-{}-{}.tmp", std::process::id(), crate::now_ms()));
    std::fs::write(&tmp, data)?;
    if let Ok(m) = std::fs::metadata(p) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

fn save(root: &Path, s: &State) -> Result<()> {
    write_atomic(&root.join("run/rules-review.json"), serde_json::to_string(s)?.as_bytes())
}

/// ADE 默认给每家 agent 的根规则里写上的一条
const IRON: [(&str, &str); 2] = [
    ("绝不复制别人的代码和资源", "# 铁律\n\n- **绝不复制别人的代码和资源**（代码、图片、图标、音频、字体、文案等，网上找到的、竞品的、开源的都算）。需要就自己重新写、重新生成一份。用包管理器正常引用依赖库不算复制。\n"),
    ("Never copy other people's code or assets", "# Hard rule\n\n- **Never copy other people's code or assets** (code, images, icons, audio, fonts, copy; from the web, competitors or open source alike). If you need it, write or generate your own. Using a dependency through a package manager is not copying.\n"),
];

/// 装好 ADE 后写一次：装了哪家就写哪家，后来装的下次启动补上。用户删掉或改掉以后不再写回去
pub fn seed(english: bool) {
    if let Some(h) = std::env::var_os("HOME") {
        let _ = seed_in(Path::new(&h), &root(), english);
    }
}

fn seed_in(home: &Path, root: &Path, english: bool) -> Result<()> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mark = root.join("run/rules-seeded.json");
    let mut done: Vec<String> = std::fs::read_to_string(&mark).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    for (dir, file) in [(".claude", "CLAUDE.md"), (".codex", "AGENTS.md"), (".gemini", "GEMINI.md")] {
        if done.iter().any(|d| d == dir) || !home.join(dir).is_dir() {
            continue;
        }
        // Codex 有 override 就只看 override
        let over = home.join(dir).join("AGENTS.override.md");
        let p = if dir == ".codex" && over.metadata().is_ok_and(|m| m.len() > 0) { over } else { home.join(dir).join(file) };
        // 是链接就改它指向的那份，链接留着
        let p = p.canonicalize().unwrap_or(p);
        let old = match std::fs::read(&p) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(_) => continue,
        };
        // 不是文字的不碰
        let Ok(text) = std::str::from_utf8(&old) else { continue };
        if !IRON.iter().any(|i| text.contains(i.0)) {
            if !text.trim().is_empty() {
                write_atomic(&root.join(format!("rules-backup/seed-{}-{file}", crate::now_ms())), &old)?;
            }
            let add = IRON[english as usize].1;
            write_atomic(&p, if text.trim().is_empty() { add.to_string() } else { format!("{add}\n{text}") }.as_bytes())?;
        }
        done.push(dir.into());
        write_atomic(&mark, serde_json::to_string(&done)?.as_bytes())?;
    }
    Ok(())
}

/// 找出所有说明文件。roots：本机的项目目录和关联目录
pub fn find(home: &Path, roots: &[String]) -> Vec<RuleFile> {
    let mut out: BTreeMap<PathBuf, RuleFile> = BTreeMap::new();
    let mut add = |p: &Path, scope: &'static str| {
        let Ok(real) = p.canonicalize() else { return };
        let Ok(m) = real.metadata() else { return };
        if !m.is_file() || m.len() == 0 {
            return;
        }
        let e = out.entry(real.clone()).or_insert_with(|| RuleFile { path: real.display().to_string(), scope, links: vec![], bytes: m.len() as usize });
        let link = p.display().to_string();
        if p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) && !e.links.contains(&link) {
            e.links.push(link);
        }
    };
    for g in [".claude/CLAUDE.md", ".codex/AGENTS.md", ".codex/AGENTS.override.md", ".gemini/GEMINI.md", ".gemini/AGENTS.md"] {
        add(&home.join(g), "global");
    }
    let named = |dir: &Path| -> Vec<PathBuf> { std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| NAMES.contains(&e.file_name().to_string_lossy().to_lowercase().as_str())).map(|e| e.path()).collect() };
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut parents = vec![];
    for r in roots {
        let r = PathBuf::from(r);
        if !r.is_dir() || r == home || home.starts_with(&r) {
            continue;
        }
        parents.extend(r.ancestors().skip(1).take_while(|a| a.starts_with(home)).map(Path::to_path_buf));
        let mut stack = vec![(r, 0)];
        while let Some((d, depth)) = stack.pop() {
            if !seen.insert(d.clone()) {
                continue;
            }
            for p in named(&d) {
                add(&p, "project");
            }
            if depth >= 5 {
                continue;
            }
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
                let (n, p) = (e.file_name().to_string_lossy().to_string(), e.path());
                // .git 是个文件的 = 另开的 worktree，内容跟主仓库重复
                if SKIP_DIRS.contains(&n.as_str()) || (n.starts_with('.') && n != ".claude" && n != ".github") || p.join(".git").is_file() || (d.ends_with(".claude") && n != "rules") {
                    continue;
                }
                stack.push((p, depth + 1));
            }
        }
    }
    for d in parents {
        if seen.insert(d.clone()) {
            for p in named(&d) {
                add(&p, "parent");
            }
        }
    }
    out.into_values().collect()
}

/// 文件里提到、但找不到的路径（只当线索：可能是构建出来的，或者相对别的目录）
pub fn missing_paths(file: &Path, text: &str) -> Vec<String> {
    let dir = file.parent().unwrap_or(Path::new("/"));
    let git = dir.ancestors().find(|a| a.join(".git").exists());
    let mut out: Vec<String> = vec![];
    for t in text.split('`').skip(1).step_by(2) {
        let t = t.trim().trim_start_matches("./").trim_end_matches('/');
        if !t.contains('/') || t.len() > 160 || t.starts_with('@') || t.starts_with('-') || t.chars().any(|c| c.is_whitespace() || "*{}<>$|:()[]?=,;…".contains(c)) || t.contains("...") {
            continue;
        }
        let there = if let Some(r) = t.strip_prefix("~/") {
            crate::home().join(r).exists()
        } else if t.starts_with('/') {
            // /api/xxx 这种是接口地址，不是文件
            if !t.starts_with("/Users/") {
                continue;
            }
            Path::new(t).exists()
        } else {
            dir.join(t).exists() || git.is_some_and(|g| g.join(t).exists())
        };
        if !there && !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    out.truncate(20);
    out
}

fn lines(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_string).collect()
}

fn bare(l: &str) -> &str {
    l.trim_end_matches('\r')
}

fn print_of(old: &[String]) -> String {
    let t: Vec<&str> = old.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    hash(t.join("\n").as_bytes())
}

fn drop_print(path: &str) -> String {
    format!("file:{path}")
}

/// 这段原文现在在第几行（0 起）
fn locate(cur: &[String], e: &Edit) -> Option<usize> {
    let n = e.old.len();
    let at = |i: usize| n > 0 && i + n <= cur.len() && (0..n).all(|k| bare(&cur[i + k]) == e.old[k]);
    let here = e.from.saturating_sub(1);
    if at(here) {
        return Some(here);
    }
    if e.old.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    let mut hit = (0..cur.len()).filter(|&i| at(i));
    hit.next().filter(|_| hit.next().is_none())
}

/// 模型给的一条：[from, to]（含，1 起）换成 text（空 = 删掉）。不合理的给 None
pub fn edit_of(text: &str, from: usize, to: usize, new: &str, reason: &str) -> Option<Edit> {
    let cur: Vec<String> = lines(text).iter().map(|l| bare(l).to_string()).collect();
    if from < 1 || to < from || to > cur.len() {
        return None;
    }
    let (mut a, mut b) = (from - 1, to);
    let mut new: Vec<String> = if new.trim().is_empty() { vec![] } else { new.trim_matches('\n').split('\n').map(|l| bare(l).to_string()).collect() };
    let blank = |i: usize| cur.get(i).is_none_or(|l| l.trim().is_empty());
    if new.is_empty() {
        // 删掉一段，前后都是空行：带走一行，不留两行空的
        if b < cur.len() && blank(b) && (a == 0 || blank(a - 1)) {
            b += 1;
        }
    } else {
        // 首尾没变的行不算改动
        while !new.is_empty() && a < b && cur[a] == new[0] {
            new.remove(0);
            a += 1;
        }
        while !new.is_empty() && b > a && cur[b - 1] == new[new.len() - 1] {
            new.pop();
            b -= 1;
        }
    }
    let old = cur[a..b].to_vec();
    // 纯加几行的不收：这里只做精简。只剩空行的也没意思
    if old.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    Some(Edit { id: hash(format!("{a}:{}", old.join("\n")).as_bytes()), from: a + 1, old, new, reason: reason.trim().chars().take(120).collect() })
}

/// 存一份检查结果；text 是 AI 看的那一版
pub fn put(path: &str, text: &str, by: &str, drop: &str, edits: Vec<Edit>) -> Result<()> {
    put_in(&root(), path, text, by, drop, edits)
}

fn put_in(root: &Path, path: &str, text: &str, by: &str, drop: &str, mut edits: Vec<Edit>) -> Result<()> {
    let _g = LOCK.lock().unwrap();
    let mut s = load(root);
    edits.retain(|e| !s.skip.contains(&print_of(&e.old)));
    edits.sort_by_key(|e| e.from);
    let mut end = 0;
    edits.retain(|e| {
        let ok = e.from > end;
        if ok {
            end = e.from + e.old.len() - 1;
        }
        ok
    });
    let drop = if s.skip.contains(&drop_print(path)) { String::new() } else { drop.trim().chars().take(200).collect() };
    s.files.insert(path.to_string(), Review { hash: hash(text.as_bytes()), at: crate::now_ms(), by: by.to_string(), drop, edits });
    save(root, &s)
}

/// 现在还能用的结果：文件变过了、找不到原文的那几条不给
pub fn reviews() -> BTreeMap<String, (Review, bool)> {
    let s = {
        let _g = LOCK.lock().unwrap();
        load(&root())
    };
    s.files
        .into_iter()
        .filter_map(|(p, mut r)| {
            let t = std::fs::read_to_string(&p).ok()?;
            let same = hash(t.as_bytes()) == r.hash;
            let cur = lines(&t);
            r.edits.retain_mut(|e| match locate(&cur, e) {
                Some(i) => {
                    e.from = i + 1;
                    true
                }
                None => false,
            });
            Some((p, (r, same)))
        })
        .collect()
}

/// 接受：ids 是要改的几条；空 = 整份删掉（移到备份里）
pub fn apply(path: &str, ids: &[String]) -> Result<Batch> {
    apply_in(&root(), path, ids)
}

fn apply_in(root: &Path, path: &str, ids: &[String]) -> Result<Batch> {
    let _g = LOCK.lock().unwrap();
    let mut s = load(root);
    let rev = s.files.get(path).cloned().ok_or_else(|| anyhow!("这份还没检查过"))?;
    let p = Path::new(path);
    let before = std::fs::read(p)?;
    let text = String::from_utf8(before.clone()).map_err(|_| anyhow!("不是 UTF-8 文本，没动"))?;
    let mut cur = lines(&text);
    let crlf = cur.iter().filter(|l| l.ends_with('\r')).count() * 2 > cur.len();
    let whole = ids.is_empty();
    let mut left = rev.clone();
    if whole {
        ensure!(!rev.drop.is_empty() && hash(&before) == rev.hash, "文件变过了，重新检查一下");
    } else {
        let mut spots = vec![];
        for e in rev.edits.iter().filter(|e| ids.contains(&e.id)) {
            spots.push((locate(&cur, e).ok_or_else(|| anyhow!("文件变过了，重新检查一下"))?, e.clone()));
        }
        ensure!(!spots.is_empty(), "这条已经处理过了");
        // 剩下的几条先定好现在的行号，改完再按行数差平移
        left.edits.retain(|e| !ids.contains(&e.id));
        left.edits.retain_mut(|e| locate(&cur, e).map(|i| e.from = i + 1).is_some());
        spots.sort_by_key(|x| x.0);
        ensure!(spots.windows(2).all(|w| w[0].0 + w[0].1.old.len() <= w[1].0), "文件变过了，重新检查一下");
        for (i, e) in spots.iter().rev() {
            let last = i + e.old.len() == cur.len();
            let new: Vec<String> = e.new.iter().enumerate().map(|(k, l)| if crlf && !(last && k + 1 == e.new.len()) { format!("{l}\r") } else { l.clone() }).collect();
            cur.splice(*i..i + e.old.len(), new);
            for r in left.edits.iter_mut().filter(|r| r.from > *i + 1) {
                r.from = r.from + e.new.len() - e.old.len();
            }
        }
    }
    let after = cur.join("\n");
    // 先备份，备份没写成就不动
    let dir = root.join("rules-backup");
    let mut at = crate::now_ms();
    while dir.join(format!("{at}.json")).exists() {
        at += 1;
    }
    let b = Batch { id: at.to_string(), path: path.to_string(), at, n: if whole { 0 } else { ids.len() }, after: if whole { String::new() } else { hash(after.as_bytes()) }, review: rev };
    write_atomic(&dir.join(format!("{at}.md")), &before)?;
    write_atomic(&dir.join(format!("{at}.json")), serde_json::to_string(&b)?.as_bytes())?;
    // 备份这会儿文件又被改了：不盖
    ensure!(std::fs::read(p)? == before, "文件刚被改过，没动它，再点一次");
    if whole {
        std::fs::remove_file(p)?;
        s.files.remove(path);
    } else {
        write_atomic(p, after.as_bytes())?;
        left.hash = b.after.clone();
        left.drop.clear();
        s.files.insert(path.to_string(), left);
    }
    save(root, &s)?;
    Ok(b)
}

/// 忽略：这几条以后不再提；ids 空 = 不整份删
pub fn skip(path: &str, ids: &[String]) -> Result<()> {
    skip_in(&root(), path, ids)
}

fn skip_in(root: &Path, path: &str, ids: &[String]) -> Result<()> {
    let _g = LOCK.lock().unwrap();
    let mut s = load(root);
    let Some(r) = s.files.get_mut(path) else { return Ok(()) };
    if ids.is_empty() {
        r.drop.clear();
        s.skip.insert(drop_print(path));
    } else {
        let gone: Vec<String> = r.edits.iter().filter(|e| ids.contains(&e.id)).map(|e| print_of(&e.old)).collect();
        r.edits.retain(|e| !ids.contains(&e.id));
        s.skip.extend(gone);
    }
    save(root, &s)
}

/// 改过的，新的在前；第二个：现在能不能撤
pub fn history() -> Vec<(Batch, bool)> {
    history_in(&root())
}

fn undoable(b: &Batch) -> bool {
    match std::fs::read(&b.path) {
        Ok(t) => !b.after.is_empty() && hash(&t) == b.after,
        Err(_) => b.after.is_empty() && !Path::new(&b.path).exists(),
    }
}

fn history_in(root: &Path) -> Vec<(Batch, bool)> {
    let mut v: Vec<Batch> = std::fs::read_dir(root.join("rules-backup")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()).collect();
    v.sort_by_key(|b| std::cmp::Reverse(b.at));
    v.truncate(100);
    v.into_iter().map(|b| { let ok = undoable(&b); (b, ok) }).collect()
}

pub fn undo(id: &str) -> Result<()> {
    undo_in(&root(), id)
}

fn undo_in(root: &Path, id: &str) -> Result<()> {
    ensure!(!id.is_empty() && id.chars().all(|c| c.is_ascii_digit()), "没有这条记录");
    let _g = LOCK.lock().unwrap();
    let dir = root.join("rules-backup");
    let b: Batch = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{id}.json")))?)?;
    let was = std::fs::read(dir.join(format!("{id}.md")))?;
    ensure!(undoable(&b), "文件后来又改过，撤销会盖掉新内容，没动它");
    write_atomic(Path::new(&b.path), &was)?;
    let mut s = load(root);
    s.files.insert(b.path.clone(), b.review);
    save(root, &s)?;
    let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.md")));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ade-rules-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    #[test]
    fn default_rule_is_written_once_per_agent() {
        let h = tmp("seed");
        let _ = std::fs::remove_dir_all(&h);
        let (r, c, x, g) = (h.join("ade"), h.join(".claude/CLAUDE.md"), h.join(".codex/AGENTS.md"), h.join(".gemini/GEMINI.md"));
        std::fs::create_dir_all(h.join(".claude")).unwrap();
        std::fs::create_dir_all(h.join(".codex")).unwrap();
        std::fs::write(h.join("real.md"), "我的规则\n").unwrap();
        std::os::unix::fs::symlink(h.join("real.md"), &c).unwrap();
        seed_in(&h, &r, false).unwrap();
        let t = std::fs::read_to_string(&c).unwrap();
        assert!(t.starts_with("# 铁律") && t.ends_with("\n我的规则\n"));
        assert!(c.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&x).unwrap(), IRON[0].1);
        assert!(!g.exists());
        // 用户删掉了不写回去；后来装的那家补上
        std::fs::write(&c, "我的规则\n").unwrap();
        std::fs::create_dir_all(h.join(".gemini")).unwrap();
        seed_in(&h, &r, true).unwrap();
        assert_eq!(std::fs::read_to_string(&c).unwrap(), "我的规则\n");
        assert_eq!(std::fs::read_to_string(&g).unwrap(), IRON[1].1);
    }

    #[test]
    fn accept_one_by_one_then_undo() {
        let d = tmp("a");
        let f = d.join("CLAUDE.md");
        let p = f.to_str().unwrap();
        // CRLF、结尾没有换行，都要原样留着
        let t = "# A\r\n\r\nwrite clean code\r\n\r\n## B\r\nlong 1\r\nlong 2\r\n\r\nkeep\r\nbad";
        std::fs::write(&f, t).unwrap();
        let es = vec![edit_of(t, 3, 3, "", "废话").unwrap(), edit_of(t, 5, 7, "## B\nshort", "压短").unwrap(), edit_of(t, 6, 7, "", "重叠").unwrap(), edit_of(t, 10, 10, "good", "x").unwrap()];
        assert_eq!((es[0].old.len(), es[1].from, es[1].old.len()), (2, 6, 2));
        put_in(&d, p, t, "claude", "", es).unwrap();
        let ids: Vec<String> = load(&d).files[p].edits.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids.len(), 3, "重叠的只留一条");
        let b1 = apply_in(&d, p, &ids[..1]).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "# A\r\n\r\n## B\r\nlong 1\r\nlong 2\r\n\r\nkeep\r\nbad");
        assert_eq!(load(&d).files[p].edits.iter().map(|e| e.from).collect::<Vec<_>>(), [4, 8]);
        let b2 = apply_in(&d, p, &ids[1..]).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "# A\r\n\r\n## B\r\nshort\r\n\r\nkeep\r\ngood");
        assert!(apply_in(&d, p, &ids[..1]).is_err());
        assert!(undo_in(&d, &b1.id).is_err(), "后面还有改动，不能先撤前面的");
        undo_in(&d, &b2.id).unwrap();
        undo_in(&d, &b1.id).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), t);
        assert_eq!(load(&d).files[p].edits.len(), 3);
        // 别人改过：找得到就照改，找不到就不动
        let t2 = format!("new line\r\n{}", t.replace("long 2", "long two"));
        std::fs::write(&f, &t2).unwrap();
        assert!(apply_in(&d, p, &ids[1..2]).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), t2);
        apply_in(&d, p, &ids[..1]).unwrap();
        assert!(!std::fs::read_to_string(&f).unwrap().contains("clean code"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn drop_whole_and_skip() {
        let d = tmp("b");
        let f = d.join("AGENTS.md");
        let p = f.to_str().unwrap();
        let t = "x\n\ny\n";
        std::fs::write(&f, t).unwrap();
        put_in(&d, p, t, "claude", "没用", vec![edit_of(t, 1, 1, "", "r").unwrap()]).unwrap();
        let id = load(&d).files[p].edits[0].id.clone();
        skip_in(&d, p, &[id]).unwrap();
        put_in(&d, p, t, "claude", "没用", vec![edit_of(t, 1, 1, "", "换个说法").unwrap()]).unwrap();
        assert!(load(&d).files[p].edits.is_empty(), "忽略过的不再提");
        let b = apply_in(&d, p, &[]).unwrap();
        assert!(!f.exists() && history_in(&d)[0].1);
        undo_in(&d, &b.id).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), t);
        assert!(edit_of(t, 1, 9, "", "").is_none() && edit_of(t, 1, 1, "x", "").is_none() && edit_of(t, 2, 2, "", "").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn find_files() {
        let h = tmp("c");
        for (p, t) in [(".claude/CLAUDE.md", "g"), ("code/CLAUDE.md", "up"), ("code/p/AGENTS.md", "a `src/x.rs` `src/no.rs` `/api/v1` `a b/c`"), ("code/p/src/x.rs", ""), ("code/p/node_modules/m/CLAUDE.md", "n"), ("code/p/wt/.git", "gitdir"), ("code/p/wt/CLAUDE.md", "w"), ("code/p/sub/CLAUDE.md", "s"), ("code/p/empty/CLAUDE.md", "")] {
            std::fs::create_dir_all(h.join(p).parent().unwrap()).unwrap();
            std::fs::write(h.join(p), t).unwrap();
        }
        std::os::unix::fs::symlink("AGENTS.md", h.join("code/p/CLAUDE.md")).unwrap();
        let v = find(&h, &[h.join("code/p").display().to_string()]);
        let mut got: Vec<(String, &str, usize)> = v.iter().map(|f| (f.path.replace(&format!("{}/", h.display()), ""), f.scope, f.links.len())).collect();
        got.sort();
        assert_eq!(got, [(".claude/CLAUDE.md".into(), "global", 0), ("code/CLAUDE.md".into(), "parent", 0), ("code/p/AGENTS.md".into(), "project", 1), ("code/p/sub/CLAUDE.md".to_string(), "project", 0)]);
        let a = h.join("code/p/AGENTS.md");
        assert_eq!(missing_paths(&a, &std::fs::read_to_string(&a).unwrap()), ["src/no.rs"]);
        let _ = std::fs::remove_dir_all(&h);
    }
}
