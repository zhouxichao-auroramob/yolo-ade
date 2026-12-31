//! 下一句输入的提示 + 个人习惯
//! - 一轮做完、输入框还空着：用当前主 agent 那一家最便宜的模型（Claude→haiku，Codex→mini 或低档，agy→flash 或低档）
//!   看最后一条回复的结尾 + 你在这个任务里说过的话 + 你的习惯，猜你下一句想说什么（≤20 字，你的口吻）。不落盘、不带工具，超时就不给。
//! - 习惯：一天一次，用这周剩余用量最多的那家，把最近 7 天你在 ADE 里说过的话总结成几条（常用说法、偏好、忌讳），
//!   存 run/habits.md；你可以自己改，改过的不再自动覆盖（文件开头有「手动」两个字就不动）。

use std::collections::HashMap;
use std::sync::Mutex;

use crate::Shared;

fn habits_path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/habits.md")
}

pub fn habits() -> String {
    std::fs::read_to_string(habits_path()).unwrap_or_default()
}

pub fn set_habits(text: &str) -> Result<(), String> {
    let t = text.trim();
    let body = if t.is_empty() || t.starts_with("手动") { t.to_string() } else { format!("手动\n{t}") };
    std::fs::write(habits_path(), body).map_err(|e| e.to_string())
}

/// 跑一条一次性的命令（$YADE_Q 是问题），超时就杀掉；取最后一段非空输出
pub(crate) fn run(cmd: &str, prompt: &str, timeout: std::time::Duration) -> Option<String> {
    run_err(cmd, prompt, timeout).ok()
}

/// 同上，没成时给出原因。输出边跑边读：长的（几十 KB）不会把管道堵死
pub(crate) fn run_err(cmd: &str, prompt: &str, timeout: std::time::Duration) -> Result<String, String> {
    use std::io::Read;
    let dir = yade_core::store::workspace_root().join("run/quick");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new("/bin/zsh")
        .args(["-l", "-i", "-c", cmd])
        .env("YADE_Q", prompt)
        .current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let read = |r: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            let _ = tx.send(String::from_utf8_lossy(&b).trim().to_string());
        });
        rx
    };
    let out = read(child.stdout.take().map(|r| Box::new(r) as _));
    let bad = read(child.stderr.take().map(|r| Box::new(r) as _));
    // 退出后还占着管道的子进程不等它
    let got = |rx: std::sync::mpsc::Receiver<String>| rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or_default();
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) => {
                let e = got(bad);
                let last = e.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("没有输出");
                return Err(last.chars().take(160).collect());
            }
            Err(e) => return Err(e.to_string()),
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} 秒没跑完", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(150)),
        }
    }
    Some(got(out)).filter(|s| !s.is_empty()).ok_or_else(|| "没有输出".into())
}

/// 要动脑子的一次性活（体检这类）：这一家的命令行。型号写明：agy 不写型号时长一点的问题会直接报错
fn smart_cmd(app: &Shared, cli: &str) -> Option<String> {
    let vars = variants_of(app, cli);
    Some(match cli {
        "claude" => {
            let m = if vars.iter().any(|v| v.contains("opus")) { " --model opus" } else { "" };
            format!(r#"claude -p "$YADE_Q"{m} --settings '{{"disableAllHooks":true}}' --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands"#)
        }
        "codex" => r#"codex exec --skip-git-repo-check --ephemeral -s read-only -c model_reasoning_effort="medium" "$YADE_Q""#.to_string(),
        "agy" => {
            let m = vars.iter().find(|v| !v.contains("orchestrator")).map(|m| format!(" --model {m}")).unwrap_or_default();
            format!(r#"agy -p "$YADE_Q"{m} --disable-slash-commands --print-timeout 240s"#)
        }
        _ => return None,
    })
}

/// 问一次：先用这周剩得最多的那家，没答上来（报错、超时、答得不成样）就换下一家；都不行给出每家的原因
pub(crate) fn ask<T>(app: &Shared, prompt: &str, timeout: std::time::Duration, ok: impl Fn(&str) -> Option<T>) -> Result<(String, T), String> {
    let clis: Vec<(String, String)> = by_room(app).into_iter().filter_map(|c| smart_cmd(app, &c).map(|cmd| (c, cmd))).collect();
    first_ok(&clis, |cmd| run_err(cmd, prompt, timeout), ok)
}

fn first_ok<T>(clis: &[(String, String)], run: impl Fn(&str) -> Result<String, String>, ok: impl Fn(&str) -> Option<T>) -> Result<(String, T), String> {
    let mut why = vec![];
    for (cli, cmd) in clis {
        match run(cmd).and_then(|o| ok(&o).ok_or_else(|| "答得不对".to_string())) {
            Ok(v) => return Ok((cli.clone(), v)),
            Err(e) => why.push(format!("{cli}：{e}")),
        }
    }
    Err(if why.is_empty() { "没有能用的模型（要 Claude、Codex 或 agy）".into() } else { why.join("；") })
}

/// 几批同时跑，最多 n 个一起
pub(crate) fn each<T: Sync>(list: &[T], n: usize, f: impl Fn(&T) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..n.min(list.len()) {
            s.spawn(|| while let Some(x) = list.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) { f(x) });
        }
    });
}

