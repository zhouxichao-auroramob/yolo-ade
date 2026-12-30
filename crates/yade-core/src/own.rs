//! 这个任务自己在这段时间改了多少。只认它自己的：
//! 目录里早就放着没提交的、别的任务同时在改的、拉下来的别人的提交，都不算
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 文件 → 改了几行
pub type Work = BTreeMap<String, usize>;

/// 临时目录里的草稿、写给用户看的网页报告、agent 自己的笔记和缓存，不算改动
fn scratch(p: &str) -> bool {
    ["/tmp/", "/private/tmp/", "/var/folders/", "/private/var/folders/", "/dev/"].iter().any(|d| p.starts_with(d))
        || ["/.yolo/ade/", "/.claude/projects/", "/.cache/"].iter().any(|d| p.contains(d))
        || p.ends_with("/&1")
}

/// 素材、数据、说明、自动生成的：行数再多也不是要审的代码
fn not_code(p: &str) -> bool {
    let name = p.rsplit('/').next().unwrap_or(p).to_lowercase();
    name.contains(".min.") || name.rsplit_once('.').is_some_and(|(_, e)| ["md", "txt", "log", "csv", "tsv", "json", "lock", "svg", "asset", "meta", "map", "snap", "pbxproj"].contains(&e))
}

/// 记录里 since 以后的那些行。记录可能几百 MB：从末尾往前翻，翻到更早的为止
fn tail_since(record: &Path, since: i64) -> Vec<Value> {
    let Ok(mut f) = std::fs::File::open(record) else { return vec![] };
    let len = f.metadata().map_or(0, |m| m.len());
    let at = |v: &Value| v.get("timestamp").and_then(Value::as_str).and_then(crate::transcript::parse_rfc3339_ms);
    let mut size = 4u64 << 20;
    loop {
        let from = len.saturating_sub(size);
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut buf).is_err() {
            return vec![];
        }
        let text = String::from_utf8_lossy(&buf);
        // 不是从头读的，第一行多半是半截
        let lines = || text.lines().skip(usize::from(from > 0));
        let first = lines().find_map(|l| serde_json::from_str::<Value>(l).ok().as_ref().and_then(at));
        if from == 0 || first.is_some_and(|t| t < since) {
            return lines().filter(|l| l.contains("tool") || l.contains("call")).filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| at(v).is_some_and(|t| t >= since)).collect();
        }
        size *= 4;
    }
}

/// 这一行里发出去的命令
fn commands(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v
        .pointer("/message/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        .filter_map(|b| b.pointer("/input/command").and_then(Value::as_str).map(str::to_string))
        .collect();
    if let Some(p) = v.get("payload").filter(|p| p.get("type").and_then(Value::as_str).is_some_and(|t| t.ends_with("_call"))) {
        if let Some(raw) = p.get("arguments").or(p.get("input")).and_then(Value::as_str) {
            let inner = serde_json::from_str::<Value>(raw).ok().and_then(|a| a.get("cmd").or(a.get("command")).map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_string)));
            out.push(inner.unwrap_or_else(|| raw.to_string()));
        }
    }
    out
}

/// 把 ~、$HOME 和这条命令里前面写的 A=… 换成真的；换不全的返回 None
fn expand(word: &str, vars: &BTreeMap<String, String>) -> Option<String> {
    let mut s = word.trim_matches(['"', '\'']).to_string();
    if let Some(r) = s.strip_prefix('~') {
        s = format!("{}{r}", crate::home().display());
    }
    for _ in 0..4 {
        // 长名字先换，免得 $A 把 $AB 换坏
        let mut names: Vec<_> = vars.iter().collect();
        names.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
        for (k, v) in names {
            s = s.replace(&format!("${{{k}}}"), v).replace(&format!("${k}"), v);
        }
    }
    (!s.contains('$') && !s.contains('`')).then_some(s)
}

/// 命令里直接写出来的文件：cat > 文件 <<EOF … EOF
fn heredocs(cmd: &str, cwd: &str) -> Vec<(String, usize)> {
    scan(cmd, cwd).0
}

