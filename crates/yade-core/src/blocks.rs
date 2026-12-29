//! 回复里的组件：agent 在 ```ade 代码块里写几行数据，这里解析成一份结构，Mac 和手机照着它画。
//!
//! 只在这里解析一次，两端不各写一套；写错一行只影响那一行，整块认不出时 parts 是空的，页面按原文显示。
//! 写法见 [`GUIDE`]（`ade ui` 打印的就是它）。

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ROWS: usize = 200;
const MAX_PARTS: usize = 40;
const MAX_SRC: usize = 200_000;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Block {
    /// 同一条消息里的同一块永远是同一个：没发的选择、已发送都按它记
    pub key: String,
    pub parts: Vec<Part>,
    /// 点「发送」发什么；没有要用户操作的组件时是空的
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub send: Vec<Seg>,
    /// 显示文字的译文（发回去的仍是原文）
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tr: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent: Option<Sent>,
    /// 用户后来已经回过话了：不用再提醒处理
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
    /// 后面又问了一遍同样的事：以那边为准，这块收起来（不然两块都能点，发出去两个打架的答案）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub newer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Sent {
    pub text: String,
    pub at: i64,
}

/// 一段字，或者引用另一处的值
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Seg {
    Text(String),
    Ref { r: String },
}

/// 直接写的字，或者算出来的数（后缀式：数、引用、+ - * /）
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Val {
    Text(String),
    Expr { expr: Vec<Tok>, unit: String },
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Tok {
    Num(f64),
    Op(String),
    Ref { r: String },
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Field {
    pub name: String,
    /// range / num / choice / toggle / text / long / date
    pub kind: &'static str,
    pub val: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Item {
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// 勾上的 / 推荐的
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on: bool,
    /// 步骤：done / now / bad / todo / dot
    #[serde(skip_serializing_if = "str::is_empty")]
    pub s: &'static str,
    /// 方案对比的一行行：（比什么，怎么样）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<(String, String)>,
    /// 快捷按钮：点了发什么
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub say: Vec<Seg>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub val: Option<Val>,
    /// 百分比、几分之几：画一条进度
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pct: Option<f64>,
    /// 命令：会删东西、改系统的，运行前再确认一次
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub risky: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Series {
    pub name: String,
    pub v: Vec<Option<f64>>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Node {
    pub label: String,
    pub col: usize,
    pub row: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Edge {
    pub a: usize,
    pub b: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Pane {
    pub title: String,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Part {
    pub t: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// 图表种类 / 提示的语气 / 排版种类
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// 夹在里面、不是数据的话；md / raw / note / html 的全文
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// 勾选清单只能选一个
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub one: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub x: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<Series>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Edge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub panes: Vec<Pane>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

// ---------- 找出回复里的 ```ade ----------

/// 一行是不是代码围栏：几个反引号、后面写的语言
fn fence(l: &str) -> Option<(usize, &str)> {
    let t = l.trim();
    let n = t.chars().take_while(|c| *c == '`').count();
    (n >= 3 && !t[n..].contains('`')).then(|| (n, t[n..].trim()))
}

/// 每个 ade 块的正文，和它连围栏在内占原文的哪几行 [a, b)。没写结尾的算到最后
pub fn fences(text: &str) -> Vec<(usize, usize, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let (mut out, mut i) = (vec![], 0);
    while i < lines.len() {
        let Some((n, lang)) = fence(lines[i]) else {
            i += 1;
            continue;
        };
        let end = (i + 1..lines.len()).find(|&j| fence(lines[j]).is_some_and(|(m, l)| m >= n && l.is_empty())).unwrap_or(lines.len());
        if lang.eq_ignore_ascii_case("ade") {
            out.push((i, (end + 1).min(lines.len()), lines[i + 1..end].join("\n")));
        }
        i = end + 1;
    }
    out
}

/// 去掉组件，只留普通文字（数「要你做的」用）
pub fn without(text: &str) -> String {
    let f = fences(text);
    text.split('\n').enumerate().filter(|(i, _)| !f.iter().any(|(a, b, _)| i >= a && i < b)).map(|(_, l)| l).collect::<Vec<_>>().join("\n")
}

/// 朗读、通知这些只有一行字的地方：组件换成它的标题
pub fn plain(text: &str) -> String {
    let f = fences(text);
    if f.is_empty() {
        return text.to_string();
    }
    let mut out = vec![];
    for (i, l) in text.split('\n').enumerate() {
        match f.iter().find(|(a, b, _)| i >= *a && i < *b) {
            Some((a, _, src)) if *a == i => {
                let t = titles(&parse(src, 0, 0).parts).join("、");
                if !t.is_empty() {
                    out.push(t);
                }
            }
            Some(_) => {}
            None => out.push(l.to_string()),
        }
    }
    out.join("\n")
}

/// 每个组件的标题
pub fn titles(parts: &[Part]) -> Vec<String> {
    parts.iter().flat_map(|p| std::iter::once(p.title.clone()).chain(p.panes.iter().flat_map(|x| titles(&x.parts)))).filter(|t| !t.is_empty()).collect()
}

/// 一条消息里的全部组件，顺序和原文一样
pub fn of(text: &str, at: i64) -> Vec<Block> {
    if !text.contains("```") {
        return vec![];
    }
    fences(text).iter().enumerate().map(|(i, (_, _, src))| parse(src, at, i)).collect()
}

/// 这块要不要用户操作
pub fn asks(b: &Block) -> bool {
    fn buttons(p: &[Part]) -> bool {
        p.iter().any(|p| p.t == "buttons" || p.panes.iter().any(|x| buttons(&x.parts)))
    }
    !b.send.is_empty() || buttons(&b.parts)
}

/// 问的是哪几件事：表单按每一栏的名字，勾选、对比这些按每一项，快捷按钮要整组一样（不管先后）才算同一件
pub fn questions(parts: &[Part]) -> BTreeSet<String> {
    let mut r = BTreeSet::new();
    for p in parts {
        match p.t {
            "form" => r.extend(p.fields.iter().map(|f| f.name.clone())),
            "pick" | "compare" | "review" | "rank" => r.extend(p.items.iter().map(|x| x.label.clone())),
            "buttons" => {
                let mut all: Vec<&str> = p.items.iter().map(|x| x.label.as_str()).collect();
                all.sort_unstable();
                r.insert(all.join("\n"));
            }
            _ => {}
        }
        p.panes.iter().for_each(|x| r.extend(questions(&x.parts)));
    }
    r
}

// ---------- 解析 ----------

/// 写法名 → 画哪种；第三个是写法名里带的种类
fn known(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "form" | "params" | "settings" => ("form", ""),
        "pick" | "select" | "checklist" | "options" | "multi" => ("pick", ""),
        "choose" | "choice" | "radio" => ("pick", "one"),
        "compare" | "comparison" => ("compare", ""),
        "review" => ("review", ""),
        "rank" | "sort" | "order" => ("rank", ""),
        "buttons" | "button" | "actions" => ("buttons", ""),
        "run" | "command" | "commands" => ("run", ""),
        "chart" => ("chart", ""),
        "stats" | "stat" | "metrics" | "metric" => ("stats", ""),
        "steps" | "progress" | "timeline" => ("steps", ""),
        "flow" | "flowchart" => ("flow", ""),
        "note" | "callout" | "alert" => ("note", ""),
        "kv" | "meter" | "facts" => ("kv", ""),
        "images" | "image" => ("images", ""),
        "html" => ("html", ""),
        "table" | "text" | "md" | "markdown" => ("md", ""),
        "tab" | "tabs" => ("group", "tabs"),
        "col" | "cols" | "column" | "columns" => ("group", "cols"),
        "fold" | "details" => ("group", "fold"),
        "send" => ("send", ""),
        "end" => ("end", ""),
        _ => return None,
    })
}

struct Head<'a> {
    t: &'static str,
    kind: &'static str,
    args: Vec<&'a str>,
    title: String,
}

/// 「@pick(fix) 标题」。只认顶格写的、名字认识的；代码里的 @Override 这些不算
fn head(l: &str) -> Option<Head<'_>> {
    let r = l.strip_prefix('@')?;
    let n = r.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(r.len());
    let (t, kind) = known(&r[..n])?;
    let r = &r[n..];
    let (args, title) = match r.strip_prefix(['(', '（']).and_then(|x| x.split_once([')', '）'])) {
        Some((a, rest)) => (a.split([',', '，']).map(str::trim).filter(|x| !x.is_empty()).collect(), rest),
        None if r.is_empty() || r.starts_with([' ', '\t', ':', '：']) => (vec![], r),
        None => return None,
    };
    Some(Head { t, kind, args, title: tidy(title.trim_start_matches([':', '：'])) })
}

fn tidy(t: &str) -> String {
    t.trim().replace("**", "")
}

/// 页面和手机靠它认出原文里的哪一段是这一块（blocks.js、AdeBlocks.kt 里是同一个算法）
pub fn hash(t: &str) -> u32 {
    t.trim().encode_utf16().fold(0x811c_9dc5, |h, c| (h ^ c as u32).wrapping_mul(0x0100_0193))
}

pub fn parse(src: &str, at: i64, nth: usize) -> Block {
    let mut b = Block { key: format!("{at}-{nth}-{:x}", hash(src)), ..Default::default() };
    if src.len() > MAX_SRC {
        return b;
    }
    // 整块都缩进了的：去掉共同的缩进
    let pad = src.lines().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let lines: Vec<&str> = src.lines().map(|l| l.get(pad..).unwrap_or("")).collect();
    let mut secs: Vec<(Option<Head>, Vec<&str>)> = vec![(None, vec![])];
    for l in lines {
        match head(l) {
            Some(h) => secs.push((Some(h), vec![])),
            None => secs.last_mut().unwrap().1.push(l),
        }
    }
    let mut template = None;
    let mut real = false;
    for (h, body) in secs.into_iter().take(MAX_PARTS + 1) {
        let Some(h) = h else {
            let t = body.join("\n").trim().to_string();
            if !t.is_empty() {
                b.parts.push(Part { t: "md", text: t, ..Default::default() });
            }
            continue;
        };
        match h.t {
            "send" => {
                let t = std::iter::once(h.title.as_str()).chain(body.iter().map(|l| l.trim())).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
                template = (!t.is_empty()).then_some(t);
            }
            "end" => {
                b.parts.push(Part { t: "end", ..Default::default() });
                into(&mut b.parts, &body);
            }
            "group" => {
                let pane = Pane { title: h.title, parts: vec![] };
                match b.parts.last_mut() {
                    Some(p) if p.t == "group" && p.kind == h.kind => p.panes.push(pane),
                    _ => b.parts.push(Part { t: "group", kind: h.kind.into(), panes: vec![pane], ..Default::default() }),
                }
                into(&mut b.parts, &body);
            }
            _ => {
                let p = part(h, &body);
                real |= p.t != "raw";
                put(&mut b.parts, p);
            }
        }
    }
    b.parts.retain(|p| p.t != "end");
    if !real {
        b.parts.clear();
        return b;
    }
    let names = refs(&b.parts);
    link(&mut b.parts, &names);
    b.send = template.map(|t| segs(&t)).filter(|s| s.iter().all(|x| !matches!(x, Seg::Ref { r } if !names.contains(r)))).filter(|_| ops(&b.parts).next().is_some()).unwrap_or_else(|| default_send(&b.parts));
    b
}

fn put(parts: &mut Vec<Part>, p: Part) {
    match parts.last_mut() {
        Some(g) if g.t == "group" => g.panes.last_mut().unwrap().parts.push(p),
        _ => parts.push(p),
    }
}

fn into(parts: &mut Vec<Part>, body: &[&str]) {
    let t = body.join("\n").trim().to_string();
    if !t.is_empty() {
        put(parts, Part { t: "md", text: t, ..Default::default() });
    }
}

/// 一行数据：去掉前面的 - * • 和 1. ；不是数据行给 None
fn row(l: &str) -> Option<&str> {
    let t = l.trim();
    if let Some(r) = ["- ", "* ", "• ", "+ "].iter().find_map(|b| t.strip_prefix(b)) {
        return Some(r.trim());
    }
    let d = t.chars().take_while(char::is_ascii_digit).count();
    if d > 0 && d < 4 {
        return ['.', '、', ')', '）'].iter().find_map(|c| t[d..].strip_prefix(*c)).filter(|r| r.starts_with(' ') || t[d..].starts_with('、')).map(str::trim);
    }
    None
}

/// 按 | 分格；\| 和反引号里的不算分隔
fn cells(l: &str) -> Vec<String> {
    let (mut out, mut cur, mut code, mut it) = (vec![], String::new(), false, l.chars().peekable());
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'|') => {
                it.next();
                cur.push('|');
            }
            '`' => {
                code = !code;
                cur.push(c);
            }
            '|' | '｜' if !code => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    // 反引号没配对：当普通字符，重新分
    if code {
        return l.replace("\\|", "\u{1}").split(['|', '｜']).map(|x| tidy(&x.replace('\u{1}', "|"))).collect();
    }
    out.iter().map(|x| tidy(x)).collect()
}

/// 「| a | b |」这种表格行；分隔线 |---| 给空的
fn table_row(l: &str) -> Option<Vec<String>> {
    let t = l.trim();
    let t = t.strip_prefix('|')?;
    let t = t.strip_suffix('|').unwrap_or(t);
    Some(if t.chars().all(|c| "-:| ".contains(c)) { vec![] } else { cells(t) })
}

/// 第一个冒号分开（全角半角都行）；网址、时间里的不算
fn colon(t: &str) -> Option<(String, String)> {
    let mut code = false;
    for (i, c) in t.char_indices() {
        if c == '`' {
            code = !code;
        }
        let rest = &t[i + c.len_utf8()..];
        let num = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        if !code && (c == '：' || (c == ':' && !rest.starts_with("//") && !(num(t[..i].chars().next_back()) && num(rest.chars().next())))) && i > 0 {
            return Some((tidy(&t[..i]), rest.trim().to_string()));
        }
    }
    None
}

/// 开头的 [x]；给（标记，剩下的）
fn mark(t: &str) -> Option<(char, &str)> {
    let r = t.strip_prefix(['[', '【'])?;
    let mut it = r.chars();
    let c = it.next()?;
    if c == ']' {
        return Some((' ', it.as_str().trim()));
    }
    it.as_str().strip_prefix([']', '】']).map(|r| (c.to_ascii_lowercase(), r.trim()))
}

const REC: [&str; 4] = ["（推荐）", "(推荐)", "(recommended)", "(Recommended)"];

fn part(h: Head, body: &[&str]) -> Part {
    let first = h.args.first().copied().unwrap_or("");
    let mut p = Part { t: h.t, title: h.title.clone(), ..Default::default() };
    let raw = || {
        let title = if h.title.is_empty() { String::new() } else { format!(" {}", h.title) };
        Part { t: "raw", text: format!("@{}{title}\n{}", h.t, body.join("\n")).trim().to_string(), ..Default::default() }
    };
    let text = body.join("\n").trim().to_string();
    let mut extra: Vec<&str> = vec![];
    // 列表类的：每行一条
    let mut rows = vec![];
    if !matches!(h.t, "run" | "html" | "md" | "note" | "chart" | "flow") {
        for l in body.iter().filter(|l| !l.trim().is_empty()) {
            match row(l) {
                Some(r) => rows.push(r),
                // 没写「- 」但明显是一行数据的也认
                None if l.contains('|') && table_row(l).is_none() || mark(l.trim()).is_some() => rows.push(l.trim()),
                None if h.t == "compare" && table_row(l).is_some() => rows.push(l.trim()),
                None if matches!(h.t, "form" | "kv" | "stats") && colon(l).is_some() => rows.push(l.trim()),
                None => extra.push(l.trim()),
            }
        }
        rows.truncate(MAX_ROWS);
    }
    let item = |r: &str| {
        let mut c = cells(r);
        let label = c.remove(0);
        Item { label, note: c.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), ..Default::default() }
    };
    match h.t {
        "md" => {
            p.text = text;
            return if p.text.is_empty() && p.title.is_empty() { raw() } else { p };
        }
        "note" => {
            let tone = |x: &str| match x.to_ascii_lowercase().as_str() {
                "ok" | "good" | "success" | "done" => Some("ok"),
                "warn" | "warning" | "caution" => Some("warn"),
                "bad" | "error" | "danger" => Some("bad"),
                "info" | "tip" | "note" => Some("info"),
                _ => None,
            };
            let (w, rest) = p.title.split_once(' ').unwrap_or((&p.title, ""));
            let (k, title) = match (tone(first), tone(w)) {
                (Some(k), _) => (k, p.title.clone()),
                (None, Some(k)) => (k, rest.trim().to_string()),
                _ => ("info", p.title.clone()),
            };
            (p.kind, p.title, p.text) = (k.into(), title, text);
            return if p.title.is_empty() && p.text.is_empty() { raw() } else { p };
        }
        "html" => {
            p.height = first.trim_end_matches("px").parse().ok().map(|n: u32| n.clamp(80, 900));
            p.text = text;
            return if p.text.contains('<') { p } else { raw() };
        }
        "run" => {
            let mut why = String::new();
            for l in body.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
                if let Some(c) = l.strip_prefix('#') {
                    why = c.trim().to_string();
                    continue;
                }
                let l = l.strip_prefix("- ").unwrap_or(l).trim();
                let l = l.strip_prefix("$ ").unwrap_or(l);
                let l = l.strip_prefix('`').and_then(|x| x.strip_suffix('`')).filter(|x| !x.contains('`')).unwrap_or(l);
                p.items.push(Item { label: l.to_string(), note: std::mem::take(&mut why), risky: risky(l), ..Default::default() });
            }
            p.items.truncate(20);
        }
        "chart" => return chart(p, &h, body).unwrap_or_else(raw),
        "flow" => return flow(p, body).unwrap_or_else(raw),
        "form" => p.fields = rows.iter().filter_map(|r| field(r)).collect(),
        "pick" => {
            p.one = h.kind == "one" || h.args.iter().any(|a| matches!(*a, "one" | "single"));
            for r in &rows {
                let (on, r) = match mark(r) {
                    Some((c, r)) => (c != ' ', r),
                    None => (false, *r),
                };
                let mut it = item(r);
                (it.label, it.on) = (it.label.clone(), on);
                if let Some(x) = REC.iter().find_map(|r| it.label.strip_suffix(r)) {
                    (it.label, it.on) = (x.trim().to_string(), true);
                }
                p.items.push(it);
            }
            // 只能选一个的：默认只留第一个勾
            if p.one {
                let mut seen = false;
                for i in &mut p.items {
                    i.on &= !seen;
                    seen |= i.on;
                }
            }
        }
        "compare" => p.items = compare(&rows),
        "review" | "rank" => p.items = rows.iter().map(|r| item(mark(r).map_or(*r, |x| x.1))).collect(),
        "images" => {
            p.items = rows.iter().map(|r| item(r)).collect::<Vec<_>>();
            for i in &mut p.items {
                i.label = i.label.trim_matches('`').to_string();
            }
        }
        "buttons" => {
            for r in &rows {
                let mut c = cells(r);
                let label = c.remove(0);
                let say = c.into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| label.clone());
                p.items.push(Item { label, say: segs(&say), ..Default::default() });
            }
        }
        "steps" => {
            for r in &rows {
                let (s, r) = match mark(r) {
                    Some(('x' | '✓' | '√' | '✔', r)) => ("done", r),
                    Some(('>' | '~' | '…' | '.', r)) => ("now", r),
                    Some(('!' | '✗' | '×', r)) => ("bad", r),
                    Some((_, r)) => ("todo", r),
                    None => ("dot", *r),
                };
                p.items.push(Item { s, ..item(r) });
            }
        }
        "stats" | "kv" => {
            for r in &rows {
                let mut c = cells(r);
                let head = c.remove(0);
                let (label, v) = match colon(&head) {
                    Some(x) => x,
                    None if !c.is_empty() => (head, c.remove(0)),
                    None => {
                        extra.push(r);
                        continue;
                    }
                };
                let (val, pct) = value(&v);
                p.items.push(Item { label, val: Some(val), pct: pct.filter(|_| h.t == "kv"), note: c.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), ..Default::default() });
            }
        }
        _ => {}
    }
    p.items.retain(|i| !i.label.is_empty());
    if p.items.is_empty() && p.fields.is_empty() {
        return raw();
    }
    if h.t == "form" {
        extra.extend(rows.iter().filter(|r| field(r).is_none()));
    }
    p.id = if matches!(first, "one" | "single") { h.args.get(1).copied().unwrap_or("") } else { first }.to_string();
    p.text = extra.join("\n");
    p
}