/// 本机这一家能用的型号
pub(crate) fn variants_of(app: &Shared, cli: &str) -> Vec<String> {
    app.store.models().into_iter().filter(|m| m.host.is_none() && m.cli() == cli).flat_map(|m| m.variants.into_iter().filter(|v| v.works != Some(false)).map(|v| v.id)).collect()
}

/// 这一家最便宜的型号（名字会换代：新的找不到就用老名字，都没有就用它默认的）
pub(crate) fn cheap_model(app: &Shared, cli: &str) -> Option<String> {
    cheapest(cli, &variants_of(app, cli))
}

fn cheapest(cli: &str, vars: &[String]) -> Option<String> {
    let small: &[&str] = match cli { "codex" => &["mini", "luna"], "agy" => &["flash", "helium"], _ => return None };
    // 同一种里有分档的（xxx-low）挑低档
    small.iter().find_map(|k| {
        let l: Vec<&String> = vars.iter().filter(|v| v.to_lowercase().contains(k)).collect();
        l.iter().find(|v| v.ends_with("-low")).or(l.first()).map(|v| v.to_string())
    })
}

/// 这一家最便宜的那个：命令行
pub(crate) fn cheap_cmd(app: &Shared, cli: &str) -> Option<String> {
    let small = cheap_model(app, cli);
    Some(match cli {
        "claude" => r#"claude -p --model haiku --settings '{"disableAllHooks":true}' --no-session-persistence --tools "" --strict-mcp-config --disable-slash-commands --system-prompt "你是一个只做文本处理的工具：按要求直接输出结果，不调用工具、不解释、不提问。" "$YADE_Q""#.to_string(),
        "codex" => match small {
            Some(m) => format!(r#"codex exec --skip-git-repo-check --ephemeral -s read-only -m {m} -c model_reasoning_effort="low" "$YADE_Q""#),
            None => r#"codex exec --skip-git-repo-check --ephemeral -s read-only -c model_reasoning_effort="low" "$YADE_Q""#.to_string(),
        },
        "agy" => match small {
            Some(m) => format!(r#"agy -p "$YADE_Q" --model {m} --effort low --disable-slash-commands --print-timeout 20s"#),
            None => r#"agy -p "$YADE_Q" --effort low --disable-slash-commands --print-timeout 20s"#.to_string(),
        },
        _ => return None,
    })
}

/// 任务 id → (最后一条回复的记号, 提示)。同一轮只算一次
static NEXT: Mutex<Option<HashMap<String, (String, Option<String>)>>> = Mutex::new(None);

pub(crate) fn own(t: &str) -> String {
    let t = t.split("\n\n[ADE · 提到的任务]").next().unwrap_or(t);
    // ADE 自动发的（重启后接着做、点了取消）、任务之间互相发的：不是你说的
    if ["[ADE · ", "（ADE 刚重启", "（用户在 ADE 里", "<cross-session", "<agent-message"].iter().any(|p| t.trim_start().starts_with(p)) { String::new() } else { t.trim().to_string() }
}

/// 给这个任务猜下一句；没有就 None
pub fn next_for(app: &Shared, id: &str) -> Option<String> {
    // CLI 自己猜了下一句（终端输入框里的灰字）：用它的，跟终端里看到的一样，也不用再跑一次模型
    if let Some(g) = app.terminals.ghost(id) {
        return Some(g);
    }
    let mut d = app.scanner.detail_n(&app.store, id, 40)?;
    let cli = d.conversation.cli.clone();
    let last = d.messages.iter().rev().find(|m| m.role == "assistant")?;
    let key = format!("{}:{}", last.at, last.text.len());
    if let Some((k, v)) = NEXT.lock().unwrap().get_or_insert_with(HashMap::new).get(id) {
        if *k == key {
            return v.clone();
        }
    }
    // 开着转翻译的，按你看到的中文来猜（上面那个 key 还按原文算，译文晚到不重猜）
    let _ = crate::translate::put(app, &mut d);
    let last = d.messages.iter().rev().find(|m| m.role == "assistant")?;
    let mine: Vec<String> = d.messages.iter().filter(|m| m.role == "user").map(|m| own(&m.text)).filter(|t| !t.is_empty()).map(|t| t.chars().take(160).collect()).collect();
    let mine = mine[mine.len().saturating_sub(12)..].join("\n- ");
    let tail: String = { let c: Vec<char> = last.text.chars().collect(); c[c.len().saturating_sub(1800)..].iter().collect() };
    let hb = habits();
    let prompt = format!(
        "你在帮一个用户猜他看完 AI 助手这轮回复后，下一句最可能打什么。\n\
         只输出那一句话本身：中文、用户的口吻、不超过 20 个字，不要引号、不要解释。猜不出就只输出「无」。\n\n\
         用户的习惯：\n{}\n\n用户在这个任务里说过的话（旧→新）：\n- {}\n\n助手这轮回复的结尾：\n{}",
        if hb.trim().is_empty() { "（还没有）".into() } else { hb.trim_start_matches("手动").trim().chars().take(1200).collect::<String>() },
        if mine.is_empty() { "（还没有）".into() } else { mine },
        tail
    );
    let out = cheap_cmd(app, &cli).and_then(|cmd| run(&cmd, &prompt, std::time::Duration::from_secs(25)));
    let s = out.and_then(|o| {
        let l = o.lines().map(str::trim).rfind(|l| !l.is_empty())?.trim_matches(|c| matches!(c, '"' | '“' | '”' | '「' | '」' | '*' | '`')).trim().to_string();
        let l = strip_label(&l);
        (!l.is_empty() && l != "无" && l.chars().count() <= 30).then_some(l)
    });
    NEXT.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), (key, s.clone()));
    s
}

