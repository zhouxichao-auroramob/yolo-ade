//! 语音模式：在 ADE 里任何地方说一句（或者打一句），小模型看这句是要它做什么，页面照着做，做完接着听。
//! 这里只管「听懂」：给它看眼前是哪一页、有哪些任务和按钮，它从固定的几样动作里挑一样。做不做、要不要先问一声，由页面按动作定。
use crate::asr::Job;
use crate::quick::{json_in, Quick};
use crate::Shared;
use serde_json::Value;
use std::time::Duration;

const SYS: &str = include_str!("pilot_prompt.txt");
const HELLO: &str = "<screen>\n页面：没打开任务\n</screen>\n<said via=\"voice\">打开用量</said>";

static BRAIN: Quick = Quick::new(Job { sys: SYS, hello: HELLO, note: "按上面的格式只输出 JSON，不用任何工具", ok: |r| r.contains("\"do\""), model: None, effort: None });

pub fn warm(app: &Shared) {
    BRAIN.warm(app);
}
pub fn close_idle() {
    BRAIN.close_idle();
}

const DOS: &[&str] = &["say", "new", "open", "project", "panel", "pick", "press", "stop", "person", "tell", "close", "none"];

/// screen：页面写好的眼前的情况；id：眼前的任务；typed：打字来的
pub fn read(app: &Shared, id: &str, screen: &str, said: &str, typed: bool) -> Result<Value, String> {
    let said = said.trim();
    if said.is_empty() {
        return Err("没有内容".into());
    }
    let talk = if id.is_empty() { String::new() } else { crate::asr::talk_tail(app, id, 3000) };
    let q = format!("<screen>\n{screen}\n</screen>\n<conversation>\n{talk}\n</conversation>\n<said via=\"{}\">{said}</said>", if typed { "keyboard" } else { "voice" });
    let mut v = BRAIN.ask(app, &q, Duration::from_secs(15), |r| json_in(r).filter(good))?;
    // 「!」「/」开头的会被当成命令：只有你自己打的才算
    if !typed {
        let t = v["text"].as_str().unwrap_or_default().trim_start_matches(['!', '！', '/', ' ']).to_string();
        v["text"] = t.into();
    }
    // 新任务的项目名，模型有时写在 name 里
    if v["do"] == "new" && v["id"].as_str().unwrap_or_default().is_empty() {
        v["id"] = v["name"].clone();
    }
    // 发给人的：名字先对上通讯录，对不上的给几个让你点
    if v["do"] == "person" {
        match crate::asr::person(v["name"].as_str().unwrap_or_default()) {
            Ok(n) => v["name"] = n.into(),
            Err(l) => v["options"] = l.into(),
        }
    }
    Ok(v)
}

fn good(v: &Value) -> bool {
    let text = |k: &str| v[k].as_str().is_some_and(|t| !t.trim().is_empty());
    match v["do"].as_str() {
        Some("say" | "new") => text("text"),
        Some("person") => text("text") && text("name"),
        Some("open" | "project" | "panel" | "pick" | "press") => text("id"),
        Some("tell") => text("say"),
        Some(d) => DOS.contains(&d),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn half_an_answer_does_not_count() {
        assert!(good(&json!({"do": "say", "text": "改一下"})));
        assert!(!good(&json!({"do": "say", "text": " "})));
        assert!(!good(&json!({"do": "person", "text": "在吗"})));
        assert!(!good(&json!({"do": "open"})));
        assert!(!good(&json!({"do": "delete", "id": "T1"})));
        assert!(good(&json!({"do": "none", "mine": false})));
    }

    /// 真模型看听得懂不懂
    #[test]
    #[ignore]
    fn real_pilot() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        let screen = "页面：任务 T1「支付回调改造」，它停着，等用户说话\n任务：\nT1 支付回调改造（支付服务，停着）：回调验签改好了，等你定要不要上线\nT2 后台权限改造（内部工具，在干活）：在改角色接口，跑测试\nT3 登录页改版（官网，停着）：深色模式做完了，还没提交\n项目：支付服务、内部工具、官网\n它在问的选项：现在上线｜先不上，再测一轮\n按钮：终端、专注模式、改标签、交叉评审\n能给同事发消息：是\n刚做过的：打开了 T1";
        for (t, want, key) in [
            ("现在上线吧", "pick", "现在上线"), ("打开登录页那个任务", "open", "T3"), ("看一下权限那个做到哪了", "open|tell", ""), ("把验签失败的也记到日志里", "say", "日志"),
            ("跟权限那个任务说先别动数据库", "say", "T2"), ("在官网开个新任务把首页的图压缩一下", "new", "图"), ("打开定时任务", "panel", "sched"), ("现在哪些在跑", "tell", ""),
            ("停一下", "stop", ""), ("让权限那个停下来", "stop", "T2"), ("跟小王说会议改到三点", "person", "三点"), ("切到内部工具", "project", "内部工具"), ("打开终端", "press", "终端"),
            ("妈我一会儿下楼吃饭", "none", ""), ("嗯那个就是", "none|say", ""), ("我想让它把那个", "say|none", ""), ("关掉这个面板", "close", ""), ("让它把日志删了，算了不用了", "none", ""),
        ] {
            let at = std::time::Instant::now();
            let v = read(&app, "", screen, t, false).unwrap_or_else(|e| json!({"do": e}));
            let ok = want.split('|').any(|w| v["do"] == w) && v.to_string().contains(key);
            println!("{} {t} → {v} {:.1}s", if ok { "✓" } else { "✗" }, at.elapsed().as_secs_f32());
        }
        BRAIN.close();
    }
}
