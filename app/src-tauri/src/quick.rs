//! 常驻的小模型：起一次要好几秒，起好后问一句一两秒。各个用处各留一个，十几分钟没用就关掉。
use crate::asr::{Fixer, Job};
use crate::Shared;
use std::sync::Mutex;
use std::time::Duration;

/// 用哪家、哪一档
enum Pick {
    /// 剩得最多的那家，最便宜的一档
    Roomiest,
    /// 你给语音选的那个（见 helper::for_voice）
    Voice,
    Cheapest(&'static str),
    Middle(&'static str),
}

pub struct Quick {
    pub job: Job<'static>,
    pick: Pick,
    held: Mutex<Option<(i64, Fixer)>>,
}

impl Quick {
    const fn with(pick: Pick, job: Job<'static>) -> Self {
        Quick { job, pick, held: Mutex::new(None) }
    }
    pub const fn new(job: Job<'static>) -> Self {
        Self::with(Pick::Roomiest, job)
    }
    pub const fn voice(job: Job<'static>) -> Self {
        Self::with(Pick::Voice, job)
    }
    pub const fn of(cli: &'static str, job: Job<'static>) -> Self {
        Self::with(Pick::Cheapest(cli), job)
    }
    pub const fn middle(cli: &'static str, job: Job<'static>) -> Self {
        Self::with(Pick::Middle(cli), job)
    }

    fn start(&self, app: &Shared) -> Option<Fixer> {
        match self.pick {
            Pick::Roomiest => crate::suggest::by_room(app).iter().find_map(|c| Fixer::start(app, c, &self.job)),
            Pick::Voice => crate::asr::start_one(app, "", &self.job, None),
            Pick::Cheapest(cli) => Fixer::start(app, cli, &self.job),
            Pick::Middle(cli) => {
                let s = crate::helper::middle(app, cli);
                Fixer::start(app, cli, &Job { model: s.model.as_deref(), effort: s.effort.as_deref(), ..self.job })
            }
        }
    }

    /// 问一句。答坏了、没答上来换个新的再问一次；ok 看这次答得能不能用
    pub fn ask<T>(&self, app: &Shared, text: &str, wait: Duration, ok: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        self.see(app, text, None, wait, ok)
    }
    /// 同上，带一张图
    pub fn see<T>(&self, app: &Shared, text: &str, img: Option<&std::path::Path>, wait: Duration, ok: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        let mut h = self.held.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..2 {
            if !h.as_mut().is_some_and(|(_, f)| f.turns < 30 && f.alive()) {
                *h = None;
                *h = Some((0, self.start(app).ok_or("没有能用的模型（Claude、Codex、Gemini 要登录一个）")?));
            }
            let (at, f) = h.as_mut().ok_or("模型没起来")?;
            *at = yade_core::now_ms();
            if let Some(t) = f.talk_see(text, img, wait).as_deref().and_then(&ok) {
                return Ok(t);
            }
            *h = None;
        }
        Err("模型没答上来，再试一次".into())
    }

    /// 先起好，用的时候不等
    pub fn warm(&'static self, app: &Shared) {
        let app = app.clone();
        std::thread::spawn(move || {
            let Ok(mut h) = self.held.try_lock() else { return };
            if !h.as_mut().is_some_and(|(_, f)| f.alive()) {
                *h = None;
                *h = self.start(&app).map(|f| (yade_core::now_ms(), f));
            }
        });
    }

    /// 马上关掉
    #[allow(dead_code)]
    pub fn close(&self) {
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn close_idle(&self) {
        if let Ok(mut h) = self.held.try_lock() {
            if h.as_ref().is_some_and(|x| yade_core::now_ms() - x.0 > 15 * 60_000) {
                *h = None;
            }
        }
    }
}

/// 答的那段里的 JSON
pub fn json_in(t: &str) -> Option<serde_json::Value> {
    serde_json::from_str(t.get(t.find('{')?..=t.rfind('}')?)?).ok()
}