/// 会删东西、改系统、把网上的脚本直接拿来跑的
fn risky(c: &str) -> bool {
    let low = format!(" {} ", c.to_lowercase());
    let words = [" sudo ", " rm ", " rmdir ", " dd ", " mkfs", " shutdown ", " reboot ", " kill ", " killall ", " pkill ", " truncate ", " chmod -r", " chown -r", "drop table", "drop database", "delete from", "--force", " push -f", "reset --hard", "clean -f", "clean -xdf", "branch -d", "kubectl delete", "terraform destroy", "docker system prune", "| sh ", "| bash ", "| zsh ", "|sh ", "|bash "];
    let low = low.replace(['(', ';', '&'], " ");
    words.iter().any(|w| low.contains(w))
}

fn is_num(t: &str) -> bool {
    !t.is_empty() && t.parse::<f64>().is_ok_and(f64::is_finite)
}

/// 「500 毫秒」→（500，毫秒）
fn num_unit(t: &str) -> Option<(f64, String)> {
    let t = t.trim().replace([',', '，'], "");
    let n = t.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && "+-".contains(*c)))).map_or(t.len(), |x| x.0);
    let v: f64 = t[..n].parse().ok()?;
    Some((v, t[n..].trim().to_string()))
}

fn field(r: &str) -> Option<Field> {
    let mut c = cells(r);
    let (name, mut val) = colon(&c.remove(0))?;
    let mut ctl = c.join(" / ");
    // 「3 (1..10)」「指数 [固定 / 指数]」这样写在后面的也认
    if ctl.is_empty() && !val.starts_with(['"', '「', '“']) {
        if let Some((i, o)) = val.char_indices().rfind(|(_, c)| "[(（".contains(*c)).filter(|_| val.ends_with([']', ')', '）'])) {
            let inner = val[i + o.len_utf8()..].trim_end_matches([']', ')', '）']).to_string();
            if range(&inner).is_some() || (o == '[' && inner.contains(['/', '、', ','])) {
                ctl = inner;
                val = val[..i].trim().to_string();
            }
        }
    }
    let val = val.trim_matches(['"', '“', '”']).trim().to_string();
    let ctl = ctl.trim().trim_matches(['[', ']']).trim().to_string();
    let mut f = Field { name, val, ..Default::default() };
    let on = |v: &str| match v.to_lowercase().as_str() {
        "on" | "true" | "yes" | "开" | "是" => Some("on"),
        "off" | "false" | "no" | "关" | "否" => Some("off"),
        _ => None,
    };
    match ctl.to_lowercase().as_str() {
        "toggle" | "switch" | "开关" | "on / off" | "开 / 关" | "bool" => {
            (f.kind, f.val) = ("toggle", on(&f.val).unwrap_or("off").into());
            return Some(f);
        }
        "date" | "日期" => {
            f.kind = "date";
            return Some(f);
        }
        "text" | "文字" | "input" | "string" => {
            f.kind = "text";
            return Some(f);
        }
        "long" | "textarea" | "多行" | "multiline" => {
            f.kind = "long";
            return Some(f);
        }
        _ => {}
    }
    if let Some((a, b, step, unit)) = range(&ctl) {
        let (v, u) = num_unit(&f.val).unwrap_or((a, String::new()));
        let whole = [a, b, v].iter().all(|x| x.fract() == 0.0);
        let step = step.unwrap_or(if whole { 1.0 } else { ((b - a) / 100.0).max(1e-6) });
        (f.kind, f.min, f.max, f.step) = ("range", Some(a), Some(b), Some(step));
        f.val = v.clamp(a, b).to_string();
        f.unit = if u.is_empty() { unit } else { u };
        return Some(f);
    }
    let opts: Vec<String> = [" / ", "、", " or ", "/", ","].iter().find(|s| ctl.contains(**s)).map(|s| ctl.split(*s).map(tidy).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    if opts.len() >= 2 {
        f.opts = opts;
        if f.val.is_empty() {
            f.val = f.opts[0].clone();
        } else if !f.opts.contains(&f.val) {
            f.opts.insert(0, f.val.clone());
        }
        f.kind = "choice";
        return Some(f);
    }
    if let Some(v) = on(&f.val) {
        (f.kind, f.val) = ("toggle", v.into());
    } else if f.val.len() == 10 && f.val.split('-').map(str::len).eq([4, 2, 2]) && f.val.replace('-', "").chars().all(|c| c.is_ascii_digit()) {
        f.kind = "date";
    } else if let Some((v, u)) = num_unit(&f.val).filter(|(_, u)| u.chars().count() <= 6 && !u.starts_with(['.', '-', ':', '/'])) {
        (f.kind, f.val, f.unit) = ("num", v.to_string(), if ctl.is_empty() { u } else { ctl });
    } else {
        f.kind = "text";
    }
    Some(f)
}

/// 「1..10 step 2 秒」「100-5000」「0~1」
fn range(t: &str) -> Option<(f64, f64, Option<f64>, String)> {
    let t = t.trim();
    let end = |t: &str| t.char_indices().find(|(i, c)| !(c.is_ascii_digit() || (*c == '.' && !t[*i..].starts_with("..")) || (*i == 0 && *c == '-'))).map_or(t.len(), |x| x.0);
    let n = end(t);
    let a: f64 = t[..n].parse().ok()?;
    let r = t[n..].trim_start();
    let r = ["..", "~", "～", "–", "—", "-", "到", "to "].iter().find_map(|s| r.strip_prefix(s))?.trim_start_matches(['.', '=']).trim_start();
    let n = end(r);
    let b: f64 = r[..n].parse().ok()?;
    let rest = r[n..].trim().trim_start_matches([',', '，', '/']).trim();
    let (step, unit) = match rest.strip_prefix("step").or_else(|| rest.strip_prefix("步长")) {
        Some(s) => {
            let s = s.trim_start_matches(['=', ':', ' ']);
            let n = end(s);
            (s[..n].parse::<f64>().ok().filter(|x| *x > 0.0), s[n..].trim().to_string())
        }
        None => (None, rest.to_string()),
    };
    (b > a && unit.chars().count() <= 8).then_some((a, b, step, unit))
}

/// 一行一个方案「内存（推荐） | 改动: 小 | 重启后: 丢失」；写成表格的，第一行是比什么
fn compare(rows: &[&str]) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    let table: Vec<Vec<String>> = rows.iter().filter_map(|r| table_row(r)).filter(|r| !r.is_empty()).collect();
    let make = |label: &str, cells: Vec<(String, String)>, note: String| {
        let hit = REC.iter().find(|r| label.contains(*r));
        Item { label: hit.map_or(label.to_string(), |r| label.replace(r, "").trim().to_string()), on: hit.is_some(), cells, note, ..Default::default() }
    };
    if table.len() >= 2 {
        let h = &table[0];
        // 表头标了推荐，或者第一格是空的 / 写着「对比项」：方案在列上
        let by_col = h[1..].iter().any(|x| REC.iter().any(|r| x.contains(r))) || h[0].is_empty() || ["对比项", "项目", "维度", "aspect", "criteria", "criterion"].contains(&h[0].to_lowercase().as_str());
        let get = |r: &Vec<String>, i: usize| r.get(i).cloned().unwrap_or_default();
        if by_col {
            return (1..h.len()).map(|c| make(&h[c], table[1..].iter().map(|r| (get(r, 0), get(r, c))).filter(|x| !x.1.is_empty()).collect(), String::new())).collect();
        }
        return table[1..].iter().map(|r| make(&r[0], (1..h.len()).map(|c| (h[c].clone(), get(r, c))).filter(|x| !x.1.is_empty()).collect(), String::new())).collect();
    }
    for r in rows {
        // 「recommend: 内存」单独一行
        if let Some((k, v)) = colon(r).filter(|(k, _)| matches!(k.to_lowercase().as_str(), "recommend" | "recommended" | "推荐")) {
            let _ = k;
            let v = v.trim_matches(['"', '「', '」', ' ']).to_string();
            out.iter_mut().for_each(|i| i.on = i.label == v);
            continue;
        }
        let r = mark(r).map_or(*r, |x| x.1);
        let mut c = cells(r);
        let label = c.remove(0);
        let (mut kv, mut note) = (vec![], vec![]);
        for x in c.into_iter().filter(|x| !x.is_empty()) {
            match colon(&x) {
                Some((k, v)) if !v.is_empty() => kv.push((k, v)),
                _ => note.push(x),
            }
        }
        out.push(make(&label, kv, note.join(" · ")));
    }
    out
}