/// 命令里写出来的文件，和它进去过的目录（cd 目录、git -C 目录）
fn scan(cmd: &str, cwd: &str) -> (Vec<(String, usize)>, Vec<String>) {
    let mut vars = BTreeMap::from([("HOME".to_string(), crate::home().display().to_string())]);
    let mut dir = cwd.to_string();
    let mut out = vec![];
    let mut seen = vec![];
    let mut lines = cmd.lines();
    while let Some(l) = lines.next() {
        for part in l.split([';', '&', '|']) {
            let words: Vec<&str> = part.split_whitespace().collect();
            for w in words.iter().map(|w| w.trim_start_matches("export ")) {
                if let Some((k, v)) = w.split_once('=').filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
                    if let Some(v) = expand(v, &vars) {
                        vars.insert(k.to_string(), v);
                    }
                }
            }
            if let ["cd", d, ..] = words[..] {
                if let Some(d) = expand(d, &vars) {
                    dir = if d.starts_with('/') { d } else { format!("{dir}/{d}") };
                    seen.push(dir.clone());
                }
            }
            if let ["git", "-C", d, ..] = words[..] {
                if let Some(d) = expand(d, &vars) {
                    seen.push(if d.starts_with('/') { d } else { format!("{dir}/{d}") });
                }
            }
        }
        let Some((_, mark)) = l.split_once("<<").filter(|(_, m)| !m.starts_with('<')) else { continue };
        let end: String = mark.trim_start_matches(['-', ' ', '\'', '"', '\\']).chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if end.is_empty() {
            continue;
        }
        let n = lines.by_ref().take_while(|x| x.trim() != end).count();
        // 只认往文件里写的：cat > 文件、tee 文件；喂给 python 之类的不算
        let head = l.split([';', '&', '|']).find(|p| p.contains("<<")).unwrap_or(l);
        let first = head.split_whitespace().next().unwrap_or("");
        let target = match first {
            "cat" => l.split_once('>').map(|(_, r)| r.trim_start_matches(['>', ' ', '|'])),
            "tee" => head.split_once("tee").map(|(_, r)| r.trim_start().trim_start_matches("-a ")),
            _ => None,
        };
        let Some(p) = target.and_then(|t| t.split_whitespace().next()).and_then(|t| expand(t.split("<<").next().unwrap_or(t), &vars)) else { continue };
        out.push((if p.starts_with('/') { p } else { format!("{dir}/{p}") }, n));
    }
    (out, seen)
}

/// 这些目录各在哪个 git 仓库里（去重）。不在仓库里的、临时目录里的不要
fn repos(dirs: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for d in dirs {
        if out.iter().any(|t| d == *t) {
            continue;
        }
        let top = std::process::Command::new("git").arg("-C").arg(&d).args(["rev-parse", "--show-toplevel"]).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if !top.is_empty() && !out.contains(&top) {
            out.push(top);
        }
    }
    out
}

/// 这段时间 git 里真变过的文件：新提交里的，和还没提交、但这段时间动过的
fn git_changed(dir: &Path, since: i64) -> Work {
    let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(dir).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let top = git(&["rev-parse", "--show-toplevel"]).trim().to_string();
    let mut out = Work::new();
    if top.is_empty() {
        return out;
    }
    let after = format!("--since=@{}", since / 1000);
    let mut add = |text: String, fresh: bool| {
        for l in text.lines() {
            let mut p = l.splitn(3, '\t');
            let (Some(a), Some(d), Some(f)) = (p.next(), p.next(), p.next()) else { continue };
            let full = format!("{top}/{f}");
            if !fresh || touched(&full, since) {
                *out.entry(full).or_default() += a.parse::<usize>().unwrap_or(0) + d.parse::<usize>().unwrap_or(0);
            }
        }
    };
    add(git(&["-c", "core.quotePath=false", "log", "--all", "--no-merges", "--numstat", "--no-renames", "--format=", &after]), false);
    add(git(&["-C", &top, "-c", "core.quotePath=false", "diff", "--numstat", "--no-renames", "HEAD"]), true);
    for f in git(&["-C", &top, "-c", "core.quotePath=false", "ls-files", "--others", "--exclude-standard"]).lines().take(3000) {
        let full = format!("{top}/{f}");
        if touched(&full, since) {
            let n = std::fs::metadata(&full).ok().filter(|m| m.len() < 2 << 20).and_then(|_| std::fs::read_to_string(&full).ok()).map_or(0, |t| t.lines().count());
            out.entry(full).or_insert(n);
        }
    }
    out
}

