//! 听错的字多半是读音相近的另一个词。把刚说的每一小段，跟这个任务的对话、你平时说的话里反复出现的词比读音，
//! 像的列给改错字的模型看，换不换由它按场景定。词都来自对话本身，没有写死的词表。
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFStringTransformMandarinLatin: *const c_void;
    static kCFStringTransformStripCombiningMarks: *const c_void;
    fn CFStringCreateMutable(alloc: *const c_void, max: isize) -> *mut c_void;
    fn CFStringAppendCharacters(s: *mut c_void, chars: *const u16, n: isize);
    fn CFStringTransform(s: *mut c_void, range: *mut c_void, transform: *const c_void, reverse: u8) -> u8;
    fn CFStringGetCString(s: *const c_void, buf: *mut i8, size: isize, enc: u32) -> u8;
    fn CFRelease(s: *const c_void);
}

fn han(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}

/// 一个字的读音：声母、韵母（系统自带的转换，不带声调）
fn sound(c: char) -> (String, String) {
    static C: Mutex<Option<HashMap<char, (String, String)>>> = Mutex::new(None);
    let mut g = C.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new)
        .entry(c)
        .or_insert_with(|| {
            let mut u = [0u16; 2];
            let u = c.encode_utf16(&mut u);
            let mut buf = [0i8; 64];
            // 建一个只装这个字的字符串，转成拼音再去掉声调；用完就放掉
            let py = unsafe {
                let s = CFStringCreateMutable(std::ptr::null(), 0);
                if s.is_null() {
                    return Default::default();
                }
                CFStringAppendCharacters(s, u.as_ptr(), u.len() as isize);
                CFStringTransform(s, std::ptr::null_mut(), kCFStringTransformMandarinLatin, 0);
                CFStringTransform(s, std::ptr::null_mut(), kCFStringTransformStripCombiningMarks, 0);
                let ok = CFStringGetCString(s, buf.as_mut_ptr(), 64, 0x0800_0100) != 0;
                CFRelease(s);
                if ok { std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().to_lowercase() } else { String::new() }
            };
            let n = if py.starts_with("zh") || py.starts_with("ch") || py.starts_with("sh") { 2 } else if py.starts_with(['a', 'e', 'o']) { 0 } else { 1 };
            (py.chars().take(n).collect(), py.chars().skip(n).collect())
        })
        .clone()
}

/// 两个字念起来差多少：0 一样，1 完全不像
fn apart(a: char, b: char) -> f32 {
    if a == b {
        return 0.0;
    }
    let ((ai, af), (bi, bf)) = (sound(a), sound(b));
    if af.is_empty() || bf.is_empty() {
        return 1.0;
    }
    let near = |x: &str, y: &str, l: &[(&str, &str)]| l.iter().any(|p| (p.0 == x && p.1 == y) || (p.1 == x && p.0 == y));
    let i = if ai == bi { 0.0 } else if near(&ai, &bi, &[("z", "zh"), ("c", "ch"), ("s", "sh"), ("n", "l"), ("f", "h"), ("r", "l")]) { 0.15 } else { 0.5 };
    let f = if af == bf { 0.0 } else if af.strip_suffix('g') == Some(&bf) || bf.strip_suffix('g') == Some(&af) { 0.1 } else { 0.5 };
    i + f
}

/// 对话里反复出现的 2～5 个字的词，和出现了几次
pub type Words = HashMap<Vec<char>, u32>;

const EDGE: &str = "的了是我你他她它这那就在有和也不吗呢吧啊都要把被给让再还很会能可以个一上下里着过得地与及并等或对为从到";

pub fn words(text: &str) -> Words {
    let mut m = Words::new();
    for run in text.split(|c: char| !han(c)) {
        let r: Vec<char> = run.chars().collect();
        for n in 2..=5usize {
            for w in r.windows(n).filter(|w| !EDGE.contains(w[0]) && !EDGE.contains(w[n - 1])) {
                *m.entry(w.to_vec()).or_default() += 1;
            }
        }
    }
    // 两个字的凑巧碰上的多，多出现一次才算
    m.retain(|w, n| *n >= if w.len() == 2 { 3 } else { 2 });
    m
}

