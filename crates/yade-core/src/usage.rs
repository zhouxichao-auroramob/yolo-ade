//! 各模型账号的用量：只读本机已有的记录，不额外调接口。
//! Codex 每次对话都会把额度写进 ~/.codex/sessions 的记录里；Kimi 的状态栏脚本把额度缓存在 ~/.kimi-code。
//! Claude、agy 的额度只给状态栏：claude-hud 打开「外部用量」、agy 的 statusline.sh 顺手写一份到 ~/.yolo/ade/usage。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::home;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Window {
    /// 「5 小时」「每周」
    pub label: String,
    /// 用了百分之几
    pub used: f64,
    /// 什么时候重置（毫秒）
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Usage {
    pub cli: String,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    /// 看不到用量时说为什么
    pub note: Option<String>,
    /// 数据是什么时候的（毫秒）
    pub at: Option<i64>,
}

fn window_label(minutes: i64) -> String {
    match minutes {
        m if m >= 10_000 => "每周".into(),
        m if m >= 1440 => format!("{} 天", m / 1440),
        m => format!("{} 小时", (m as f64 / 60.0).round() as i64),
    }
}

/// 秒或毫秒都认
fn ms(v: &Value) -> Option<i64> {
    let n = v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))?;
    Some(if n > 1e12 { n as i64 } else { (n * 1000.0) as i64 })
}

fn modified_ms(p: &Path) -> Option<i64> {
    Some(fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

/// 从 Codex 记录里最后一条带 rate_limits 的事件读额度
pub fn parse_codex(text: &str) -> Option<(Option<String>, Vec<Window>, Option<String>)> {
    let line = text.lines().rev().find(|l| l.contains("\"rate_limits\""))?;
    let v: Value = serde_json::from_str(line).ok()?;
    let rl = v.pointer("/payload/rate_limits").or_else(|| v.get("rate_limits"))?;
    let windows = ["primary", "secondary"]
        .iter()
        .filter_map(|k| {
            let w = rl.get(*k)?;
            Some(Window {
                label: window_label(w.get("window_minutes")?.as_i64()?),
                used: w.get("used_percent")?.as_f64()?,
                resets_at: w.get("resets_at").and_then(ms),
            })
        })
        .collect();
    // 加购的额度（credits）：周额度用完后还能接着用的那部分；Codex 没有「重置」，只有这个
    let credits = rl.get("credits").map(|c| {
        if c.get("unlimited").and_then(Value::as_bool) == Some(true) {
            "加购额度：不限".to_string()
        } else if c.get("has_credits").and_then(Value::as_bool) == Some(true) {
            format!("加购额度：还剩 {}", c.get("balance").and_then(|b| b.as_str().map(str::to_string).or_else(|| b.as_f64().map(|f| f.to_string()))).unwrap_or_default())
        } else {
            String::new()
        }
    }).filter(|s| !s.is_empty());
    Some((rl.get("plan_type").and_then(|p| p.as_str()).map(str::to_string), windows, credits))
}

/// codex app-server 的 account/rateLimits/read 返回的 rateLimits（驼峰写法）：服务端此刻的额度。
/// 本地记录只在 Codex 下一次请求时才更新，用了免费重置后要靠这个马上看到变化
pub fn parse_codex_live(rl: &Value) -> Vec<Window> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|k| {
            let w = rl.get(*k)?;
            Some(Window {
                label: window_label(w.get("windowDurationMins")?.as_i64()?),
                used: w.get("usedPercent")?.as_f64()?,
                resets_at: w.get("resetsAt").and_then(ms),
            })
        })
        .collect()
}

