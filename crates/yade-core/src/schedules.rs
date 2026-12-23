//! 定时任务：系统 crontab、launchd、Claude 会话里的（CronCreate / ScheduleWakeup）和写进项目的（.claude/scheduled_tasks.json），
//! 并从对话记录里找出每条是哪个任务装的。
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 停用的 crontab 行前面加的记号
const OFF: &str = "#ADE-OFF ";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Sched {
    /// cron:<行> / launchd:<Label> / claude:<任务>:<编号> / file:<文件>:<编号>
    pub id: String,
    /// cron / launchd / claude / wake / file
    pub kind: String,
    /// 做什么：上面那行注释、脚本名、交给 Claude 的话
    pub what: String,
    /// 原命令或者整段话（鼠标放上去看）
    pub detail: String,
    /// 五段的 cron 写法，或者 @daily 这类
    pub cron: Option<String>,
    /// 隔多少秒一次
    pub every: Option<i64>,
    /// launchd 的日历：每项是 {Minute, Hour, Day, Weekday, Month}
    pub calendar: Vec<Value>,
    /// 只跑一次的：几点（毫秒）
    pub once_at: Option<i64>,
    /// 哪个任务装的
    pub task: Option<String>,
    /// 那个对话叫什么（直接在终端里开的，ADE 里没有这个任务，只能写名字）
    #[serde(default)]
    pub from: Option<String>,
    pub on: bool,
    /// 上次退出码（launchd 有）
    pub last_exit: Option<i64>,
    pub created: Option<i64>,
}

// ---------- 从对话记录里找 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct FileScan {
    title: Option<String>,
    len: u64,
    /// 装过的：路径或 Label → 最后一次装的时间
    installs: BTreeMap<String, i64>,
    /// 会话里的定时：编号 → 内容
    crons: BTreeMap<String, Sched>,
    /// 发出去还没看到结果的 CronCreate
    pending: BTreeMap<String, Value>,
    wake: Option<Sched>,
}

/// 扫过的记录（只存路径、Label 和定时的内容，不存命令全文）
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Index {
    files: HashMap<String, FileScan>,
}

fn has(line: &[u8], needle: &str) -> bool {
    memchr::memmem::find(line, needle.as_bytes()).is_some()
}

/// 这条命令是不是在装定时（光看一眼的 crontab -l、launchctl list 不算）
fn installs(cmd: &str) -> bool {
    let mut words = cmd.split(|c: char| c.is_whitespace() || ";|&()".contains(c)).filter(|w| !w.is_empty()).peekable();
    while let Some(w) = words.next() {
        let next = words.peek().copied().unwrap_or("");
        let name = w.rsplit('/').next().unwrap_or(w);
        if (name == "crontab" && (next == "-" || (!next.is_empty() && !next.starts_with('-') && !next.starts_with(['2', '>', '"', '\''])))) || (name == "launchctl" && matches!(next, "load" | "bootstrap" | "enable" | "submit")) {
            return true;
        }
    }
    false
}

/// 命令里提到的路径（~ 和 $HOME 换成真的），plist 另外记下 Label
fn paths_in(text: &str, home: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .split(|c: char| c.is_whitespace() || "\"'`;|&()<>=,:{}[]\\".contains(c))
        .filter_map(|w| {
            let p = if let Some(r) = w.strip_prefix("~/") { format!("{home}/{r}") } else if let Some(r) = w.strip_prefix("$HOME/") { format!("{home}/{r}") } else { w.to_string() };
            (p.starts_with(&format!("{home}/")) && p.len() > home.len() + 3).then_some(p)
        })
        .collect();
    let labels: Vec<String> = text
        .split(|c: char| c.is_whitespace() || "\"'`;|&()<>=,/".contains(c))
        .filter_map(|w| w.strip_suffix(".plist").filter(|l| l.contains('.')).map(str::to_string))
        .collect();
    out.extend(labels);
    out
}

fn ts(v: &Value) -> i64 {
    v.get("timestamp").and_then(Value::as_str).and_then(crate::transcript::parse_rfc3339_ms).unwrap_or(0)
}