/// 刚说的话里，哪一段念起来像对话里的哪个词：（听到的, 可能是）。最像的在前，最多 8 个
pub fn alike(heard: &str, words: &Words) -> Vec<(String, String)> {
    let mut hits: Vec<(f32, usize, usize, String, String)> = vec![];
    let mut base = 0;
    for run in heard.split(|c: char| !han(c)) {
        let r: Vec<char> = run.chars().collect();
        for (w, n) in words {
            for (at, h) in r.windows(w.len()).enumerate() {
                let known = words.get(h).copied().unwrap_or(0);
                // 听到的本来就是常说的词：不提
                if h == w.as_slice() || known >= *n {
                    continue;
                }
                let d: Vec<f32> = h.iter().zip(w).map(|(a, b)| apart(*a, *b)).collect();
                let avg = d.iter().sum::<f32>() / d.len() as f32;
                let close = d.iter().filter(|x| **x <= 0.15).count();
                if close * 2 < d.len() || avg > if d.len() == 2 { 0.25 } else { 0.3 } {
                    continue;
                }
                // 长的、常说的、念得更像的优先
                let score = w.len() as f32 * (1.0 - 2.0 * avg) + (*n as f32).ln() * 0.4;
                hits.push((score, base + at, w.len(), h.iter().collect(), w.iter().collect()));
            }
        }
        base += r.len() + 1;
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.4.cmp(&b.4)));
    // 同一处只留最好的两个
    let mut out: Vec<(f32, usize, usize, String, String)> = vec![];
    for h in hits {
        // 已经有更长的包着它（叫他平衡 → 交叉评审）：半截的不要
        if out.iter().any(|o| h.1 >= o.1 && h.1 + h.2 <= o.1 + o.2 && o.4.contains(&h.4)) {
            continue;
        }
        if out.iter().filter(|o| h.1 < o.1 + o.2 && o.1 < h.1 + h.2).count() < 2 {
            out.push(h);
        }
        if out.len() == 8 {
            break;
        }
    }
    out.into_iter().map(|h| (h.3, h.4)).collect()
}

/// 时间线最后一段是停下后单独说的一个词（2～6 个字）：前面哪一段念着最像它。
/// 听错时常常连声母带韵母都差一点（「放缓存」听成「办法群」），所以比 alike 松；像不像、换不换由模型定
pub fn said_again(timeline: &str) -> Option<(String, String)> {
    let mut said: Vec<Vec<char>> = vec![];
    for l in timeline.lines() {
        let t = l.split_once("] ").map_or(l, |x| x.1).trim();
        if !t.starts_with("(停顿") {
            said.push(t.trim_start_matches("[NEW]").chars().filter(|c| han(*c)).collect());
        }
    }
    let word = said.pop().filter(|w| (2..=6).contains(&w.len()))?;
    let before = said.concat();
    if before.windows(word.len()).any(|w| w == word.as_slice()) {
        return None;
    }
    let loose = |a: char, b: char| {
        let ((ai, af), (bi, bf)) = (sound(a), sound(b));
        let group = |x: &str, l: &[&[&str]]| l.iter().position(|g| g.contains(&x));
        let i = if ai == bi { 0.0 } else if group(&ai, INITIAL).is_some_and(|g| group(&bi, INITIAL) == Some(g)) { 0.2 } else { 0.5 };
        // 韵母去掉介音、鼻音比：huan / fa，qun / cun
        let core = |f: &str| f.trim_end_matches(['g', 'n']).trim_start_matches(['i', 'u']).to_string();
        let f = if af == bf { 0.0 } else if core(&af) == core(&bf) { 0.2 } else { 0.5 };
        i + f
    };
    let score = |w: &[char]| w.iter().zip(&word).map(|(a, b)| loose(*a, *b)).sum::<f32>() / word.len() as f32;
    let best = before.windows(word.len()).min_by(|a, b| score(a).total_cmp(&score(b)))?;
    (score(best) <= 0.45).then(|| (best.iter().collect(), word.iter().collect()))
}
const INITIAL: &[&[&str]] = &[&["f", "h"], &["z", "zh", "j"], &["c", "ch", "q"], &["s", "sh", "x"], &["n", "l", "r"], &["b", "p"], &["d", "t"], &["g", "k"]];

/// 单个字母念着像的：ESPM 其实是 eCPM，BPI 其实是 CPI
fn letters(a: char, b: char) -> f32 {
    const L: [&str; 6] = ["bcdegptvz", "ajkh", "flmnsx", "iy", "quw", "scxz"];
    if a == b { 0.0 } else if L.iter().any(|g| g.contains(a) && g.contains(b)) { 0.35 } else { 1.0 }
}

