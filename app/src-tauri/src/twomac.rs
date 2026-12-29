//! 两台 Mac 同步：这台（连得上对方的那台）每 2 分钟、或有改动时，跟设置里选的那台远程机器同步一次。
//!
//! 一轮：SSH 过去让那边的 ADE 导出快照（`ade sync-export`）→ 跟这边的快照、上次同步的基准三方合并 →
//! 这边的改动自己应用，那边的改动传过去让那边的 ADE 自己应用（`ade sync-apply`）→ 会话文件按哪边长了往哪边补。
//! 不从外面直写对方的库；对方那边正在干活的任务，不往它的会话文件里写，等它停下来。
//! 两边都有新内容时比对话本身定用哪份、怎么合：规则在 yade_core::sync_talk。

use crate::Shared;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex};
use tauri::Emitter;
use yade_core::models::Host;
use yade_core::sync::{self, Changes, Snap};
use yade_core::sync_talk::{self, Verdict};

fn dir() -> PathBuf {
    yade_core::store::workspace_root().join("run/sync")
}

fn home() -> String {
    yade_core::home().to_string_lossy().to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct FileInfo {
    cli: String,
    /// `~/…`
    path: String,
    size: u64,
    mtime: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Export {
    version: u32,
    home: String,
    snap: Snap,
    /// 这台上开着终端、正在跑的任务
    live: Vec<String>,
    files: BTreeMap<String, FileInfo>,
    /// 允许连的手机：在一台上点了允许，另一台也认（走 SSH，不经过中转）
    #[serde(default)]
    phones: crate::phones::Book,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Incoming {
    #[serde(default)]
    phones: crate::phones::Book,
    changes: Changes,
    /// 任务 → (cli, `~/…` 会话文件)：Codex、Gemini 的任务和会话文件的对照，那边记上才认得
    maps: BTreeMap<String, (String, String)>,
}

/// 上次同步成功时的样子
#[derive(Debug, Default, Serialize, Deserialize)]
struct Base {
    snap: Snap,
    /// 任务 → (这边读到哪, 那边读到哪)：jsonl 是字节数，Gemini 的库是 (大小, 修改时间) 合成的签名
    files: BTreeMap<String, (u64, u64)>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub host: String,
    pub at: i64,
    pub ok: bool,
    pub err: Option<String>,
    pub pulled: usize,
    pub pushed: usize,
    pub files_up: usize,
    pub files_down: usize,
    /// 两边都有新内容、要写的那台还在用：等它停下来再合
    pub waiting: Vec<String>,
    /// 那边正在跑的任务（这边显示「在那边跑」）
    pub remote_live: Vec<String>,
    pub running: bool,
}

// ---------- 那边调的：导出 / 应用 ----------

fn mapping_file(cli: &str) -> Option<PathBuf> {
    let root = yade_core::store::workspace_root().join("run");
    Some(match cli {
        "codex" => root.join("codex-sessions.json"),
        "agy" => root.join("agy-sessions.json"),
        _ => return None,
    })
}

fn read_map(cli: &str) -> BTreeMap<String, String> {
    mapping_file(cli).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn file_info(cli: &str, p: &Path, home: &str) -> Option<FileInfo> {
    let m = std::fs::metadata(p).ok()?;
    // Gemini 的库开着时新内容先写在 -wal 里，主文件不变：时间取两个里新的
    let mtime = if cli == "agy" { yade_core::agy_log::modified_ms(p) } else { m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64 };
    let s = p.to_string_lossy();
    let path = s.strip_prefix(&format!("{home}/")).map(|r| format!("~/{r}"))?;
    Some(FileInfo { cli: cli.into(), path, size: m.len(), mtime })
}

/// 每个任务的会话文件在这台的哪儿
fn session_files(snap: &Snap, home: &str) -> BTreeMap<String, FileInfo> {
    let mut out = BTreeMap::new();
    let tasks: Vec<(String, String)> = snap
        .items
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("task:")?.to_string(), v.get("cli")?.as_str()?.to_string())))
        .collect();
    // Claude：~/.claude/projects/<目录>/<任务>.jsonl，扫一遍建索引
    let mut claude = BTreeMap::new();
    for d in std::fs::read_dir(format!("{home}/.claude/projects")).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if let Some(id) = name.strip_suffix(".jsonl") {
                claude.insert(id.to_string(), f.path());
            }
        }
    }
    let (cx, ag) = (read_map("codex"), read_map("agy"));
    for (id, cli) in tasks {
        let p = match cli.as_str() {
            "claude" => claude.get(&id).cloned(),
            "codex" => cx.get(&id).map(PathBuf::from),
            "agy" => ag.get(&id).map(PathBuf::from),
            _ => None,
        };
        if let Some(info) = p.and_then(|p| file_info(&cli, &p, home)) {
            out.insert(id, info);
        }
    }
    out
}

fn export(app: &Shared) -> Result<Export, String> {
    let home = home();
    let snap = app.store.sync_snapshot(&home).map_err(|e| e.to_string())?;
    let live = app.terminals.list().into_iter().filter(|r| r.alive).map(|r| r.id).collect();
    let files = session_files(&snap, &home);
    Ok(Export { version: sync::VERSION, home, snap, live, files, phones: crate::phones::book() })
}