fn first_line(s: &str, n: usize) -> String {
    crate::transcript::shorten(s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(""), n)
}

impl FileScan {
    fn scan(&mut self, task: &str, path: &Path) {
        let home = crate::home().to_string_lossy().to_string();
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len < self.len {
            *self = FileScan::default();
        }
        if len == self.len {
            return;
        }
        let Ok(mut f) = std::fs::File::open(path) else { return };
        if f.seek(SeekFrom::Start(self.len)).is_err() {
            return;
        }
        let mut r = BufReader::with_capacity(1 << 20, f.take(len - self.len));
        let mut buf = Vec::with_capacity(1 << 16);
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                // 最后半行还没写完：留到下次
                Ok(n) if n > 0 && buf.ends_with(b"\n") => {
                    self.len += n as u64;
                    self.line(task, &buf, &home);
                }
                _ => break,
            }
        }
    }

    fn tool(&mut self, task: &str, name: &str, id: &str, input: &Value, at: i64, home: &str) {
        let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
        match name {
            "CronCreate" => {
                self.pending.insert(id.to_string(), input.clone());
            }
            "CronDelete" => {
                self.crons.remove(text("id"));
            }
            "ScheduleWakeup" => {
                let secs = input.get("delaySeconds").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                self.wake = (input.get("stop").and_then(Value::as_bool) != Some(true) && secs > 0).then(|| Sched {
                    id: format!("wake:{task}"),
                    kind: "wake".into(),
                    what: first_line(if text("reason").is_empty() { text("prompt") } else { text("reason") }, 80),
                    detail: text("prompt").to_string(),
                    once_at: Some(at + secs.clamp(60, 3600) * 1000),
                    task: Some(task.into()),
                    on: true,
                    created: Some(at),
                    ..Default::default()
                });
            }
            // 直接把 plist 写进 LaunchAgents 的也算装
            "Write" | "Edit" if text("file_path").contains("/LaunchAgents/") => {
                for p in paths_in(text("file_path"), home) {
                    self.installs.insert(p, at);
                }
            }
            _ => {
                let cmd = match input {
                    Value::String(s) => s.clone(),
                    v => v.get("command").or_else(|| v.get("cmd")).map(|c| c.as_str().map(str::to_string).unwrap_or_else(|| c.to_string())).unwrap_or_default(),
                };
                if installs(&cmd) {
                    for p in paths_in(&cmd, home) {
                        self.installs.insert(p, at);
                    }
                }
            }
        }
    }

    fn line(&mut self, task: &str, raw: &[u8], home: &str) {
        let waiting = !self.pending.is_empty() && has(raw, "tool_result");
        if !waiting && !["crontab", "launchctl", "LaunchAgents", "CronCreate", "CronDelete", "ScheduleWakeup", "ai-title", "custom-title"].iter().any(|n| has(raw, n)) {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(raw) else { return };
        // 自己起的名字压过 AI 起的
        match v.get("type").and_then(Value::as_str) {
            Some("custom-title") => self.title = v.get("customTitle").and_then(Value::as_str).map(|t| format!("={t}")),
            Some("ai-title") if !self.title.as_ref().is_some_and(|t| t.starts_with('=')) => self.title = v.get("aiTitle").and_then(Value::as_str).map(str::to_string),
            _ => {}
        }
        let at = ts(&v);
        // Claude：message.content 里的 tool_use / tool_result
        for b in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
            let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("");
            match s("type") {
                "tool_use" => self.tool(task, s("name"), s("id"), b.get("input").unwrap_or(&Value::Null), at, home),
                "tool_result" => {
                    let Some(input) = self.pending.remove(s("tool_use_id")) else { continue };
                    let r = v.get("toolUseResult").cloned().unwrap_or(Value::Null);
                    let said = b.get("content").map(|c| c.to_string()).unwrap_or_default();
                    // 「Scheduled recurring job 0b20f650 (…)」
                    let id = r.get("id").and_then(Value::as_str).map(str::to_string).or_else(|| said.split_once(" job ").and_then(|(_, x)| x.split([' ', '.', '(']).next().map(str::to_string)));
                    let Some(id) = id.filter(|x| !x.is_empty()) else { continue };
                    let prompt = input.get("prompt").and_then(Value::as_str).unwrap_or("");
                    let once = input.get("recurring").and_then(Value::as_bool) == Some(false);
                    self.crons.insert(
                        id.clone(),
                        Sched {
                            id: format!("claude:{task}:{id}"),
                            kind: "claude".into(),
                            what: first_line(prompt, 80),
                            detail: prompt.to_string(),
                            cron: input.get("cron").and_then(Value::as_str).map(str::to_string),
                            once_at: once.then(|| r.get("nextFireAt").and_then(Value::as_f64).map(|x| x as i64)).flatten(),
                            task: Some(task.into()),
                            on: true,
                            created: Some(at),
                            ..Default::default()
                        },
                    );
                }
                _ => {}
            }
        }
        // Codex：payload 里的 function_call（arguments 是一段 JSON 字）/ custom_tool_call
        if let Some(p) = v.get("payload").filter(|p| matches!(p.get("type").and_then(Value::as_str), Some("function_call" | "custom_tool_call" | "local_shell_call"))) {
            let raw = p.get("arguments").or_else(|| p.get("input")).and_then(Value::as_str).unwrap_or("");
            let input = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()));
            self.tool(task, "shell", "", &input, at, home);
        }
    }
}

