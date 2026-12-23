//! 一步改了哪些文件、改了哪几行：从 CLI 自己的记录里取，不另外跑 git（别人同时在改也分得清）
use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// 挂在步骤上的：哪个文件、加了几行、删了几行
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Edited {
    pub path: String,
    pub add: usize,
    pub del: usize,
}

/// 连着的一段：从新文件第几行起（记录里没写行号的是 None），每行开头是 + - 或空格
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Hunk {
    pub old: Option<u64>,
    pub new: Option<u64>,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct FileDiff {
    pub path: String,
    /// new / deleted / 空
    pub kind: String,
    pub hunks: Vec<Hunk>,
    /// 不是 CLI 记录里的、从 git 里取的：写明是哪来的
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
}

pub fn summary(d: &[FileDiff]) -> Vec<Edited> {
    let count = |f: &FileDiff, c: char| f.hunks.iter().flat_map(|h| &h.lines).filter(|l| l.starts_with(c)).count();
    d.iter().map(|f| Edited { path: f.path.clone(), add: count(f, '+'), del: count(f, '-') }).collect()
}

fn hunks(v: Option<&Value>) -> Vec<Hunk> {
    let list = v.and_then(Value::as_array).into_iter().flatten();
    list.map(|h| Hunk {
        old: h.get("oldStart").and_then(Value::as_u64),
        new: h.get("newStart").and_then(Value::as_u64),
        lines: h.get("lines").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
    })
    .collect()
}

/// Claude：改文件的工具和命令里顺手改的文件，记录里都带着改动
pub fn of_claude(v: &Value) -> Vec<FileDiff> {
    let Some(r) = v.get("toolUseResult") else { return vec![] };
    let path = |x: &Value| x.get("filePath").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(b) = r.get("bashEditDiff") {
        let mut out: Vec<FileDiff> = b
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|f| {
                let is = |k: &str| f.get(k).and_then(Value::as_bool) == Some(true);
                FileDiff { path: path(f), kind: if is("deleted") { "deleted" } else if is("created") { "new" } else { "" }.into(), hunks: hunks(f.get("hunks")), ..Default::default() }
            })
            .collect();
        // 文件太多时后面的只记了名字
        for p in b.get("changedFiles").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !out.iter().any(|f| f.path == p) {
                out.push(FileDiff { path: p.into(), ..Default::default() });
            }
        }
        return out;
    }
    if r.get("structuredPatch").is_none() {
        return vec![];
    }
    let mut hs = hunks(r.get("structuredPatch"));
    let new = r.get("type").and_then(Value::as_str) == Some("create");
    if let (true, true, Some(c)) = (new, hs.is_empty(), r.get("content").and_then(Value::as_str)) {
        hs.push(Hunk { old: Some(0), new: Some(1), lines: c.lines().map(|l| format!("+{l}")).collect() });
    }
    if hs.is_empty() {
        return vec![];
    }
    vec![FileDiff { path: path(r), kind: if new { "new" } else { "" }.into(), hunks: hs, ..Default::default() }]
}

/// Codex：apply_patch 的补丁原文（可能裹在一小段脚本的字符串里）
pub fn of_codex(p: &Value) -> Vec<FileDiff> {
    let text = p.get("input").or(p.get("arguments")).and_then(Value::as_str).unwrap_or("");
    let (mut out, mut rest) = (Vec::<FileDiff>::new(), text);
    while let Some(i) = rest.find("*** Begin Patch") {
        let end = rest[i..].find("*** End Patch").map_or(rest.len(), |e| i + e);
        let quote = rest[..i].chars().next_back();
        let mut body = rest[i..end].to_string();
        if matches!(quote, Some('"' | '\'' | '`')) {
            body = unquote(&body);
        }
        for l in body.lines() {
            let head = |k: &str| l.strip_prefix(k).map(|p| p.trim().to_string());
            if let Some(path) = head("*** Update File: ") {
                out.push(FileDiff { path, ..Default::default() });
            } else if let Some(path) = head("*** Add File: ") {
                out.push(FileDiff { path, kind: "new".into(), hunks: vec![Hunk { old: Some(0), new: Some(1), lines: vec![] }], ..Default::default() });
            } else if let Some(path) = head("*** Delete File: ") {
                out.push(FileDiff { path, kind: "deleted".into(), ..Default::default() });
            } else if l.starts_with("*** ") {
            } else if let Some(f) = out.last_mut() {
                if l.starts_with("@@") {
                    f.hunks.push(Hunk::default());
                } else if l.starts_with(['+', '-', ' ']) || l.is_empty() {
                    if f.hunks.is_empty() {
                        f.hunks.push(Hunk::default());
                    }
                    f.hunks.last_mut().unwrap().lines.push(if l.is_empty() { " ".into() } else { l.into() });
                }
            }
        }
        rest = &rest[end..];
    }
    out
}

/// 脚本字符串里的转义还原：\n \t \\ \` \" \$
fn unquote(s: &str) -> String {
    let (mut out, mut it) = (String::with_capacity(s.len()), s.chars());
    while let Some(c) = it.next() {
        match (c, if c == '\\' { it.next() } else { None }) {
            ('\\', Some('n')) => out.push('\n'),
            ('\\', Some('t')) => out.push('\t'),
            ('\\', Some(x)) => out.push(x),
            _ => out.push(c),
        }
    }
    out
}