pub fn export_file(app: &Shared) -> Result<String, String> {
    let e = export(app)?;
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let p = dir().join("out.json");
    std::fs::write(&p, serde_json::to_vec(&e).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(p.to_string_lossy().to_string())
}

fn apply_maps(maps: &BTreeMap<String, (String, String)>, home: &str) {
    for (task, (cli, p)) in maps {
        let p = PathBuf::from(p.strip_prefix("~/").map(|r| format!("{home}/{r}")).unwrap_or_else(|| p.clone()));
        match cli.as_str() {
            "codex" => yade_core::codex_log::remember(task, p),
            "agy" => yade_core::agy_log::remember(task, p),
            _ => {}
        }
    }
}

pub fn apply_file(handle: &tauri::AppHandle, app: &Shared, file: &str) -> Result<String, String> {
    let p = PathBuf::from(file);
    if !p.starts_with(dir()) || !p.is_file() {
        return Err("只认 run/sync 下的文件".into());
    }
    let inc: Incoming = serde_json::from_slice(&std::fs::read(&p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let n = app.store.sync_apply(&inc.changes, &home()).map_err(|e| e.to_string())?;
    apply_maps(&inc.maps, &home());
    if crate::phones::merge(&inc.phones) {
        let _ = handle.emit("phones", ());
    }
    let _ = std::fs::remove_file(&p);
    let _ = handle.emit("tasks-changed", ());
    Ok(n.to_string())
}

// ---------- 这边跑的：一轮同步 ----------

/// 在那台上跑一段 bash（脚本 base64 过去，路径里有中文、空格都不怕）；stdin 可以带数据
fn remote(h: &Host, script: &str, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    remote_until(h, script, input, None).map(|r| r.0)
}

/// 同上；给了 `until` 就只喂到那时候，返回（输出, 喂了多少）。对话都是文字，压缩着传
fn remote_until(h: &Host, script: &str, input: Option<&[u8]>, until: Option<std::time::Instant>) -> Result<(Vec<u8>, usize), String> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(script);
    let mut c = Command::new("ssh");
    c.arg("-C").args(yade_core::models::ssh_args(h, false)).arg(format!("eval \"$(echo {b64} | base64 -d)\""));
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let fed = match (input, child.stdin.take()) {
        (Some(data), Some(mut si)) => crate::bigsend::feed(&mut si, data, until),
        _ => Ok(0),
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        return Err(e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh 失败").trim().to_string());
    }
    Ok((out.stdout, fed.map_err(|e| e.to_string())?))
}

fn b64(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s)
}

/// `~/x` 在那台上：脚本里用 `$P`
fn remote_path_var(tilde: &str) -> String {
    format!("P=\"$HOME/$(echo {} | base64 -d)\"", b64(tilde.trim_start_matches("~/")))
}

fn local_path(tilde: &str) -> PathBuf {
    PathBuf::from(format!("{}/{}", home(), tilde.trim_start_matches("~/")))
}

fn sig(f: &FileInfo) -> u64 {
    f.size ^ (f.mtime as u64).rotate_left(20)
}

/// 会话文件放在另一台的哪儿：Claude 按那边的 cwd 算目录名；Codex、Gemini 用同样的相对路径。
/// 任务没单独记 cwd（多数任务，用的是项目的目录）：照它在这边的目录名放，只把开头的家目录换成那边的
fn target_path(f: &FileInfo, task: &serde_json::Value, id: &str, from_home: &str, to_home: &str) -> String {
    if f.cli != "claude" {
        return f.path.clone();
    }
    let dir = match task.get("cwd").and_then(|v| v.as_str()).filter(|c| !c.is_empty()) {
        Some(cwd) => sync::claude_dir_name(&cwd.strip_prefix('~').map_or_else(|| cwd.to_string(), |r| format!("{to_home}{r}"))),
        None => {
            let had = Path::new(&f.path).parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let (from, to) = (sync::claude_dir_name(from_home), sync::claude_dir_name(to_home));
            had.strip_prefix(&from).filter(|r| r.is_empty() || r.starts_with('-')).map_or(had.clone(), |r| format!("{to}{r}"))
        }
    };
    format!("~/.claude/projects/{dir}/{id}.jsonl")
}

/// 以前没记 cwd 的都传到了 projects 根目录，那边找不到：挪过来当没传完的半份，核对过开头再接着传，不用重传几百 MB
fn rescue(h: &Host, id: &str, to: &str) {
    let old = remote_path_var(&format!("~/.claude/projects/{id}.jsonl"));
    // 传到一半的那份更新，先挪它；10 分钟内还有人在写的不动
    let _ = remote(h, &format!("{old}; O=\"$P\"; {}; mkdir -p \"$(dirname \"$P\")\"; for F in \"$O.ade-part\" \"$O\"; do [ -n \"$(find \"$F\" -mmin +10 2>/dev/null)\" ] && [ ! -e \"$P\" ] && [ ! -e \"$P.ade-part\" ] && mv \"$F\" \"$P.ade-part\"; done; true", remote_path_var(to)), None);
}

#[derive(Default)]
struct FileSync {
    up: usize,
    down: usize,
    waiting: Vec<String>,
    remote_maps: BTreeMap<String, (String, String)>,
    local_maps: BTreeMap<String, (String, String)>,
}

/// 等对方停下来的，隔几分钟再比一次：比内容要读完整份对话，不每轮都做
static WAIT: Mutex<BTreeMap<String, i64>> = Mutex::new(BTreeMap::new());

fn later(id: &str) {
    WAIT.lock().unwrap().insert(id.to_string(), yade_core::now_ms() + 5 * 60_000);
}

/// 一轮里一个任务要用的东西
struct Pair<'a> {
    handle: &'a tauri::AppHandle,
    app: &'a Shared,
    h: &'a Host,
    id: &'a str,
    a: &'a FileInfo,
    b: &'a FileInfo,
    ha: &'a str,
    hb: &'a str,
    live_a: bool,
    live_b: bool,
}

impl Pair<'_> {
    fn mark(&self, f: &FileInfo) -> u64 {
        if f.cli == "agy" { sig(f) } else { f.size }
    }

    /// 那边开着终端：请那边看看能不能先关（闲着才关）。关不了就这轮不写
    fn free_b(&self) -> Result<bool, String> {
        if !self.live_b {
            return Ok(true);
        }
        let out = remote(self.h, &format!("\"$HOME/.yolo/ade/bin/ade\" sync-quiet {}", self.id), None)?;
        Ok(String::from_utf8_lossy(&out).trim() == "ok")
    }

    /// 要往这边写：开着的终端闲着就先关掉，写完马上重开，页面上还是原来那样
    fn write_a(&self, f: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
        if !self.live_a {
            return f().map(|_| true);
        }
        let Ok(timers) = quiet(self.app, self.id, true) else { return Ok(false) };
        let r = f();
        let cwd = self.app.store.tasks().into_iter().find(|t| t.id == self.id).and_then(|t| t.cwd.clone().or_else(|| self.app.store.project(&t.project).map(|p| p.path)));
        // 会话里的定时跟着终端没了：让它照原样建回来
        let say = (!timers.is_empty()).then(|| {
            let l: Vec<String> = timers.iter().map(|s| format!("- {}：{}", s.cron.clone().unwrap_or_else(|| "一次性".into()), s.detail)).collect();
            format!("（ADE 把另一台电脑上接着聊的内容同步过来，重开了你的终端。你在会话里定的定时先用 CronList 看还在不在，没了的按原样建回来，别的不用做：\n{}）", l.join("\n"))
        });
        if let Some(cwd) = cwd {
            if let Err(e) = crate::resume_tracked(self.handle, self.app, self.id, cwd, say, false) {
                eprintln!("同步后重开 {} 失败：{e}", self.id);
            }
        }
        r.map(|_| true)
    }

    /// 写之前再看一眼：导出以后这份又变了，就放到下一轮，不盖掉刚说的话
    fn same_a(&self) -> Result<(), String> {
        let now = file_info(&self.a.cli, &local_path(&self.a.path), self.ha).map(|f| f.size);
        if now == Some(self.a.size) { Ok(()) } else { Err("这边刚又变了，下一轮再写".into()) }
    }

    fn a_to_b(&self, keep_old: bool) -> Result<(u64, u64), String> {
        let keep = keep_old.then(|| backup_script(self.id, &self.b.cli));
        let r = push_whole(self.h, self.a, &self.b.path, self.ha, self.hb, Some(self.b.size), keep.as_deref())?;
        Ok(if self.a.cli == "agy" { (sig(self.a), remote_sig(self.h, &self.b.path).ok_or("看不到那边写完的文件")?) } else { r })
    }

    fn b_to_a(&self, keep_old: bool) -> Result<(u64, u64), String> {
        self.same_a()?;
        let r = pull_whole(self.h, self.b, &self.a.path, self.hb, self.ha, &|| {
            self.same_a()?;
            if keep_old { backup_a(self.id, self.a) } else { Ok(()) }
        })?;
        Ok(if self.a.cli == "agy" { (file_info("agy", &local_path(&self.a.path), self.ha).map(|f| sig(&f)).ok_or("写完看不到文件")?, sig(self.b)) } else { r })
    }

    /// 那边的整份取到这边的一个临时文件
    fn fetch_b(&self) -> Result<PathBuf, String> {
        let tmp = dir().join(format!("other-{}", if self.b.cli == "agy" { "agy.db" } else { "talk.jsonl" }));
        if self.b.cli != "agy" && self.b.size as usize > crate::bigsend::SMALL {
            let mine = std::fs::read(local_path(&self.a.path)).map_err(|e| e.to_string())?;
            let data = fetch_big(self.h, self.b, &mine, self.ha, self.hb, &dir().join(format!("part-{}", self.id)))?;
            std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
            return Ok(tmp);
        }
        let get = if self.b.cli == "agy" { "T=$(mktemp); sqlite3 \"$P\" \".backup '$T'\" && cat \"$T\"; rm -f \"$T\"" } else { "cat \"$P\"" };
        let data = remote(self.h, &format!("{}; {get}", remote_path_var(&self.b.path)), None)?;
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        Ok(tmp)
    }

    /// 两边都变了（或者第一次对上）：比内容定用哪份，真的两边都聊了就合起来。返回新的基准；None = 这轮先等着
    fn settle(&self, primary_here: bool) -> Result<Option<(u64, u64)>, String> {
        if WAIT.lock().unwrap().get(self.id).is_some_and(|t| *t > yade_core::now_ms()) {
            return Ok(None);
        }
        let homes = [self.ha, self.hb];
        let ka = sync_talk::keys(&self.a.cli, &local_path(&self.a.path), &homes)?;
        let raw = remote(self.h, &format!("\"$HOME/.yolo/ade/bin/ade\" sync-keys {} \"{}\"", self.id, self.ha), None)?;
        let kb: Vec<sync_talk::Key> = serde_json::from_slice(&raw).map_err(|_| format!("那边读不出对话：{}", String::from_utf8_lossy(&raw).trim().chars().take(80).collect::<String>()))?;
        let agy = self.a.cli == "agy";
        let mut new = None;
        match sync_talk::decide(&ka, &kb) {
            Verdict::Same => return Ok(Some((self.mark(self.a), self.mark(self.b)))),
            Verdict::TakeA { lost } => {
                if self.free_b()? {
                    new = Some(self.a_to_b(lost || agy)?);
                }
            }
            Verdict::TakeB { lost } => {
                let ok = self.write_a(|| {
                    new = Some(self.b_to_a(lost || agy)?);
                    Ok(())
                })?;
                if !ok {
                    new = None;
                }
            }
            Verdict::Fork => {
                if self.free_b()? {
                    self.write_a(|| {
                        new = Some(self.merge_fork(primary_here)?);
                        Ok(())
                    })?;
                }
            }
        }
        if new.is_none() {
            later(self.id);
        }
        Ok(new)
    }

    fn merge_fork(&self, primary_here: bool) -> Result<(u64, u64), String> {
        self.same_a()?;
        let mine = local_path(&self.a.path);
        let other = self.fetch_b()?;
        if self.a.cli != "agy" {
            let ours = std::fs::read(&mine).map_err(|e| e.to_string())?;
            let (theirs, _) = sync::rewrite_chunk(&std::fs::read(&other).map_err(|e| e.to_string())?, self.hb, self.ha);
            let (main, rest) = if primary_here { (&ours, &theirs) } else { (&theirs, &ours) };
            if let Some(out) = sync_talk::join(&self.a.cli, main, rest, &[self.ha, self.hb]) {
                // 先写那边再写这边：那边没写成就两边都没动，下一轮重来
                let (sent, _) = sync::rewrite_chunk(&out, self.ha, self.hb);
                write_b(self.h, &self.b.path, &sent, Some(self.b.size), Some(&backup_script(self.id, &self.b.cli)))?;
                self.same_a()?;
                backup_a(self.id, self.a)?;
                write_atomic(&mine, &out)?;
                let _ = std::fs::remove_file(&other);
                return Ok((out.len() as u64, sent.len() as u64));
            }
        }
        // 接不起来（压缩过、Gemini 的库）：留主的，另一边的话整理成一段，下次说话时带给它
        let (ma, mb) = (messages(&self.a.cli, &mine), messages(&self.a.cli, &other));
        let _ = std::fs::remove_file(&other);
        let (kept, lost) = if primary_here { (ma, mb) } else { (mb, ma) };
        let r = if primary_here { self.a_to_b(true)? } else { self.b_to_a(true)? };
        if let Some(t) = sync_talk::carry_text(&kept, &lost) {
            let key = format!("carry:{}", self.id);
            let had = self.app.store.setting(&key).filter(|s| !s.is_empty()).map(|s| s + "\n\n").unwrap_or_default();
            self.app.store.set_setting(&key, &(had + &t)).map_err(|e| e.to_string())?;
        }
        Ok(r)
    }
}