fn touched(p: &str, since: i64) -> bool {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|d| d.as_millis() as i64 >= since)
}

/// records：这个任务和它派出去的人的记录；dirs：项目的目录。
/// known：记录看得懂（Claude、Codex）；看不懂的只能按这段时间 git 里变过的算
pub fn work(records: &[std::path::PathBuf], dirs: &[String], since: i64, known: bool) -> Work {
    let mut out = Work::new();
    let mut cmds: Vec<String> = vec![];
    // 它真进去干活的目录：项目配的可能只是装着好几个仓库的文件夹，或者活在另外的 worktree 里
    let mut been = std::collections::BTreeSet::new();
    for r in records {
        for v in tail_since(r, since) {
            let cwd = v.get("cwd").and_then(Value::as_str).unwrap_or("");
            let edits = if v.get("toolUseResult").is_some() { crate::edits::of_claude(&v) } else { v.get("payload").map(crate::edits::of_codex).unwrap_or_default() };
            for e in crate::edits::summary(&edits) {
                *out.entry(if e.path.starts_with('/') { e.path } else { format!("{}/{}", dirs.first().map_or("", String::as_str), e.path) }).or_default() += e.add + e.del;
            }
            for c in commands(&v) {
                let (files, dirs) = scan(&c, cwd);
                for (p, n) in files {
                    out.entry(p).and_modify(|x| *x = (*x).max(n)).or_insert(n);
                }
                been.insert(cwd.to_string());
                been.extend(dirs);
                cmds.push(c);
            }
        }
    }
    if !known || !cmds.is_empty() {
        been.retain(|d| d.starts_with('/') && !scratch(&format!("{d}/")));
        for d in repos(dirs.iter().cloned().chain(been)) {
            for (p, n) in git_changed(Path::new(&d), since) {
                let name = p.rsplit('/').next().unwrap_or(&p);
                // 命令里提到过它才算自己改的；行数不会比提到它的那些命令还长（文件里早有的改动不算进来）
                let said: usize = cmds.iter().filter(|c| c.contains(name)).map(|c| c.lines().count()).sum();
                if !known {
                    out.entry(p).or_insert(n);
                } else if said > 0 {
                    out.entry(p).and_modify(|x| if *x == 0 { *x = n.min(said) }).or_insert(n.min(said));
                }
            }
        }
    }
    out.retain(|p, _| !scratch(p));
    out
}