/// 「= {次数} * 2 秒」是算式；「70%」「3 / 5」带一条进度
fn value(v: &str) -> (Val, Option<f64>) {
    if let Some((expr, unit)) = v.trim().strip_prefix(['=', '＝']).and_then(formula) {
        return (Val::Expr { expr, unit }, None);
    }
    let v = tidy(v);
    let pct = match v.split_once('/') {
        Some((a, b)) => a.trim().parse::<f64>().ok().zip(num_unit(b).map(|x| x.0)).filter(|x| x.1 > 0.0).map(|(a, b)| a / b * 100.0),
        None => v.strip_suffix('%').and_then(|x| x.trim().parse::<f64>().ok()),
    };
    (Val::Text(v), pct.filter(|p| (0.0..=100.0).contains(p)))
}

/// 四则运算转后缀式；算式后面剩下的是单位
fn formula(t: &str) -> Option<(Vec<Tok>, String)> {
    let (mut out, mut ops, mut rest): (Vec<Tok>, Vec<char>, &str) = (vec![], vec![], t.trim_start());
    let rank = |c: char| if "*/".contains(c) { 2 } else { 1 };
    let mut want = true; // 该出现一个数
    while let Some(c) = rest.chars().next() {
        if want {
            if c == '(' || c == '（' {
                ops.push('(');
                rest = &rest[c.len_utf8()..];
            } else if c == '{' {
                let (name, r) = rest[1..].split_once('}')?;
                out.push(Tok::Ref { r: name.trim().to_string() });
                (rest, want) = (r, false);
            } else {
                let n = rest.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && *c == '-'))).map_or(rest.len(), |x| x.0);
                out.push(Tok::Num(rest[..n].parse().ok()?));
                (rest, want) = (&rest[n..], false);
            }
        } else {
            let op = match c {
                '×' => '*',
                '÷' => '/',
                '）' => ')',
                c => c,
            };
            if op == ')' && ops.contains(&'(') {
                while let Some(o) = ops.pop().filter(|o| *o != '(') {
                    out.push(Tok::Op(o.into()));
                }
                rest = &rest[c.len_utf8()..];
            } else if "+-*/".contains(op) {
                while let Some(&o) = ops.last().filter(|o| **o != '(' && rank(**o) >= rank(op)) {
                    ops.pop();
                    out.push(Tok::Op(o.into()));
                }
                ops.push(op);
                (rest, want) = (&rest[c.len_utf8()..], true);
            } else {
                break;
            }
        }
        rest = rest.trim_start();
    }
    if want || ops.contains(&'(') || rest.chars().count() > 12 || rest.contains(['{', '(', ')', '*']) {
        return None;
    }
    out.extend(ops.into_iter().rev().map(|o| Tok::Op(o.into())));
    Some((out, rest.trim().to_string()))
}

