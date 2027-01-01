//! CLI 连不上模型时说的话：认出它正在自己重试，把英文原话写成一句中文，再判断网络通了没有。

use std::collections::HashMap;
use std::sync::Mutex;

/// 一句话说清为什么连不上；认不出的照原话
pub(crate) fn why(raw: &str) -> String {
    let low = raw.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let code = |codes: &[&str]| codes.iter().any(|c| crate::live::has_code(&low, c));
    let said = if has(&["firewall", "econnrefused"]) {
        "连接被拦下了，可能是代理没开或防火墙拦截"
    } else if has(&["proxy"]) {
        "代理连不上"
    } else if has(&["mid-response", "stopped arriving", "connection lost"]) {
        "回复到一半断了"
    } else if has(&["overloaded"]) || code(&["529"]) {
        "模型那边太忙"
    } else if has(&["rate limit", "too many requests"]) || code(&["429"]) {
        "请求太多，被限流了"
    } else if is_network(raw) {
        "网络不通"
    } else if has(&["internal server error"]) || code(&["500", "502", "503", "504"]) {
        "模型服务出错"
    } else {
        return yade_core::transcript::shorten(raw.trim().trim_start_matches("API Error: "), 120);
    };
    said.to_string()
}

/// 是网络这一类（断网、代理、超时、断流）：网络一通就能接着做
pub(crate) fn is_network(raw: &str) -> bool {
    let low = raw.to_lowercase();
    [
        "firewall", "proxy", "econn", "enet", "etimedout", "epipe", "eai_again", "enotfound", "socket", "internet", "network", "timed out", "timeout",
        "connection error", "connection failed", "connection dropped", "connection lost", "connection refused", "stopped arriving", "stream disconnected", "went to sleep",
    ]
    .iter()
    .any(|w| low.contains(w))
}

/// CLI 正在自己重试
#[derive(Debug, PartialEq)]
pub(crate) struct Retry {
    /// 它的原话
    pub raw: String,
    /// 第几次
    pub nth: Option<u32>,
    /// 一共试几次
    pub of: Option<u32>,
}

impl Retry {
    pub fn text(&self) -> String {
        let count = match (self.nth, self.of) {
            (Some(n), Some(m)) => format!("（第 {n}/{m} 次）"),
            (Some(n), None) => format!("（第 {n} 次）"),
            _ => String::new(),
        };
        format!("{}，正在自动重试{count}", why(&self.raw))
    }
}

/// 屏幕上写着它在重试：Claude「✻ 原因 · retrying in 15s · attempt 6/10」（窄了会折行），Codex「• Reconnecting... 2/5」+ 下一行「└ 原因」
pub(crate) fn on_screen(tail: &str) -> Option<Retry> {
    const SPIN: [char; 9] = ['·', '✢', '✳', '✶', '✻', '✽', '*', '•', '◦'];
    let lines: Vec<&str> = tail.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let i = lines.iter().rposition(|l| l.starts_with(SPIN))?;
    let head = lines[i].trim_start_matches(SPIN).trim_start();
    let below = || lines[i + 1..].iter().take_while(|l| !l.starts_with(['─', '❯', '›', '⎿', '>']));
    if head.starts_with("Reconnecting") {
        let raw = below().find_map(|l| l.strip_prefix('└')).unwrap_or("network").trim().to_string();
        let (nth, of) = fraction(head);
        return Some(Retry { raw, nth, of });
    }
    let whole = std::iter::once(head).chain(below().take(3).copied()).collect::<Vec<_>>().join(" ");
    let (raw, rest) = whole.split_once(" · retrying in")?;
    let (nth, of) = rest.split_once("attempt ").map_or((None, None), |(_, r)| fraction(r));
    Some(Retry { raw: raw.to_string(), nth, of })
}

/// Gemini 的重试记在会话里：「…(attempt 8)」
pub(crate) fn in_log(e: &str) -> Option<Retry> {
    let (raw, n) = e.split_once("(attempt ")?;
    Some(Retry { raw: raw.trim().to_string(), nth: n.split(')').next()?.trim().parse().ok(), of: None })
}

