//! ADE 里的任务用了多少 token：Claude 读对话记录里每条回复的 usage（同一条回复会拆成好几行写，按 message.id 只算一次），
//! Codex 读会话记录里 token_count 的累计数（total_token_usage），每次多出来的算到那一天。

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::grow::Mark;
use crate::transcript::parse_rfc3339_ms;

#[derive(Debug, Serialize, Deserialize, Default, Clone, Copy, PartialEq)]
pub struct Tokens {
    /// 没走缓存的输入
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn add(&mut self, o: &Tokens) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }
    fn sub(&self, o: &Tokens) -> Tokens {
        Tokens {
            input: self.input.saturating_sub(o.input),
            output: self.output.saturating_sub(o.output),
            cache_read: self.cache_read.saturating_sub(o.cache_read),
            cache_write: self.cache_write.saturating_sub(o.cache_write),
        }
    }
}

/// 一个任务的用量：全部，和按天分（键是本地日期的天数编号，见 day_of）
#[derive(Debug, Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct Usage {
    pub all: Tokens,
    pub days: BTreeMap<i64, Tokens>,
    /// 按小时分（本地时间的小时编号，见 hour_of）
    pub hours: BTreeMap<i64, Tokens>,
}

impl Usage {
    pub fn add(&mut self, o: &Usage) {
        self.all.add(&o.all);
        for (d, t) in &o.days {
            self.days.entry(*d).or_default().add(t);
        }
        for (h, t) in &o.hours {
            self.hours.entry(*h).or_default().add(t);
        }
    }
    /// 从第 from 天（含）起加起来
    pub fn since(&self, from: i64) -> Tokens {
        let mut t = Tokens::default();
        for (_, x) in self.days.range(from..) {
            t.add(x);
        }
        t
    }
}

/// 本地日期的天数编号：tz_ms 是本地时区比 UTC 快多少毫秒
pub fn day_of(at_ms: i64, tz_ms: i64) -> i64 {
    (at_ms + tz_ms).div_euclid(86_400_000)
}

/// 本地时间的小时编号
pub fn hour_of(at_ms: i64, tz_ms: i64) -> i64 {
    (at_ms + tz_ms).div_euclid(3_600_000)
}

/// 一个记录文件数到哪儿了
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Count {
    mark: Mark,
    tz: i64,
    sum: ByModel,
    /// Claude：同一条回复按 id 只留最后一行（最后一行的 output 才是全的）。最近这些还可能再写，先不加进 sum
    open: VecDeque<(String, i64, String, Tokens)>,
    /// Codex：上一次的累计数、当时用的模型
    prev: Tokens,
    model: String,
}

/// 同一条回复的几行隔不了多远：留最近这么多条就够
const OPEN: usize = 400;

/// 数过的（存盘，重开 ADE 接着数）；第二个是有没有新的要存
static CACHE: Mutex<Option<(HashMap<PathBuf, Count>, bool)>> = Mutex::new(None);
const FILE: &str = "tokens.json";

fn with<R>(f: impl FnOnce(&mut (HashMap<PathBuf, Count>, bool)) -> R) -> R {
    f(CACHE.lock().unwrap().get_or_insert_with(|| (crate::grow::load(FILE), false)))
}

/// 有新数的就存一份；已经不在的文件不留
pub fn save() {
    let all = with(|c| std::mem::take(&mut c.1).then(|| {
        c.0.retain(|p, _| p.exists());
        c.0.clone()
    }));
    if let Some(all) = all {
        crate::grow::save(FILE, &all);
    }
}

/// 按模型分的用量（键是模型 id，比如 claude-opus-5-5、gpt-6.3-astra；读不到的记「未知」）
pub type ByModel = BTreeMap<String, Usage>;

/// 几个模型加起来
pub fn total(m: &ByModel) -> Usage {
    let mut u = Usage::default();
    for x in m.values() {
        u.add(x);
    }
    u
}

pub fn put(m: &mut ByModel, model: &str, at: i64, t: &Tokens, tz_ms: i64) {
    let u = m.entry(model.to_string()).or_default();
    u.all.add(t);
    u.days.entry(day_of(at, tz_ms)).or_default().add(t);
    u.hours.entry(hour_of(at, tz_ms)).or_default().add(t);
}

/// 一个任务的记录用了多少，按模型分（只读新长出来的）
pub fn of_file(path: &Path, codex: bool, tz_ms: i64) -> ByModel {
    let mut c = with(|m| m.0.get(path).cloned()).filter(|c| c.tz == tz_ms).unwrap_or_else(|| Count::new(tz_ms));
    let mut mark = std::mem::take(&mut c.mark);
    let new = crate::grow::read(&mut mark, path, &mut c, Default::default(), |c| *c = Count::new(tz_ms), |c, l| if codex { c.codex(l) } else { c.claude(l) });
    c.mark = mark;
    let out = c.total();
    if new {
        with(|m| {
            m.0.insert(path.to_path_buf(), c);
            m.1 = true;
        });
    }
    out
}

/// Gemini 的会话库不是一行行往后长的：样子没变就用存着的数
pub fn of_db(path: &Path, look: u64, tz_ms: i64, make: impl FnOnce() -> ByModel) -> ByModel {
    if let Some(c) = with(|m| m.0.get(path).filter(|c| c.tz == tz_ms && c.mark.len == look).cloned()) {
        return c.sum;
    }
    let sum = make();
    if !sum.is_empty() {
        with(|m| {
            m.0.insert(path.to_path_buf(), Count { mark: Mark::of(look), tz: tz_ms, sum: sum.clone(), ..Default::default() });
            m.1 = true;
        });
    }
    sum
}