fn chart(mut p: Part, h: &Head, body: &[&str]) -> Option<Part> {
    let kind = |x: &str| match x.to_ascii_lowercase().as_str() {
        "line" | "area" | "折线" | "折线图" => Some("line"),
        "bar" | "column" | "柱状" | "柱状图" => Some("bar"),
        "stack" | "stacked" | "堆叠" => Some("stack"),
        "share" | "pie" | "donut" | "占比" => Some("share"),
        _ => None,
    };
    let (w, rest) = p.title.split_once(' ').unwrap_or((&p.title, ""));
    let from_title = kind(w);
    let k = h.args.iter().find_map(|a| kind(a)).or(from_title);
    if from_title.is_some() {
        p.title = rest.trim().to_string();
    }
    if let Some(u) = h.args.iter().find(|a| kind(a).is_none()) {
        p.unit = u.to_string();
    }
    // 标题最后的（秒）是单位
    if p.unit.is_empty() && p.title.ends_with([')', '）']) {
        if let Some((i, c)) = p.title.char_indices().rfind(|(_, c)| "(（".contains(*c)) {
            let u = p.title[i + c.len_utf8()..].trim_end_matches([')', '）']).trim().to_string();
            if u.chars().count() <= 8 {
                p.unit = u;
                p.title = p.title[..i].trim().to_string();
            }
        }
    }
    let mut rows: Vec<Vec<String>> = vec![];
    for l in body.iter().filter(|l| !l.trim().is_empty()) {
        let c = table_row(l).unwrap_or_else(|| cells(row(l).unwrap_or(l.trim())));
        match c.as_slice() {
            [] => {}
            [one] => rows.extend(colon(one).map(|(a, b)| vec![a, b])),
            _ => rows.push(c),
        }
    }
    let num = |t: &str| {
        let t = t.trim().trim_start_matches(['$', '¥', '￥', '€', '~', '≈']);
        num_unit(t).filter(|(_, u)| u.chars().count() <= 8).map(|(v, u)| match u.as_str() {
            "k" | "K" => v * 1e3,
            "M" => v * 1e6,
            "万" => v * 1e4,
            "亿" => v * 1e8,
            _ => v,
        })
    };
    let head = rows.first().filter(|r| r[1..].iter().any(|c| !c.is_empty() && num(c).is_none())).cloned();
    if head.is_some() {
        rows.remove(0);
    }
    rows.truncate(MAX_ROWS);
    let n = rows.iter().map(Vec::len).max()?.min(7);
    p.x = rows.iter().map(|r| r[0].clone()).collect();
    p.series = (1..n)
        .map(|i| Series { name: head.as_ref().and_then(|h| h.get(i)).cloned().unwrap_or_default(), v: rows.iter().map(|r| r.get(i).and_then(|c| num(c))).collect() })
        .filter(|s| s.v.iter().any(Option::is_some))
        .collect();
    p.kind = k.unwrap_or(if p.x.len() > 6 { "line" } else { "bar" }).into();
    // 占比只看一组数、不能有负的；一个点画不成线
    if p.kind == "share" && (p.series.len() != 1 || p.series[0].v.iter().flatten().any(|v| *v < 0.0)) || (p.kind == "line" && p.x.len() < 2) {
        p.kind = "bar".into();
    }
    if p.kind == "stack" && (p.series.len() < 2 || p.series.iter().flat_map(|s| s.v.iter().flatten()).any(|v| *v < 0.0)) {
        p.kind = "bar".into();
    }
    (!p.series.is_empty()).then_some(p)
}

