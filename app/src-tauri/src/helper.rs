//! 在后台帮忙的小模型：听写改错字、写进展、翻译这些各用哪个模型、用了多少。
//! 语音用的可以在「模型」里换；没换过就跟着任务的主 agent：同一家，用最快的一档。

use crate::Shared;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use yade_core::model::ModelSpec;

const KEY: &str = "voice-spec";

/// 你给语音选的模型；没选过是 None
pub fn chosen(app: &Shared) -> Option<ModelSpec> {
    app.store.setting(KEY).and_then(|v| serde_json::from_str(&v).ok()).filter(crate::valid_spec).filter(|s: &ModelSpec| crate::asr::can_stay(&s.cli))
}

pub fn choose(app: &Shared, spec: Option<ModelSpec>) -> Result<(), String> {
    let v = match &spec {
        Some(s) if !crate::valid_spec(s) => return Err("模型写得不对".into()),
        Some(s) if !crate::asr::can_stay(&s.cli) => return Err("语音只能用 Claude、Codex、Gemini 的模型".into()),
        Some(s) => serde_json::to_string(s).map_err(|e| e.to_string())?,
        None => String::new(),
    };
    app.store.set_setting(KEY, &v).map_err(|e| e.to_string())
}

/// 这一家给语音用的那档：要快，又要改得准。
/// Claude 用中档、低思考：拿真录音比过，比最小的那个多改对三分之一，一次也就慢半秒
fn fast(app: &Shared, cli: &str) -> ModelSpec {
    let model = if cli == "claude" { Some("sonnet".into()) } else { crate::suggest::cheap_model(app, cli) };
    ModelSpec { cli: cli.into(), model, effort: Some("low".into()), host: None }
}

/// 语音依次用哪几个：你选的；没选就是这个任务主 agent 的那家。后面的是它不能用时的替补
pub fn for_voice(app: &Shared, id: &str) -> Vec<ModelSpec> {
    chosen_first(chosen(app), clis_for(app, id).iter().map(|c| fast(app, c)).collect())
}

fn chosen_first(chosen: Option<ModelSpec>, mut rest: Vec<ModelSpec>) -> Vec<ModelSpec> {
    if let Some(s) = &chosen {
        rest.retain(|r| r.cli != s.cli);
    }
    chosen.into_iter().chain(rest).collect()
}

/// 这个任务的小活依次给哪几家：主 agent 那家在前，后面按剩得多少。
/// 开了「我说的转英文」的任务，中文不交给 Claude（你自己选了它的除外）
pub fn clis_for(app: &Shared, id: &str) -> Vec<String> {
    let main = app.store.tasks().into_iter().find(|t| t.id == id).map(|t| t.cli).unwrap_or_else(|| crate::coordinator_spec(app).cli);
    main_first(&main, crate::suggest::by_room(app), crate::translate::conf(app, id).input)
}

fn main_first(main: &str, by_room: Vec<String>, no_claude: bool) -> Vec<String> {
    let mut clis: Vec<String> = by_room.into_iter().filter(|c| crate::asr::can_stay(c) && !(no_claude && c == "claude")).collect();
    clis.sort_by_key(|c| c != main);
    clis
}

/// 中等的那档、低思考：要动脑子、又得等着看结果的活。
/// 比过低和中两种思考深度：写出来差不多，低的 GPT 快一半、Gemini 快三分之一，Claude 一样快
pub fn middle(app: &Shared, cli: &str) -> ModelSpec {
    ModelSpec { cli: cli.into(), model: middle_of(cli, &crate::suggest::variants_of(app, cli)), effort: Some("low".into()), host: None }
}

fn middle_of(cli: &str, vars: &[String]) -> Option<String> {
    match cli {
        "claude" => Some("sonnet".into()),
        "codex" => vars.iter().find(|v| v.ends_with("-sol")).cloned(),
        _ => vars.iter().find(|v| v.starts_with("gemini") && !v.contains("orchestrator")).cloned(),
    }
}

// ---------- 用了多少 ----------

/// 几次、读了多少、写了多少（token）
#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Debug)]
pub struct Used {
    pub n: u64,
    pub input: u64,
    pub output: u64,
}
impl std::ops::AddAssign for Used {
    fn add_assign(&mut self, u: Used) {
        self.n += u.n;
        self.input += u.input;
        self.output += u.output;
    }
}
/// 哪天 → 「用处|哪家|型号」→ 用量。只留 14 天
type Days = BTreeMap<String, BTreeMap<String, Used>>;
static USED: Mutex<Option<Days>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/helper_used.json")
}