/// 第一个「6/10」
fn fraction(s: &str) -> (Option<u32>, Option<u32>) {
    s.split_whitespace()
        .find_map(|w| {
            let (a, b) = w.split_once('/')?;
            Some((Some(a.parse().ok()?), Some(b.parse().ok()?)))
        })
        .unwrap_or((None, None))
}

/// 这家模型现在连得上吗（每家 10 秒内只真测一次）；不知道它走什么代理时是 None
pub(crate) fn online(app: &crate::Shared, cli: &str) -> Option<bool> {
    static SEEN: Mutex<Option<HashMap<String, (i64, Option<bool>)>>> = Mutex::new(None);
    let now = yade_core::now_ms();
    if let Some((at, up)) = SEEN.lock().unwrap().get_or_insert_with(Default::default).get(cli) {
        if now - at < 10_000 {
            return *up;
        }
    }
    let up = app.store.models().iter().find(|m| m.host.is_none() && m.cli() == cli).and_then(yade_core::models::online);
    SEEN.lock().unwrap().get_or_insert_with(Default::default).insert(cli.to_string(), (yade_core::now_ms(), up));
    up
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: &str = "────────────\n❯ \n────────────\n  [Haiku 5.5] │ m1\n  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt";

    #[test]
    fn claude_retry_line() {
        let r = on_screen(&format!("❯ say hi\n\n✻ Connection refused — a firewall or proxy may be blocking it (ECONNREFUSED) · retrying in 15s · attempt 6/10\n\n{BAR}")).unwrap();
        assert_eq!((r.nth, r.of), (Some(6), Some(10)));
        assert_eq!(r.text(), "连接被拦下了，可能是代理没开或防火墙拦截，正在自动重试（第 6/10 次）");
        // 窄了折成两行
        let r = on_screen(&format!("✻ Couldn't connect through your proxy (ERR_PROXY_TUNNEL) — the proxy refused the tunnel: check its credentials and that\n  it allows this host · retrying in 2s · attempt 4/10\n{BAR}")).unwrap();
        assert_eq!(r.text(), "代理连不上，正在自动重试（第 4/10 次）");
        assert!(r.raw.ends_with("it allows this host"));
    }

    #[test]
    fn codex_and_gemini_retries() {
        let codex = |head: &str| format!("› say hi\n• {head}\n  └ Connection failed: error sending request\n────\n› Ask Codex to do anything\n────");
        assert_eq!(on_screen(&codex("Reconnecting... waiting for network (11s • esc to interrupt)")).unwrap().text(), "网络不通，正在自动重试");
        assert_eq!(on_screen(&codex("Reconnecting... 2/5 (3s • esc to interrupt)")).unwrap().text(), "网络不通，正在自动重试（第 2/5 次）");
        assert_eq!(in_log("API error: 503 service unavailable (attempt 8)").unwrap().text(), "模型服务出错，正在自动重试（第 8 次）");
    }

    #[test]
    fn working_or_talking_about_it_is_not_a_retry() {
        for s in [
            format!("✻ Pondering… (12s · ↓ 340 tokens)\n  ⎿  Tip: retrying in 5s · attempt 1/2\n{BAR}"),
            format!("● 日志里写着 foo · retrying in 15s · attempt 6/10\n✻ Pondering… (12s)\n{BAR}"),
            format!("● 已经改好重试：第 6/10 次会 retrying in 15s\n{BAR}"),
        ] {
            assert_eq!(on_screen(&s), None, "{s}");
        }
    }

    #[test]
    fn network_errors_can_wait_for_the_network() {
        assert!(is_network("API Error: Connection lost mid-response. The response above may be incomplete."));
        assert!(is_network("API Error: Connection dropped (ECONNRESET). Check the proxy set in HTTPS_PROXY, then try again."));
        assert!(!is_network("API Error: 529 overloaded") && !is_network("API Error: 500 Internal server error"));
        assert_eq!(why("API Error: something else"), "something else");
    }
}