/// 「A -> B: 说明」；分好第几列第几行，两端画出来一样
fn flow(mut p: Part, body: &[&str]) -> Option<Part> {
    let mut extra = vec![];
    for l in body.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        let l = row(l).unwrap_or(l).replace("-->", "→").replace("->", "→").replace("=>", "→");
        if !l.contains('→') {
            extra.push(l);
            continue;
        }
        let (path, label) = match l.rfind('→').and_then(|i| colon(&l[i + '→'.len_utf8()..]).map(|(b, t)| (format!("{}{b}", &l[..i + '→'.len_utf8()]), t))) {
            Some(x) => x,
            None => (l, String::new()),
        };
        let ids: Vec<usize> = path.split('→').map(|x| tidy(x).trim_matches(['[', ']', '"']).to_string()).filter(|x| !x.is_empty()).map(|x| p.nodes.iter().position(|n| n.label == x).unwrap_or_else(|| {
            p.nodes.push(Node { label: x, col: 0, row: 0 });
            p.nodes.len() - 1
        })).collect();
        for w in ids.windows(2) {
            let last = w[1] == *ids.last().unwrap();
            if !p.edges.iter().any(|e| e.a == w[0] && e.b == w[1]) {
                p.edges.push(Edge { a: w[0], b: w[1], label: if last { tidy(&label) } else { String::new() } });
            }
        }
    }
    let n = p.nodes.len();
    if p.edges.is_empty() || n > 30 {
        return None;
    }
    // 往回指的箭头不参与分列，免得绕圈
    let mut state = vec![0u8; n];
    let mut back = vec![false; p.edges.len()];
    fn walk(i: usize, edges: &[Edge], state: &mut [u8], back: &mut [bool]) {
        state[i] = 1;
        for (k, e) in edges.iter().enumerate().filter(|(_, e)| e.a == i) {
            match state[e.b] {
                0 => walk(e.b, edges, state, back),
                1 => back[k] = true,
                _ => {}
            }
        }
        state[i] = 2;
    }
    for i in 0..n {
        if state[i] == 0 {
            walk(i, &p.edges, &mut state, &mut back);
        }
    }
    for _ in 0..n {
        for (k, e) in p.edges.iter().enumerate() {
            if !back[k] {
                p.nodes[e.b].col = p.nodes[e.b].col.max(p.nodes[e.a].col + 1);
            }
        }
    }
    let mut used = vec![0; n + 1];
    for x in &mut p.nodes {
        x.row = used[x.col];
        used[x.col] += 1;
    }
    p.text = extra.join("\n");
    Some(p)
}

