//! CLI 的记录里只写了文件名、没写改了哪几行时（一条命令改了很多文件，或者整个文件就一行），去 git 里取
use crate::edits::{FileDiff, Hunk};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// 一行超过这么长，按行看没意义：JSON 改成按字段看
const LONG: usize = 2000;
/// 太大的文件不比
const BIG: usize = 30_000_000;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git").arg("-C").arg(dir).args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=false", "--no-pager"]).args(args).output().ok()?;
    (o.status.success() && o.stdout.len() <= BIG).then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// 这一步（几点开始、几点做完，毫秒）把这个文件改成了什么样：
/// 做的时候就提交了 → 那几个提交；后来才提交 → 之后第一个提交；还没提交 → 现在跟上次提交比
pub fn of_file(path: &Path, start: i64, end: i64) -> Option<FileDiff> {
    let (dir, name) = (path.parent()?, path.file_name()?.to_str()?);
    git(dir, &["rev-parse", "--is-inside-work-tree"])?;
    let since = format!("--since=@{}", (start / 1000 - 1).max(0));
    let log = git(dir, &["log", "--first-parent", "--reverse", "--format=%H %ct %s", &since, "--", name]).unwrap_or_default();
    let commits: Vec<(&str, i64, &str)> = log.lines().filter_map(|l| { let mut p = l.splitn(3, ' '); Some((p.next()?, p.next()?.parse::<i64>().ok()? * 1000, p.next().unwrap_or(""))) }).filter(|c| c.1 >= start - 1000).collect();
    let during: Vec<_> = commits.iter().filter(|c| c.1 <= end + 1000).collect();
    let pick = during.first().zip(during.last()).map(|(a, b)| (**a, **b)).or(commits.first().map(|c| (*c, *c)));
    let label = |c: &(&str, i64, &str)| format!("{} {}", &c.0[..7.min(c.0.len())], crate::transcript::shorten(c.2, 80));
    let (old, new, from) = match pick {
        Some((a, b)) if during.len() > 1 => (format!("{}^", a.0), Some(b.0.to_string()), format!("git 提交（{} 个，到 {}）", during.len(), label(&b))),
        Some((a, _)) => (format!("{}^", a.0), Some(a.0.to_string()), format!("git 提交 {}", label(&a))),
        None if git(dir, &["ls-files", "--", name])?.is_empty() => {
            // 还没加进 git 的新文件：整份都是新的
            let t = std::fs::read(path).ok().filter(|b| b.len() < 2_000_000)?;
            let t = String::from_utf8(t).ok()?;
            let h = Hunk { old: Some(0), new: Some(1), lines: t.lines().map(|l| format!("+{l}")).collect() };
            return Some(FileDiff { path: path.display().to_string(), kind: "new".into(), hunks: vec![h], from: "新文件，还没加进 git".into() });
        }
        None => ("HEAD".to_string(), None, "还没提交的改动".to_string()),
    };
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-U3", &old];
    args.extend(new.as_deref());
    args.extend(["--", name]);
    // 仓库里第一个提交没有上一个：跟空的比
    const EMPTY: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    let out = git(dir, &args).or_else(|| { args[5] = EMPTY; git(dir, &args) })?;
    let mut hunks = parse(&out);
    if hunks.iter().flat_map(|h| &h.lines).any(|l| l.len() > LONG) {
        let at = |rev: &str| git(dir, &["show", &format!("{rev}:./{name}")]).and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let now = || std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        if let (Some(a), Some(b)) = (at(&old), new.as_deref().map_or_else(now, at)) {
            hunks = json(&a, &b);
        }
    }
    let kind = if out.contains("\nnew file mode") { "new" } else if out.contains("\ndeleted file mode") { "deleted" } else { "" };
    (!hunks.is_empty()).then(|| FileDiff { path: path.display().to_string(), kind: kind.into(), hunks, from })
}

fn parse(out: &str) -> Vec<Hunk> {
    let mut hs: Vec<Hunk> = vec![];
    for l in out.lines() {
        if let Some(r) = l.strip_prefix("@@ -") {
            let n = |s: &str| s.split([',', ' ']).next().and_then(|x| x.parse().ok());
            hs.push(Hunk { old: n(r), new: r.split_once(" +").and_then(|(_, r)| n(r)), lines: vec![] });
        } else if let (Some(h), true) = (hs.last_mut(), l.starts_with(['+', '-', ' '])) {
            h.lines.push(l.into());
        }
    }
    hs
}

/// 两份 JSON 按字段比：每处写成「- 路径: 原来的」「+ 路径: 现在的」，同一条数据的归在一起
pub fn json(a: &Value, b: &Value) -> Vec<Hunk> {
    let mut rows = vec![];
    walk("", a, b, &mut rows);
    let mut hs: Vec<(String, Hunk)> = vec![];
    for (path, line) in rows {
        // 按到第一个 [n] 为止的那段分组：levels[6]
        let top = path.find(']').map_or(path.as_str(), |i| &path[..=i]).to_string();
        if hs.last().is_none_or(|(t, _)| *t != top) {
            hs.push((top.clone(), Hunk { lines: vec![format!(" {top}")], ..Default::default() }));
        }
        hs.last_mut().unwrap().1.lines.push(line);
    }
    hs.into_iter().map(|x| x.1).collect()
}

fn short(v: &Value) -> String {
    let t = v.to_string();
    if t.chars().count() > 160 { t.chars().take(160).chain(['…']).collect() } else { t }
}