impl Index {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self, path: &Path) {
        if let Ok(b) = serde_json::to_vec(self) {
            let _ = write_atomic(path, &b);
        }
    }

    /// 接着上次的地方往下扫；文件变小了（重写过）就从头扫
    pub fn scan(&mut self, task: &str, path: &Path) {
        self.files.entry(task.to_string()).or_default().scan(task, path);
    }

    /// 一批一起扫，分 4 路（第一次有几个 GB 要看）
    pub fn scan_many(&mut self, mut list: Vec<(String, PathBuf)>) {
        // 大的先来，免得最后剩一个大的在等
        list.sort_by_key(|(_, p)| std::cmp::Reverse(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let old = std::sync::Mutex::new(std::mem::take(&mut self.files));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while let Some((task, path)) = list.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let mut one = old.lock().unwrap().get(task).cloned().unwrap_or_default();
                        one.scan(task, path);
                        old.lock().unwrap().insert(task.clone(), one);
                    }
                });
            }
        });
        self.files = old.into_inner().unwrap();
    }

    /// 谁装的：装过同一个路径 / Label 的任务里最近的那个
    fn owner(&self, keys: &[String]) -> Option<String> {
        self.files.iter().flat_map(|(t, f)| keys.iter().filter_map(move |k| f.installs.get(k).map(|at| (*at, t)))).max().map(|(_, t)| t.clone())
    }

    /// 会话里的定时。`since`：这个任务的 Claude 眼下这次是几点起来的（没开着是 None：定时跟着进程走，也就不跑）
    pub fn in_sessions(&self, now: i64, open: impl Fn(&str) -> bool) -> Vec<Sched> {
        let mut out = vec![];
        for (task, f) in &self.files {
            if !open(task) {
                continue;
            }
            // 7 天到期；只跑一次的过点就没了
            out.extend(f.crons.values().filter(|s| s.created.is_none_or(|c| now - c < 7 * 86_400_000) && s.once_at.is_none_or(|t| t > now)).cloned());
            out.extend(f.wake.iter().filter(|s| s.once_at.is_some_and(|t| t > now)).cloned());
        }
        out
    }
}

// ---------- 系统里的 ----------

fn run(bin: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(bin).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).to_string()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

fn crontab() -> Result<String, String> {
    match run("/usr/bin/crontab", &["-l"]) {
        Err(e) if e.contains("no crontab") => Ok(String::new()),
        r => r,
    }
}

/// 一行 crontab 拆成（什么时候，命令）；变量、注释不是
fn split_cron(line: &str) -> Option<(String, String)> {
    let l = line.trim();
    if l.is_empty() || l.starts_with('#') {
        return None;
    }
    let n = if l.starts_with('@') { 1 } else { 5 };
    let mut rest = l;
    let mut when = vec![];
    for _ in 0..n {
        let (a, b) = rest.split_once(char::is_whitespace)?;
        when.push(a);
        rest = b.trim_start();
    }
    let ok = n == 1 || when.iter().all(|w| w.chars().all(|c| c.is_ascii_alphanumeric() || "*/,-".contains(c)));
    (ok && !rest.is_empty()).then(|| (when.join(" "), rest.to_string()))
}