/// 模型有时在前面加个说明，如「催进度的一句：怎么样了」「下一句：继续」：只留后面那句
fn strip_label(l: &str) -> String {
    if let Some((head, rest)) = l.split_once(['：', ':']) {
        let h = head.trim();
        if !rest.trim().is_empty() && h.chars().count() <= 10 && ["一句", "下一句", "建议", "猜", "回复", "用户", "输入"].iter().any(|k| h.contains(k)) {
            return rest.trim().trim_matches(|c| matches!(c, '"' | '“' | '”' | '「' | '」')).trim().to_string();
        }
    }
    l.to_string()
}

static INFLIGHT: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);

/// 手机来看这个任务时用：算过就直接给；没算过、这轮做完了，就在后台开始算（下一次推送带上），这次先不给
pub fn peek_or_start(app: &Shared, id: &str, busy: bool, last_key: &str) -> Option<String> {
    // 在干活 = 你已经回过了，上一轮猜的那句过时了
    if busy {
        return None;
    }
    if let Some(g) = app.terminals.ghost(id) {
        return Some(g);
    }
    if let Some((k, v)) = NEXT.lock().unwrap().get_or_insert_with(HashMap::new).get(id) {
        if k == last_key {
            return v.clone();
        }
    }
    if last_key.is_empty() || !INFLIGHT.lock().unwrap().get_or_insert_with(Default::default).insert(id.to_string()) {
        return None;
    }
    let (app, id) = (app.clone(), id.to_string());
    std::thread::spawn(move || {
        let _ = next_for(&app, &id);
        INFLIGHT.lock().unwrap().get_or_insert_with(Default::default).remove(&id);
    });
    None
}

/// 这周剩余用量最多的那家（看不到用量的不算）
pub(crate) fn roomiest(app: &Shared) -> Option<String> {
    by_room(app).into_iter().next()
}