fn walk(path: &str, a: &Value, b: &Value, out: &mut Vec<(String, String)>) {
    if a == b || out.len() > 20_000 {
        return;
    }
    let mut put = |c: char, p: &str, v: &Value| out.push((p.to_string(), format!("{c}{p}: {}", short(v))));
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                match y.get(k) {
                    Some(w) => walk(&p, v, w, out),
                    None => out.push((p.clone(), format!("-{p}: {}", short(v)))),
                }
            }
            for (k, v) in y.iter().filter(|(k, _)| !x.contains_key(*k)) {
                let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                out.push((p.clone(), format!("+{p}: {}", short(v))));
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            // 先对齐：中间删掉几条，后面的不能全算成改了
            let head = x.iter().zip(y).take_while(|(p, q)| p == q).count();
            let tail = x[head..].iter().rev().zip(y[head..].iter().rev()).take_while(|(p, q)| p == q).count();
            let (m, n) = (&x[head..x.len() - tail], &y[head..y.len() - tail]);
            // 一样长的按位置比；都是数字、文字的短列表整条写
            let small = |l: &[Value]| l.iter().all(|v| !v.is_array() && !v.is_object());
            if small(x) && small(y) && x.len().max(y.len()) <= 40 {
                put('-', path, a);
                put('+', path, b);
                return;
            }
            let pairs = if m.len() != n.len() && m.len() * n.len() <= 4_000_000 { lcs(m, n) } else { vec![] };
            let (mut i, mut j) = (0, 0);
            for (p, q) in pairs.into_iter().chain([(m.len(), n.len())]) {
                // 两头对上了，中间这一段：成对的往里比，多出来的算删 / 加
                while i < p && j < q {
                    walk(&format!("{path}[{}]", head + j), &m[i], &n[j], out);
                    (i, j) = (i + 1, j + 1);
                }
                for k in i..p {
                    let t = format!("{path}[{}]", head + k);
                    out.push((t.clone(), format!("-{t}: {}", short(&m[k]))));
                }
                for k in j..q {
                    let t = format!("{path}[{}]", head + k);
                    out.push((t.clone(), format!("+{t}: {}", short(&n[k]))));
                }
                (i, j) = (p + 1, q + 1);
            }
        }
        _ => {
            put('-', path, a);
            put('+', path, b);
        }
    }
}

/// 两串里按顺序对得上的那些：(左边第几个, 右边第几个)
fn lcs(a: &[Value], b: &[Value]) -> Vec<(usize, usize)> {
    let key = |l: &[Value]| l.iter().map(|v| { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); v.to_string().hash(&mut h); h.finish() }).collect::<Vec<_>>();
    let (x, y, w) = (key(a), key(b), b.len() + 1);
    let mut t = vec![0u32; (a.len() + 1) * w];
    for i in (0..x.len()).rev() {
        for j in (0..y.len()).rev() {
            t[i * w + j] = if x[i] == y[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < x.len() && j < y.len() {
        if x[i] == y[j] {
            out.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_is_compared_field_by_field() {
        let a = json!({"levels":[{"id":"a","w":1,"snakes":[[1,2],[3,4],[5,6],[7,8]]},{"id":"b"}],"v":1});
        let b = json!({"levels":[{"id":"a","w":2,"snakes":[[1,2],[5,6],[7,8]]},{"id":"b","new":true}],"v":1});
        let h = json(&a, &b);
        let l: Vec<Vec<&str>> = h.iter().map(|h| h.lines.iter().map(String::as_str).collect()).collect();
        assert_eq!(l, vec![vec![" levels[0]", "-levels[0].snakes[1]: [3,4]", "-levels[0].w: 1", "+levels[0].w: 2"], vec![" levels[1]", "+levels[1].new: true"]]);
    }

    #[test]
    fn finds_the_commit_made_by_the_step_or_after_it() {
        let d = std::env::temp_dir().join(format!("yade-gitdiff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let run = |at: i64, args: &[&str]| assert!(Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).env("GIT_COMMITTER_DATE", format!("@{} +0000", 1_700_000_000 + at)).output().unwrap().status.success());
        let f = d.join("中 文.txt");
        let put = |t: &str| std::fs::write(&f, t).unwrap();
        run(0, &["init", "-q"]);
        put("1\n");
        let new = of_file(&f, 5_000, 6_000).unwrap();
        assert_eq!((new.kind.as_str(), new.hunks[0].lines.clone()), ("new", vec!["+1".to_string()]));
        for (at, t) in [(1000, "1\n"), (2000, "1\n2\n"), (3000, "1\n2\n3\n")] {
            put(t);
            run(at, &["add", "."]);
            run(at, &["commit", "-qm", &format!("c{at}")]);
        }
        let plus = |s: i64, e: i64| of_file(&f, (1_700_000_000 + s) * 1000, (1_700_000_000 + e) * 1000).map(|d| (d.hunks.iter().flat_map(|h| &h.lines).filter(|l| l.starts_with('+')).cloned().collect::<Vec<_>>().join(""), d.from));
        assert_eq!(plus(1990, 2010).unwrap().0, "+2");
        assert_eq!(plus(2100, 2200).unwrap().0, "+3");
        assert_eq!(plus(1990, 3010).unwrap().0, "+2+3");
        assert_eq!(plus(900, 1100).unwrap().0, "+1");
        assert_eq!(plus(4000, 4100), None);
        put("1\n2\n3\n4\n");
        assert_eq!(plus(4000, 4100).unwrap(), ("+4".to_string(), "还没提交的改动".to_string()));
        assert!(of_file(Path::new("/nowhere/x.txt"), 0, 1).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