fn messages(cli: &str, p: &Path) -> Vec<yade_core::model::Message> {
    match cli {
        "codex" => yade_core::codex_log::read(p, 400).0,
        "agy" => yade_core::agy_log::read(p, 400).0,
        _ => yade_core::transcript::read_tail(p, 400).0,
    }
}

fn sync_files(handle: &tauri::AppHandle, app: &Shared, h: &Host, merged: &Snap, me: &Export, them: &Export, base: &mut Base, primary_here: bool) -> FileSync {
    let mut r = FileSync::default();
    let (ha, hb) = (me.home.as_str(), them.home.as_str());
    // 小的先来：几百 MB 的那个一轮传不完，不能挡着后面的
    let mut items: Vec<_> = merged.items.iter().filter_map(|(k, t)| Some((k.strip_prefix("task:")?, t))).collect();
    items.sort_by_key(|(id, _)| me.files.get(*id).map_or(0, |f| f.size).max(them.files.get(*id).map_or(0, |f| f.size)));
    crate::bigsend::start_round();
    for (id, task) in items {
        let (a, b) = (me.files.get(id), them.files.get(id));
        let (live_a, live_b) = (me.live.iter().any(|x| x == id), them.live.iter().any(|x| x == id));
        let was = base.files.get(id).copied();
        let res: Result<Option<(u64, u64)>, String> = (|| {
            Ok(match (a, b) {
                // 只有这边有：整份传过去
                (Some(a), None) if !live_b => {
                    let to = target_path(a, task, id, ha, hb);
                    if a.cli == "claude" && a.size as usize > crate::bigsend::SMALL {
                        rescue(h, id, &to);
                    }
                    let n = push_whole(h, a, &to, ha, hb, None, None)?;
                    if a.cli != "claude" {
                        r.remote_maps.insert(id.into(), (a.cli.clone(), to.clone()));
                    }
                    r.up += 1;
                    Some(if a.cli == "agy" { (sig(a), remote_sig(h, &to).ok_or("看不到那边写完的文件")?) } else { n })
                }
                (None, Some(b)) if !live_a => {
                    let to = target_path(b, task, id, hb, ha);
                    let n = pull_whole(h, b, &to, hb, ha, &|| Ok(()))?;
                    if b.cli != "claude" {
                        r.local_maps.insert(id.into(), (b.cli.clone(), to.clone()));
                    }
                    r.down += 1;
                    Some(if b.cli == "agy" { (file_info("agy", &local_path(&to), ha).map(|f| sig(&f)).ok_or("写完看不到文件")?, sig(b)) } else { n })
                }
                (Some(a), Some(b)) if a.cli == b.cli => {
                    let p = Pair { handle, app, h, id, a, b, ha, hb, live_a, live_b };
                    let (na, nb) = (p.mark(a), p.mark(b));
                    let (ga, gb) = was.map_or((true, true), |(ba, bb)| (na != ba, nb != bb));
                    // 要写的那边开着终端、或者整份变短了：也先比内容，只是多了设置之类的就不去打扰它
                    let short = a.cli != "agy" && was.is_some_and(|(ba, bb)| a.size < ba || b.size < bb);
                    if !ga && !gb {
                        None
                    } else if ga && gb || ga && live_b || gb && live_a || short {
                        let new = p.settle(primary_here)?;
                        match new {
                            None => r.waiting.push(id.into()),
                            Some((x, y)) => {
                                r.up += (y != nb) as usize;
                                r.down += (x != na) as usize;
                            }
                        }
                        new
                    } else if ga {
                        r.up += 1;
                        Some(if a.cli == "agy" || a.size.saturating_sub(was.unwrap_or_default().0) > crate::bigsend::SMALL as u64 { p.a_to_b(false)? } else {
                            let (ba, bb) = was.unwrap_or_default();
                            let (out, used) = sync::rewrite_chunk(&read_from(&local_path(&a.path), ba)?, ha, hb);
                            if used > 0 {
                                remote(h, &format!("{}; {}; cat >> \"$P\"", remote_path_var(&b.path), guard(Some(b.size))), Some(&out))?;
                            }
                            (ba + used as u64, bb + out.len() as u64)
                        })
                    } else {
                        r.down += 1;
                        Some(if a.cli == "agy" || b.size.saturating_sub(was.unwrap_or_default().1) > crate::bigsend::SMALL as u64 { p.b_to_a(false)? } else {
                            let (ba, bb) = was.unwrap_or_default();
                            let bytes = remote(h, &format!("{}; tail -c +{} \"$P\"", remote_path_var(&b.path), bb + 1), None)?;
                            let (out, used) = sync::rewrite_chunk(&bytes, hb, ha);
                            p.same_a()?;
                            std::fs::OpenOptions::new().append(true).open(local_path(&a.path)).and_then(|mut f| f.write_all(&out)).map_err(|e| e.to_string())?;
                            (ba + out.len() as u64, bb + used as u64)
                        })
                    }
                }
                _ => None,
            })
        })();
        match res {
            Ok(Some(n)) => {
                base.files.insert(id.into(), n);
                // 写完一个记一个：中途断了，下一轮不会把同一段再追加一遍
                if Some(n) != was {
                    save_base(&h.id, base);
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("同步会话 {id} 失败：{e}"),
        }
    }
    r
}

fn save_base(host: &str, base: &Base) {
    if let Ok(t) = serde_json::to_vec(base) {
        let _ = write_atomic(&base_path(host), &t);
    }
}

fn write_atomic(p: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.ade-tmp", p.display()));
    std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, p)).map_err(|e| e.to_string())
}

