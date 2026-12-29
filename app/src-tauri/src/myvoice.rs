//! 听写时认出是不是你在说：旁边的人说的话、杂音认成的字，不写进输入框。
//! 每 0.3 秒取 1.2 秒的声音算一次声纹，跟你的比；字带着时间，看盖住它的那几段像不像你。
//! 声纹模型是阿里 3D-Speaker 的 CAM++（Apache-2.0），头一次用语音时下载到本机，声音不出这台电脑。
//! 你的声音从你自己的听写里学，不用专门录。没学会、这次一直没听到你（换了人说、麦克风变了）：什么都不去掉。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tract_onnx::prelude::*;

const SHA: &str = "e6af4d4c444f3dab01d991bb9b7d5af98eb979e329f6c8880a19d5553561ed25";
const FROM: [&str; 2] = [
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh-cn_16k-common.onnx",
    "https://hf-mirror.com/csukuangfj/speaker-embedding-models/resolve/main/3dspeaker_speech_campplus_sv_zh-cn_16k-common.onnx",
];
const RATE: usize = 16_000;
/// 一段 1.2 秒，隔 0.3 秒取一段
const WIN: usize = RATE * 12 / 10;
const HOP: usize = RATE * 3 / 10;
/// 真录音量过：本人的字 0.4 以上，别人的、杂音 0.3 以下
const NOT_ME: f32 = 0.33;
/// 紧挨着别人的话、又不太像你的，也算别人的（一段里夹着两个人的声音，分数会被抬高）
const UNSURE: f32 = 0.5;
const ME: f32 = 0.6;

type Print = Vec<f32>;
type Net = TypedRunnableModel<TypedModel>;
static NET: Mutex<Option<Arc<Net>>> = Mutex::new(None);
static MINE: Mutex<Option<Mine>> = Mutex::new(None);

fn dir() -> PathBuf {
    yade_core::store::workspace_root().join("voice")
}

// ---------- 模型 ----------

/// 没有就下载，读进来备好。在后台跑
pub fn warm() {
    std::thread::spawn(|| {
        static ONE: Mutex<()> = Mutex::new(());
        let Ok(_one) = ONE.try_lock() else { return };
        if NET.lock().unwrap().is_none() {
            let Some(net) = model_bytes().and_then(|b| load(&b).ok()) else { return };
            *NET.lock().unwrap() = Some(Arc::new(net));
        }
        if learned().is_none() {
            learn_from_kept();
        }
    });
}

fn model_bytes() -> Option<Vec<u8>> {
    let p = dir().join("campplus.onnx");
    let good = |b: &[u8]| crate::bigsend::sha(b) == SHA;
    if let Some(b) = std::fs::read(&p).ok().filter(|b| good(b)) {
        return Some(b);
    }
    // 连不上时不要每次说话都去试
    static TRIED: Mutex<i64> = Mutex::new(0);
    let now = yade_core::now_ms();
    if now - std::mem::replace(&mut *TRIED.lock().unwrap(), now) < 600_000 {
        return None;
    }
    std::fs::create_dir_all(dir()).ok()?;
    let part = dir().join("campplus.part");
    for url in FROM {
        // 走登录 shell：用你平时的代理
        let ok = std::process::Command::new("/bin/zsh").args(["-l", "-i", "-c", r#"curl -fsSL --connect-timeout 15 --speed-limit 10000 --speed-time 30 -m 1200 -o "$OUT" "$URL""#]).env("OUT", &part).env("URL", url)
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        if let Some(b) = std::fs::read(&part).ok().filter(|b| ok && good(b)) {
            std::fs::rename(&part, &p).ok()?;
            return Some(b);
        }
    }
    let _ = std::fs::remove_file(&part);
    None
}

fn load(b: &[u8]) -> TractResult<Net> {
    tract_onnx::onnx().model_for_read(&mut &b[..])?.with_input_fact(0, f32::fact([1, FRAMES, MELS]).into())?.into_optimized()?.into_runnable()
}

/// 一段声音的声纹（长度归一）
fn print_of(net: &Net, pcm: &[i16]) -> Option<Print> {
    let x = Tensor::from_shape(&[1, FRAMES, MELS], &features(pcm)).ok()?;
    let out = net.run(tvec!(x.into())).ok()?;
    let v = out.first()?.to_array_view::<f32>().ok()?.iter().copied().collect();
    Some(unit(v))
}

fn unit(mut v: Print) -> Print {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= n);
    v
}
fn like(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// ---------- 声音 → 模型要的频谱：25 毫秒一帧、隔 10 毫秒，80 个频带取对数，减去整段平均 ----------

const FRAME: usize = 400;
const STEP: usize = 160;
const FFT: usize = 512;
const MELS: usize = 80;
const FRAMES: usize = 1 + (WIN - FRAME) / STEP;

struct Tables {
    window: Vec<f32>,
    /// 每个频带：从第几格起、各格的权重
    bands: Vec<(usize, Vec<f32>)>,
}
static TABLES: std::sync::LazyLock<Tables> = std::sync::LazyLock::new(|| {
    let mel = |hz: f32| 1127.0 * (1.0 + hz / 700.0).ln();
    let (lo, hi) = (mel(20.0), mel(RATE as f32 / 2.0));
    let gap = (hi - lo) / (MELS + 1) as f32;
    let bands = (0..MELS).map(|i| {
        let left = lo + i as f32 * gap;
        let w: Vec<f32> = (0..=FFT / 2).map(|k| { let m = mel((k * RATE) as f32 / FFT as f32); ((m - left) / gap).min((left + 2.0 * gap - m) / gap).max(0.0) }).collect();
        let from = w.iter().position(|x| *x > 0.0).unwrap_or(0);
        let to = w.iter().rposition(|x| *x > 0.0).map_or(from, |x| x + 1);
        (from, w[from..to].to_vec())
    }).collect();
    let window = (0..FRAME).map(|i| (0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FRAME - 1) as f32).cos()).powf(0.85)).collect();
    Tables { window, bands }
});