/// 名字：命令里最后一个像脚本的文件名，没有就用命令开头
fn script_name(cmd: &str) -> String {
    let home = crate::home().to_string_lossy().to_string();
    let script = |p: &&String| [".sh", ".py", ".js", ".mjs", ".ts", ".rb"].iter().any(|x| p.ends_with(x));
    paths_in(cmd, &home).iter().find(script).and_then(|p| p.rsplit('/').next().map(str::to_string)).unwrap_or_else(|| first_line(cmd, 80))
}

pub fn parse_crontab(text: &str, ix: &Index) -> Vec<Sched> {
    let home = crate::home().to_string_lossy().to_string();
    let mut out = vec![];
    let mut note: Option<String> = None;
    for line in text.lines() {
        let (on, body) = line.strip_prefix(OFF).map_or((true, line), |b| (false, b));
        let Some((cron, cmd)) = split_cron(body) else {
            note = line.trim().strip_prefix('#').map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            continue;
        };
        out.push(Sched {
            id: format!("cron:{body}"),
            kind: "cron".into(),
            what: note.take().unwrap_or_else(|| script_name(&cmd)),
            task: ix.owner(&paths_in(&cmd, &home)),
            detail: cmd,
            cron: Some(cron),
            on,
            ..Default::default()
        });
    }
    out
}

fn agents_dir() -> PathBuf {
    crate::home().join("Library/LaunchAgents")
}