fn with<T>(f: impl FnOnce(&mut Days) -> T) -> T {
    let mut g = USED.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()))
}

pub fn add(what: &str, cli: &str, model: &str, (input, output): (u64, u64)) {
    with(|days| {
        *days.entry(crate::ymd(yade_core::now_ms())).or_default().entry(format!("{what}|{cli}|{model}")).or_default() += Used { n: 1, input, output };
        while days.len() > 14 {
            days.pop_first();
        }
        if let Ok(t) = serde_json::to_string(days) {
            let _ = std::fs::write(file(), t);
        }
    });
}

/// 一行输出里的用量：(读, 写)。读的里面算上了缓存
pub fn used_of(cli: &str, v: &serde_json::Value) -> Option<(u64, u64)> {
    let n = |v: &serde_json::Value, l: &[&str]| l.iter().map(|k| v[*k].as_u64().unwrap_or(0)).sum::<u64>();
    match cli {
        "claude" if v["type"] == "result" => Some((n(&v["usage"], &["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]), n(&v["usage"], &["output_tokens"]))),
        "agy" if v["event"] == "result" => Some((n(&v["result"]["usage"], &["input_tokens"]), n(&v["result"]["usage"], &["output_tokens"]))),
        "codex" if v["method"] == "thread/tokenUsage/updated" => Some((n(&v["params"]["tokenUsage"]["last"], &["inputTokens"]), n(&v["params"]["tokenUsage"]["last"], &["outputTokens"]))),
        _ => None,
    }
}

/// 给「模型」里看：语音现在用的和选没选过，每个用处今天、近 14 天各用了多少
pub fn info(app: &Shared, id: &str) -> serde_json::Value {
    let today = crate::ymd(yade_core::now_ms());
    let rows = with(|days| {
        let mut m: BTreeMap<String, (Used, Used)> = BTreeMap::new();
        for (d, l) in days.iter() {
            for (k, u) in l {
                let (t, all) = m.entry(k.clone()).or_default();
                *all += *u;
                if *d == today {
                    *t += *u;
                }
            }
        }
        m
    });
    let rows: Vec<_> = rows.iter().filter_map(|(k, (today, all))| {
        let mut p = k.splitn(3, '|');
        Some(serde_json::json!({"what": p.next()?, "cli": p.next()?, "model": p.next()?, "today": today, "all": all}))
    }).collect();
    serde_json::json!({"voice": for_voice(app, id).first(), "chosen": chosen(app).is_some(), "used": rows})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn voice_follows_the_main_agent_unless_you_chose() {
        let room = || vec!["agy".to_string(), "kimi".into(), "codex".into(), "claude".into()];
        assert_eq!(main_first("claude", room(), false), ["claude", "agy", "codex"]);
        assert_eq!(main_first("claude", room(), true), ["agy", "codex"], "转英文的任务不把中文给 Claude");
        assert_eq!(main_first("kimi", room(), false), ["agy", "codex", "claude"], "主 agent 不能常驻：用剩得最多的");
        let mine = ModelSpec { cli: "codex".into(), model: Some("x".into()), ..Default::default() };
        let rest = || vec![ModelSpec::cli("claude"), ModelSpec::cli("codex")];
        assert_eq!(chosen_first(Some(mine.clone()), rest()), [mine, ModelSpec::cli("claude")]);
        assert_eq!(chosen_first(None, rest()), rest());
    }

    #[test]
    fn reads_usage_of_each_cli() {
        assert_eq!(used_of("claude", &json!({"type": "result", "usage": {"input_tokens": 4, "cache_creation_input_tokens": 6, "cache_read_input_tokens": 100, "output_tokens": 9}})), Some((110, 9)));
        assert_eq!(used_of("agy", &json!({"event": "result", "result": {"usage": {"input_tokens": 50, "cache_read_tokens": 40, "output_tokens": 3}}})), Some((50, 3)));
        assert_eq!(used_of("codex", &json!({"method": "thread/tokenUsage/updated", "params": {"tokenUsage": {"last": {"inputTokens": 7, "outputTokens": 2}}}})), Some((7, 2)));
        assert_eq!(used_of("claude", &json!({"type": "assistant"})), None);
    }

    #[test]
    fn middle_model_skips_the_biggest() {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(middle_of("codex", &v(&["a-astra", "a-sol", "b-sol"])).as_deref(), Some("a-sol"));
        assert_eq!(middle_of("agy", &v(&["agy", "gemini-pro-orchestrator", "gemini-x"])).as_deref(), Some("gemini-x"));
    }
}