// ---------- 引用和发送 ----------

/// 「次数 {次数}」→ 字和引用一段段分开
fn segs(t: &str) -> Vec<Seg> {
    let (mut out, mut rest) = (vec![], t);
    while let Some((a, b)) = rest.split_once('{') {
        let Some((name, r)) = b.split_once('}') else { break };
        if !a.is_empty() {
            out.push(Seg::Text(a.into()));
        }
        out.push(Seg::Ref { r: name.trim().into() });
        rest = r;
    }
    if !rest.is_empty() {
        out.push(Seg::Text(rest.into()));
    }
    out
}

/// 要用户操作、点「发送」一起发的（快捷按钮和命令是点了就走，不算）
fn ops(parts: &[Part]) -> Box<dyn Iterator<Item = &Part> + '_> {
    Box::new(parts.iter().flat_map(|p| -> Box<dyn Iterator<Item = &Part>> {
        if p.t == "group" {
            Box::new(p.panes.iter().flat_map(|x| ops(&x.parts)))
        } else {
            Box::new(std::iter::once(p).filter(|p| matches!(p.t, "form" | "pick" | "compare" | "review" | "rank")))
        }
    }))
}

/// 能引用的名字：表单的每一项，和每个组件的 id
fn refs(parts: &[Part]) -> Vec<String> {
    ops(parts).flat_map(|p| p.fields.iter().map(|f| f.name.clone()).chain((!p.id.is_empty() && p.t != "form").then(|| p.id.clone()))).collect()
}