/// 够大才自动交叉评审：代码改了 300 行以上，或者写了一份 100 行以上的文档（方案、设计）。
/// 只看行数不看文件数：十个文件各改一两行也是小改动
pub fn big(w: &Work) -> bool {
    w.iter().filter(|(p, _)| !not_code(p)).map(|(_, n)| n).sum::<usize>() >= 300 || w.iter().any(|(p, n)| p.to_lowercase().ends_with(".md") && *n >= 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(d: &Path, c: &str) {
        assert!(std::process::Command::new("sh").arg("-c").arg(c).current_dir(d).status().unwrap().success());
    }

    #[test]
    fn only_its_own_changes_count() {
        let d = std::env::temp_dir().join(format!("yade-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, "git init -q . && git config user.email a@b.c && git config user.name a && echo 1 > old.txt && echo 1 > mine.py && git add . && GIT_COMMITTER_DATE='2020-01-01T00:00:00Z' git commit -qm x --date 2020-01-01T00:00:00Z && seq 5000 > old.txt && touch -t 202001010000 old.txt");
        let since = crate::now_ms() - 60_000;
        let rec = d.join("r.jsonl");
        let line = |cmd: &str| serde_json::json!({"timestamp": "2099-01-01T00:00:00.000Z", "cwd": "/w", "message": {"content": [{"type": "tool_use", "input": {"command": cmd}}]}}).to_string() + "\n";
        let raw = git_changed(&d, since);
        assert!(!raw.keys().any(|k| k.ends_with("old.txt")), "早就放着没提交的不算");
        // 别的任务刚改的：git 里有，这个任务的命令没提到过
        sh(&d, "seq 900 > other.txt");
        std::fs::write(&rec, line("ls")).unwrap();
        let dirs = [d.display().to_string()];
        let go = || {
            // 测试目录本身在临时目录里，去掉那道筛选再看
            let mut w = Work::new();
            for v in tail_since(&rec, since) {
                for c in commands(&v) {
                    for (p, _) in git_changed(&d, since) {
                        if c.contains(p.rsplit('/').next().unwrap()) {
                            w.insert(p, 1);
                        }
                    }
                }
            }
            w
        };
        assert!(go().is_empty());
        assert!(work(&[rec.clone()], &dirs, since, true).is_empty());
        sh(&d, "seq 9 > mine.py");
        std::fs::write(&rec, line("python3 fix.py mine.py")).unwrap();
        assert_eq!(go().len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_large_change_is_reviewed_by_itself() {
        let w = |l: &[(&str, usize)]| l.iter().map(|(p, n)| (p.to_string(), *n)).collect::<Work>();
        let many: Work = (0..12).map(|i| (format!("/r/src/f{i}.rs"), 9)).collect();
        assert!(!big(&many), "十几个文件各改几行");
        assert!(!big(&w(&[("/r/a.rs", 200), ("/r/font.asset", 9000), ("/r/package-lock.json", 5000), ("/r/README.md", 60)])));
        assert!(big(&w(&[("/r/a.rs", 200), ("/r/b.kt", 100)])));
        assert!(big(&w(&[("/r/doc/plan.md", 120)])));
        assert!(scratch("/h/.claude/projects/x/memory/a.md") && scratch("/h/.cache/t/run.py") && scratch("/r/&1"));
    }

    #[test]
    fn files_written_in_a_command() {
        let h = crate::home().display().to_string();
        let got = heredocs("K=~/.claude/skills/x; T=/tmp/t\ncat > $K/a.py <<'EOF'\n1\n2\nEOF\ncat <<E > $T/b\n1\nE\npython3 - <<'P'\nopen('q')\nP\ncd /w && cat > c.md << 'Z'\n1\nZ", "/r");
        assert_eq!(got, [(format!("{h}/.claude/skills/x/a.py"), 2), ("/tmp/t/b".into(), 1), ("/w/c.md".into(), 1)]);
        assert!(scratch("/tmp/t/b") && !scratch("/w/c.md"));
    }

    #[test]
    fn work_in_a_worktree_outside_the_project_counts() {
        let (_, dirs) = scan("W=/w/.wt/a\ncd $W/src && sed -i '' s/a/b/ x.rs\ngit -C /w/b status; cd ../c", "/r");
        assert_eq!(dirs, ["/w/.wt/a/src", "/w/b", "/w/.wt/a/src/../c"]);
        // 装着两个仓库的文件夹：自己不是仓库，里面的才是；同一个仓库的子目录只算一次
        let d = std::env::temp_dir().join(format!("yade-repos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/src")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        sh(&d, "git init -q a && git init -q b");
        let at = |p: &str| d.join(p).display().to_string();
        assert_eq!(repos([at(""), at("a/src"), at("a"), at("b"), at("none")]).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 拿真实会话重放：YADE_REPLAY=记录文件:项目目录
    #[test]
    #[ignore]
    fn replay() {
        let v = std::env::var("YADE_REPLAY").unwrap();
        let (rec, dir) = v.split_once(':').unwrap();
        for m in std::env::var("YADE_SINCE").unwrap().split(',') {
            let since: i64 = m.parse().unwrap();
            let t = std::time::Instant::now();
            let w = work(&[rec.into()], &[dir.into()], since, true);
            println!("{since} big={} files={} lines={} {:?} {:?}", big(&w), w.len(), w.values().sum::<usize>(), t.elapsed(), w.iter().take(6).collect::<Vec<_>>());
        }
    }
}