/// 那边的文件还是导出时那么大才写
fn guard(size: Option<u64>) -> String {
    size.map_or("true".into(), |n| format!("[ \"$(stat -f %z \"$P\")\" = {n} ] || {{ echo '那边刚又变了，下一轮再写' >&2; exit 5; }}"))
}

fn write_b(h: &Host, to: &str, data: &[u8], size: Option<u64>, keep: Option<&str>) -> Result<(), String> {
    let (p, g, keep) = (remote_path_var(to), guard(size), keep.unwrap_or("true"));
    if data.len() > crate::bigsend::SMALL {
        let run = |s: &str, d: Option<&[u8]>, u: Option<std::time::Instant>| remote_until(h, s, d, u);
        return crate::bigsend::send(&run, &p, data, &g, keep, crate::bigsend::until());
    }
    remote(h, &format!("{p}; mkdir -p \"$(dirname \"$P\")\"; cat > \"$P.ade-tmp\" && {{ {g}; }} && {{ {keep}; }} && mv \"$P.ade-tmp\" \"$P\""), Some(data)).map(|_| ())
}

/// 这边已有的，拿来当那边那份的开头去比：比那边长就只取到那么长（最后不满一行的不要）
fn shared_start(mine: &[u8], size: u64) -> Vec<u8> {
    let m = &mine[..mine.len().min(size as usize)];
    m[..m.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)].to_vec()
}