/// 听到的英文词、缩写，像对话里的哪个：（听到的, 可能是）。本来就在对话里的不提，每个最多给两个
pub fn alike_en(heard: &str, terms: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for h in heard.split(|c: char| !c.is_ascii_alphanumeric()).filter(|h| (2..=14).contains(&h.len()) && h.chars().any(|c| c.is_ascii_alphabetic())) {
        if terms.iter().any(|t| t.eq_ignore_ascii_case(h)) || out.iter().any(|o| o.0 == h) {
            continue;
        }
        let a: Vec<char> = h.to_ascii_lowercase().chars().collect();
        let mut l: Vec<(f32, &String)> = terms
            .iter()
            .filter(|t| t.len() >= 2 && t.len().abs_diff(h.len()) <= 2)
            .map(|t| {
                let b: Vec<char> = t.to_ascii_lowercase().chars().collect();
                let mut row: Vec<f32> = (0..=b.len()).map(|x| x as f32).collect();
                for (i, x) in a.iter().enumerate() {
                    let mut diag = row[0];
                    row[0] = i as f32 + 1.0;
                    for (j, y) in b.iter().enumerate() {
                        let v = (diag + letters(*x, *y)).min(row[j] + 1.0).min(row[j + 1] + 1.0);
                        diag = std::mem::replace(&mut row[j + 1], v);
                    }
                }
                (row[b.len()] / a.len().max(b.len()) as f32, t)
            })
            .filter(|x| x.0 <= 0.34)
            .collect();
        l.sort_by(|x, y| x.0.total_cmp(&y.0));
        out.extend(l.into_iter().take(2).map(|x| (h.to_string(), x.1.clone())));
    }
    out.truncate(6);
    out
}

/// 整理出来的话是不是凭空编的：里面的字，一半以上在听到的话里找不到念着像的（「献丑的一」→「你好」）
pub fn made_up(heard: &str, clean: &str) -> bool {
    let h: Vec<char> = heard.chars().filter(|c| han(*c)).collect();
    let c: Vec<char> = clean.chars().filter(|c| han(*c)).collect();
    if c.len() < 2 || h.is_empty() {
        return false;
    }
    let miss = c.iter().filter(|x| h.iter().all(|y| apart(**x, *y) >= 0.5)).count();
    miss * 2 > c.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_terms_by_letter_sound() {
        let t: Vec<String> = ["eCPM", "CPM", "CPI", "Puzzle", "Redshift"].map(String::from).into();
        let got = alike_en("变现的 ESPM 降了，投放的 CPM 呢？看下 Puzle 和 Redshift", &t);
        assert_eq!(got[0], ("ESPM".into(), "eCPM".into()), "{got:?}");
        assert!(got.contains(&("Puzle".into(), "Puzzle".into())), "{got:?}");
        assert!(got.iter().all(|x| x.0 != "CPM" && x.0 != "Redshift"), "{got:?}");
        assert!(alike_en("打开 Chrome 看 UI", &t).is_empty());
    }

    #[test]
    fn a_word_said_again_points_at_what_it_replaces() {
        let t = |a: &str, b: &str| said_again(&format!("[0.0s] [NEW] {a}\n[4.0s] (停顿 1.2 秒)\n[5.2s] [NEW] {b}\n[6.0s] (停顿中，已 0.9 秒)"));
        let p = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(t("这些是不是应该先办法群里边。", "缓存"), p("法群", "缓存"));
        assert_eq!(t("今天的数据和流程怎么样？", "留存"), p("流程", "留存"));
        assert_eq!(t("这个表要不要先见个所以呢", "索引"), p("所以", "索引"));
        assert_eq!(t("帮我查一下线上的报错", "按天列出来"), None);
        assert_eq!(t("先看缓存", "缓存"), None, "前面已经是对的");
        assert_eq!(said_again("[0.0s] [NEW] 缓存"), None);
    }

    #[test]
    fn spots_invented_text() {
        assert!(made_up("献丑的一", "你好"));
        assert!(!made_up("叫他平衡一下", "交叉评审一下"));
        assert!(!made_up("嗯看一下留存", "看一下留存"));
        assert!(!made_up("月球基地的观察", "月球基地的关卡"));
    }

    #[test]
    fn finds_words_that_sound_the_same() {
        let w = words("做完交叉评审再给我看。交叉评审过了吗？这一关的关卡太难，关卡数据也差，看下关卡。再做交叉评审");
        for (said, heard, word) in [
            ("然后你跟叫他平衡一下", "叫他平衡", "交叉评审"),
            ("做出来之后做加查评审", "加查评审", "交叉评审"),
            ("这个过了交叉凭什么", "交叉凭什", "交叉评审"),
            ("月球基地的观察", "观察", "关卡"),
        ] {
            let got = alike(said, &w);
            assert!(got.contains(&(heard.into(), word.into())), "{said} → {got:?}");
        }
        assert!(alike("今天天气不错，出去走走", &w).is_empty());
        assert!(alike("做一下交叉评审", &w).iter().all(|x| x.0 != "交叉评审"));
    }
}