/// 点开几步：去记录里按 id 找到那几行，把改动取出来（记录可能几十 MB，只扫一遍，找齐就停）
pub fn of_steps(record: &Path, ids: &[String]) -> Vec<FileDiff> {
    let Ok(f) = std::fs::File::open(record) else { return vec![] };
    let mut left: Vec<&str> = ids.iter().map(String::as_str).filter(|i| i.len() >= 6).collect();
    let mut out = vec![];
    let mut r = BufReader::with_capacity(1 << 20, f);
    let mut line = Vec::new();
    while !left.is_empty() && { line.clear(); r.read_until(b'\n', &mut line).unwrap_or(0) > 0 } {
        let s = String::from_utf8_lossy(&line);
        if !(s.contains("toolUseResult") || s.contains("*** Begin Patch")) {
            continue;
        }
        let Some(id) = left.iter().copied().find(|i| s.contains(i)) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&s) else { continue };
        let codex = v.pointer("/payload/call_id").and_then(Value::as_str) == Some(id);
        let claude = v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten().any(|b| b.get("tool_use_id").and_then(Value::as_str) == Some(id));
        let d = if codex { of_codex(&v["payload"]) } else if claude { of_claude(&v) } else { vec![] };
        if !d.is_empty() {
            out.extend(d);
            left.retain(|i| *i != id);
        }
    }
    out
}

/// 这几步从几点到几点（毫秒）：按编号在记录里头一次、最后一次出现算
pub fn span_of(record: &Path, ids: &[String]) -> Option<(i64, i64)> {
    let mut r = BufReader::with_capacity(1 << 20, std::fs::File::open(record).ok()?);
    let (mut line, mut out) = (Vec::new(), None::<(i64, i64)>);
    let ids: Vec<&String> = ids.iter().filter(|i| i.len() >= 6).collect();
    while { line.clear(); r.read_until(b'\n', &mut line).unwrap_or(0) > 0 } {
        let s = String::from_utf8_lossy(&line);
        if !ids.iter().any(|i| s.contains(i.as_str())) {
            continue;
        }
        let Some(at) = serde_json::from_str::<Value>(&s).ok().and_then(|v| crate::transcript::parse_rfc3339_ms(v.get("timestamp")?.as_str()?)) else { continue };
        out = Some(out.map_or((at, at), |(a, b)| (a.min(at), b.max(at))));
    }
    out
}

/// 太大的改动只给前面一部分（页面画得动、手机省流量）；返回截没截
pub fn clip(d: &mut [FileDiff], mut lines: usize, width: usize) -> bool {
    let mut cut = false;
    for h in d.iter_mut().flat_map(|f| f.hunks.iter_mut()) {
        cut |= h.lines.len() > lines;
        h.lines.truncate(lines);
        lines -= h.lines.len();
        for l in h.lines.iter_mut() {
            if let Some((i, _)) = l.char_indices().nth(width) {
                l.truncate(i);
                l.push('…');
            }
        }
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_edits_new_files_and_bash_edits() {
        let e = json!({"toolUseResult": {"filePath": "/a/x.rs", "structuredPatch": [{"oldStart": 3, "newStart": 3, "lines": [" a", "-b", "+c", "+d"]}]}});
        assert_eq!(summary(&of_claude(&e)), [Edited { path: "/a/x.rs".into(), add: 2, del: 1 }]);
        let w = json!({"toolUseResult": {"type": "create", "filePath": "/a/n.md", "content": "一\n二\n", "structuredPatch": []}});
        assert_eq!((of_claude(&w)[0].kind.as_str(), summary(&of_claude(&w))[0].add), ("new", 2));
        let b = json!({"toolUseResult": {"stdout": "", "bashEditDiff": {"files": [{"filePath": "/a/x", "hunks": [{"oldStart": 1, "newStart": 1, "lines": ["+k"]}]}], "changedFiles": ["/a/x", "/a/y"]}}});
        assert_eq!(summary(&of_claude(&b)).iter().map(|x| (x.path.as_str(), x.add)).collect::<Vec<_>>(), [("/a/x", 1), ("/a/y", 0)]);
        assert!(of_claude(&json!({"toolUseResult": {"stdout": "ok"}})).is_empty());
        assert!(of_claude(&json!({"toolUseResult": "Error: x"})).is_empty());
    }

    #[test]
    fn codex_patch_inside_a_script() {
        let s = "text(await tools.apply_patch(`*** Begin Patch\n*** Update File: a/b.js\n@@\n-let x = 1\n+let x = \\`2\\`\n*** Add File: n.txt\n+hi\n*** End Patch`));";
        let d = of_codex(&json!({"input": s}));
        assert_eq!(d[0].hunks[0].lines, ["-let x = 1", "+let x = `2`"]);
        assert_eq!((d[1].path.as_str(), d[1].kind.as_str(), d[1].hunks[0].lines.len()), ("n.txt", "new", 1));
        let one = of_codex(&json!({"input": r#"tools.apply_patch("*** Begin Patch\n*** Update File: a\n@@\n-1\n+2\n*** End Patch\n")"#}));
        assert_eq!(one[0].hunks[0].lines, ["-1", "+2"]);
    }

    #[test]
    fn finds_the_step_and_clips() {
        let p = std::env::temp_dir().join(format!("yade-edits-{}.jsonl", std::process::id()));
        let row = |id: &str, l: &str| json!({"message": {"content": [{"type": "tool_result", "tool_use_id": id}]}, "toolUseResult": {"filePath": "/x", "structuredPatch": [{"oldStart": 1, "newStart": 1, "lines": [l, "+2", "+3"]}]}}).to_string();
        std::fs::write(&p, format!("{}\n{}\n", row("toolu_1", "+a"), row("toolu_2", "+b"))).unwrap();
        let mut d = of_steps(&p, &["toolu_2".into()]);
        assert_eq!(d[0].hunks[0].lines[0], "+b");
        assert!(clip(&mut d, 2, 80) && d[0].hunks[0].lines.len() == 2);
        assert!(of_steps(&p, &["toolu_9".into()]).is_empty());
        let _ = std::fs::remove_file(&p);
    }
}