/// 大的从那边接着取：`mine` 是这边已有的，换成那边的写法（家目录 `here` → `there`）当开头
fn fetch_big(h: &Host, f: &FileInfo, mine: &[u8], here: &str, there: &str, part: &Path) -> Result<Vec<u8>, String> {
    let run = |s: &str, d: Option<&[u8]>, u: Option<std::time::Instant>| remote_until(h, s, d, u);
    let seed = shared_start(&sync::rewrite_chunk(mine, here, there).0, f.size);
    crate::bigsend::fetch(&run, &remote_path_var(&f.path), f.size as usize, &seed, part, crate::bigsend::until())
}

/// 覆盖、合并前留一份（压缩过的），每个任务留最近 3 份：在 run/sync/backup
fn backup_script(id: &str, cli: &str) -> String {
    let src = if cli == "agy" { "T=$(mktemp); sqlite3 \"$P\" \".backup '$T'\" && gzip -c \"$T\" > \"$F\" && rm -f \"$T\"" } else { "gzip -c \"$P\" > \"$F\"" };
    format!("D=\"$HOME/.yolo/ade/run/sync/backup\"; mkdir -p \"$D\"; F=\"$D/{id}-$(date +%Y%m%d-%H%M%S).{}.gz\"; {{ {src}; }} || {{ rm -f \"$F\"; echo '备份没成' >&2; exit 6; }}; ls -t \"$D/{id}-\"* | tail -n +4 | while read -r O; do rm -f \"$O\"; done", if cli == "agy" { "db" } else { "jsonl" })
}