fn features(pcm: &[i16]) -> Vec<f32> {
    let t = &*TABLES;
    let mut out = vec![0f32; FRAMES * MELS];
    for f in 0..FRAMES {
        let s = &pcm[f * STEP..f * STEP + FRAME];
        let mean = s.iter().map(|x| *x as f32).sum::<f32>() / FRAME as f32;
        let (mut re, mut im) = (vec![0f32; FFT], vec![0f32; FFT]);
        for i in 0..FRAME {
            let (now, before) = (s[i] as f32 - mean, s[i.max(1) - 1] as f32 - mean);
            re[i] = (now - 0.97 * before) * t.window[i];
        }
        fft(&mut re, &mut im);
        for (m, (from, w)) in t.bands.iter().enumerate() {
            let e: f32 = w.iter().enumerate().map(|(k, w)| w * (re[from + k].powi(2) + im[from + k].powi(2))).sum();
            out[f * MELS + m] = e.max(1.19e-7).ln();
        }
    }
    for m in 0..MELS {
        let mean = (0..FRAMES).map(|f| out[f * MELS + m]).sum::<f32>() / FRAMES as f32;
        (0..FRAMES).for_each(|f| out[f * MELS + m] -= mean);
    }
    out
}

/// 原地做，长度是 2 的幂
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = -2.0 * std::f64::consts::PI / len as f64;
        for k in 0..len / 2 {
            let (s, c) = (a * k as f64).sin_cos();
            let (s, c) = (s as f32, c as f32);
            for i in (k..n).step_by(len) {
                let o = i + len / 2;
                let (r, m) = (re[o] * c - im[o] * s, re[o] * s + im[o] * c);
                (re[o], im[o]) = (re[i] - r, im[i] - m);
                re[i] += r;
                im[i] += m;
            }
        }
        len *= 2;
    }
}

// ---------- 你的声音 ----------

/// 学到的声纹：加起来的和、多少段。旧的慢慢让位给新的（换麦克风、嗓子变了也跟得上）
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Mine {
    sum: Print,
    n: f32,
}
const KEEP: f32 = 400.0;
/// 学够这么多段（大约 8 秒的话）才开始用
const ENOUGH: f32 = 24.0;

