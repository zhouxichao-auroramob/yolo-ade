//! 语音助手：在 ADE 里任何地方说一句（或者打一句），小模型看着屏幕一步步替用户做完，做完接着听。
//! 这里只管「想」：给它眼前的画面、做过的步骤，要看图时附一张 ADE 窗口的截图，它答接下来的几步。动手、要不要先问一声，都在页面（pilot.js、hands.js）。
use crate::asr::Job;
use crate::quick::{json_in, Quick};
use crate::Shared;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

const SYS: &str = include_str!("pilot_prompt.txt");
const HELLO: &str = "<screen>\n页面：没打开任务\n</screen>\n<said via=\"voice\">打开用量</said>";

/// 两个轮着用：你接着往下说时，前一句不等它答完，另一个马上接手
static BRAINS: [Quick; 2] = [Quick::voice(JOB), Quick::voice(JOB)];
const JOB: Job = Job { what: "voice", sys: SYS, hello: HELLO, note: "按上面的格式只输出 JSON，不用任何工具（有截图时只看那张图）", ok: |r| r.contains("\"acts\""), model: None, effort: None };

pub fn warm(app: &Shared) {
    BRAINS.iter().for_each(|b| b.warm(app));
}
pub fn close_idle() {
    BRAINS.iter().for_each(Quick::close_idle);
}

/// 每样动作少了哪几格就没法做
const DOS: &[(&str, &[&str])] = &[
    ("say", &["text"]), ("new", &["text"]), ("open", &["id"]), ("project", &["id"]), ("panel", &["id"]), ("terminal", &["id"]), ("click", &["id"]), ("menu", &["id"]),
    ("type", &["id"]), ("key", &["id"]), ("scroll", &["text"]), ("read", &["id"]), ("look", &[]), ("point", &["text"]), ("close", &[]), ("stop", &[]), ("person", &["name", "text"]), ("tell", &["text"]),
];

/// screen：页面写好的眼前的画面；id：眼前的任务；typed：打字来的；end：他已经停下来不说了，不能再等；did：为这句已经做过的；img：截图
pub fn read(app: &Shared, id: &str, screen: &str, said: &str, typed: bool, did: &str, img: Option<&Path>, end: bool) -> Result<Value, String> {
    let said = said.trim();
    if said.is_empty() {
        return Err("没有内容".into());
    }
    let talk = if id.is_empty() { String::new() } else { crate::asr::talk_tail(app, id, if did.is_empty() { 1500 } else { 600 }) };
    let did = if did.is_empty() { String::new() } else { format!("\n<did>\n{did}\n</did>") };
    let q = format!("<screen>\n{screen}\n</screen>\n<conversation>\n{talk}\n</conversation>\n<said via=\"{}\"{}>{said}</said>{did}", if typed { "keyboard" } else { "voice" }, if end { " end=\"true\"" } else { "" });
    let wait = Duration::from_secs(if img.is_some() { 40 } else { 20 });
    let brain = BRAINS.iter().find(|b| b.free()).unwrap_or(&BRAINS[0]);
    let from = yade_core::now_ms();
    let r = brain.see(app, &q, img, wait, |r| json_in(r).filter(good));
    note(screen.lines().next().unwrap_or_default(), said, end, yade_core::now_ms() - from, &r);
    let mut v = r?;
    brain.renew(app);
    for a in v["acts"].as_array_mut().into_iter().flatten() {
        // 「!」「/」开头的会被当成命令：只有你自己打的才算
        if !typed && matches!(a["do"].as_str(), Some("say" | "new" | "type")) {
            let t = a["text"].as_str().unwrap_or_default().trim_start_matches(['!', '！', '/', ' ']).to_string();
            a["text"] = t.into();
        }
        // 新任务的项目名，模型有时写在 name 里
        if a["do"] == "new" && a["id"].as_str().unwrap_or_default().is_empty() {
            a["id"] = a["name"].clone();
        }
        // 发给人的：名字先对上通讯录，对不上的给几个让你点
        if a["do"] == "person" {
            match crate::asr::person(a["name"].as_str().unwrap_or_default()) {
                Ok(n) => a["name"] = n.into(),
                Err(l) => a["options"] = l.into(),
            }
        }
    }
    Ok(v)
}

/// 最近 200 句：听到什么、答了什么、用了多久。只存在本机，出了问题能回头看
fn note(page: &str, said: &str, end: bool, ms: i64, r: &Result<Value, String>) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = crate::asr::voice_dir().map(|d| d.join("pilot.jsonl")) else { return };
    let line = serde_json::json!({ "at": yade_core::now_ms(), "page": page, "said": said, "end": end, "ms": ms, "answer": r.as_ref().map_or_else(|e| Value::from(e.as_str()), |v| v["acts"].clone()) }).to_string();
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let l: Vec<&str> = old.lines().chain([line.as_str()]).collect();
    if let Err(e) = std::fs::write(&p, l[l.len().saturating_sub(200)..].join("\n") + "\n") {
        eprintln!("语音记录没写进去：{e}");
    }
}

fn good(v: &Value) -> bool {
    v["acts"].as_array().is_some_and(|l| {
        l.iter().all(|a| {
            DOS.iter().find(|d| a["do"] == d.0).is_some_and(|d| d.1.iter().all(|k| a[*k].as_str().is_some_and(|t| !t.trim().is_empty())))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn half_an_answer_does_not_count() {
        let one = |a: Value| good(&json!({ "acts": [a] }));
        assert!(one(json!({"do": "say", "text": "改一下"})));
        assert!(!one(json!({"do": "say", "text": " "})));
        assert!(!one(json!({"do": "person", "text": "在吗"})));
        assert!(!one(json!({"do": "click"})));
        assert!(!one(json!({"do": "delete", "id": "T1"})));
        assert!(one(json!({"do": "look"})));
        assert!(good(&json!({"mine": false, "acts": []})));
        assert!(!good(&json!({"do": "say", "text": "旧格式"})));
    }

    /// 真模型：从标准输入一行一个 {screen, said, did, img}，回一行答案。给页面测试当脑子用，走的就是正式的提示和模型
    #[test]
    #[ignore]
    fn brain_pipe() {
        use std::io::{BufRead, Write};
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            let v: Value = serde_json::from_str(&l).unwrap();
            let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            let img = v["img"].as_str().map(Path::new);
            let r = read(&app, "", &s("screen"), &s("said"), v["typed"] == true, &s("did"), img, v["end"] == true).unwrap_or_else(|e| json!({ "error": e }));
            let mut o = std::io::stdout();
            writeln!(o, "@@{r}").unwrap();
            o.flush().unwrap();
        }
        BRAINS.iter().for_each(Quick::close);
    }
}
