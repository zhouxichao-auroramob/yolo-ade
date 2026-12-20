//! 两台 Mac 同步：这台（连得上对方的那台）每 2 分钟、或有改动时，跟设置里选的那台远程机器同步一次。
//!
//! 一轮：SSH 过去让那边的 ADE 导出快照（`ade sync-export`）→ 跟这边的快照、上次同步的基准三方合并 →
//! 这边的改动自己应用，那边的改动传过去让那边的 ADE 自己应用（`ade sync-apply`）→ 会话文件按哪边长了往哪边补。
//! 不从外面直写对方的库；对方那边正在跑的任务，不往它的会话文件里写。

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
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Incoming {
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
pub struct Status {
    pub host: String,
    pub at: i64,
    pub ok: bool,
    pub err: Option<String>,
    pub pulled: usize,
    pub pushed: usize,
    pub files_up: usize,
    pub files_down: usize,
    pub conflicts: Vec<String>,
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
    let mtime = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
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
    Ok(Export { version: sync::VERSION, home, snap, live, files })
}

pub fn export_file(app: &Shared) -> Result<String, String> {
    let e = export(app)?;
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let p = dir().join("out.json");
    std::fs::write(&p, serde_json::to_vec(&e).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(p.to_string_lossy().to_string())
}

fn apply_maps(maps: &BTreeMap<String, (String, String)>, home: &str) {
    for cli in ["codex", "agy"] {
        let mine: Vec<_> = maps.iter().filter(|(_, (c, _))| c == cli).collect();
        if mine.is_empty() {
            continue;
        }
        let mut m = read_map(cli);
        for (task, (_, p)) in mine {
            m.insert(task.clone(), p.strip_prefix("~/").map(|r| format!("{home}/{r}")).unwrap_or_else(|| p.clone()));
        }
        if let (Some(f), Ok(t)) = (mapping_file(cli), serde_json::to_string(&m)) {
            let _ = std::fs::write(f, t);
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
    let _ = std::fs::remove_file(&p);
    let _ = handle.emit("tasks-changed", ());
    Ok(n.to_string())
}

// ---------- 这边跑的：一轮同步 ----------

/// 在那台上跑一段 bash（脚本 base64 过去，路径里有中文、空格都不怕）；stdin 可以带数据
fn remote(h: &Host, script: &str, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(script);
    let mut c = Command::new("ssh");
    c.args(yade_core::models::ssh_args(h, false)).arg(format!("eval \"$(echo {b64} | base64 -d)\""));
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    if let (Some(data), Some(mut si)) = (input, child.stdin.take()) {
        si.write_all(data).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        return Err(e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh 失败").trim().to_string());
    }
    Ok(out.stdout)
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

/// 会话文件放在另一台的哪儿：Claude 按那边的 cwd 算目录名；Codex、Gemini 用同样的相对路径
fn target_path(f: &FileInfo, task: &serde_json::Value, id: &str, to_home: &str) -> String {
    if f.cli == "claude" {
        let cwd = task.get("cwd").and_then(|v| v.as_str()).unwrap_or("~");
        let full = cwd.strip_prefix("~").map(|r| format!("{to_home}{r}")).unwrap_or_else(|| cwd.to_string());
        format!("~/.claude/projects/{}/{id}.jsonl", sync::claude_dir_name(&full))
    } else {
        f.path.clone()
    }
}

struct FileSync {
    up: usize,
    down: usize,
    conflicts: Vec<String>,
    remote_maps: BTreeMap<String, (String, String)>,
    local_maps: BTreeMap<String, (String, String)>,
}

#[allow(clippy::too_many_arguments)]
fn sync_files(h: &Host, merged: &Snap, me: &Export, them: &Export, base: &mut Base) -> FileSync {
    let mut r = FileSync { up: 0, down: 0, conflicts: vec![], remote_maps: BTreeMap::new(), local_maps: BTreeMap::new() };
    let (ha, hb) = (me.home.as_str(), them.home.as_str());
    for (key, task) in &merged.items {
        let Some(id) = key.strip_prefix("task:") else { continue };
        let (a, b) = (me.files.get(id), them.files.get(id));
        let (live_a, live_b) = (me.live.iter().any(|x| x == id), them.live.iter().any(|x| x == id));
        let res: Result<(), String> = (|| {
            match (a, b) {
                (None, None) => {}
                // 只有这边有：整份传过去
                (Some(a), None) if !live_b => {
                    let to = target_path(a, task, id, hb);
                    let size = push_whole(h, a, &to, ha, hb)?;
                    base.files.insert(id.into(), (if a.cli == "agy" { sig(a) } else { a.size }, size));
                    if a.cli != "claude" {
                        r.remote_maps.insert(id.into(), (a.cli.clone(), to));
                    }
                    r.up += 1;
                }
                (None, Some(b)) if !live_a => {
                    let to = target_path(b, task, id, ha);
                    let size = pull_whole(h, b, &to, hb, ha)?;
                    base.files.insert(id.into(), (size, if b.cli == "agy" { sig(b) } else { b.size }));
                    if b.cli != "claude" {
                        r.local_maps.insert(id.into(), (b.cli.clone(), to));
                    }
                    r.down += 1;
                }
                (Some(a), Some(b)) if a.cli == "agy" => {
                    let (sa, sb) = (sig(a), sig(b));
                    match base.files.get(id).copied() {
                        None => {
                            base.files.insert(id.into(), (sa, sb));
                        }
                        Some((ba, bb)) => {
                            let (ca, cb) = (sa != ba, sb != bb);
                            if ca && cb {
                                r.conflicts.push(id.into());
                            } else if ca && !live_b {
                                push_whole(h, a, &b.path, ha, hb)?;
                                base.files.insert(id.into(), (sa, remote_sig(h, &b.path).unwrap_or(sb)));
                                r.up += 1;
                            } else if cb && !live_a {
                                pull_whole(h, b, &a.path, hb, ha)?;
                                let now = file_info("agy", &local_path(&a.path), ha).map(|f| sig(&f)).unwrap_or(sa);
                                base.files.insert(id.into(), (now, sb));
                                r.down += 1;
                            }
                        }
                    }
                }
                (Some(a), Some(b)) => match base.files.get(id).copied() {
                    // 第一次：两边都有（之前拷过一次）。这边比那边新（拷过去以后这边又聊了）就整份传过去；
                    // 否则当成一样，记下长度，以后按长了多少补
                    None => {
                        if a.mtime > b.mtime + 5_000 && !live_b {
                            let size = push_whole(h, a, &b.path, ha, hb)?;
                            base.files.insert(id.into(), (a.size, size));
                            r.up += 1;
                        } else {
                            base.files.insert(id.into(), (a.size, b.size));
                        }
                    }
                    Some((ba, bb)) => {
                        let (ga, gb) = (a.size != ba, b.size != bb);
                        if ga && gb {
                            r.conflicts.push(id.into());
                        } else if ga && !live_b {
                            if a.size < ba {
                                // 这边变短了（/compact 之类重写了）：整份重传
                                let size = push_whole(h, a, &b.path, ha, hb)?;
                                base.files.insert(id.into(), (a.size, size));
                            } else {
                                let bytes = read_from(&local_path(&a.path), ba)?;
                                let (out, used) = sync::rewrite_chunk(&bytes, ha, hb);
                                if used > 0 {
                                    remote(h, &format!("{}; cat >> \"$P\"", remote_path_var(&b.path)), Some(&out))?;
                                    base.files.insert(id.into(), (ba + used as u64, bb + out.len() as u64));
                                    r.up += 1;
                                }
                            }
                        } else if gb && !live_a {
                            if b.size < bb {
                                let size = pull_whole(h, b, &a.path, hb, ha)?;
                                base.files.insert(id.into(), (size, b.size));
                            } else {
                                let bytes = remote(h, &format!("{}; tail -c +{} \"$P\"", remote_path_var(&b.path), bb + 1), None)?;
                                let (out, used) = sync::rewrite_chunk(&bytes, hb, ha);
                                if used > 0 {
                                    std::fs::OpenOptions::new().append(true).open(local_path(&a.path)).and_then(|mut f| f.write_all(&out)).map_err(|e| e.to_string())?;
                                    base.files.insert(id.into(), (ba + out.len() as u64, bb + used as u64));
                                    r.down += 1;
                                }
                            }
                        }
                    }
                },
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = res {
            eprintln!("同步会话 {id} 失败：{e}");
        }
    }
    r
}

fn read_from(p: &Path, offset: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut v = vec![];
    f.read_to_end(&mut v).map_err(|e| e.to_string())?;
    Ok(v)
}

fn remote_sig(h: &Host, tilde: &str) -> Option<u64> {
    let out = remote(h, &format!("{}; stat -f '%z %m' \"$P\"", remote_path_var(tilde)), None).ok()?;
    let t = String::from_utf8_lossy(&out);
    let mut it = t.split_whitespace();
    let (size, m): (u64, i64) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    Some(size ^ ((m * 1000) as u64).rotate_left(20))
}

/// 整份传过去，返回那边的大小（jsonl 改写后长度会变）
fn push_whole(h: &Host, f: &FileInfo, to: &str, from_home: &str, to_home: &str) -> Result<u64, String> {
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
             [ \"$(sqlite3 \"$P.incoming\" 'PRAGMA quick_check' 2>/dev/null)\" = ok ] || {{ rm -f \"$P.incoming\"; echo bad >&2; exit 4; }}; \
             rm -f \"$P-wal\" \"$P-shm\"; mv \"$P.incoming\" \"$P\"; stat -f %z \"$P\"",
            remote_path_var(to)
        );
        let out = remote(h, &script, Some(&data))?;
        return Ok(String::from_utf8_lossy(&out).trim().parse().unwrap_or(data.len() as u64));
    }
    let bytes = std::fs::read(&src).map_err(|e| e.to_string())?;
    let (out, _) = sync::rewrite_chunk(&bytes, from_home, to_home);
    remote(h, &format!("{}; mkdir -p \"$(dirname \"$P\")\"; cat > \"$P.ade-tmp\" && mv \"$P.ade-tmp\" \"$P\"", remote_path_var(to)), Some(&out))?;
    Ok(out.len() as u64)
}

/// 整份拉回来，返回这边的大小
fn pull_whole(h: &Host, f: &FileInfo, to: &str, from_home: &str, to_home: &str) -> Result<u64, String> {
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
        for ext in ["db-wal", "db-shm"] {
            let _ = std::fs::remove_file(dst.with_extension(ext));
        }
        std::fs::rename(&inc, &dst).map_err(|e| e.to_string())?;
        return Ok(data.len() as u64);
    }
    let bytes = remote(h, &format!("{}; cat \"$P\"", remote_path_var(&f.path)), None)?;
    let (out, _) = sync::rewrite_chunk(&bytes, from_home, to_home);
    let tmp = dst.with_extension("jsonl.ade-tmp");
    std::fs::write(&tmp, &out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
    Ok(out.len() as u64)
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
    let fs = sync_files(h, &merged, &me, &them, &mut base);
    apply_maps(&fs.local_maps, &home);
    if !to_them.is_empty() || !fs.remote_maps.is_empty() {
        let inc = Incoming { changes: to_them.clone(), maps: fs.remote_maps.clone() };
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
        conflicts: fs.conflicts,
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