/// 没写 id 的补上编号；引用了不存在的名字的：算式、按钮里原样写出来，不留空洞
fn link(parts: &mut [Part], names: &[String]) {
    fn go(parts: &mut [Part], names: &[String], n: &mut usize) {
        let sure = |v: &mut Vec<Seg>| {
            for s in v {
                if let Seg::Ref { r } = s {
                    if !names.contains(r) {
                        *s = Seg::Text(format!("{{{r}}}"));
                    }
                }
            }
        };
        for p in parts {
            *n += 1;
            if p.id.is_empty() && matches!(p.t, "pick" | "compare" | "review" | "rank") {
                p.id = format!("#{n}");
            }
            for i in &mut p.items {
                sure(&mut i.say);
                if let Some(Val::Expr { expr, .. }) = &i.val {
                    if expr.iter().any(|t| matches!(t, Tok::Ref { r } if !names.contains(r))) {
                        i.val = Some(Val::Text("—".into()));
                    }
                }
            }
            for x in &mut p.panes {
                go(&mut x.parts, names, n);
            }
        }
    }
    go(parts, names, &mut 0);
}

/// 没写 @send：把每一项列出来
fn default_send(parts: &[Part]) -> Vec<Seg> {
    let cjk = |t: &str| t.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}'));
    let list: Vec<&Part> = ops(parts).collect();
    let mut out: Vec<Seg> = vec![];
    let mut push = |t: String| if !t.is_empty() { out.push(Seg::Text(t)) };
    let mut tail = vec![];
    for (i, p) in list.iter().enumerate() {
        if i > 0 {
            push("\n".into());
        }
        let zh = cjk(&p.title) || p.fields.iter().any(|f| cjk(&f.name)) || p.items.iter().any(|x| cjk(&x.label));
        // 只有一张没标题的表单，或者就一个选择：直接说
        let title = p.title.trim_end_matches(['？', '?', '：', ':', ' ']);
        if !title.is_empty() {
            push(format!("{title}{}", if zh { "：" } else { ": " }));
        }
        if p.t == "form" {
            for (j, f) in p.fields.iter().enumerate() {
                push(format!("{}{} ", if j == 0 { "" } else if zh { "，" } else { ", " }, f.name));
                push(format!("\u{1}{}", f.name));
            }
        } else {
            push(format!("\u{1}{}", p.id));
        }
        tail.push(());
    }
    // 相邻的字并在一起，\u{1} 开头的是引用
    let mut merged: Vec<Seg> = vec![];
    for s in out {
        match s {
            Seg::Text(t) if t.starts_with('\u{1}') => merged.push(Seg::Ref { r: t[1..].into() }),
            Seg::Text(t) => match merged.last_mut() {
                Some(Seg::Text(a)) => a.push_str(&t),
                _ => merged.push(Seg::Text(t)),
            },
            r => merged.push(r),
        }
    }
    merged
}

// ---------- 翻译 ----------

/// 给人看的那些字（要翻译的）；路径、命令、数字、算式不在里面
pub fn strings(b: &Block) -> Vec<String> {
    fn go(parts: &[Part], out: &mut Vec<String>) {
        for p in parts {
            if matches!(p.t, "raw" | "html" | "run") {
                out.extend(std::iter::once(p.title.clone()).chain(p.items.iter().map(|i| i.note.clone())));
                continue;
            }
            out.extend([p.title.clone(), p.unit.clone()]);
            out.extend(p.text.lines().map(str::to_string));
            for i in &p.items {
                if p.t != "images" {
                    out.push(i.label.clone());
                }
                out.push(i.note.clone());
                out.extend(i.cells.iter().flat_map(|(a, b)| [a.clone(), b.clone()]));
                match &i.val {
                    Some(Val::Text(t)) => out.push(t.clone()),
                    Some(Val::Expr { unit, .. }) => out.push(unit.clone()),
                    None => {}
                }
            }
            for f in &p.fields {
                out.extend([f.name.clone(), f.unit.clone()]);
                out.extend(f.opts.iter().cloned());
            }
            out.extend(p.x.iter().cloned().chain(p.series.iter().map(|s| s.name.clone())));
            out.extend(p.nodes.iter().map(|n| n.label.clone()).chain(p.edges.iter().map(|e| e.label.clone())));
            for x in &p.panes {
                out.push(x.title.clone());
                go(&x.parts, out);
            }
        }
    }
    let mut out = vec![];
    go(&b.parts, &mut out);
    let mut seen = std::collections::HashSet::new();
    out.retain(|t| t.chars().filter(|c| c.is_alphabetic()).count() > 1 && !is_num(t) && seen.insert(t.clone()));
    out
}

/// `ade ui` 打印的完整写法
pub const GUIDE: &str = include_str!("blocks_guide.md");

#[cfg(test)]
mod tests {
    use super::*;

