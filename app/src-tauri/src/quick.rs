//! 常驻的小模型：起一次要好几秒，起好后问一句一两秒。各个用处各留一个，十几分钟没用就关掉。
use crate::asr::{Fixer, Job};
use crate::Shared;
use std::sync::Mutex;
use std::time::Duration;

/// 用哪家、哪一档
enum Pick {
    /// 剩得最多的那家，最便宜的一档
    Roomiest,
    /// 你给语音选的那个，没选就跟主 agent（见 helper::for_voice）
    Voice,
    Cheapest(&'static str),
    Middle(&'static str),
}

/// 对话越长越慢、越费：平常问满这么多句换个新的
const MOST: u32 = 30;

pub struct Quick {
    pub job: Job<'static>,
    pick: Pick,
    held: Mutex<Option<(i64, Fixer)>>,
    most: u32,
}

impl Quick {
    const fn with(pick: Pick, most: u32, job: Job<'static>) -> Self {
        Quick { job, pick, held: Mutex::new(None), most }
    }
    pub const fn new(job: Job<'static>) -> Self {
        Self::with(Pick::Roomiest, MOST, job)
    }
    /// 语音助手：每句都带一整屏画面，攒得快，勤换新的
    pub const fn voice(job: Job<'static>) -> Self {
        Self::with(Pick::Voice, 6, job)
    }
    pub const fn of(cli: &'static str, job: Job<'static>) -> Self {
        Self::with(Pick::Cheapest(cli), MOST, job)
    }
    pub const fn middle(cli: &'static str, job: Job<'static>) -> Self {
        Self::with(Pick::Middle(cli), MOST, job)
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
            // 旁边那个还没起好（见 renew）：先多用几句，不让人等
            if !h.as_mut().is_some_and(|(_, f)| f.turns < self.most.max(12) && f.alive()) {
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

    /// 这会儿没在答别的
    pub fn free(&self) -> bool {
        self.held.try_lock().is_ok()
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

    /// 问得多了：旁边先起好一个新的再换上，下一句不用等
    pub fn renew(&'static self, app: &Shared) {
        static ONE: Mutex<()> = Mutex::new(());
        if !self.held.try_lock().is_ok_and(|h| h.as_ref().is_some_and(|(_, f)| f.turns >= self.most)) {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || {
            let Ok(_one) = ONE.try_lock() else { return };
            if let Some(f) = self.start(&app) {
                let old = self.held.lock().unwrap_or_else(|e| e.into_inner()).replace((yade_core::now_ms(), f));
                drop(old); // 放了锁再关旧的，不挡下一句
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
