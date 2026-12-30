//! Gemini（agy）的会话记录：~/.gemini/antigravity-cli/conversations/<会话>.db（SQLite），
//! steps 表一行一步，内容是 protobuf。认得的几种：
//! - 14 用户的话：19.2 是原文
//! - 15 模型这一轮：20.1 是回给人的话（只调工具时是空的），20.3 是思考摘要
//! - 132 调工具：5.4.2 工具名，5.4.3 参数（JSON，里面常有 toolSummary）
//! - 17 出错（连不上模型之类），原文在某个字符串字段里
//!
//! 每步的开始时间在 5.1.1（秒），结束在 5.8.1。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use crate::model::{Activity, Message, Step, Turn};
use crate::transcript::shorten;

static FOUND: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);
/// 会话文件 → 第一句话是几点
static BEGAN: std::sync::LazyLock<Mutex<HashMap<PathBuf, i64>>> = std::sync::LazyLock::new(Default::default);

fn dir() -> PathBuf {
    crate::home().join(".gemini/antigravity-cli/conversations")
}

fn map_file() -> PathBuf {
    crate::store::workspace_root().join("run/agy-sessions.json")
}

/// protobuf 里的一个字段：路径（字段号一层层）和值
enum Val {
    Int(u64),
    Str(String),
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let (mut r, mut s) = (0u64, 0);
    loop {
        let c = *b.get(*i)?;
        *i += 1;
        r |= ((c & 0x7f) as u64) << s;
        if c < 0x80 {
            return Some(r);
        }
        s += 7;
        if s > 63 {
            return None;
        }
    }
}

/// 不知道 schema，按「能整段解成子消息就当子消息，否则当字符串」往下拆
fn walk(b: &[u8], path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, Val)>, depth: usize) -> bool {
    let mut i = 0;
    while i < b.len() {
        let Some(k) = varint(b, &mut i) else { return false };
        let (field, wire) = ((k >> 3) as u32, k & 7);
        if field == 0 {
            return false;
        }
        match wire {
            0 => {
                let Some(v) = varint(b, &mut i) else { return false };
                path.push(field);
                out.push((path.clone(), Val::Int(v)));
                path.pop();
            }
            2 => {
                let Some(l) = varint(b, &mut i) else { return false };
                let Some(v) = b.get(i..i + l as usize) else { return false };
                i += l as usize;
                path.push(field);
                let mut sub = vec![];
                if depth < 10 && v.len() > 1 && walk(v, path, &mut sub, depth + 1) {
                    out.extend(sub);
                    // 用户的话（19.2）、它的回复（20.1）：「hi」这种短字也能被硬解成子消息（字段 13、值 105），是正常的文字就把字符串也留着，不然这句话就没了。
                    // 只对这两处这么做：别处（工具名之类）多出来的字符串会被当成步骤
                    let text_field = matches!(path.as_slice(), [19, 2] | [20, 1]);
                    if let Some(s) = std::str::from_utf8(v).ok().filter(|s| text_field && s.chars().all(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))) {
                        out.push((path.clone(), Val::Str(s.to_string())));
                    }
                } else if let Ok(s) = std::str::from_utf8(v) {
                    out.push((path.clone(), Val::Str(s.to_string())));
                }
                path.pop();
            }
            1 => i += 8,
            5 => i += 4,
            _ => return false,
        }
    }
    i == b.len()
}