fn gui() -> String {
    // SAFETY：getuid 没有前提条件，也不会失败
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchd(ix: &Index) -> Vec<Sched> {
    let home = crate::home().to_string_lossy().to_string();
    let loaded: HashMap<String, Option<i64>> = run("/bin/launchctl", &["list"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            (c.len() == 3).then(|| (c[2].to_string(), c[1].parse().ok()))
        })
        .collect();
    let mut out = vec![];
    for f in std::fs::read_dir(agents_dir()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "plist")) {
        // 先看有没有定时那两项，省得每个都起一个 plutil（二进制的 plist 里键名也是明文）
        if !std::fs::read(&f).is_ok_and(|b| has(&b, "StartInterval") || has(&b, "StartCalendarInterval")) {
            continue;
        }
        let Some(v) = run("/usr/bin/plutil", &["-convert", "json", "-o", "-", &f.to_string_lossy()]).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { continue };
        let Some(label) = v["Label"].as_str().map(str::to_string) else { continue };
        let args: Vec<&str> = v["ProgramArguments"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let cmd = if args.is_empty() { v["Program"].as_str().unwrap_or("").to_string() } else { args.join(" ") };
        let calendar = match &v["StartCalendarInterval"] {
            Value::Array(a) => a.clone(),
            o @ Value::Object(_) => vec![o.clone()],
            _ => vec![],
        };
        // 认它是谁装的：plist 本身、Label、它跑的脚本
        let keys: Vec<String> = [f.to_string_lossy().to_string(), label.clone()].into_iter().chain(paths_in(&cmd, &home)).collect();
        out.push(Sched {
            id: format!("launchd:{label}"),
            kind: "launchd".into(),
            what: label.clone(),
            task: ix.owner(&keys),
            detail: cmd,
            every: v["StartInterval"].as_i64(),
            calendar,
            on: loaded.contains_key(&label),
            last_exit: loaded.get(&label).copied().flatten(),
            ..Default::default()
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn sched_file(dir: &str) -> PathBuf {
    Path::new(dir).join(".claude/scheduled_tasks.json")
}

/// 写进项目里的（Claude 的 durable 定时）
fn in_files(dirs: &[String]) -> Vec<Sched> {
    let mut out = vec![];
    for d in dirs {
        let p = sched_file(d);
        let Some(v) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        for t in v["tasks"].as_array().into_iter().flatten() {
            let Some(id) = t["id"].as_str() else { continue };
            let prompt = t["prompt"].as_str().unwrap_or("");
            out.push(Sched {
                id: format!("file:{id}:{d}"),
                kind: "file".into(),
                what: first_line(prompt, 80),
                detail: prompt.into(),
                cron: t["cron"].as_str().map(str::to_string),
                on: true,
                created: t["createdAt"].as_i64(),
                ..Default::default()
            });
        }
    }
    out
}

/// 全部定时。`dirs` 是各项目和任务的目录
/// 同一个任务里话和时间都一样的会话定时并成一条：重启后 agent 常会照原样再建一个。
/// 编号用 + 连着，取消时一起取消；显示最新那条
fn same_once(list: Vec<Sched>) -> Vec<Sched> {
    let mut out: Vec<Sched> = vec![];
    for s in list {
        let same = (s.kind == "claude").then(|| out.iter().position(|o| o.kind == s.kind && o.task == s.task && o.detail == s.detail && o.cron == s.cron && o.once_at == s.once_at)).flatten();
        let Some(i) = same else {
            out.push(s);
            continue;
        };
        let id = format!("{}+{}", out[i].id, s.id.rsplit(':').next().unwrap_or(""));
        if s.created > out[i].created {
            out[i] = s;
        }
        out[i].id = id;
    }
    out
}

pub fn all(ix: &Index, dirs: &[String], now: i64, open: impl Fn(&str) -> bool) -> Vec<Sched> {
    let mut files = in_files(dirs);
    let mut live = same_once(ix.in_sessions(now, open));
    // 写进文件的，对话里也有一份：并成一条，留文件那条（删得掉），记上是谁建的
    for f in files.iter_mut() {
        let id = f.id.split(':').nth(1).unwrap_or("").to_string();
        f.task = ix.files.iter().find(|(_, s)| s.crons.contains_key(&id)).map(|(t, _)| t.clone());
        live.retain(|s| !s.id.rsplit(':').next().unwrap_or("").split('+').any(|x| x == id));
    }
    let mut out = live;
    out.extend(files);
    out.extend(parse_crontab(&crontab().unwrap_or_default(), ix));
    out.extend(launchd(ix));
    for s in out.iter_mut() {
        s.from = s.task.as_ref().and_then(|t| ix.files.get(t)?.title.as_ref()).map(|t| t.trim_start_matches('=').to_string());
    }
    out
}

// ---------- 改 ----------

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// 改 crontab：先读、改、备份，写之前再读一次，中间被别人动过就不写
fn edit_crontab(backup: &Path, f: impl Fn(&str) -> Result<String, String>) -> Result<(), String> {
    let old = crontab()?;
    let new = f(&old)?;
    write_atomic(&backup.join(format!("crontab-{}", crate::now_ms())), old.as_bytes()).map_err(|e| e.to_string())?;
    if crontab()? != old {
        return Err("crontab 刚被别的程序改了，再点一次".into());
    }
    let mut c = Command::new("/usr/bin/crontab").arg("-").stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    c.stdin.take().ok_or("写不进 crontab")?.write_all(new.as_bytes()).map_err(|e| e.to_string())?;
    let o = c.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!("crontab 没改成：{}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(())
}

pub fn toggle_line(text: &str, body: &str, on: bool) -> Result<String, String> {
    let from = if on { format!("{OFF}{body}") } else { body.to_string() };
    let to = if on { body.to_string() } else { format!("{OFF}{body}") };
    swap_line(text, &from, Some(&to))
}

fn swap_line(text: &str, from: &str, to: Option<&str>) -> Result<String, String> {
    let mut lines: Vec<&str> = text.lines().collect();
    let i = lines.iter().position(|l| *l == from).ok_or("crontab 里已经没有这一行了")?;
    match to {
        Some(t) => lines[i] = t,
        None => {
            lines.remove(i);
        }
    }
    Ok(lines.iter().map(|l| format!("{l}\n")).collect())
}

fn plist_of(label: &str) -> Result<PathBuf, String> {
    // 文件名多半就是 Label；不是就挨个看
    let direct = agents_dir().join(format!("{label}.plist"));
    if direct.exists() {
        return Ok(direct);
    }
    std::fs::read_dir(agents_dir())
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "plist"))
        .find(|p| run("/usr/bin/plutil", &["-extract", "Label", "raw", "-o", "-", &p.to_string_lossy()]).is_ok_and(|l| l.trim() == label))
        .ok_or_else(|| "找不到它的 plist 文件".into())
}

fn launchd_set(label: &str, on: bool) -> Result<(), String> {
    let target = format!("{}/{label}", gui());
    if on {
        let p = plist_of(label)?;
        run("/bin/launchctl", &["enable", &target])?;
        return run("/bin/launchctl", &["bootstrap", &gui(), &p.to_string_lossy()]).map(|_| ());
    }
    // 没在跑的 bootout 会报错，不要紧；disable 是为了重启电脑后也不再跑
    let _ = run("/bin/launchctl", &["bootout", &target]);
    run("/bin/launchctl", &["disable", &target]).map(|_| ())
}

/// 开 / 停
pub fn set_on(id: &str, on: bool, backup: &Path) -> Result<(), String> {
    match id.split_once(':') {
        Some(("cron", body)) => edit_crontab(backup, |t| toggle_line(t, body, on)),
        Some(("launchd", label)) => launchd_set(label, on),
        _ => Err("这种定时只能取消".into()),
    }
}

/// 删掉；返回撤销要用的东西
pub fn delete(id: &str, on: bool, backup: &Path) -> Result<Value, String> {
    match id.split_once(':') {
        Some(("cron", body)) => {
            let line = if on { body.to_string() } else { format!("{OFF}{body}") };
            edit_crontab(backup, |t| swap_line(t, &line, None))?;
            Ok(serde_json::json!({"kind": "cron", "line": line}))
        }
        Some(("launchd", label)) => {
            let p = plist_of(label)?;
            let _ = run("/bin/launchctl", &["bootout", &format!("{}/{label}", gui())]);
            std::fs::create_dir_all(backup).map_err(|e| e.to_string())?;
            let to = backup.join(format!("{}-{}", crate::now_ms(), p.file_name().unwrap_or_default().to_string_lossy()));
            std::fs::rename(&p, &to).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({"kind": "launchd", "from": to, "to": p, "on": on, "label": label}))
        }
        Some(("file", rest)) => {
            let (tid, dir) = rest.split_once(':').ok_or("编号不对")?;
            let p = sched_file(dir);
            let mut v: Value = serde_json::from_slice(&std::fs::read(&p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let list = v["tasks"].as_array_mut().ok_or("文件里没有定时")?;
            let i = list.iter().position(|t| t["id"] == tid).ok_or("已经没有这一条了")?;
            let gone = list.remove(i);
            write_atomic(&p, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({"kind": "file", "path": p, "task": gone}))
        }
        _ => Err("这种定时要让任务自己取消".into()),
    }
}

/// 撤销刚才的删除
pub fn undo(u: &Value, backup: &Path) -> Result<(), String> {
    let s = |k: &str| u[k].as_str().unwrap_or("");
    match s("kind") {
        "cron" => edit_crontab(backup, |t| Ok(format!("{t}{}{}\n", if t.is_empty() || t.ends_with('\n') { "" } else { "\n" }, s("line")))),
        "launchd" => {
            // 只搬回自己备份的那份
            if !Path::new(s("from")).starts_with(backup) || Path::new(s("to")).parent() != Some(&agents_dir()) {
                return Err("撤销不了".into());
            }
            std::fs::rename(s("from"), s("to")).map_err(|e| e.to_string())?;
            if u["on"] == true { launchd_set(s("label"), true) } else { Ok(()) }
        }
        "file" => {
            let p = PathBuf::from(s("path"));
            if !p.ends_with(".claude/scheduled_tasks.json") {
                return Err("撤销不了".into());
            }
            let mut v: Value = serde_json::from_slice(&std::fs::read(&p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            v["tasks"].as_array_mut().ok_or("文件里没有定时")?.push(u["task"].clone());
            write_atomic(&p, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())
        }
        _ => Err("撤销不了".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_installing_from_looking() {
        assert!(installs("crontab -l | grep -v x | crontab - && crontab -l"));
        assert!(installs("(crontab -l; echo '0 10 * * * /a/b.sh') | crontab -"));
        assert!(installs("crontab /tmp/new.cron"));
        assert!(installs("launchctl bootstrap gui/501 ~/Library/LaunchAgents/a.b.plist"));
        assert!(!installs("crontab -l 2>/dev/null | grep unsign"));
        assert!(!installs("crontab -l; launchctl list | grep x"));
        assert!(!installs("grep -n \"crontab\" a.py"));
    }

    #[test]
    fn crontab_lines_toggle_and_come_back() {
        let t = "PATH=/usr/bin\n# 每天留 400\n0 10 * * * /bin/bash /x/a.sh\n@daily /x/b\n";
        let l = parse_crontab(t, &Index::default());
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].what.as_str(), l[0].cron.as_deref(), l[0].on), ("每天留 400", Some("0 10 * * *"), true));
        assert_eq!(l[1].cron.as_deref(), Some("@daily"));
        let body = l[0].id.strip_prefix("cron:").unwrap();
        let off = toggle_line(t, body, false).unwrap();
        let o = parse_crontab(&off, &Index::default());
        assert_eq!((o.len(), o[0].on, &o[0].id), (2, false, &l[0].id));
        assert_eq!(o[0].what, "每天留 400");
        assert_eq!(toggle_line(&off, body, true).unwrap(), t);
        assert!(toggle_line(t, "没有这行", false).is_err());
    }

    #[test]
    fn finds_who_made_it_and_what_is_still_on() {
        let home = crate::home().to_string_lossy().to_string();
        let p = std::env::temp_dir().join(format!("yade-sched-{}.jsonl", std::process::id()));
        let use_ = |name: &str, id: &str, input: Value| serde_json::json!({"type":"assistant","timestamp":"2026-12-22T08:00:00Z","message":{"content":[{"type":"tool_use","name":name,"id":id,"input":input}]}}).to_string();
        let done = |id: &str, job: &str| serde_json::json!({"type":"user","timestamp":"2026-12-22T08:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":format!("Scheduled recurring job {job} (Every hour). Next run")}]}}).to_string();
        let mut lines = vec![
            r#"{"type":"ai-title","aiTitle":"解约"}"#.to_string(),
            use_("Bash", "a", serde_json::json!({"command": "(crontab -l; echo '0 10 * * * /bin/bash ~/w/daily.sh') | crontab -"})),
            use_("CronCreate", "b", serde_json::json!({"cron":"7 * * * *","prompt":"汇报进度","recurring":true})),
            done("b", "cba05932"),
            use_("CronCreate", "c", serde_json::json!({"cron":"9 * * * *","prompt":"别的","recurring":true})),
            done("c", "deadbeef"),
        ];
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let mut ix = Index::default();
        ix.scan("t1", &p);
        let cron = parse_crontab(&format!("0 10 * * * /bin/bash {home}/w/daily.sh\n5 5 * * * {home}/other.sh\n"), &ix);
        assert_eq!((cron[0].task.as_deref(), cron[1].task.as_deref()), (Some("t1"), None));
        let now = crate::transcript::parse_rfc3339_ms("2026-12-22T09:00:00Z").unwrap();
        assert_eq!(ix.in_sessions(now, |_| true).len(), 2);
        assert_eq!(ix.files["t1"].title.as_deref(), Some("解约"));
        assert!(ix.in_sessions(now, |_| false).is_empty());
        assert!(ix.in_sessions(now + 8 * 86_400_000, |_| true).is_empty());
        // 接着扫：后面取消了一条
        lines.push(use_("CronDelete", "d", serde_json::json!({"id":"deadbeef"})));
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        ix.scan("t1", &p);
        let left = ix.in_sessions(now, |_| true);
        assert_eq!((left.len(), left[0].what.as_str(), left[0].id.as_str()), (1, "汇报进度", "claude:t1:cba05932"));
        let _ = std::fs::remove_file(&p);
    }

    /// 真机上量一下：cargo test -p yade-core real_scan -- --ignored --nocapture（只读，不改任何定时）
    #[test]
    #[ignore]
    fn real_scan() {
        let t0 = std::time::Instant::now();
        let mut ix = Index::default();
        let (mut n, mut bytes) = (0, 0);
        let mut list = vec![];
        for d in std::fs::read_dir(crate::home().join(".claude/projects")).unwrap().flatten().filter(|d| !d.path().to_string_lossy().contains("observer")) {
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")) {
                bytes += f.metadata().map(|m| m.len()).unwrap_or(0);
                n += 1;
                list.push((f.file_stem().unwrap().to_string_lossy().to_string(), f));
            }
        }
        ix.scan_many(list);
        println!("{n} 个记录 {} MB，{:?}", bytes >> 20, t0.elapsed());
        for s in all(&ix, &[], crate::now_ms(), |_| true) {
            println!("{} | {} | {:?} {:?} {:?} | on={} exit={:?} | 任务 {:?}", s.kind, s.what, s.cron, s.every, s.calendar, s.on, s.last_exit, s.task.map(|t| (t[..8].to_string(), s.from)));
        }
    }

    /// 真的改一遍再还原：自己加一条永远不会到点的，停、开、删、撤销，最后 crontab 要和原来一字不差
    #[test]
    #[ignore]
    fn real_change() {
        let bk = std::env::temp_dir().join(format!("yade-sched-bk-{}", std::process::id()));
        let before = crontab().unwrap();
        let body = "0 0 31 2 * /usr/bin/true ade-self-test";
        let id = format!("cron:{body}");
        let state = || parse_crontab(&crontab().unwrap(), &Index::default()).into_iter().find(|s| s.id == id).map(|s| s.on);
        undo(&serde_json::json!({"kind": "cron", "line": body}), &bk).unwrap();
        assert_eq!(state(), Some(true));
        set_on(&id, false, &bk).unwrap();
        assert_eq!(state(), Some(false));
        set_on(&id, true, &bk).unwrap();
        let u = delete(&id, true, &bk).unwrap();
        assert_eq!(state(), None);
        undo(&u, &bk).unwrap();
        assert_eq!(state(), Some(true));
        delete(&id, true, &bk).unwrap();
        assert_eq!(crontab().unwrap(), before);

        let label = "dev.yolo-ade.selftest";
        let p = agents_dir().join(format!("{label}.plist"));
        std::fs::write(&p, format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array><string>/usr/bin/true</string></array><key>StartCalendarInterval</key><dict><key>Month</key><integer>2</integer><key>Day</key><integer>31</integer></dict></dict></plist>"#)).unwrap();
        let on = || launchd(&Index::default()).into_iter().find(|s| s.what == label).map(|s| s.on);
        let id = format!("launchd:{label}");
        assert_eq!(on(), Some(false));
        set_on(&id, true, &bk).unwrap();
        assert_eq!(on(), Some(true));
        set_on(&id, false, &bk).unwrap();
        assert_eq!(on(), Some(false));
        set_on(&id, true, &bk).unwrap();
        let u = delete(&id, true, &bk).unwrap();
        assert_eq!(on(), None);
        undo(&u, &bk).unwrap();
        assert_eq!(on(), Some(true));
        delete(&id, true, &bk).unwrap();
        assert!(!p.exists());
        let _ = std::fs::remove_dir_all(&bk);
    }
}

#[cfg(test)]
mod once_tests {
    use super::*;
    #[test]
    fn same_session_schedule_shows_once() {
        let mk = |id: &str, detail: &str, at: i64| Sched { id: format!("claude:t1:{id}"), kind: "claude".into(), detail: detail.into(), cron: Some("33 */2 * * *".into()), task: Some("t1".into()), created: Some(at), on: true, ..Default::default() };
        let l = same_once(vec![mk("aa", "看一下", 1), mk("bb", "看一下", 2), mk("cc", "别的", 3)]);
        assert_eq!(l.iter().map(|s| (s.id.as_str(), s.created)).collect::<Vec<_>>(), [("claude:t1:aa+bb", Some(2)), ("claude:t1:cc", Some(3))]);
    }
}