fn learned() -> Option<Mine> {
    let mut g = MINE.lock().unwrap();
    if g.is_none() {
        *g = std::fs::read_to_string(dir().join("me.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    }
    g.clone()
}

fn learn(l: &[Print]) {
    if l.is_empty() {
        return;
    }
    let mut m = learned().unwrap_or(Mine { sum: vec![0.0; l[0].len()], n: 0.0 });
    for p in l {
        m.sum.iter_mut().zip(p).for_each(|(s, x)| *s += x);
        m.n += 1.0;
    }
    if m.n > KEEP {
        let k = KEEP / m.n;
        m.sum.iter_mut().for_each(|x| *x *= k);
        m.n = KEEP;
    }
    if let Ok(t) = serde_json::to_string(&m) {
        let _ = std::fs::create_dir_all(dir());
        let _ = std::fs::write(dir().join("me.json"), t);
    }
    *MINE.lock().unwrap() = Some(m);
}

/// 还不认识你：拿最近留着的录音学。大多数段都像的那个声音就是你；谁都占不了多数就先不学，下次再说
fn learn_from_kept() {
    let mut all = vec![];
    for f in crate::asr::kept().iter().rev() {
        let mut e = Ear::new();
        crate::asr::pcm_of_file(f, |b| e.hear(b));
        all.extend(e.prints.into_iter().flatten());
        // 一分多钟的话足够认出你，不用全听完
        if all.len() >= 240 {
            break;
        }
    }
    if let Some(l) = main_voice(&all) {
        learn(&l);
    }
}

fn main_voice(all: &[Print]) -> Option<Vec<Print>> {
    let near = |c: &Print, least: f32| all.iter().filter(|p| like(p, c) >= least).cloned().collect::<Vec<_>>();
    // 从跟别的段最像的那一段起步
    let seed = all.iter().step_by(1 + all.len() / 60).max_by_key(|c| near(c, 0.4).len())?;
    let mut l = near(seed, 0.4);
    for _ in 0..3 {
        l = near(&average(&l)?, 0.5);
    }
    (l.len() as f32 >= ENOUGH && l.len() * 2 > all.len()).then_some(l)
}

fn average(l: &[Print]) -> Option<Print> {
    let mut s = vec![0f32; l.first()?.len()];
    l.iter().for_each(|p| s.iter_mut().zip(p).for_each(|(a, x)| *a += x));
    Some(unit(s))
}

// ---------- 听一次说话 ----------

/// 一小段字和它的时间（秒）
pub type Run = (String, f32, f32);

pub struct Ear {
    pcm: Vec<i16>,
    /// 前面丢掉了多少（一直听着时不攒着）
    cut: usize,
    /// 每一段的分数；太轻的不算，直接是 0
    scores: Vec<f32>,
    prints: Vec<Option<Print>>,
    loudest: f32,
    me: Option<Print>,
    net: Option<Arc<Net>>,
}

/// 同一段声音算过的不再算：手机边说边传，每次都是从头到现在的整段
static DONE: Mutex<Option<HashMap<u64, Print>>> = Mutex::new(None);

impl Ear {
    pub fn new() -> Self {
        Ear { pcm: vec![], cut: 0, scores: vec![], prints: vec![], loudest: -90.0, me: learned().filter(|m| m.n >= ENOUGH).map(|m| unit(m.sum)), net: NET.lock().unwrap().clone() }
    }

    /// 新来的声音（16k 单声道 16 位）
    pub fn hear(&mut self, bytes: &[u8]) {
        let Some(net) = self.net.clone() else { return };
        self.pcm.extend(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        while self.scores.len() * HOP + WIN <= self.cut + self.pcm.len() {
            let from = self.scores.len() * HOP - self.cut;
            let p = self.one(&net, from);
            self.scores.push(match (&p, &self.me) { (Some(p), Some(me)) => like(p, me), _ => 0.0 });
            self.prints.push(p);
        }
        // 只留还要用的那点
        let old = (self.scores.len() * HOP).saturating_sub(self.cut).min(self.pcm.len());
        self.pcm.drain(..old);
        self.cut += old;
    }

    fn one(&mut self, net: &Net, from: usize) -> Option<Print> {
        let s = &self.pcm[from..from + WIN];
        let db = 20.0 * ((s.iter().map(|x| (*x as f32 / 32768.0).powi(2)).sum::<f32>() / WIN as f32).sqrt() + 1e-9).log10();
        self.loudest = self.loudest.max(db);
        // 没人说话的那几段
        if db < -45.0 && db < self.loudest - 20.0 {
            return None;
        }
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        s.hash(&mut h);
        let key = h.finish();
        if let Some(p) = DONE.lock().unwrap().as_ref().and_then(|d| d.get(&key)) {
            return Some(p.clone());
        }
        let p = print_of(net, s)?;
        let mut d = DONE.lock().unwrap();
        let d = d.get_or_insert_with(HashMap::new);
        if d.len() > 600 {
            d.clear();
        }
        d.insert(key, p.clone());
        Some(p)
    }

    /// 只留你说的字
    pub fn mine(&self, runs: &[Run]) -> String {
        let all = || runs.iter().map(|r| r.0.as_str()).collect::<String>();
        // 这次还没听到过你：分不出来，都留着
        if !self.scores.iter().any(|s| *s >= ME) {
            return all();
        }
        let word = |t: &str| t.chars().any(char::is_alphanumeric);
        let score: Vec<Option<f32>> = runs.iter().map(|r| if word(&r.0) { Some(self.score(r.1, r.2)) } else { None }).collect();
        let mut keep: Vec<bool> = score.iter().map(|s| s.is_none_or(|s| s >= NOT_ME)).collect();
        let words: Vec<usize> = (0..runs.len()).filter(|i| score[*i].is_some()).collect();
        // 往两边带：挨着别人的、又不太像你的
        for l in [words.clone(), words.iter().rev().copied().collect()] {
            for p in l.windows(2) {
                if !keep[p[0]] && score[p[1]].is_some_and(|s| s < UNSURE) {
                    keep[p[1]] = false;
                }
            }
        }
        // 标点跟着前面那个字
        for i in 0..runs.len() {
            if score[i].is_none() {
                keep[i] = i == 0 || keep[i - 1];
            }
        }
        runs.iter().zip(&keep).filter(|x| *x.1).map(|x| x.0 .0.as_str()).collect()
    }

    /// 盖住这个字的几段里最像你的那个。还没听到那么远的：看最近一段，它是别人就先当别人的，免得闪一下又没了
    fn score(&self, from: f32, to: f32) -> f32 {
        // 停顿后的第一个字，时间会从停顿开头算起
        let from = from.max(to - 0.3);
        let at = |i: usize| (i * HOP) as f32 / RATE as f32;
        let long = WIN as f32 / RATE as f32;
        let first = (((to - 0.05 - long) / at(1)).ceil().max(0.0)) as usize;
        let hit = (first..self.scores.len()).take_while(|i| at(*i) <= from + 0.05).map(|i| self.scores[i]).fold(f32::MIN, f32::max);
        if hit > f32::MIN {
            return hit;
        }
        self.scores.last().copied().filter(|s| *s > 0.0).unwrap_or(1.0)
    }

    /// 说完了：像你的那些段记下来，越用越准
    pub fn done(&self) {
        if self.me.is_some() {
            learn(&self.prints.iter().zip(&self.scores).filter(|x| *x.1 >= ME).filter_map(|x| x.0.clone()).step_by(4).collect::<Vec<_>>());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ear(scores: &[f32]) -> Ear {
        Ear { pcm: vec![], cut: 0, scores: scores.to_vec(), prints: vec![], loudest: 0.0, me: None, net: None }
    }
    /// 一个字 0.3 秒，从 1.2 秒起
    fn said(t: &str) -> Vec<Run> {
        t.chars().enumerate().map(|(i, c)| (c.to_string(), 1.2 + i as f32 * 0.3, 1.5 + i as f32 * 0.3)).collect()
    }

    #[test]
    fn drops_what_others_said() {
        // 前面是你，中间别人插了一句，后面又是你
        let s = [vec![0.8; 8], vec![0.45], vec![0.1; 9], vec![0.8; 10]].concat();
        assert_eq!(ear(&s).mine(&said("改一下登录页，明天去哪里吃饭再把按钮调大")), "改一下登录页，再把按钮调大");
    }

    #[test]
    fn keeps_everything_when_it_cannot_tell() {
        assert_eq!(ear(&[0.1; 20]).mine(&said("改一下登录页")), "改一下登录页", "一直没听到你");
        assert_eq!(ear(&[]).mine(&said("改一下")), "改一下", "没有模型");
        assert_eq!(ear(&[0.8; 3]).mine(&said("改一下登录页的按钮")), "改一下登录页的按钮", "后面的还没听到");
    }

    #[test]
    fn learns_the_voice_heard_most() {
        let v = |i: usize| { let mut p = vec![0.0; 8]; p[i] = 1.0; p };
        let mut all = vec![v(0); 40];
        all.extend(vec![v(1); 10]);
        assert_eq!(main_voice(&all).unwrap().len(), 40);
        assert!(main_voice(&[vec![v(0); 30], vec![v(1); 30], vec![v(2); 30]].concat()).is_none(), "谁都不占多数");
        assert!(main_voice(&[]).is_none());
    }

    #[test]
    fn fft_finds_the_tone() {
        let mut re: Vec<f32> = (0..FFT).map(|i| (2.0 * std::f32::consts::PI * 32.0 * i as f32 / FFT as f32).sin()).collect();
        let mut im = vec![0.0; FFT];
        fft(&mut re, &mut im);
        let e: Vec<f32> = (0..FFT / 2).map(|k| re[k].hypot(im[k])).collect();
        assert!((e[32] - FFT as f32 / 2.0).abs() < 0.5 && e[31] < 0.1 && e[40] < 0.1);
    }

    /// 真录音：每段留下什么、去掉什么。要本机有模型、有留着的录音
    #[test]
    #[ignore]
    fn replay_kept() {
        let net = load(&model_bytes().expect("没有模型")).unwrap();
        *NET.lock().unwrap() = Some(Arc::new(net));
        if learned().is_none() {
            learn_from_kept();
        }
        for f in crate::asr::kept() {
            let mut e = Ear::new();
            let t = std::time::Instant::now();
            let runs = crate::asr::pcm_of_file(&f, |b| e.hear(b));
            let (all, kept) = (runs.iter().map(|r| r.0.clone()).collect::<String>(), e.mine(&runs));
            println!("{} {:.1}s {}{all}{}", f.file_stem().unwrap().to_string_lossy(), t.elapsed().as_secs_f32(), if all == kept { "= " } else { "\n  原 " }, if all == kept { String::new() } else { format!("\n  留 {kept}") });
        }
    }
}