/// 最近几天的 Codex 记录，按修改时间从新到旧。目录是 年/月/日（补零的，按名字排就是时间顺序）；
/// 只看最近 3 个日目录，不能按目录的修改时间筛（年、月目录只在新建子目录时才变）
fn recent_codex_logs() -> Vec<PathBuf> {
    let sorted = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        v.sort();
        v.reverse();
        v
    };
    let mut days = vec![];
    'outer: for y in sorted(&home().join(".codex/sessions")) {
        for m in sorted(&y) {
            for d in sorted(&m) {
                days.push(d);
                if days.len() >= 3 {
                    break 'outer;
                }
            }
        }
    }
    let mut files: Vec<(i64, PathBuf)> = days
        .iter()
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonl"))
        .filter_map(|p| Some((modified_ms(&p)?, p)))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().map(|(_, p)| p).collect()
}

fn codex() -> Usage {
    // 最新动过、而且带额度的那个记录（审命令的小会话、刚开的会话里可能还没有额度那一条）
    let (file, parsed) = recent_codex_logs()
        .into_iter()
        .take(20)
        .find_map(|f| {
            // 只读文件尾部，记录可能很大
            let text = fs::read(&f).ok()?;
            let tail = &text[text.len().saturating_sub(512 * 1024)..];
            parse_codex(&String::from_utf8_lossy(tail)).map(|p| (f, p))
        })
        .map_or((None, None), |(f, p)| (Some(f), Some(p)));
    match parsed {
        Some((plan, windows, credits)) => Usage { cli: "codex".into(), plan, windows, note: credits, at: file.as_deref().and_then(modified_ms) },
        None => Usage { cli: "codex".into(), plan: None, windows: vec![], note: Some("还没有用过 Codex，开一次就有了".into()), at: None },
    }
}

/// claude-hud 写出来的快照：{five_hour: {used_percentage, resets_at}, seven_day: {...}}
pub fn parse_claude(text: &str) -> Vec<Window> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    [("five_hour", "5 小时"), ("seven_day", "每周")]
        .iter()
        .filter_map(|(k, label)| {
            let w = v.get(*k)?;
            Some(Window { label: label.to_string(), used: w.get("used_percentage")?.as_f64()?, resets_at: w.get("resets_at").and_then(ms).or_else(|| w.get("resets_at")?.as_str().and_then(iso_ms)) })
        })
        .collect()
}

/// 只认 UTC 的 ISO 时间：2026-12-15T10:00:00.000Z、2026-12-15T10:00:00Z
pub fn iso_ms(s: &str) -> Option<i64> {
    let (d, t) = s.trim_end_matches('Z').split_once('T')?;
    let mut d = d.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = t.split(':');
    let (h, mi, sec) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?, t.next()?.parse::<f64>().ok()?);
    // 公历日期换成天数（1970-01-01 起）
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400 + h * 3600 + mi * 60) as f64 * 1000.0 + sec * 1000.0) as i64)
}