fn num(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn has(raw: &[u8], what: &str) -> bool {
    memchr::memmem::find(raw, what.as_bytes()).is_some()
}

impl Count {
    fn new(tz: i64) -> Self {
        Count { tz, model: "未知".into(), ..Default::default() }
    }

    fn total(&self) -> ByModel {
        let mut out = self.sum.clone();
        for (_, at, model, t) in &self.open {
            settle(&mut out, model, *at, t, self.tz);
        }
        out
    }

    fn claude(&mut self, raw: &[u8]) {
        if !has(raw, "\"usage\"") {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(raw) else { return };
        let Some(m) = v.get("message") else { return };
        let (Some(id), Some(u)) = (m.get("id").and_then(Value::as_str), m.get("usage")) else { return };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).unwrap_or(0);
        let t = Tokens { input: num(u, "input_tokens"), output: num(u, "output_tokens"), cache_read: num(u, "cache_read_input_tokens"), cache_write: num(u, "cache_creation_input_tokens") };
        let model = m.get("model").and_then(Value::as_str).unwrap_or("未知").to_string();
        self.open.retain(|x| x.0 != id);
        self.open.push_back((id.to_string(), at, model, t));
        if self.open.len() > OPEN {
            if let Some((_, at, model, t)) = self.open.pop_front() {
                settle(&mut self.sum, &model, at, &t, self.tz);
            }
        }
    }

    /// Codex 记的是累计数：每次比上一次多出来的，算到那一天、当时用的模型（turn_context 里写着）
    fn codex(&mut self, raw: &[u8]) {
        if has(raw, "\"turn_context\"") {
            if let Some(m) = serde_json::from_slice::<Value>(raw).ok().and_then(|v| v.pointer("/payload/model").and_then(Value::as_str).map(str::to_string)) {
                self.model = m;
            }
            return;
        }
        if !has(raw, "\"token_count\"") {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(raw) else { return };
        let Some(x) = v.pointer("/payload/info/total_token_usage") else { return };
        let cached = num(x, "cached_input_tokens");
        let t = Tokens { input: num(x, "input_tokens").saturating_sub(cached), output: num(x, "output_tokens"), cache_read: cached, cache_write: num(x, "cache_write_input_tokens") };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(parse_rfc3339_ms).unwrap_or(0);
        put(&mut self.sum, &self.model, at, &t.sub(&self.prev), self.tz);
        self.prev = t;
    }
}

/// <synthetic> 是 Claude Code 自己补的占位消息，不算
fn settle(out: &mut ByModel, model: &str, at: i64, t: &Tokens, tz: i64) {
    if model != "<synthetic>" {
        put(out, model, at, t, tz);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude_usage(text: &str, tz: i64) -> ByModel {
        let mut c = Count::new(tz);
        text.lines().for_each(|l| c.claude(l.as_bytes()));
        c.total()
    }
    fn codex_usage(text: &str, tz: i64) -> ByModel {
        let mut c = Count::new(tz);
        text.lines().for_each(|l| c.codex(l.as_bytes()));
        c.total()
    }

    #[test]
    fn counts_claude_once_per_reply() {
        let text = [
            r#"{"timestamp":"2026-12-14T10:00:00.000Z","message":{"id":"a","model":"claude-opus-5-5","usage":{"input_tokens":5,"output_tokens":1,"cache_read_input_tokens":100,"cache_creation_input_tokens":10}}}"#,
            r#"{"timestamp":"2026-12-14T10:00:01.000Z","message":{"id":"a","model":"claude-opus-5-5","usage":{"input_tokens":5,"output_tokens":40,"cache_read_input_tokens":100,"cache_creation_input_tokens":10}}}"#,
            r#"{"timestamp":"2026-12-15T10:00:00.000Z","message":{"id":"b","model":"claude-haiku-5-5","usage":{"input_tokens":2,"output_tokens":3,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
        ]
        .join("\n");
        let m = claude_usage(&text, 0);
        assert_eq!(m["claude-opus-5-5"].all, Tokens { input: 5, output: 40, cache_read: 100, cache_write: 10 });
        let u = total(&m);
        assert_eq!(u.all, Tokens { input: 7, output: 43, cache_read: 100, cache_write: 10 });
        let today = day_of(parse_rfc3339_ms("2026-12-15T00:00:00.000Z").unwrap(), 0);
        assert_eq!(u.since(today), Tokens { input: 2, output: 3, cache_read: 0, cache_write: 0 });
        // 东八区：UTC 12-14 10:00 是本地 12-14 18:00，还是前一天
        assert_eq!(total(&claude_usage(&text, 8 * 3_600_000)).since(today), Tokens { input: 2, output: 3, cache_read: 0, cache_write: 0 });
    }

    #[test]
    fn counts_codex_cumulative() {
        let text = [
            r#"{"timestamp":"2026-12-14T10:00:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":10}}}}"#,
            r#"{"timestamp":"2026-12-15T10:00:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":300,"cached_input_tokens":200,"output_tokens":25}}}}"#,
        ]
        .join("\n");
        let u = total(&codex_usage(&text, 0));
        assert_eq!(u.all, Tokens { input: 100, output: 25, cache_read: 200, cache_write: 0 });
        let today = day_of(parse_rfc3339_ms("2026-12-15T00:00:00.000Z").unwrap(), 0);
        assert_eq!(u.since(today), Tokens { input: 60, output: 15, cache_read: 140, cache_write: 0 });
    }
}