/// 能用的几家：看得到用量的按这周剩余从多到少，看不到的排后面
pub(crate) fn by_room(app: &Shared) -> Vec<String> {
    let usable: Vec<String> = app.store.models().into_iter().filter(|m| m.host.is_none() && m.kind != "none" && m.works != Some(false)).map(|m| m.cli().to_string()).collect();
    let mut room: Vec<(String, f64)> = crate::mobile::cached_usage(app)
        .into_iter()
        .filter(|u| usable.contains(&u.cli))
        .filter_map(|u| u.windows.iter().find(|w| w.label.contains("周")).map(|w| (u.cli.clone(), w.used as f64)))
        .collect();
    room.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<String> = vec![];
    for c in room.into_iter().map(|x| x.0).chain(usable) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// 只是在回答选项（1A、2B、A、是、好、选 2…），不算习惯
pub(crate) fn is_option_answer(t: &str) -> bool {
    let t = t.trim().trim_matches(|c: char| c.is_ascii_punctuation() || "，。！？、".contains(c)).trim();
    if t.is_empty() {
        return true;
    }
    let n = t.chars().count();
    let words: Vec<String> = t
        .split(|c: char| c.is_whitespace() || ",，、;；".contains(c))
        .map(|w| w.trim_start_matches("选").trim_start_matches("回").trim_matches(|c| c == '「' || c == '」').to_string())
        .filter(|w| !w.is_empty())
        .collect();
    let all_opt = !words.is_empty() && words.iter().all(|w| w.chars().count() <= 3 && w.chars().all(|c| c.is_ascii_alphanumeric()));
    all_opt || (n <= 2 && ["是", "否", "对", "不", "好", "行", "嗯", "ok", "OK"].iter().any(|x| t == *x))
}

pub fn habits_html_path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("reports/my-habits.html")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 把模型给的几段 + 自己算的数字，排成一页本地 HTML（深浅色跟着系统）
fn render_html(v: &serde_json::Value, stats: &[(String, String)], hours: &[usize; 24], phrases: &[(String, usize)], n: usize, cli: &str) -> String {
    let list = |k: &str| -> String {
        v[k].as_array().map(|a| a.iter().filter_map(|x| {
            let (t, d) = match x { serde_json::Value::String(s) => (s.clone(), String::new()), _ => (x["text"].as_str().unwrap_or("").to_string(), x["why"].as_str().or(x["note"].as_str()).unwrap_or("").to_string()) };
            (!t.is_empty()).then(|| format!("<li><b>{}</b>{}</li>", esc(&t), if d.is_empty() { String::new() } else { format!("<span>{}</span>", esc(&d)) }))
        }).collect::<String>()).unwrap_or_default()
    };
    let max = (*hours.iter().max().unwrap_or(&1)).max(1);
    let bars: String = hours.iter().enumerate().map(|(h, c)| format!("<i style=\"height:{}%\" title=\"{h} 点：{c} 句\"></i>", (*c as f64 / max as f64 * 100.0).round())).collect();
    let chips: String = phrases.iter().take(14).map(|(p, c)| format!("<span class=\"chip\">{}<em>{c}</em></span>", esc(p))).collect();
    let kpis: String = stats.iter().map(|(k, v)| format!("<div class=\"kpi\"><b>{}</b><span>{}</span></div>", esc(v), esc(k))).collect();
    let sec = |title: &str, k: &str| { let l = list(k); if l.is_empty() { String::new() } else { format!("<section><h2>{title}</h2><ul>{l}</ul></section>") } };
    format!(r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>我的习惯</title><style>
:root{{--bg:#e0e0dc;--card:#ebebe7;--ink:#25272b;--muted:#555a63;--line:#c6c6c1;--accent:#1f4a9c;--warn:#8e2130}}
@media (prefers-color-scheme:dark){{:root{{--bg:#15171b;--card:#1f2228;--ink:#f0f1f3;--muted:#a3acbd;--line:#2b2e35;--accent:#91b5ff;--warn:#ff9090}}}}
body{{margin:0;background:var(--bg);color:var(--ink);font:14px/1.7 -apple-system,"PingFang SC",sans-serif}}
main{{max-width:860px;margin:0 auto;padding:32px 28px 48px}}
h1{{font-size:20px;margin:0 0 4px}} .sub{{color:var(--muted);font-size:12.5px;margin-bottom:22px}}
.lead{{font-size:15px;line-height:1.8;padding:14px 16px;border-radius:10px;background:var(--card);margin-bottom:22px}}
.kpis{{display:grid;grid-template-columns:repeat(4,1fr);gap:10px;margin-bottom:22px}} .kpi{{background:var(--card);border-radius:10px;padding:12px 14px}}
.kpi b{{display:block;font-size:20px;font-variant-numeric:tabular-nums}} .kpi span{{color:var(--muted);font-size:12px}}
h2{{font-size:15px;margin:26px 0 10px}} ul{{margin:0;padding:0;list-style:none}} li{{padding:9px 0;border-bottom:1px solid var(--line)}}
li b{{font-weight:500}} li span{{display:block;color:var(--muted);font-size:12.5px}}
.hours{{display:flex;align-items:flex-end;gap:3px;height:80px;padding:8px 0;border-bottom:1px solid var(--line)}} .hours i{{flex:1;background:var(--accent);opacity:.75;border-radius:2px 2px 0 0;min-height:1px}}
.hx{{display:flex;justify-content:space-between;color:var(--muted);font-size:11px;margin-top:4px}}
.chip{{display:inline-flex;gap:6px;align-items:center;margin:0 6px 8px 0;padding:3px 10px;border-radius:12px;background:var(--card);font-size:13px}} .chip em{{font-style:normal;color:var(--muted);font-size:11.5px}}
.red li b{{color:var(--warn)}}
</style></head><body><main>
<h1>我的习惯</h1><div class="sub">{day} 更新 · 最近 7 天你在 ADE 里说的 {n} 句话 · {cli} 总结</div>
{lead}<div class="kpis">{kpis}</div>
<section><h2>什么时候说话最多</h2><div class="hours">{bars}</div><div class="hx"><span>0 点</span><span>6 点</span><span>12 点</span><span>18 点</span><span>23 点</span></div></section>
{phr}{a}{b}{c}<div class="red">{d}</div>{e}
</main></body></html>"#,
        day = { let t = crate::local(yade_core::now_ms()); format!("{} 月 {} 日 {:02}:{:02}", t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min) },
        lead = v["summary"].as_str().map(|t| format!("<div class=\"lead\">{}</div>", esc(t))).unwrap_or_default(),
        phr = if chips.is_empty() { String::new() } else { format!("<section><h2>常说的话</h2>{chips}</section>") },
        a = sec("怎么交代活", "workflow"),
        b = sec("要的结果长什么样", "output"),
        c = sec("偏好", "prefs"),
        d = sec("红线：明确不让做的", "redlines"),
        e = sec("猜下一句时用的提示", "next_hints"),
    )
}

/// 一天一次：总结最近 7 天的说话习惯（手动改过的不动）：一页 HTML（reports/my-habits.html）+ 一小段给猜下一句用的（run/habits.md）
pub fn habits_tick(app: &Shared) {
    habits_run(app, false);
}

/// 这段时间你在各个主任务里说过的话（旧→新，一条不漏；ADE 自己发的不算）。
/// 每个任务要读够条数：AI 的回复也占条数，只读末尾几十条的话，聊得多的任务会漏掉大半
fn said_since(app: &Shared, since: i64, limit: usize) -> Vec<(i64, String)> {
    let ov = app.scanner.overview(&app.store);
    let mut said: Vec<(i64, String)> = vec![];
    for c in ov.conversations.iter().filter(|c| c.last_at > since && c.host.is_none() && c.parent.is_none()) {
        if let Some(mut d) = app.scanner.detail_n(&app.store, &c.id, limit) {
            crate::translate::put(app, &mut d); // 开了转翻译的，记录里是英文：换回你的原话
            said.extend(d.messages.iter().filter(|m| m.role == "user" && m.at > since).map(|m| (m.at, own(&m.text))).filter(|(_, t)| !t.is_empty()));
        }
    }
    said.sort_by_key(|x| x.0);
    said
}

/// 说过的短句和次数，多的在前，一样多的新的在前。回答选项的（1A、「2B 先不上」）不算。said 是旧→新
fn short_said(said: &[(i64, String)]) -> Vec<(String, usize)> {
    let picked = |t: &str| t.strip_prefix(|c: char| c.is_ascii_digit()).is_some_and(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(|c: char| c.is_ascii_uppercase()));
    let mut n: HashMap<&str, (usize, i64)> = HashMap::new();
    for (at, t) in said.iter().filter(|x| !is_option_answer(&x.1) && !picked(x.1.trim())) {
        let k = t.trim().trim_end_matches(['。', '！', '？', '?', '!', '.', '，']);
        if k.chars().count() <= 16 && !k.contains(['\n', '/']) {
            let x = n.entry(k).or_default();
            *x = (x.0 + 1, *at);
        }
    }
    let mut l: Vec<(&str, (usize, i64))> = n.into_iter().collect();
    l.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    l.into_iter().take(200).map(|(k, x)| (k.to_string(), x.0)).collect()
}

/// 常说的话：意思一样的由模型归成一句（给的是编号），次数自己加；没归出来就用一字不差的
fn phrases_of(v: &serde_json::Value, short: &[(String, usize)]) -> Vec<(String, usize)> {
    let mut used = std::collections::HashSet::new();
    let mut l: Vec<(String, usize)> = v["phrases"].as_array().into_iter().flatten().filter_map(|p| {
        let n = p["ids"].as_array()?.iter().filter_map(|i| i.as_u64()).filter(|i| used.insert(*i)).filter_map(|i| short.get((i as usize).checked_sub(1)?)).map(|x| x.1).sum();
        Some((p["text"].as_str()?.trim().to_string(), n))
    }).filter(|x| !x.0.is_empty()).collect();
    if l.is_empty() {
        l = short.to_vec();
    }
    l.retain(|x| x.1 >= 2);
    l.sort_by_key(|x| std::cmp::Reverse(x.1));
    l
}

/// 从整段时间里均匀挑 n 条（新→旧），不只看最近两天的
fn spread<T>(v: &[T], n: usize) -> Vec<&T> {
    let step = v.len().div_ceil(n).max(1);
    v.iter().rev().step_by(step).collect()
}

pub fn habits_run(app: &Shared, force: bool) -> bool {
    let p = habits_path();
    let cur = habits();
    if cur.starts_with("手动") && !force {
        return false;
    }
    let fresh = std::fs::metadata(habits_html_path()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 86_400);
    if fresh && !force {
        return false;
    }
    let since = yade_core::now_ms() - 7 * 86_400_000;
    let said = said_since(app, since, 5000);
    if said.len() < 10 {
        return false;
    }
    // 自己算的：多少句、哪几个钟点、平均多长
    let tz = 8 * 3_600_000i64;
    let mut hours = [0usize; 24];
    for (at, _) in &said {
        hours[(((at + tz) / 3_600_000) % 24) as usize] += 1;
    }
    let short = short_said(&said);
    let days = said.iter().map(|x| (x.0 + tz) / 86_400_000).collect::<std::collections::HashSet<_>>().len().max(1);
    // 取中间那句的长度：偶尔贴一大段日志，平均数会被带得很高
    let mut lens: Vec<usize> = said.iter().map(|x| x.1.chars().count()).collect();
    lens.sort_unstable();
    let mid = lens[lens.len() / 2];
    let peak = hours.iter().enumerate().max_by_key(|x| x.1).map(|x| x.0).unwrap_or(0);
    let stats = vec![("句（7 天）".into(), said.len().to_string()), ("每天平均".into(), format!("{} 句", said.len() / days)), ("一句一般".into(), format!("{mid} 字")), ("最常在".into(), format!("{peak} 点"))];
    let talk: Vec<String> = said.iter().filter(|x| !is_option_answer(&x.1)).map(|x| x.1.replace('\n', " ").chars().take(240).collect()).collect();
    let lines: Vec<&str> = spread(&talk, 260).into_iter().map(|x| x.as_str()).collect();
    let mut body = lines.join("\n- ");
    if body.chars().count() > 20_000 {
        body = body.chars().take(20_000).collect();
    }
    let Some(cli) = roomiest(app) else { return false };
    let cmd = match cli.as_str() {
        "claude" => r#"claude -p "$YADE_Q" --no-session-persistence --tools """#,
        "codex" => r#"codex exec --skip-git-repo-check --ephemeral -s read-only "$YADE_Q""#,
        "agy" => r#"agy -p "$YADE_Q" --disable-slash-commands --print-timeout 180s"#,
        _ => return false,
    };
    let prompt = format!(
        "下面是一个用户最近 7 天对 AI 编程助手说过的话（新→旧，已经去掉了回答选项的 1A、2B 这类）。\n\
         请总结他「怎么跟 AI 干活」的习惯——不是罗列他说过的话，而是归纳出规律，以后用来猜他下一句、也给他自己看。\n\
         只输出一个 JSON 对象（不要 markdown 代码块），字段：\n\
         summary：两三句话画像（他是谁、怎么用 AI、最在意什么）；\n\
         workflow：数组，他交代活、推进、验收的方式，每项 {{\"text\":\"一句结论\",\"why\":\"依据，引一两句他的原话\"}}，4–6 项；\n\
         output：数组，他要的产出长什么样（格式、详略、语言风格），同上格式，2–4 项；\n\
         prefs：数组，偏好（工具、模型、速度、提醒方式等），同上格式，2–5 项；\n\
         redlines：数组，他明确不让做的事，同上格式，2–6 项；\n\
         next_hints：数组，3–6 条「什么情况下他下一句通常会说什么」，每项 {{\"text\":\"情况 → 他常说的话\"}}；\n\
         phrases：数组，他常说的短句，最多 14 项，每项 {{\"text\":\"他最常用的那种说法\",\"ids\":[编号]}}。从最后「短句」那一段里归：换着说意思完全不变的才合成一项（比如「发」「发吧」「都发」）；只是话题相同的不合（「交叉评审卡住了吧」和「先过交叉评审」是两回事），带具体对象的（某个人、某个功能）不要；合起来不到 2 次的不要，宁少勿错。\n\
         不要把回答选项（1A、2B、是/否）当习惯；用他的原话做依据，不要编。\n\n- {body}\n\n短句（编号 说法 ×次数）：\n{}",
        short.iter().enumerate().map(|(i, (t, c))| format!("{} {t} ×{c}", i + 1)).collect::<Vec<_>>().join("\n")
    );
    let Some(out) = run(cmd, &prompt, std::time::Duration::from_secs(300)) else { return false };
    let j = out.find('{').and_then(|a| out.rfind('}').map(|b| &out[a..=b])).and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok());
    let Some(v) = j else { return false };
    let html = render_html(&v, &stats, &hours, &phrases_of(&v, &short), said.len(), &cli);
    let hp = habits_html_path();
    let _ = std::fs::create_dir_all(hp.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(&hp, html);
    // 给猜下一句用的短版本（手动改过的不覆盖）
    if !cur.starts_with("手动") {
        let pick = |k: &str| v[k].as_array().map(|a| a.iter().filter_map(|x| x["text"].as_str().or(x.as_str())).map(|t| format!("- {t}")).collect::<Vec<_>>()).unwrap_or_default();
        let mut short = vec![];
        if let Some(sm) = v["summary"].as_str() { short.push(sm.to_string()); }
        short.extend(pick("next_hints"));
        short.extend(pick("redlines").into_iter().map(|t| t.replacen("- ", "- 不要：", 1)));
        short.extend(pick("output"));
        let _ = std::fs::write(&p, short.join("\n") + "\n");
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_meaning_counts_as_one_phrase() {
        let said: Vec<(i64, String)> = ["发", "发吧。", "发", "都发", "继续", "1A", "2B 先不上", "2B 先不上", "这句话特别特别特别特别长不算短句"].iter().map(|t| (0, t.to_string())).collect();
        let short = super::short_said(&said);
        assert_eq!(short[0], ("发".into(), 2));
        let id = |t: &str| short.iter().position(|x| x.0 == t).unwrap() + 1;
        let v = serde_json::json!({"phrases": [{"text": "发吧", "ids": [id("发"), id("发吧"), id("都发"), 99, 0]}, {"text": "再来", "ids": [id("发"), id("继续")]}]});
        assert_eq!(super::phrases_of(&v, &short), [("发吧".to_string(), 4)], "一句只算一次，编号不对的不算");
        assert_eq!(super::phrases_of(&serde_json::json!({}), &short), [("发".to_string(), 2)]);
    }

    #[test]
    #[ignore]
    fn real_phrases() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: crate::Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let short = super::short_said(&super::said_since(&app, yade_core::now_ms() - 7 * 86_400_000, 5000));
        short.iter().enumerate().for_each(|(i, (t, c))| println!("{} {t} ×{c}", i + 1));
    }

    #[test]
    fn next_one_when_first_fails() {
        let c: Vec<(String, String)> = ["agy", "claude"].iter().map(|x| (x.to_string(), x.to_string())).collect();
        let t = std::time::Duration::from_secs(60);
        let run = |cmd: &str| super::run_err(if cmd == "agy" { "echo 坏了 >&2; exit 3" } else { "head -c 200000 /dev/zero | tr '\\0' x; echo $YADE_Q" }, "END", t);
        let (cli, out) = super::first_ok(&c, run, |o| Some(o.to_string())).unwrap();
        assert!(cli == "claude" && out.ends_with("END") && out.len() > 200_000);
        assert_eq!(super::first_ok(&c[..1], run, |o| Some(o.to_string())).unwrap_err(), "agy：坏了");
        let n = std::sync::atomic::AtomicUsize::new(0);
        super::each(&[1usize, 2, 3, 4, 5], 2, |x| { n.fetch_add(*x, std::sync::atomic::Ordering::Relaxed); });
        assert_eq!(n.into_inner(), 15);
    }

    #[test]
    fn auto_messages_are_not_mine() {
        for t in ["（ADE 刚重启，打断了你上一步）接着做", "<agent-message from=\"a\">好了</agent-message>", "<cross-session-message>x", "[ADE · 交回] x"] {
            assert_eq!(super::own(t), "", "{t}");
        }
        assert_eq!(super::own("ADE 刚重启了吗？"), "ADE 刚重启了吗？");
    }

    #[test]
    fn spread_covers_the_whole_week() {
        let v: Vec<i32> = (0..1000).collect();
        let s = super::spread(&v, 260);
        assert!(s.len() <= 260 && *s[0] == 999 && **s.last().unwrap() < 10);
        assert_eq!(super::spread(&v[..5], 260).len(), 5);
        assert!(super::spread(&v[..0], 260).is_empty());
    }

    /// 拿这台电脑上真实的记录对一下数（只读，只打印数字）
    #[test]
    #[ignore]
    fn real_said() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: crate::Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let since = yade_core::now_ms() - 7 * 86_400_000;
        for n in [60, 5000] {
            let t = std::time::Instant::now();
            let v = super::said_since(&app, since, n);
            let mut day = std::collections::BTreeMap::new();
            let mut kind = std::collections::BTreeMap::new();
            for (at, x) in &v {
                *day.entry((at + 8 * 3_600_000) / 86_400_000).or_insert(0) += 1;
                let k: String = if x.starts_with(['<', '[', '（', '#', '{']) { x.chars().take(14).collect() } else { "正常".into() };
                *kind.entry(k).or_insert(0) += 1;
            }
            let mut u: Vec<_> = v.iter().collect();
            u.dedup();
            let mut kind: Vec<_> = kind.into_iter().collect();
            kind.sort_by_key(|x| -x.1);
            kind.truncate(14);
            println!("读 {n}: {} 句，去重 {}，用时 {:?}，每天 {:?}\n  开头 {:?}", v.len(), u.len(), t.elapsed(), day.values().collect::<Vec<_>>(), kind);
        }
    }

    #[test]
    fn option_answers_are_not_habits() {
        for t in ["1A", "1B", "2", "A", "选 2", "回「1C」", "1A 2B", "是", "好", "ok", "1A，2B"] {
            assert!(super::is_option_answer(t), "{t}");
        }
        for t in ["继续", "推", "弄完给我说下哈", "先给我方案，写成完整的html", "B 方案不行"] {
            assert!(!super::is_option_answer(t), "{t}");
        }
    }
}

#[cfg(test)]
mod label_tests {
    #[test]
    fn strips_explanation_labels_only() {
        assert_eq!(super::strip_label("催进度的一句：怎么样了，好了没"), "怎么样了，好了没");
        assert_eq!(super::strip_label("下一句: 继续"), "继续");
        assert_eq!(super::strip_label("推：test 分支"), "推：test 分支");
        assert_eq!(super::strip_label("先看日志：哪里报错"), "先看日志：哪里报错");
    }
}