/// 反过来：毫秒 → 2026-12-15T10:00:00Z
pub fn ms_iso(ms: i64) -> String {
    let (days, s) = (ms.div_euclid(86_400_000) + 719_468, ms.rem_euclid(86_400_000) / 1000);
    let (era, doe) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let m2 = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * m2 + 2) / 5 + 1, if m2 < 10 { m2 + 3 } else { m2 - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub fn claude_snapshot() -> PathBuf {
    crate::store::workspace_root().join("usage/claude.json")
}

fn claude() -> Usage {
    let f = claude_snapshot();
    match fs::read_to_string(&f).ok().map(|t| parse_claude(&t)).filter(|w| !w.is_empty()) {
        Some(windows) => Usage { cli: "claude".into(), plan: None, windows, note: None, at: modified_ms(&f) },
        None => Usage { cli: "claude".into(), plan: None, windows: vec![], note: Some("Claude 的用量只给状态栏插件，要在 claude-hud 里打开「外部用量」".into()), at: None },
    }
}

/// Kimi 状态栏脚本的缓存：{ts, quota: {week: {remaining, reset}, 5h: {...}}}，remaining 是剩下的百分比
pub fn parse_kimi(text: &str) -> Option<(Vec<Window>, Option<i64>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let q = v.get("quota")?;
    let windows: Vec<Window> = [("5h", "5 小时"), ("week", "每周")]
        .iter()
        .filter_map(|(k, label)| {
            let w = q.get(*k)?;
            Some(Window { label: label.to_string(), used: 100.0 - w.get("remaining")?.as_f64()?, resets_at: w.get("reset").and_then(|r| r.as_str()).and_then(iso_ms) })
        })
        .collect();
    Some((windows, v.get("ts").and_then(ms))).filter(|(w, _)| !w.is_empty())
}

fn kimi() -> Usage {
    let f = home().join(".kimi-code/statusline-quota-cache.json");
    match fs::read_to_string(&f).ok().and_then(|t| parse_kimi(&t)) {
        Some((windows, at)) => Usage { cli: "kimi".into(), plan: None, windows, note: None, at },
        None => Usage { cli: "kimi".into(), plan: None, windows: vec![], note: Some("Kimi 的状态栏还没记下额度，开一次 Kimi 就有了".into()), at: None },
    }
}

/// agy 的额度名：gemini-5h → Gemini 5 小时，3p-weekly → 其他模型 每周
fn agy_label(k: &str) -> String {
    let (who, win) = k.rsplit_once('-').unwrap_or(("", k));
    let who = match who {
        "gemini" => "Gemini",
        "3p" => "其他模型",
        w => w,
    };
    let win = match win {
        "5h" => "5 小时",
        "weekly" => "每周",
        w => w,
    };
    format!("{who} {win}").trim().to_string()
}

/// agy 状态栏写的快照：{ts, quota: {名字: {used, resets_at}}}
pub fn parse_agy(text: &str) -> Option<(Vec<Window>, Option<i64>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mut windows: Vec<Window> = v
        .get("quota")?
        .as_object()?
        .iter()
        .filter_map(|(k, w)| Some(Window { label: agy_label(k), used: w.get("used")?.as_f64()?, resets_at: w.get("resets_at").and_then(ms) }))
        .collect();
    // Gemini 排前面
    windows.sort_by_key(|w| !w.label.starts_with("Gemini"));
    Some((windows, v.get("ts").and_then(ms))).filter(|(w, _)| !w.is_empty())
}

/// `agy usage` 的一行：「Gemini Models⇥Weekly Limit Remaining⇥67%⇥2026-12-27T13:34:36Z」→ 跟状态栏快照一样的格式
fn agy_usage_json(text: &str) -> Option<Value> {
    let mut q = serde_json::Map::new();
    for l in text.lines() {
        let c: Vec<&str> = l.split('\t').map(str::trim).collect();
        let [who, win, left, rest @ ..] = c.as_slice() else { continue };
        let Some(left) = left.strip_suffix('%').and_then(|n| n.parse::<f64>().ok()) else { continue };
        let win = match win.to_lowercase() {
            w if w.contains("week") => "weekly",
            w if w.contains("hour") => "5h",
            _ => continue,
        };
        let who = if who.starts_with("Gemini") { "gemini" } else { "3p" };
        let at = rest.first().and_then(|t| iso_ms(t));
        q.insert(format!("{who}-{win}"), serde_json::json!({"used": 100.0 - left, "resets_at": at}));
    }
    (!q.is_empty()).then(|| serde_json::json!({"ts": crate::now_ms(), "quota": q}))
}

/// 问 agy 自己还剩多少（`agy usage`，不发话、不花额度）。5 分钟问一次，同一时间只问一个；
/// 开着的会话装了状态栏脚本的，它自己也会写这份快照
fn refresh_agy(f: &Path) {
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    static RUNNING: AtomicBool = AtomicBool::new(false);
    static TRIED: AtomicI64 = AtomicI64::new(0);
    let now = crate::now_ms();
    let fresh = modified_ms(f).is_some_and(|t| now - t < 5 * 60_000) || now - TRIED.load(Ordering::SeqCst) < 60_000;
    if fresh || RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    TRIED.store(now, Ordering::SeqCst);
    let f = f.to_path_buf();
    std::thread::spawn(move || {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        // alarm 过了 exec 还在：卡住了 40 秒自己结束，不留在后台
        let out = std::process::Command::new("/usr/bin/perl")
            .args(["-e", "alarm 40; exec @ARGV", &shell, "-l", "-i", "-c", "agy usage"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        if let Some(v) = out.ok().and_then(|o| agy_usage_json(&String::from_utf8_lossy(&o.stdout))) {
            let tmp = f.with_extension("json.tmp");
            let _ = f.parent().map(fs::create_dir_all);
            if fs::write(&tmp, v.to_string()).is_ok() {
                let _ = fs::rename(&tmp, &f);
            }
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

/// agy 每个开着的会话都会写这份快照，有的会话只报一部分额度（比如只有 5 小时的）：
/// 后写的会把「每周」盖掉，页面上的数就在 83% 和 7% 之间跳。按名字记住每项最近一次的值，这次没报的用上次的（还没到重置时间才用）
static AGY_LAST: std::sync::Mutex<Vec<Window>> = std::sync::Mutex::new(Vec::new());

fn merge_agy(mut windows: Vec<Window>) -> Vec<Window> {
    let now = crate::now_ms();
    let mut last = AGY_LAST.lock().unwrap();
    for w in &windows {
        last.retain(|x| x.label != w.label);
        last.push(w.clone());
    }
    for x in last.iter() {
        if !windows.iter().any(|w| w.label == x.label) && x.resets_at.is_some_and(|r| r > now) {
            windows.push(x.clone());
        }
    }
    windows.sort_by_key(|w| (!w.label.starts_with("Gemini"), w.label.contains("每周")));
    windows
}

fn agy() -> Usage {
    let f = crate::store::workspace_root().join("usage/agy.json");
    refresh_agy(&f);
    match fs::read_to_string(&f).ok().and_then(|t| parse_agy(&t)) {
        Some((windows, at)) => Usage { cli: "agy".into(), plan: None, windows: merge_agy(windows), note: None, at },
        None => Usage { cli: "agy".into(), plan: None, windows: vec![], note: Some("正在读 agy 的额度，过一会儿再看".into()), at: None },
    }
}

/// Cursor 查不到用量，只能看出是什么套餐（问一次就记住）
fn cursor() -> Usage {
    static PLAN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let plan = PLAN.get_or_init(|| {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let out = std::process::Command::new(shell).args(["-l", "-c", "cursor-agent about 2>/dev/null"]).stdin(std::process::Stdio::null()).output().ok()?;
        String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.trim().strip_prefix("Subscription Tier").map(|t| t.trim().to_string())).filter(|t| !t.is_empty())
    });
    Usage { cli: "cursor-agent".into(), plan: plan.clone(), windows: vec![], note: Some("Cursor 不提供用量查询".into()), at: None }
}

/// 装了的模型各自的用量
pub fn all(clis: &[String]) -> Vec<Usage> {
    clis.iter()
        .map(|c| match c.as_str() {
            "codex" => codex(),
            "claude" => claude(),
            "kimi" => kimi(),
            "agy" => agy(),
            "cursor-agent" => cursor(),
            _ => Usage { cli: c.clone(), plan: None, windows: vec![], note: Some("这个工具查不到用量".into()), at: None },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_time_goes_both_ways() {
        for t in ["2026-12-30T05:03:09Z", "2024-02-29T23:59:59Z", "2025-01-01T00:00:00Z", "2000-03-01T12:00:00Z"] {
            assert_eq!(super::ms_iso(super::iso_ms(t).unwrap()), t);
        }
    }

    #[test]
    fn finds_real_codex_logs() {
        // 本机真的有 Codex 记录时，最新的那个能找到、能读出额度
        if home().join(".codex/sessions").exists() {
            let u = codex();
            assert!(!u.windows.is_empty(), "本机有 Codex 记录却读不到额度：{:?}", u.note);
        }
    }

    #[test]
    fn reads_agy_usage_command() {
        let t = "Gemini Models\tWeekly Limit Remaining\t67%\t2026-12-27T13:34:36Z\nGemini Models\tFive Hour Limit Remaining\t90%\t2026-12-23T16:53:46Z\nClaude and GPT models\tFive Hour Limit Remaining\t100%\t\n";
        let (w, _) = parse_agy(&agy_usage_json(t).unwrap().to_string()).unwrap();
        assert_eq!(w.len(), 3);
        let week = w.iter().find(|x| x.label == "Gemini 每周").unwrap();
        assert_eq!((week.used, week.resets_at), (33.0, Some(1_798_378_476_000)));
        assert!(agy_usage_json("Error: not signed in").is_none());
    }

    #[test]
    fn reads_codex_limits() {
        let log = r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":4.0,"window_minutes":10080,"resets_at":1797900675},"secondary":{"used_percent":12.5,"window_minutes":300,"resets_at":1797300000},"plan_type":"pro"}}}"#;
        let (plan, w, _) = parse_codex(&format!("{{}}\n{log}\n{{\"type\":\"x\"}}")).unwrap();
        assert_eq!(plan.as_deref(), Some("pro"));
        assert_eq!(w[0], Window { label: "每周".into(), used: 4.0, resets_at: Some(1_797_900_675_000) });
        assert_eq!(w[1].label, "5 小时");
    }

    #[test]
    fn agy_keeps_missing_weekly() {
        let far = crate::now_ms() + 86_400_000;
        let full = vec![Window { label: "Gemini 5 小时".into(), used: 7.0, resets_at: Some(far) }, Window { label: "Gemini 每周".into(), used: 83.0, resets_at: Some(far) }];
        merge_agy(full);
        let only5h = merge_agy(vec![Window { label: "Gemini 5 小时".into(), used: 8.0, resets_at: Some(far) }]);
        assert_eq!(only5h.iter().map(|w| (w.label.as_str(), w.used as i64)).collect::<Vec<_>>(), vec![("Gemini 5 小时", 8), ("Gemini 每周", 83)]);
    }

    #[test]
    fn reads_kimi_and_agy() {
        let (w, at) = parse_kimi(r#"{"ts":1797320816.2,"quota":{"week":{"remaining":96.5,"reset":"2026-12-16T07:07:23Z"},"5h":{"remaining":99.75,"reset":"2026-12-15T11:07:23Z"}}}"#).unwrap();
        assert_eq!((w[0].label.as_str(), w[0].used), ("5 小时", 0.25));
        assert_eq!((w[1].label.as_str(), w[1].used), ("每周", 3.5));
        assert_eq!(at, Some(1_797_320_816_200));
        let (w, _) = parse_agy(r#"{"ts":1797321286420,"quota":{"3p-5h":{"used":0.0,"resets_at":null},"gemini-weekly":{"used":3.2,"resets_at":1797773675419},"gemini-5h":{"used":2.3,"resets_at":1797321511419}}}"#).unwrap();
        let labels: Vec<&str> = w.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, vec!["Gemini 5 小时", "Gemini 每周", "其他模型 5 小时"]);
        assert_eq!(w[0].resets_at, Some(1_797_321_511_419));
    }

    #[test]
    fn reads_claude_snapshot() {
        let w = parse_claude(r#"{"five_hour":{"used_percentage":62,"resets_at":"2026-12-15T10:00:00.000Z"},"seven_day":{"used_percentage":31,"resets_at":null}}"#);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].used, 62.0);
        assert_eq!(w[0].resets_at, Some(1_797_328_800_000));
        assert_eq!(w[1].resets_at, None);
    }
}