fn backup_a(id: &str, f: &FileInfo) -> Result<(), String> {
    let o = Command::new("/bin/bash").arg("-c").arg(backup_script(id, &f.cli)).env("P", local_path(&f.path)).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

/// 要往这个任务的会话文件里写：它的终端闲着就关掉、等它真的退干净。在干活、有后台命令、停在确认框、
/// 有没发的字、3 分钟内动过的都不关。`timers`：有会话里的定时时也关（返回它们，重开后建回来）
fn quiet(app: &Shared, id: &str, timers: bool) -> Result<Vec<yade_core::schedules::Sched>, String> {
    let mut ov = app.scanner.overview(&app.store);
    crate::merge_terminals(app, &mut ov);
    let c = ov.conversations.iter().find(|c| c.id == id);
    let Some((true, last)) = app.terminals.activity(id) else {
        return if c.is_some_and(|c| c.live) { Err("在 ADE 外面开着".into()) } else { Ok(vec![]) };
    };
    if c.is_some_and(|c| c.status == "busy" || !c.jobs.is_empty()) || ov.conversations.iter().any(|k| k.parent.as_deref() == Some(id) && k.status == "busy") {
        return Err("在干活".into());
    }
    let last = last.max(app.terminals.last_input(id).unwrap_or(0));
    if yade_core::now_ms() - last < 180_000 || app.terminals.has_draft(id) || crate::in_menu(app, id) {
        return Err("刚用过，或者在等你确认".into());
    }
    let sched = crate::schedules::in_session(app, id);
    if !sched.is_empty() && !timers {
        return Err("会话里有定时".into());
    }
    let chain = app.terminals.pid(id).map(crate::process_tree).unwrap_or_default();
    crate::mark_reaped(id);
    app.terminals.kill(id);
    for _ in 0..40 {
        if chain.iter().all(|p| !crate::process_alive(p)) {
            return Ok(sched);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    // 没退干净：不写，下一轮再看
    Err("终端还没退干净".into())
}

/// 那边调的：能不能往这个任务里写（能就先把闲着的终端关掉）
pub fn quiet_for_peer(app: &Shared, id: &str) -> String {
    match quiet(app, id, false) {
        Ok(_) => "ok".into(),
        Err(e) => e,
    }
}

/// 那边调的：这台上这个任务说过的话
pub fn keys_for_peer(app: &Shared, id: &str, other_home: &str) -> Result<String, String> {
    let home = home();
    let snap = app.store.sync_snapshot(&home).map_err(|e| e.to_string())?;
    let f = session_files(&snap, &home).remove(id).ok_or("这台上没有这个会话文件")?;
    let k = sync_talk::keys(&f.cli, &local_path(&f.path), &[&home, other_home])?;
    serde_json::to_string(&k).map_err(|e| e.to_string())
}

fn read_from(p: &Path, offset: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut v = vec![];
    f.read_to_end(&mut v).map_err(|e| e.to_string())?;
    Ok(v)
}

/// 跟那边自己导出时算的一样：大小 + 毫秒的修改时间
fn remote_sig(h: &Host, tilde: &str) -> Option<u64> {
    let out = remote(h, &format!("{}; stat -f '%z %Fm' \"$P\"", remote_path_var(tilde)), None).ok()?;
    parse_sig(&String::from_utf8_lossy(&out))
}

fn parse_sig(t: &str) -> Option<u64> {
    let (size, m) = t.trim().split_once(' ')?;
    let (sec, frac) = m.split_once('.').unwrap_or((m, "0"));
    let ms: String = format!("{frac}000").chars().take(3).collect();
    let mtime = sec.parse::<i64>().ok()? * 1000 + ms.parse::<i64>().ok()?;
    Some(size.parse::<u64>().ok()? ^ (mtime as u64).rotate_left(20))
}

/// 整份传过去，返回（这边读到哪, 那边写了多少）：读的时候可能又长了，按真读到的算。`old`：那边现在该有多大
fn push_whole(h: &Host, f: &FileInfo, to: &str, from_home: &str, to_home: &str, old: Option<u64>, keep: Option<&str>) -> Result<(u64, u64), String> {
    let src = local_path(&f.path);
    if f.cli == "agy" {
        // Gemini 的库：先做一份一致的快照，那边校验过、删掉旧的 -wal -shm 再换上；那边 agy 正开着就不换
        let tmp = dir().join("agy-snap.db");
        let _ = std::fs::remove_file(&tmp);
        snapshot_db(&src, &tmp)?;
        let data = std::fs::read(&tmp).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&tmp);
        let script = format!(
            "{}; mkdir -p \"$(dirname \"$P\")\"; lsof -t \"$P\" >/dev/null 2>&1 && {{ echo busy >&2; exit 3; }}; cat > \"$P.incoming\" && \
             [ \"$(sqlite3 \"$P.incoming\" 'PRAGMA quick_check' 2>/dev/null)\" = ok ] || {{ rm -f \"$P.incoming\"; echo bad >&2; exit 4; }}; {{ {}; }}; {{ {}; }}; \
             rm -f \"$P-wal\" \"$P-shm\"; mv \"$P.incoming\" \"$P\"; stat -f %z \"$P\"",
            remote_path_var(to),
            guard(old),
            keep.unwrap_or("true")
        );
        remote(h, &script, Some(&data))?;
        return Ok((f.size, data.len() as u64));
    }
    let bytes = std::fs::read(&src).map_err(|e| e.to_string())?;
    let (out, used) = sync::rewrite_chunk(&bytes, from_home, to_home);
    write_b(h, to, &out, old, keep)?;
    Ok((used as u64, out.len() as u64))
}

/// 整份拉回来，返回（这边写了多少, 那边读到哪）
fn pull_whole(h: &Host, f: &FileInfo, to: &str, from_home: &str, to_home: &str, before: &dyn Fn() -> Result<(), String>) -> Result<(u64, u64), String> {
    let dst = local_path(to);
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    if f.cli == "agy" {
        if busy(&dst) {
            return Err("这边的 agy 正开着这个会话".into());
        }
        let data = remote(h, &format!("{}; T=$(mktemp); sqlite3 \"$P\" \".backup '$T'\" && cat \"$T\"; rm -f \"$T\"", remote_path_var(&f.path)), None)?;
        let inc = dst.with_extension("db.incoming");
        std::fs::write(&inc, &data).map_err(|e| e.to_string())?;
        let ok = Command::new("sqlite3").arg(&inc).arg("PRAGMA quick_check").output().map(|o| String::from_utf8_lossy(&o.stdout).trim() == "ok").unwrap_or(false);
        if !ok {
            let _ = std::fs::remove_file(&inc);
            return Err("拉回来的库校验没过".into());
        }
        before()?;
        for ext in ["db-wal", "db-shm"] {
            let _ = std::fs::remove_file(dst.with_extension(ext));
        }
        std::fs::rename(&inc, &dst).map_err(|e| e.to_string())?;
        return Ok((data.len() as u64, f.size));
    }
    // 取的时候这边自己写了它（新开的会话）：不覆盖，下一轮再比
    let size = || std::fs::metadata(&dst).map_or(0, |m| m.len());
    let was = size();
    let bytes = if f.size as usize > crate::bigsend::SMALL {
        let mine = std::fs::read(&dst).unwrap_or_default();
        fetch_big(h, f, &mine, to_home, from_home, &PathBuf::from(format!("{}.ade-part", dst.display())))?
    } else {
        remote(h, &format!("{}; cat \"$P\"", remote_path_var(&f.path)), None)?
    };
    let (out, used) = sync::rewrite_chunk(&bytes, from_home, to_home);
    before()?;
    if size() != was {
        return Err("这边刚又变了，下一轮再写".into());
    }
    write_atomic(&dst, &out)?;
    Ok((out.len() as u64, used as u64))
}

fn snapshot_db(src: &Path, dst: &Path) -> Result<(), String> {
    let out = Command::new("sqlite3").arg(src).arg(format!(".backup '{}'", dst.display())).output().map_err(|e| e.to_string())?;
    if out.status.success() && dst.is_file() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

fn busy(p: &Path) -> bool {
    Command::new("lsof").arg("-t").arg(p).output().map(|o| !o.stdout.is_empty()).unwrap_or(false)
}

fn base_path(host: &str) -> PathBuf {
    dir().join(format!("base-{host}.json"))
}

fn round(handle: &tauri::AppHandle, app: &Shared, h: &Host) -> Result<Status, String> {
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let raw = remote(h, "\"$HOME/.yolo/ade/bin/ade\" sync-export", None).map_err(|e| format!("那边导出失败（那边的 ADE 开着吗？）：{e}"))?;
    let them: Export = serde_json::from_slice(&raw).map_err(|e| format!("那边给的不对（两边 ADE 版本一样吗？）：{e}"))?;
    if them.version != sync::VERSION {
        return Err(format!("两边 ADE 版本不一样（这边 {}，那边 {}），先把两台都升到最新", sync::VERSION, them.version));
    }
    let me = export(app)?;
    let mut base: Base = std::fs::read(base_path(&h.id)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let primary_here = app.store.setting("sync-primary").as_deref() != Some("remote");
    let (to_me, to_them, merged) = sync::merge(&base.snap, &me.snap, &them.snap, primary_here);
    let home = home();
    app.store.sync_apply(&to_me, &home).map_err(|e| e.to_string())?;
    let fs = sync_files(handle, app, h, &merged, &me, &them, &mut base, primary_here);
    apply_maps(&fs.local_maps, &home);
    if crate::phones::merge(&them.phones) {
        let _ = handle.emit("phones", ());
    }
    let phones = crate::phones::book();
    let phones_new = them.phones.clone().merge(&phones);
    if !to_them.is_empty() || !fs.remote_maps.is_empty() || phones_new {
        let inc = Incoming { phones, changes: to_them.clone(), maps: fs.remote_maps.clone() };
        let data = serde_json::to_vec(&inc).map_err(|e| e.to_string())?;
        remote(
            h,
            "mkdir -p \"$HOME/.yolo/ade/run/sync\" && cat > \"$HOME/.yolo/ade/run/sync/in.json\" && \"$HOME/.yolo/ade/bin/ade\" sync-apply \"$HOME/.yolo/ade/run/sync/in.json\"",
            Some(&data),
        )?;
    }
    base.snap = merged;
    std::fs::write(base_path(&h.id), serde_json::to_vec(&base).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if !to_me.is_empty() || fs.down > 0 {
        let _ = handle.emit("tasks-changed", ());
    }
    Ok(Status {
        host: h.id.clone(),
        at: yade_core::now_ms(),
        ok: true,
        err: None,
        pulled: to_me.len(),
        pushed: to_them.len(),
        files_up: fs.up,
        files_down: fs.down,
        waiting: fs.waiting,
        remote_live: them.live,
        running: false,
    })
}

// ---------- 定时 + 手动 ----------

static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static RUNNING: Mutex<()> = Mutex::new(());

/// 马上同步一次（改了任务、点了「立即同步」）
pub fn kick() {
    let (m, c) = &WAKE;
    *m.lock().unwrap() = true;
    c.notify_all();
}

pub fn peer(app: &Shared) -> Option<Host> {
    let id = app.store.setting("sync-peer").filter(|s| !s.is_empty())?;
    app.store.host(&id)
}

pub fn status(app: &Shared) -> Option<Status> {
    serde_json::from_str(&app.store.setting("sync-status")?).ok()
}

pub fn run_once(handle: &tauri::AppHandle, app: &Shared) -> Option<Status> {
    let h = peer(app)?;
    let Ok(_g) = RUNNING.try_lock() else { return status(app) };
    let st = round(handle, app, &h).unwrap_or_else(|e| {
        let prev = status(app).unwrap_or_default();
        Status { host: h.id.clone(), at: yade_core::now_ms(), ok: false, err: Some(e), remote_live: prev.remote_live, ..Default::default() }
    });
    let _ = app.store.set_setting("sync-status", &serde_json::to_string(&st).unwrap_or_default());
    let _ = handle.emit("sync-status", &st);
    Some(st)
}

pub fn start(handle: tauri::AppHandle, app: Shared) {
    std::thread::spawn(move || {
        // 开机先等一会儿，等任务都起来
        std::thread::sleep(std::time::Duration::from_secs(20));
        loop {
            let t = std::time::Instant::now();
            run_once(&handle, &app);
            let (m, c) = &WAKE;
            let g = m.lock().unwrap();
            let (mut g, _) = c.wait_timeout_while(g, std::time::Duration::from_secs(120), |woke| !*woke).unwrap();
            *g = false;
            drop(g);
            // 改动一多就会连着叫醒：两轮之间至少隔 45 秒
            if let Some(rest) = std::time::Duration::from_secs(45).checked_sub(t.elapsed()) {
                std::thread::sleep(rest);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sig_from_stat_is_the_same_as_the_exported_one() {
        let p = std::env::temp_dir().join(format!("ade-sig-{}", std::process::id()));
        std::fs::write(&p, "abc").unwrap();
        let out = Command::new("stat").args(["-f", "%z %Fm"]).arg(&p).output().unwrap();
        let home = p.parent().unwrap().to_string_lossy().trim_end_matches('/').to_string();
        let f = file_info("agy", &p, &home).unwrap();
        assert_eq!(parse_sig(&String::from_utf8_lossy(&out.stdout)), Some(sig(&f)));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn talks_without_their_own_folder_go_to_the_same_project() {
        let f = |cli: &str, path: &str| FileInfo { cli: cli.into(), path: path.into(), size: 1, mtime: 0 };
        let a = f("claude", "~/.claude/projects/-Users-me-code-shop/x.jsonl");
        let to = |task: serde_json::Value| target_path(&a, &task, "x", "/Users/me", "/Users/you.b");
        let want = "~/.claude/projects/-Users-you-b-code-shop/x.jsonl";
        assert_eq!(to(serde_json::json!({"cwd": ""})), want);
        assert_eq!(to(serde_json::json!({})), want);
        assert_eq!(to(serde_json::json!({"cwd": "~/code/shop"})), want);
        assert_eq!(to(serde_json::json!({"cwd": "/tmp/a"})), "~/.claude/projects/-tmp-a/x.jsonl");
        // 名字只是开头一样的别的用户、不在家目录下的，原样
        let b = f("claude", "~/.claude/projects/-Users-meme-app/x.jsonl");
        assert_eq!(target_path(&b, &serde_json::json!({}), "x", "/Users/me", "/Users/you"), b.path);
        let c = f("codex", "~/.codex/sessions/2026/x.jsonl");
        assert_eq!(target_path(&c, &serde_json::json!({}), "x", "/Users/me", "/Users/you"), c.path);
    }

    #[test]
    fn guard_stops_a_write_when_the_file_moved_on() {
        let p = std::env::temp_dir().join(format!("ade-guard-{}", std::process::id()));
        std::fs::write(&p, "abc").unwrap();
        let run = |n| Command::new("bash").arg("-c").arg(format!("{{ {}; }}; echo wrote", guard(n))).env("P", &p).output().unwrap().status.success();
        assert!(run(None) && run(Some(3)) && !run(Some(4)));
        let _ = std::fs::remove_file(&p);
    }
}