fn put_varint(mut n: u64, out: &mut Vec<u8>) {
    while n > 127 {
        out.push((n as u8 & 0x7f) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// 把 protobuf 里整个等于 old 的字符串换成 new，外面每一层的长度跟着改；没有 old 的字段原样照抄
fn swap_str(b: &[u8], old: &[u8], new: &[u8]) -> Option<Vec<u8>> {
    let (mut i, mut out) = (0, Vec::with_capacity(b.len() + 16));
    while i < b.len() {
        let from = i;
        let k = varint(b, &mut i)?;
        match k & 7 {
            0 => {
                varint(b, &mut i)?;
            }
            1 => i += 8,
            5 => i += 4,
            2 => {
                let l = varint(b, &mut i)? as usize;
                let v = b.get(i..i.checked_add(l)?)?;
                i += l;
                if v.windows(old.len()).any(|w| w == old) {
                    let v = if v == old { new.to_vec() } else { swap_str(v, old, new).unwrap_or_else(|| v.to_vec()) };
                    put_varint(k, &mut out);
                    put_varint(v.len() as u64, &mut out);
                    out.extend(v);
                    continue;
                }
            }
            _ => return None,
        }
        out.extend(b.get(from..i)?);
    }
    Some(out)
}

fn file_uri(path: &str) -> String {
    let enc: String = path.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("file://{enc}")
}

fn uri_path(uri: &str) -> Option<String> {
    let (b, mut i, mut out) = (uri.strip_prefix("file://")?.as_bytes(), 0, vec![]);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok()
}

/// agy 跑命令用的是会话里记着的工作目录，不是启动时所在的目录。会话从另一台电脑同步过来（或者目录挪过），
/// 那个目录这里没有，每条命令都会报 no such directory。接回之前把不存在的换成任务现在的目录
pub fn fix_workspace(db: &Path, cwd: &str) -> bool {
    let run = || -> rusqlite::Result<bool> {
        let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        c.busy_timeout(std::time::Duration::from_millis(500))?;
        let rows: Vec<(i64, Vec<u8>)> = c.prepare("select rowid, data from trajectory_metadata_blob")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut changed = false;
        for (id, data) in rows {
            let mut fields = vec![];
            walk(&data, &mut vec![], &mut fields, 0);
            let mut now = data.clone();
            for (_, v) in &fields {
                let Val::Str(s) = v else { continue };
                if uri_path(s).is_some_and(|p| p.starts_with('/') && !Path::new(&p).exists()) {
                    now = swap_str(&now, s.as_bytes(), file_uri(cwd).as_bytes()).unwrap_or(now);
                }
            }
            if now != data {
                c.execute("update trajectory_metadata_blob set data = ?1 where rowid = ?2", rusqlite::params![now, id])?;
                changed = true;
            }
        }
        Ok(changed)
    };
    Path::new(cwd).is_dir() && db.is_file() && run().unwrap_or(false)
}

/// 会话记着的工作目录；库还没写到这里、读不了是空的
fn workspaces(db: &Path) -> Vec<PathBuf> {
    let run = || -> rusqlite::Result<Vec<Vec<u8>>> {
        let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        c.busy_timeout(std::time::Duration::from_millis(300))?;
        let rows = c.prepare("select data from trajectory_metadata_blob")?.query_map([], |r| r.get(0))?.collect();
        rows
    };
    let mut fields = vec![];
    for d in run().unwrap_or_default() {
        walk(&d, &mut vec![], &mut fields, 0);
    }
    fields.iter().filter_map(|(_, v)| if let Val::Str(s) = v { uri_path(s) } else { None }).map(PathBuf::from).collect()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

fn in_dir(db: &Path, cwd: &str) -> bool {
    workspaces(db).iter().any(|d| same_dir(d, Path::new(cwd)))
}

struct Row {
    kind: i64,
    fields: Vec<(Vec<u32>, Val)>,
}

impl Row {
    fn str(&self, p: &[u32]) -> Option<&str> {
        self.fields.iter().find_map(|(k, v)| match v {
            Val::Str(s) if k == p => Some(s.as_str()),
            _ => None,
        })
    }
    fn int(&self, p: &[u32]) -> Option<u64> {
        self.fields.iter().find_map(|(k, v)| match v {
            Val::Int(n) if k == p => Some(*n),
            _ => None,
        })
    }
    fn at(&self) -> i64 {
        self.int(&[5, 1, 1]).map_or(0, |s| s as i64 * 1000)
    }
    fn longest(&self) -> Option<&str> {
        self.fields.iter().filter_map(|(_, v)| if let Val::Str(s) = v { Some(s.as_str()) } else { None }).max_by_key(|s| s.len())
    }
}

/// 会话库现在的样子：主文件和 -wal 的大小、时间。没变就是没写过，用上次算好的。
/// SQLite 每打开一次就要重建 -shm（写 32 KB），列表几秒刷一遍、几十个会话都打开一次，一天能写几百 GB
type Stamp = [u128; 4];

fn stamp(db: &Path) -> Stamp {
    let m = |p: &Path| {
        let m = std::fs::metadata(p).ok().filter(|m| m.len() > 0);
        let at = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        (m.map_or(0, |m| m.len() as u128), at)
    };
    let (a, b) = (m(db), m(&PathBuf::from(format!("{}-wal", db.display()))));
    [a.0, a.1, b.0, b.1]
}

struct Memo<T>(Mutex<Vec<(PathBuf, i64, Stamp, T)>>);

impl<T: Clone> Memo<T> {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }
    /// 会话库没变就用上次的；keep 说这次的结果能不能留着用，最多留 max 份（最近用的在后面）
    fn get(&self, db: &Path, arg: i64, max: usize, keep: impl FnOnce(&T) -> bool, make: impl FnOnce() -> T) -> T {
        let now = stamp(db);
        {
            let mut m = self.0.lock().unwrap();
            if let Some(i) = m.iter().position(|x| x.1 == arg && x.2 == now && x.0 == db) {
                let hit = m.remove(i);
                let v = hit.3.clone();
                m.push(hit);
                return v;
            }
        }
        // 先记样子再读：读的时候又写了，下次样子对不上会重读。算的时候不占着锁
        let v = make();
        if now[0] > 0 && keep(&v) {
            let mut m = self.0.lock().unwrap();
            m.retain(|x| x.0 != db || x.1 != arg);
            m.push((db.to_path_buf(), arg, now, v.clone()));
            let extra = m.len().saturating_sub(max);
            m.drain(..extra);
        }
        v
    }
}

fn rows(db: &Path) -> Vec<Row> {
    rows_from(db, "0")
}

/// from：从第几步读起（SQL）
fn rows_from(db: &Path, from: &str) -> Vec<Row> {
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX) else {
        return vec![];
    };
    let _ = c.busy_timeout(std::time::Duration::from_millis(300));
    let Ok(mut st) = c.prepare(&format!("select step_type, step_payload from steps where idx >= {from} order by idx")) else { return vec![] };
    st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)))
        .map(|it| {
            it.flatten()
                .map(|(kind, p)| {
                    let mut fields = vec![];
                    walk(&p.unwrap_or_default(), &mut vec![], &mut fields, 0);
                    Row { kind, fields }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 一次工具调用写成一步：优先用它自己写的 toolSummary，没有就「运行 xxx」「读 xxx」
fn step_of(r: &Row) -> Option<Step> {
    let text = if r.kind == 17 { error_of(r) } else { describe(r) }?;
    let args: Value = r.str(&[5, 4, 3]).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
    let cmd = args.get("CommandLine").and_then(Value::as_str).filter(|c| c.chars().count() > 100 || c.contains('\n'));
    let id = args.get("CommandLine").map(|_| format!("agy-{}", r.at()));
    Some(Step { text, at: r.at(), cmd: cmd.and_then(crate::model::clip_cmd), id, done: None, ..Default::default() })
}

/// 一步的原命令全文。记录里没有编号，按「几点做的 + 页面上那段开头」找
pub fn command_of(db: &Path, id: &str, shown: &str) -> Option<String> {
    let shown = shown.trim_end_matches('…');
    rows(db).iter().filter(|r| r.kind == 132 && format!("agy-{}", r.at()) == id).find_map(|r| {
        let args: Value = serde_json::from_str(r.str(&[5, 4, 3])?).ok()?;
        args.get("CommandLine")?.as_str().map(|c| c.trim().to_string()).filter(|c| c.starts_with(shown))
    })
}

/// Gemini 一步一步来：下一步开始就是上一步做完了
fn push_step(turn: &mut Turn, r: &Row) {
    let Some(s) = step_of(r) else { return };
    if let Some(last) = turn.steps.last_mut() {
        last.done = Some(r.at());
    }
    turn.steps.push(s);
}

fn describe(r: &Row) -> Option<String> {
    let name = r.str(&[5, 4, 2])?;
    let args: Value = r.str(&[5, 4, 3]).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("");
    let summary = s("toolSummary");
    Some(match name {
        "run_command" => format!("运行 {}", shorten(s("CommandLine"), 100)),
        "read_file" | "view_file" => format!("读 {}", shorten(s("Path").rsplit('/').next().unwrap_or(""), 80)),
        "write_file" | "edit_file" => format!("改 {}", shorten(s("Path").rsplit('/').next().unwrap_or(""), 80)),
        "search_web" => format!("搜索 {}", shorten(s("query"), 80)),
        _ if !summary.is_empty() => shorten(summary, 100),
        _ => name.to_string(),
    })
}

fn error_of(r: &Row) -> Option<String> {
    let e = r.longest()?;
    let e = e.split(": request failed").next().unwrap_or(e);
    Some(format!("出错：{}", shorten(e, 80)))
}

/// 两台电脑比对用：第几步 + 哪种 + 几点。不比原文：agy 压缩后会把旧步骤的内容瘦身，同一步两边对不上
pub fn sync_keys(db: &Path) -> Result<Vec<crate::sync_talk::Key>, String> {
    use crate::sync_talk::{Key, COMPACT as ZIP, USER, WORK};
    if !db.is_file() {
        return Err("没有这个会话文件".into());
    }
    Ok(rows(db)
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let f = match r.kind {
                14 => {
                    let t = user_words(r.str(&[19, 2]).unwrap_or(""));
                    if t.starts_with("（ADE") { 0 } else { USER }
                }
                15 | 132 => WORK,
                COMPACT => ZIP,
                _ => 0,
            };
            Key(format!("{i}:{}:{}", r.kind, r.at()), f)
        })
        .collect())
}

/// 用户的话：ADE 放在前面的说明不算，只留「用户的需求：」后面那段
fn user_words(t: &str) -> String {
    let t = ["User request:\n", "Your task:\n", "用户的需求：\n", "要做的事：\n"].iter().find_map(|m| t.split_once(m).map(|(_, r)| r)).unwrap_or(t);
    let owned = crate::transcript::own_words(t);
    let t = owned.as_str();
    t.trim().to_string()
}

/// 消息、最近的步骤（Gemini 的记录里没有型号名，型号由 ADE 自己记）
pub fn read(db: &Path, limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    static SEEN: Memo<(Vec<Message>, Activity, Option<String>)> = Memo::new();
    SEEN.get(db, limit as i64, 8, |x| !x.0.is_empty(), || read_now(db, limit))
}

fn read_now(db: &Path, limit: usize) -> (Vec<Message>, Activity, Option<String>) {
    let mut messages = vec![];
    let mut steps = crate::model::Ran::default();
    let mut compacting = false;
    for r in rows(db) {
        match r.kind {
            14 => {
                let t = user_words(r.str(&[19, 2]).unwrap_or(""));
                compacting = t.starts_with("/compact");
                if compacting {
                    // 压缩画成一条分隔线，不当成有人说了一句「/compact」
                    steps.new_turn(&mut messages, r.at());
                } else if !t.is_empty() {
                    steps.new_turn(&mut messages, r.at());
                    messages.push(Message { role: "user".into(), text: t, at: r.at(), ..Default::default() });
                }
            }
            15 => {
                if let Some(t) = r.str(&[20, 1]).map(str::trim).filter(|t| !t.is_empty()) {
                    messages.push(Message { role: "assistant".into(), text: t.to_string(), at: r.at(), ..Default::default() });
                }
            }
            COMPACT if r.int(&[4]) == Some(3) => {
                messages.push(crate::transcript::compact_note(r.at(), None, Some(!std::mem::take(&mut compacting))));
            }
            // Gemini 一步一步来：下一步开始就是上一步做完了
            132 | 17 => {
                if let Some(s) = step_of(&r) {
                    steps.finish(&mut messages, "last", r.at());
                    steps.add(&mut messages, "last", s);
                }
            }
            _ => {}
        }
    }
    if messages.len() > limit {
        messages.drain(..messages.len() - limit);
    }
    (messages, crate::model::activity_of(&steps.steps, None), None)
}

/// 最后一句用户的话之后：几点开始、做过的步骤；最后一步是模型回了话（不再调工具）就算这一轮做完了
pub fn steps_since_prompt(db: &Path) -> Turn {
    static SEEN: Memo<Turn> = Memo::new();
    let now = crate::now_ms();
    // 没做完的那一轮，隔一阵没动静也会算停（见 turn_of）：要等过了那段时间，结果才不会再变
    let settled = |t: &Turn| t.ended.is_some() || (t.started.is_some() && now - modified_ms(db) > 180_000);
    // 只读最后一句用户的话往后的：前面的不影响这一轮，长会话整份读一遍要几十毫秒
    SEEN.get(db, 0, 300, settled, || turn_of(&rows_from(db, "coalesce((select max(idx) from steps where step_type = 14), 0)"), now))
}

/// 压缩上下文那一步（/compact，或者满了自己压的）：30.5 是压出来的摘要
const COMPACT: i64 = 23;

/// 只看记录里写了什么，不看文件什么时候动过：库文件被打开读一下、清一次 -wal，时间就变了，
/// 以前按「8 秒内动过就算在干活」，做完的任务会跳成在干活、几秒后又变回来
fn turn_of(rows: &[Row], now: i64) -> Turn {
    let mut turn = Turn::default();
    let mut compacting = false;
    // 后台命令跑完，agy 自己接着干（101 系统消息）：从这时起算新的一段，不接着上一轮的钟
    let mut woken: Option<i64> = None;
    for r in rows {
        let state = r.int(&[4]);
        let end = r.int(&[5, 8, 1]).map(|s| s as i64 * 1000).unwrap_or(r.at());
        if matches!(r.kind, 15 | 132) {
            if let Some(at) = woken.take().filter(|_| turn.ended.is_some()) {
                turn = Turn { started: Some(at), ended: None, steps: vec![] };
            }
        }
        match r.kind {
            14 => {
                turn = Turn { started: Some(r.at()), ended: None, steps: vec![] };
                compacting = r.str(&[19, 2]).is_some_and(|t| t.trim().starts_with("/compact"));
                woken = None;
            }
            101 => woken = Some(r.at()),
            // /compact 压完就完了；干活途中自己压的，压完接着干
            COMPACT if compacting && state == Some(3) => turn.ended = Some(end),
            132 => {
                push_step(&mut turn, r);
                turn.ended = None;
            }
            17 => {
                let text = error_of(r);
                // 出错后 agy 这一轮就停了（不会再写「回完话」那一步）：算这一轮结束，不然页面一直「在干活」、
                // 主 agent 也收不到「停下来了」。「API error (attempt 8)」这种是它自己在重试，不算停
                let retrying = text.as_deref().is_some_and(|t| t.contains("(attempt"));
                push_step(&mut turn, r);
                turn.ended = if retrying { None } else { Some(r.at()) };
            }
            15 => {
                // 回了话、这一步做完了（4 = 3）、而且没再调工具（20.7 是这一步要调的工具）：这一轮才算做完。
                // 先说一句再调工具的，中间那一下不能算做完，不然页面在「在干活 / 等你回复」之间来回跳。
                // 4 = 6 是被打断了：后面不会再接着干
                let said = r.str(&[20, 1]).is_some_and(|t| !t.trim().is_empty());
                let calls = r.fields.iter().any(|(k, _)| k.len() >= 2 && k[0] == 20 && k[1] == 7);
                turn.ended = (state == Some(6) || (said && !calls && state == Some(3))).then_some(end);
                // 它自己重试成功、回完话了：前面那几条「API error (attempt N)」是过程，不是这一轮的结果
                if turn.ended.is_some() {
                    while turn.steps.last().is_some_and(|s| s.text.starts_with("出错：") && s.text.contains("(attempt")) {
                        turn.steps.pop();
                    }
                }
            }
            _ => {}
        }
    }
    let last = rows.last();
    // 最后一步是「API error (attempt N)」、之后 90 秒什么都没写：它自己重试也放弃了，这一轮停了
    if turn.ended.is_none() && last.is_some_and(|r| r.kind == 17 && now - r.at() > 90_000) {
        turn.ended = turn.steps.last().map(|s| s.at);
    }
    // 命令跑到一半被打断，之后 15 秒没接着干：停了
    if turn.ended.is_none() {
        if let Some(r) = last.filter(|r| r.kind == 132 && r.int(&[4]) == Some(6)) {
            let end = r.int(&[5, 8, 1]).map(|s| s as i64 * 1000).unwrap_or(r.at());
            if now - end > 15_000 {
                turn.ended = Some(end);
            }
        }
    }
    turn
}

/// 会话里最后一步是什么时候（列表排序、「多久以前」用）；读不到就看文件时间
pub fn last_at(db: &Path) -> i64 {
    static SEEN: Memo<Option<i64>> = Memo::new();
    SEEN.get(db, 0, 2000, Option::is_some, || last_at_now(db)).unwrap_or_else(|| modified_ms(db))
}

fn last_at_now(db: &Path) -> Option<i64> {
    {
        let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
        let _ = c.busy_timeout(std::time::Duration::from_millis(300));
        let p: Vec<u8> = c.query_row("select step_payload from steps order by idx desc limit 1", [], |r| r.get(0)).ok()?;
        let mut fields = vec![];
        walk(&p, &mut vec![], &mut fields, 0);
        let r = Row { kind: 0, fields };
        Some(r.at().max(r.int(&[5, 8, 1]).map_or(0, |s| s as i64 * 1000))).filter(|t| *t > 0)
    }
}

/// 对照用：整份读一遍算出来的这一轮（和 steps_since_prompt 应该一样）
#[doc(hidden)]
pub fn turn_from_all(db: &Path) -> Turn {
    turn_of(&rows(db), crate::now_ms())
}

pub fn turn_done(db: &Path) -> bool {
    steps_since_prompt(db).ended.is_some()
}

/// 会话的「最后改动」：SQLite 开着 WAL 时写在 -wal 里，主文件不变
pub fn modified_ms(db: &Path) -> i64 {
    let m = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
    m(db).max(m(&PathBuf::from(format!("{}-wal", db.display()))))
}

/// 记下的对应关系
fn load(found: &mut Option<HashMap<String, PathBuf>>) -> &mut HashMap<String, PathBuf> {
    found.get_or_insert_with(|| std::fs::read_to_string(map_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

/// 另一台同步过来的对应关系：内存里那份一起改，不然下次存的时候把它盖掉
pub fn remember(task: &str, db: PathBuf) {
    let mut found = FOUND.lock().unwrap();
    let map = load(&mut found);
    map.insert(task.to_string(), db);
    if let Ok(t) = serde_json::to_string(map) {
        let _ = std::fs::write(map_file(), t);
    }
}

/// 已经记下的这个任务的 Gemini 会话（不去找，便宜）
pub fn known(task: &str) -> Option<PathBuf> {
    let mut found = FOUND.lock().unwrap();
    load(&mut found).get(task).cloned()
}

/// 这个任务对应的 Gemini 会话：记过就用记下的；没记过按工作目录、开始时间（第一句话的时间）和第一句话里的标题对，对上了记下来
pub fn find(task: &str, cwd: &str, since_ms: i64, title: &str) -> Option<PathBuf> {
    static CHECKED: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
    let had = known(task);
    if let Some(p) = &had {
        // 以前只按时间认，会认到别的项目的会话上：每次启动核对一遍目录，不对的重新找
        if CHECKED.lock().unwrap().contains(task) || in_dir(p, cwd) {
            CHECKED.lock().unwrap().insert(task.to_string());
            return had;
        }
    }
    // 开了一阵还没对上的（会话清掉了）：一分钟最多再翻一次，别每次刷列表都把几千个会话过一遍
    static MISSED: std::sync::LazyLock<Mutex<HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);
    let now = crate::now_ms();
    if had.is_none() && now - since_ms > 600_000 {
        let mut missed = MISSED.lock().unwrap();
        if missed.get(task).is_some_and(|at| now - at < 60_000) {
            return None;
        }
        missed.insert(task.to_string(), now);
    }
    // 翻会话的时候不占着锁：几千个会话要翻一阵，占着锁别的地方（任务列表、对话）全得等
    let taken: std::collections::HashSet<PathBuf> = FOUND.lock().unwrap().iter().flat_map(|m| m.values().cloned()).collect();
    // 只是核对的，看那会儿新建的几份就够，不为它把几千个会话都打开一遍
    let mut cands = candidates(task, cwd, since_ms, title, had.is_some());
    // 找完才算核对过：先记的话，同时来问的（刚启动、正要接回终端）会拿到还没改过来的那份
    if had.is_some() {
        CHECKED.lock().unwrap().insert(task.to_string());
    }
    cands.retain(|c| !taken.contains(&c.2));
    // 标题对不上、又有好几份挨得近的（同一个目录前后脚开两个 Gemini）：先不认，免得看到别的任务的对话；过一会儿它的第一句写进去了再认
    if cands.first().is_some_and(|c| c.0) && cands.len() > 1 && crate::now_ms() - since_ms < 120_000 {
        return had;
    }
    // 目录对不上、也没有更合适的：任务挪过项目、或者从另一台同步过来的，接着用原来那份
    let Some((_, _, p)) = cands.into_iter().next() else { return had };
    let mut found = FOUND.lock().unwrap();
    let map = load(&mut found);
    // 翻的这会儿别处已经给它对上了，或者这份被别的任务认走了
    if let Some(now) = map.get(task).filter(|x| Some(*x) != had.as_ref()) {
        return Some(now.clone());
    }
    if map.values().any(|x| *x == p) {
        return had;
    }
    map.insert(task.to_string(), p.clone());
    if let Ok(t) = serde_json::to_string(map) {
        let _ = std::fs::write(map_file(), t);
    }
    Some(p)
}

/// 在这个目录里、这个时间前后开的会话：（第一句里没有标题和编号，第一句话是几点，会话库），最像的在前。
/// few：只看那会儿新建的文件，快；同步、整理过的会话文件是后来重建的，会漏
fn candidates(task: &str, cwd: &str, since_ms: i64, title: &str, few: bool) -> Vec<(bool, i64, PathBuf)> {
    let hint: String = title.chars().take(16).collect();
    // ADE 开的子任务，第一句里写着它的编号
    let no: String = task.chars().take(8).collect();
    let made = |p: &Path| p.metadata().and_then(|m| m.created()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
    let mut cands: Vec<(bool, i64, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("db") && modified_ms(p) >= since_ms - 60_000 && (!few || made(p) <= since_ms + 240_000))
        .filter_map(|p| {
            // 第一句话是几点不会变，读过就记着；时间对不上的不用再打开
            let began = BEGAN.lock().unwrap().get(&p).copied();
            if began.is_some_and(|at| at < since_ms - 15_000 || at > since_ms + 180_000) {
                return None;
            }
            let first = rows_head(&p)?;
            BEGAN.lock().unwrap().insert(p.clone(), first.0);
            // 子任务的标题是 ADE 起的，不一定在第一句话里：对不上标题时只认开始时间挨得很近的
            let named = (hint.chars().count() >= 4 && first.1.contains(&hint)) || first.1.contains(&no);
            let near = first.0 >= since_ms - 15_000 && first.0 <= since_ms + if named { 180_000 } else { 60_000 };
            // 目录对不上的是别的项目的、或者 ADE 后台小模型的
            (near && in_dir(&p, cwd)).then_some((!named, first.0, p))
        })
        .collect();
    // 任务建好以前就开了的（时间只记到秒，差 2 秒以内不算）排后面
    cands.sort_by_key(|(unnamed, at, _)| (*unnamed, *at < since_ms - 2_000, *at));
    cands
}

/// 第 from 步往后调工具的那些步骤（原始内容），和现在到第几步了；读不了是 None
pub(crate) fn tool_steps(db: &Path, from: i64) -> Option<(Vec<Vec<u8>>, i64)> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let _ = c.busy_timeout(std::time::Duration::from_millis(300));
    let last: Option<i64> = c.query_row("select max(idx) from steps", [], |r| r.get(0)).ok()?;
    let mut st = c.prepare("select step_payload from steps where step_type = 132 and idx >= ?1 order by idx").ok()?;
    let rows = st.query_map([from], |r| r.get::<_, Option<Vec<u8>>>(0)).ok()?.flatten().flatten().collect();
    Some((rows, last.unwrap_or(0)))
}

/// 会话的第一步（原始内容）：子代理的角色写在里面
pub(crate) fn first_step_raw(db: &Path) -> Option<Vec<u8>> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let _ = c.busy_timeout(std::time::Duration::from_millis(300));
    c.query_row("select step_payload from steps order by idx limit 1", [], |r| r.get(0)).ok()
}

/// 第一句用户的话：几点、原文
fn rows_head(db: &Path) -> Option<(i64, String)> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let p: Vec<u8> = c.query_row("select step_payload from steps where step_type = 14 order by idx limit 1", [], |r| r.get(0)).ok()?;
    let mut fields = vec![];
    walk(&p, &mut vec![], &mut fields, 0);
    let r = Row { kind: 14, fields };
    Some((r.at(), r.str(&[19, 2]).unwrap_or("").to_string()))
}

/// 当前会话占了多少上下文：gen_metadata 从后往前第一行有数的，1.9.10.1 是送进去的 token 数、1.9.10.4 是上限
pub fn context_of(db: &Path) -> Option<crate::model::ContextUse> {
    static SEEN: Memo<Option<crate::model::ContextUse>> = Memo::new();
    SEEN.get(db, 0, 300, Option::is_some, || context_now(db))
}

fn context_now(db: &Path) -> Option<crate::model::ContextUse> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    let _ = c.busy_timeout(std::time::Duration::from_millis(300));
    // 压缩完还没再调过模型：手上只有压缩前的数，不能当现在的用（不然隔 10 分钟又替它压一次）
    let compacted: Option<i64> = c.query_row("select max(idx) from steps where step_type = ?1", [COMPACT], |r| r.get(0)).ok().flatten();
    let mut st = c.prepare("select data from gen_metadata order by idx desc limit 20").ok()?;
    let rows = st.query_map([], |r| r.get::<_, Option<Vec<u8>>>(0)).ok()?;
    for data in rows.flatten().flatten() {
        let mut f = vec![];
        walk(&data, &mut vec![], &mut f, 0);
        let r = Row { kind: 0, fields: f };
        if let (Some(used), Some(window)) = (r.int(&[1, 9, 10, 1]).filter(|n| *n > 0), r.int(&[1, 9, 10, 4]).filter(|n| *n > 0)) {
            if compacted.is_some_and(|k| first_step(&data).is_some_and(|s| (s as i64) < k)) {
                return None;
            }
            return Some(crate::model::ContextUse { used, window });
        }
    }
    None
}

/// gen_metadata 一行里第 2 个字段：这次调模型对应的步骤号（打包的变长整数），取第一步。walk 会把它当字符串或子消息，这里自己读
fn first_step(data: &[u8]) -> Option<u64> {
    let mut i = 0;
    let mut first = None;
    while i < data.len() {
        let Some(k) = varint(data, &mut i) else { break };
        match k & 7 {
            0 => {
                if varint(data, &mut i).is_none() {
                    break;
                }
            }
            2 => {
                let Some(l) = varint(data, &mut i) else { break };
                let end = i + l as usize;
                if k >> 3 == 2 {
                    let mut j = i;
                    first = varint(&data[..end.min(data.len())], &mut j);
                }
                i = end;
            }
            1 => i += 8,
            5 => i += 4,
            _ => break,
        }
    }
    first
}

/// 这个会话用了多少 token：gen_metadata 一行是一次调模型。1.4.2 新输入、1.4.5 读缓存、1.4.3 输出、1.4.9 思考（按输出算），
/// 1.19 是型号；第 2 个字段是这次调用对应的步骤号（打包的变长整数），取第一步的时间
pub fn usage(db: &Path, tz_ms: i64) -> crate::tokens::ByModel {
    static SEEN: Memo<crate::tokens::ByModel> = Memo::new();
    SEEN.get(db, tz_ms, 2000, |u| !u.is_empty(), || {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        stamp(db).hash(&mut h);
        crate::tokens::of_db(db, h.finish(), tz_ms, || usage_now(db, tz_ms))
    })
}

fn usage_now(db: &Path, tz_ms: i64) -> crate::tokens::ByModel {
    let mut out = crate::tokens::ByModel::new();
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return out };
    let _ = c.busy_timeout(std::time::Duration::from_millis(300));
    // 步骤号 → 时间
    let mut at: HashMap<u64, i64> = HashMap::new();
    if let Ok(mut st) = c.prepare("select idx, step_payload from steps") {
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)));
        for (idx, p) in rows.into_iter().flatten().flatten() {
            let mut f = vec![];
            walk(&p.unwrap_or_default(), &mut vec![], &mut f, 0);
            at.insert(idx as u64, Row { kind: 0, fields: f }.at());
        }
    }
    let last = at.values().copied().max().unwrap_or(0);
    let Ok(mut st) = c.prepare("select data from gen_metadata order by idx") else { return out };
    let rows = st.query_map([], |r| r.get::<_, Option<Vec<u8>>>(0));
    for data in rows.into_iter().flatten().flatten().flatten() {
        let first_step = first_step(&data);
        let mut f = vec![];
        walk(&data, &mut vec![], &mut f, 0);
        let r = Row { kind: 0, fields: f };
        let n = |p: &[u32]| r.int(p).unwrap_or(0);
        let t = crate::tokens::Tokens { input: n(&[1, 4, 2]), output: n(&[1, 4, 3]) + n(&[1, 4, 9]), cache_read: n(&[1, 4, 5]), cache_write: 0 };
        if t.input + t.output + t.cache_read == 0 {
            continue;
        }
        let model = r.str(&[1, 19]).unwrap_or("gemini").to_string();
        let when = first_step.and_then(|s| at.get(&s).copied()).filter(|a| *a > 0).unwrap_or(last);
        crate::tokens::put(&mut out, &model, when, &t, tz_ms);
    }
    out
}