    /// 两端照着画的样例：Mac（tools/blocks_test.mjs）和手机（AdeBlocksTest）读同一份
    #[test]
    fn shared_cases() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/blocks_cases.json");
        let cases: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let got: Vec<serde_json::Value> = cases.iter().map(|c| serde_json::json!({"name": c["name"], "text": c["text"], "ade": of(c["text"].as_str().unwrap(), 1), "want": c["want"], "say": c["say"]})).collect();
        if std::env::var("YADE_BLESS").is_ok() {
            std::fs::write(path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
            return;
        }
        for (c, g) in cases.iter().zip(&got) {
            assert_eq!(c["ade"], g["ade"], "{}", c["name"]);
        }
    }

    fn one(src: &str) -> Block {
        parse(src, 0, 0)
    }

    #[test]
    fn fences_inside_other_code_are_left_alone() {
        let t = "看：\n````md\n```ade\n@pick a\n- x\n```\n````\n然后\n```ade\n@pick b\n- y\n```\n完";
        let f = fences(t);
        assert_eq!((f.len(), f[0].2.as_str()), (1, "@pick b\n- y"));
        assert_eq!(plain("好\n```ade\n@pick 修哪些\n- y\n```\n完"), "好\n修哪些\n完");
        assert_eq!(without("好\n```ade\n@pick b\n- y\n```\n完"), "好\n完");
        // 忘了写结尾：到最后都算
        assert_eq!(fences("```ade\n@pick b\n- y").len(), 1);
    }

    #[test]
    fn form_controls() {
        let k = |r: &str| field(r).map(|f| (f.kind, f.val, f.unit)).unwrap();
        assert_eq!(k("次数: 3 | 1..10"), ("range", "3".into(), "".into()));
        assert_eq!(k("间隔：500 毫秒 | 100..5000 step 100"), ("range", "500".into(), "毫秒".into()));
        assert_eq!(k("超时: 30 (10-60)"), ("range", "30".into(), "".into()));
        assert_eq!(k("比例: 0.5 | 0~1"), ("range", "0.5".into(), "".into()));
        assert_eq!(k("策略: 指数 | 固定 / 指数").0, "choice");
        assert_eq!(k("策略: 指数 [固定 / 指数]").0, "choice");
        assert_eq!(k("方法: GET | GET / POST").1, "GET");
        assert_eq!(k("日志: on"), ("toggle", "on".into(), "".into()));
        assert_eq!(k("备注: \"修复 (登录) 问题\"").1, "修复 (登录) 问题");
        assert_eq!(k("路径: src/[id]/page.tsx"), ("text", "src/[id]/page.tsx".into(), "".into()));
        assert_eq!(k("地址: https://a.com:8080/x"), ("text", "https://a.com:8080/x".into(), "".into()));
        assert_eq!(k("日期: 2026-12-28").0, "date");
        assert_eq!(k("版本: 1.2.3").0, "text");
        assert_eq!(k("端口: 8080").0, "num");
        assert!(field("没有冒号").is_none());
    }

    #[test]
    fn formulas() {
        let f = |t: &str| formula(t).map(|(e, u)| (serde_json::to_string(&e).unwrap(), u));
        assert_eq!(f(" {次数} * {间隔} / 1000 秒"), Some((r#"[{"r":"次数"},{"r":"间隔"},"*",1000.0,"/"]"#.into(), "秒".into())));
        assert_eq!(f("(1 + 2) × 3"), Some((r#"[1.0,2.0,"+",3.0,"*"]"#.into(), "".into())));
        assert_eq!(f("8 - 2 - 1").unwrap().0, r#"[8.0,2.0,"-",1.0,"-"]"#);
        assert_eq!(f("2 * -3").unwrap().0, r#"[2.0,-3.0,"*"]"#);
        for bad in ["", "1 +", "(1 + 2", "round(3)", "{a", "1 2 {b}"] {
            assert_eq!(f(bad), None, "{bad}");
        }
        // 引用了没有的名字：不留半截算式
        assert_eq!(one("@stats\n- 总共: = {没有} * 2").parts[0].items[0].val, Some(Val::Text("—".into())));
    }

    #[test]
    fn code_in_a_block_does_not_start_a_section() {
        let b = one("@note warn 注意\n@Override 要保留\n@media 也是");
        assert_eq!((b.parts.len(), b.parts[0].kind.as_str()), (1, "warn"));
        assert!(b.parts[0].text.contains("@Override"));
        let b = one("@run 清理\n# 看看大小\ndu -sh a | sort\nrm -rf build");
        assert_eq!(b.parts[0].items.iter().map(|i| (i.label.as_str(), i.risky)).collect::<Vec<_>>(), [("du -sh a | sort", false), ("rm -rf build", true)]);
        assert!(b.send.is_empty());
        let b = one("@html\n<style>\n@media print{}\n</style>\n@pick x\n- y");
        assert_eq!((b.parts.len(), b.parts[0].t, b.parts[1].t), (2, "html", "pick"));
        assert!(b.parts[0].text.contains("@media"));
    }

    #[test]
    fn a_bad_part_stays_readable_and_the_rest_still_works() {
        let b = one("@chart 没有数\n- 甲 | 乙\n@pick 选\n- a");
        assert_eq!(b.parts.iter().map(|p| p.t).collect::<Vec<_>>(), ["raw", "pick"]);
        // 一块都认不出：按原文显示
        assert!(one("随便写的\n@unknown x").parts.is_empty());
        // 引用不存在：不用那句模板，按默认的发
        let b = one("@pick(a) 选\n- x\n@send 选了 {b}");
        assert_eq!(b.send, [Seg::Text("选：".into()), Seg::Ref { r: "a".into() }]);
    }

    #[test]
    fn asks_only_when_there_is_something_to_do() {
        assert!(asks(&one("@tab 一\n@pick 选\n- a")));
        assert!(asks(&one("@buttons\n- 继续")));
        assert!(!asks(&one("@stats\n- 时间: 3 秒")));
        assert!(!asks(&one("@run\nls")));
    }

    #[test]
    fn odd_input_never_panics() {
        for t in ["", "@", "@pick", "@pick(", "@form\n- :\n- ：", "@chart\n|\n||", "@flow\n->\nA->", "@steps\n- [\n- []", "@tab\n@tab", "@stats\n- a: =", "@compare\n|a|\n|b|", "- 一\n@form\n- 甲: 乙 | 1..\n- 丙: | 9..1", "@kv\n- a: 1/0\n- b: 120%", "\u{3000}@pick 全角\n\u{3000}- 甲"] {
            let b = one(t);
            let _ = (strings(&b), asks(&b));
        }
    }
}
