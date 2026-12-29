//! 边说边改错字：单独一个快的模型，只管把听到的话改对，一次一秒多，说话的时候一直在改。
//! 听没听完、是不是指令、发不发，还是停下来后由 asr::read 判断；两边各用各的进程，不互相等。

use crate::asr::{self, Fixer, Job};
use crate::Shared;
use std::sync::Mutex;
use std::time::Duration;

const SYS: &str = include_str!("hearfix_prompt.txt");
const HELLO: &str = "<a>你好</a>\n<b>你好</b>";
/// 边说边改，晚了就没用了
const WAIT: Duration = Duration::from_secs(4);
/// 对话攒长了会变慢，问够这么多次换个新的
const TURNS: u32 = 60;
const IDLE: i64 = 15 * 60_000;

/// 上次用的时间；给它看过的场景记在 Fixer.bg，没变就不再给
static HELD: Mutex<Option<(i64, Fixer)>> = Mutex::new(None);

fn start(app: &Shared, id: &str) -> Option<Fixer> {
    asr::start_one(app, id, &Job { what: "voice", sys: SYS, hello: HELLO, note: "按上面说的只输出改好的话，不用任何工具", ok: |r| r.contains("你好"), model: None, effort: None }, None)
}

/// 开始说话时：起好，把这个任务的场景先给它看过
pub fn prime(app: &Shared, id: &str) {
    let (app, id) = (app.clone(), id.to_string());
    std::thread::spawn(move || {
        let scene = asr::live_scene(&app, &id);
        let mut h = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if !h.as_mut().is_some_and(|(_, f)| f.turns < TURNS && f.alive() && asr::still_right(&app, &id, f)) {
            *h = None;
            *h = start(&app, &id).map(|f| (0, f));
        }
        let Some((at, f)) = h.as_mut() else { return };
        *at = yade_core::now_ms();
        if f.bg != scene {
            if f.talk(&format!("{scene}\n\n{HELLO}"), Duration::from_secs(20)).is_some() {
                f.bg = scene;
            } else {
                *h = None;
            }
        }
    });
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Fixed {
    /// 改好的
    Text(String),
    /// 他叫你把说过的全擦掉
    Clear,
    /// 还没起好、正忙：等会儿再来
    Wait,
    /// 没答上来、答得不像话
    Fail,
}

/// 改一次。done 是更前面已经整理好的（只用来看上下文），heard 是要改的那段，shown 是它在屏幕上现在的样子，also 是另一个识别器听到的整段
pub fn fix(done: &str, heard: &str, shown: &str, also: &str) -> Fixed {
    let Ok(mut h) = HELD.try_lock() else { return Fixed::Wait };
    let Some((at, f)) = h.as_mut() else { return Fixed::Wait };
    *at = yade_core::now_ms();
    let part = |k: &str, t: &str| if t.is_empty() { String::new() } else { format!("<{k}>{t}</{k}>\n") };
    let ask = format!("{}{}<a>{heard}</a>\n<b>{also}</b>", part("done", done), part("shown", if shown == heard { "" } else { shown }));
    let Some(out) = f.talk(&ask, WAIT) else {
        // 迟到的答案会串到下一句：不能再用，下次说话时换新的
        *h = None;
        return Fixed::Fail;
    };
    if out.trim() == "<clear>" {
        return Fixed::Clear;
    }
    sane(heard, also, &out).map_or(Fixed::Fail, Fixed::Text)
}

/// 只收「同一句话改了几个字」：答非所问、丢了一半、多出一截的不要
fn sane(heard: &str, also: &str, out: &str) -> Option<String> {
    let out = out.trim();
    let n = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).count();
    let (was, now) = (n(heard), n(out));
    let ok = !out.is_empty() && !out.contains(['\n', '<']) && now * 10 >= was * 6 && now * 10 <= was * 13 + 60 && !crate::sounds::made_up(&format!("{heard}{also}"), out);
    ok.then(|| out.to_string())
}

pub fn close_idle() {
    if let Ok(mut h) = HELD.try_lock() {
        if h.as_ref().is_some_and(|x| yade_core::now_ms() - x.0 > IDLE) {
            *h = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真场景：打印某个任务给改字模型看的那段，比提示、比模型用。TASK=任务编号
    #[test]
    #[ignore]
    fn print_scene() {
        let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
        let app: Shared = std::sync::Arc::new(crate::App { store, scanner: Default::default(), terminals: Default::default() });
        println!("{}", asr::live_scene(&app, &std::env::var("TASK").unwrap()));
    }

    #[test]
    fn keeps_only_small_corrections() {
        assert_eq!(sane("先放办法群里", "先放缓存里", " 先放缓存里 ").as_deref(), Some("先放缓存里"));
        assert_eq!(sane("先存到瑞迪斯", "先存到redis", "先存到 Redis").as_deref(), Some("先存到 Redis"));
        assert_eq!(sane("先看一下昨天的留存再说", "", "先看"), None, "丢了一大截");
        assert_eq!(sane("部署了吗", "", "已经部署好了，昨天晚上八点发布到线上，目前一切正常"), None, "在回答，不是在改字");
        assert_eq!(sane("看一下留存", "", "看一下留存\n没有要改的"), None);
        assert_eq!(sane("看一下留存", "", ""), None);
    }
}