/// agy --conversation 要用的会话编号：就是文件名
pub fn conversation_id(db: &Path) -> Option<String> {
    db.file_stem().and_then(|s| s.to_str()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_short_text_that_also_parses_as_protobuf() {
        // 19.2（用户的话）里是「hi」两个字节：0x68 0x69 也能解成字段 13 = 105
        let msg = [0x9a, 0x01, 0x04, 0x12, 0x02, b'h', b'i'];
        let mut out = vec![];
        assert!(super::walk(&msg, &mut vec![], &mut out, 0));
        assert!(out.iter().any(|(p, v)| p == &vec![19, 2] && matches!(v, super::Val::Str(s) if s == "hi")));
    }

    use super::*;

    #[test]
    fn an_unchanged_conversation_is_not_opened_again() {
        let db = std::env::temp_dir().join(format!("yade-memo-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("pragma journal_mode=wal; create table steps(idx integer primary key, step_type integer, step_payload blob)").unwrap();
        // 5.1.1 = 几点（秒）；19.2 = 用户的话
        let add = |i: i64, kind: i64, sec: u64, said: &str| {
            let mut at = vec![0x08];
            put_varint(sec, &mut at);
            let at = [vec![0x0a, at.len() as u8], at].concat();
            let mut p = [vec![0x2a, at.len() as u8], at].concat();
            if !said.is_empty() {
                p.extend([0x9a, 0x01, said.len() as u8 + 2, 0x12, said.len() as u8]);
                p.extend(said.as_bytes());
            }
            c.execute("insert into steps values(?1, ?2, ?3)", rusqlite::params![i, kind, p]).unwrap();
        };
        add(0, 14, 1_700_000_000, "first question here");
        add(1, 14, 1_700_000_050, "second question here");
        assert_eq!(last_at(&db), 1_700_000_050_000);
        assert_eq!(steps_since_prompt(&db).started, Some(1_700_000_050_000));
        assert_eq!(read(&db, 10).0.len(), 2);
        // 写了新的一步：马上看得到
        add(2, 14, 1_700_000_100, "third question here");
        assert_eq!(last_at(&db), 1_700_000_100_000);
        assert_eq!(steps_since_prompt(&db).started, Some(1_700_000_100_000));
        assert_eq!(read(&db, 10).0.len(), 3);
        // 没变：不再去算
        static SEEN: Memo<i64> = Memo::new();
        assert_eq!(SEEN.get(&db, 0, 9, |_| true, || 7), 7);
        assert_eq!(SEEN.get(&db, 0, 9, |_| true, || panic!("没变还去读")), 7);
        assert_eq!(SEEN.get(&db, 1, 9, |_| false, || 8), 8);
        assert_eq!(SEEN.get(&db, 1, 9, |_| true, || 9), 9);
        drop(c);
        let _ = std::fs::remove_file(&db);
    }

    #[test]
    fn a_folder_from_another_mac_is_replaced_on_resume() {
        fn field(n: u64, v: &[u8]) -> Vec<u8> {
            let mut o = vec![];
            put_varint(n << 3 | 2, &mut o);
            put_varint(v.len() as u64, &mut o);
            o.extend(v);
            o
        }
        let dir = std::env::temp_dir().join(format!("yade 工作区 {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.to_str().unwrap();
        let blob = |uri: &str| [field(1, &[field(1, uri.as_bytes()), vec![0x1a, 0]].concat()), vec![0x10, 0x96, 0x01], field(7, uri.as_bytes()), field(18, b"default-cli-project")].concat();
        let db = dir.join("a.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("create table trajectory_metadata_blob (id text primary key, data blob)").unwrap();
        c.execute("insert into trajectory_metadata_blob values ('main', ?1)", [blob("file:///Users/someone-else/%E6%9D%82")]).unwrap();
        assert!(fix_workspace(&db, cwd));
        let got: Vec<u8> = c.query_row("select data from trajectory_metadata_blob", [], |r| r.get(0)).unwrap();
        assert_eq!(got, blob(&file_uri(cwd)));
        assert_eq!(uri_path(&file_uri(cwd)).as_deref(), Some(cwd));
        // 认会话要对目录：同一个目录才算，别的项目、后台小模型用的都不算
        assert!(in_dir(&db, cwd) && !in_dir(&db, "/") && !in_dir(&dir.join("没有的.db"), cwd));
        // 目录在的就不动
        assert!(!fix_workspace(&db, "/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn row(kind: i64, at: i64, end: i64, state: u64, text: &str) -> Row {
        let mut fields = vec![(vec![5, 1, 1], Val::Int(at as u64)), (vec![4], Val::Int(state))];
        if end > 0 {
            fields.push((vec![5, 8, 1], Val::Int(end as u64)));
        }
        if !text.is_empty() {
            fields.push((if kind == 14 { vec![19, 2] } else { vec![20, 1] }, Val::Str(text.into())));
        }
        Row { kind, fields }
    }

    #[test]
    fn a_finished_turn_stays_finished() {
        // 回完话就是做完了，跟现在几点、文件动没动过无关
        let done = vec![row(14, 100, 0, 3, "看一下"), row(101, 101, 101, 3, ""), row(15, 101, 109, 3, "看完了")];
        for now in [109_500, 110_000, 9_000_000] {
            assert_eq!(turn_of(&done, now).ended, Some(109_000));
        }
        // 正在回话
        assert_eq!(turn_of(&[row(14, 100, 0, 3, "看一下"), row(15, 101, 0, 2, "看")], 102_000).ended, None);
        // /compact 压完就完了；没压完还在忙；干活途中自己压的不算完
        assert_eq!(turn_of(&[row(14, 200, 0, 3, "/compact"), row(COMPACT, 200, 230, 3, "")], 231_000).ended, Some(230_000));
        assert_eq!(turn_of(&[row(14, 200, 0, 3, "/compact"), row(COMPACT, 200, 0, 2, "")], 231_000).ended, None);
        assert_eq!(turn_of(&[row(14, 200, 0, 3, "改一下"), row(COMPACT, 200, 230, 3, "")], 231_000).ended, None);
        // 被打断
        assert_eq!(turn_of(&[row(14, 200, 0, 3, "改一下"), row(15, 201, 205, 6, "")], 206_000).ended, Some(205_000));
        // 后台命令跑完自己接着干：钟从那时起算
        let mut again = done;
        again.extend([row(101, 900, 900, 3, ""), row(15, 900, 0, 2, "")]);
        let t = turn_of(&again, 905_000);
        assert_eq!((t.started, t.ended), (Some(900_000), None));
    }

    #[test]
    fn decodes_nested_strings() {
        // 字段 20 { 1: "你好" }，字段 5 { 1 { 1: 100 } }
        let inner = [0x0a, 6, 0xe4, 0xbd, 0xa0, 0xe5, 0xa5, 0xbd];
        let mut b = vec![0xa2, 0x01, inner.len() as u8];
        b.extend(inner);
        b.extend([0x2a, 4, 0x0a, 2, 0x08, 100]);
        let mut f = vec![];
        assert!(walk(&b, &mut vec![], &mut f, 0));
        let r = Row { kind: 15, fields: f };
        assert_eq!(r.str(&[20, 1]), Some("你好"));
        assert_eq!(r.at(), 100_000);
    }

    #[test]
    fn reads_real_agy_usage() {
        // 最近动过的会话里第一个有用量的（刚开的会话还没调过模型，没有用量）
        let Ok(d) = std::fs::read_dir(dir()) else { return };
        let mut dbs: Vec<_> = d.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("db")).collect();
        dbs.sort_by_key(|p| std::cmp::Reverse(modified_ms(p)));
        let Some((p, u)) = dbs.into_iter().take(10).map(|p| { let u = crate::tokens::total(&usage(&p, 8 * 3600 * 1000)); (p, u) }).find(|(_, u)| u.all.input + u.all.cache_read > 0) else { return };
        eprintln!("agy usage {:?} context {:?}", u.all, context_of(&p));
        assert!(u.all.input + u.all.cache_read > 0, "{p:?} 读不出用量");
    }

    #[test]
    fn reads_real_agy_conversation() {
        // 本机有 Gemini 会话时，最新那个能读出用户的话
        let Some(p) = std::fs::read_dir(dir()).ok().and_then(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("db")).max_by_key(|p| modified_ms(p))) else { return };
        let (m, _, _) = read(&p, 60);
        assert!(m.iter().any(|m| m.role == "user"), "{p:?} 读不出用户的话");
    }

    /// 本机真实的 Gemini 任务，按现在的规则认，和记下的对不对得上（只读）
    #[test]
    #[ignore]
    fn real_workspaces() {
        let store = crate::store::Store::open(crate::store::default_path()).unwrap();
        let map: HashMap<String, PathBuf> = serde_json::from_str(&std::fs::read_to_string(map_file()).unwrap()).unwrap();
        let (mut ok, mut took) = (0, vec![]);
        for t in store.tasks().into_iter().filter(|t| t.cli == "agy" && t.host.is_none()) {
            let Some(db) = map.get(&t.id) else { continue };
            let (dir, at) = (store.dir_of(&t), std::time::Instant::now());
            let l = candidates(&t.id, &dir, t.created_at, &t.title, !in_dir(db, &dir));
            took.push(at.elapsed().as_millis());
            if l.first().is_some_and(|c| c.2 == *db) { ok += 1; continue }
            println!("{} {} 记的那份目录{}，现在认 {:?}（{} 份）", &t.id[..8], t.title, if in_dir(db, &dir) { "对" } else { "不对" }, l.first().map(|c| c.2.file_name().unwrap().to_owned()), l.len());
        }
        took.sort();
        println!("一样 {ok}，最慢 {:?} 毫秒，中间 {:?} 毫秒", took.last(), took.get(took.len() / 2));
    }
}
