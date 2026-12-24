//! 中文分词和拼音（用系统自带的）：从对话里挑出常说的中文词，再找出听写里跟它们读音相近的词。
//! 语音识别常把词写成同音、近音的另一个词；光靠模型自己想不一定想得到，把候选直接摆出来，它只要看哪个放进去通。
use std::collections::HashMap;

/// 哪儿都会出现的词：不算这个任务的常用词
const COMMON: &str = "一下 一个 一些 一样 不是 不要 不用 不能 不会 不过 没有 没用 可以 可能 可是 但是 还是 还有 就是 只是 都是 也是 如果 因为 所以 而且 然后 之后 之前 以后 以前 以上 以下 现在 今天 昨天 明天 上午 下午 晚上 刚才 刚刚 时候 时间 小时 分钟 这个 那个 这些 那些 这里 那里 这样 那样 这边 那边 什么 怎么 为什么 多少 哪个 哪些 哪里 我们 你们 他们 自己 别人 大家 需要 应该 必须 开始 结束 继续 已经 正在 一直 一起 一次 一点 一条 两个 几个 每个 每次 所有 全部 其他 另外 里面 上面 下面 前面 后面 旁边 看看 看到 看下 知道 觉得 告诉 说明 建议 问题 事情 东西 地方 原因 结果 情况 方式 办法 内容 直接 重新 单独 目前 最近 最后 第一 第二 真的 的话 有点 有的 比较 非常 特别 完全 确实 其实 或者 以及 并且 只有 只要 除了 关于 对应 相关 进行 使用 处理 回来 出来 起来 下来 过来 上去 出现 发现 确认 检查 修改 改成 改完 做完 完成 可用 支持 影响 正常 不对 左右 大概 差不多 要不 要是 是否 能不能 是不是 有没有 回复 用户 同意 选择 执行";

#[cfg(target_os = "macos")]
mod sys {
    use std::os::raw::c_void;
    type Ref = *const c_void;
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Range {
        pub at: isize,
        pub len: isize,
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFStringTransformMandarinLatin: Ref;
        static kCFStringTransformStripCombiningMarks: Ref;
        fn CFRelease(r: Ref);
        fn CFStringCreateWithCharacters(a: Ref, c: *const u16, n: isize) -> Ref;
        fn CFStringCreateMutableCopy(a: Ref, max: isize, s: Ref) -> Ref;
        fn CFStringTransform(s: Ref, r: *mut Range, t: Ref, back: u8) -> u8;
        fn CFStringGetLength(s: Ref) -> isize;
        fn CFStringGetCharacters(s: Ref, r: Range, out: *mut u16);
        fn CFLocaleCreate(a: Ref, id: Ref) -> Ref;
        fn CFStringTokenizerCreate(a: Ref, s: Ref, r: Range, opt: usize, loc: Ref) -> Ref;
        fn CFStringTokenizerAdvanceToNextToken(t: Ref) -> usize;
        fn CFStringTokenizerGetCurrentTokenRange(t: Ref) -> Range;
    }
    fn make(u: &[u16]) -> Ref {
        // SAFETY: 指针和长度来自同一个切片，CF 会自己复制一份
        unsafe { CFStringCreateWithCharacters(std::ptr::null(), u.as_ptr(), u.len() as isize) }
    }
    pub fn split(text: &str) -> Vec<String> {
        let u: Vec<u16> = text.encode_utf16().collect();
        let zh: Vec<u16> = "zh_CN".encode_utf16().collect();
        let mut out = vec![];
        // SAFETY: 都是刚建的对象，用完各放一次；范围由系统给出，按 u 的长度截住
        unsafe {
            let (s, id) = (make(&u), make(&zh));
            let loc = CFLocaleCreate(std::ptr::null(), id);
            let t = CFStringTokenizerCreate(std::ptr::null(), s, Range { at: 0, len: u.len() as isize }, 0, loc);
            if !t.is_null() {
                while CFStringTokenizerAdvanceToNextToken(t) != 0 {
                    let r = CFStringTokenizerGetCurrentTokenRange(t);
                    if let Some(w) = u.get(r.at.max(0) as usize..(r.at + r.len).max(0) as usize) {
                        out.push(String::from_utf16_lossy(w));
                    }
                }
                CFRelease(t);
            }
            CFRelease(loc);
            CFRelease(id);
            CFRelease(s);
        }
        out
    }
    pub fn latin(c: char) -> String {
        let mut b = [0u16; 2];
        // SAFETY: 同上；取字符的范围就是它自己的长度
        unsafe {
            let s = make(c.encode_utf16(&mut b));
            let m = CFStringCreateMutableCopy(std::ptr::null(), 0, s);
            CFStringTransform(m, std::ptr::null_mut(), kCFStringTransformMandarinLatin, 0);
            CFStringTransform(m, std::ptr::null_mut(), kCFStringTransformStripCombiningMarks, 0);
            let n = CFStringGetLength(m);
            let mut v = vec![0u16; n.max(0) as usize];
            CFStringGetCharacters(m, Range { at: 0, len: n }, v.as_mut_ptr());
            CFRelease(m);
            CFRelease(s);
            String::from_utf16_lossy(&v).trim().to_lowercase()
        }
    }
}
#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn split(_: &str) -> Vec<String> { vec![] }
    pub fn latin(_: char) -> String { String::new() }
}

fn han(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}

/// 一段段对话里说得最多的中文词（两个字以上，不算哪儿都有的），多的在前
pub fn often<'a>(texts: impl Iterator<Item = &'a str>, n: usize) -> Vec<String> {
    let common: std::collections::HashSet<&str> = COMMON.split_whitespace().collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for t in texts {
        for w in sys::split(t) {
            let k = w.chars().count();
            if (2..=6).contains(&k) && w.chars().all(han) && !common.contains(w.as_str()) {
                *count.entry(w).or_default() += 1;
            }
        }
    }
    let mut v: Vec<_> = count.into_iter().filter(|x| x.1 >= 2).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().take(n).map(|x| x.0).collect()
}

/// 声母、韵母；平翘舌、前后鼻音、n/l 这类常混的算一样
fn parts(p: &str) -> (String, String) {
    let k = p.find(|c| "aeiouüv".contains(c)).unwrap_or(p.len());
    let (a, b) = p.split_at(k);
    let a = match a { "zh" => "z", "ch" => "c", "sh" => "s", "n" => "l", x => x };
    let b = b.strip_suffix('g').filter(|x| x.ends_with('n')).unwrap_or(b);
    (a.into(), b.into())
}

/// 两个字读音差多少：0 一样，1 声母或韵母有一个对得上，9 不像
fn far(a: &str, b: &str) -> u32 {
    if a.is_empty() || b.is_empty() {
        return 9;
    }
    let (x, y) = (parts(a), parts(b));
    match (x.0 == y.0, x.1 == y.1) {
        (true, true) => 0,
        // 韵母差一截（ji / jie）还算像，完全两样的（ma / mu）不算
        (true, false) if x.1.starts_with(&y.1) || y.1.starts_with(&x.1) => 1,
        (false, true) => 1,
        _ => 9,
    }
}

/// 听写里跟这些词读音相近、写法不同的地方：(听到的, 可能是)。整个词最多差一处
pub fn alike(said: &str, terms: &[String]) -> Vec<(String, String)> {
    let mut read: HashMap<char, String> = HashMap::new();
    let mut py = |c: char| read.entry(c).or_insert_with(|| if han(c) { sys::latin(c) } else { String::new() }).clone();
    let chars: Vec<char> = said.chars().collect();
    let sound: Vec<String> = chars.iter().map(|c| py(*c)).collect();
    let mut out: Vec<(u32, usize, String, String)> = vec![];
    for (rank, t) in terms.iter().enumerate() {
        let w: Vec<char> = t.chars().collect();
        if w.len() < 2 || w.len() > chars.len() || !w.iter().all(|c| han(*c)) {
            continue;
        }
        let ws: Vec<String> = w.iter().map(|c| py(*c)).collect();
        for i in 0..=chars.len() - w.len() {
            let span = &chars[i..i + w.len()];
            // 有字一样的多半是另一个正经词（数据 / 收据），至少两个字都不同，或者读音完全一样
            let d: u32 = (0..w.len()).map(|k| far(&sound[i + k], &ws[k])).sum();
            let same = span.iter().zip(&w).filter(|(a, b)| a == b).count();
            if span == w.as_slice() || d > 1 || (d == 1 && same > 0) {
                continue;
            }
            let heard: String = span.iter().collect();
            if !out.iter().any(|x| x.2 == heard && x.3 == *t) {
                out.push((d, rank, heard, t.clone()));
            }
        }
    }
    out.sort();
    out.into_iter().take(8).map(|x| (x.2, x.3)).collect()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn picks_the_words_a_task_keeps_saying() {
        let l = often(["关卡太难了，关卡 3 的失败率很高", "没有广告的关卡，失败率正常"].into_iter(), 9);
        assert_eq!(l, ["关卡", "失败率"]);
    }

    #[test]
    fn finds_words_that_sound_like_the_task_s_own() {
        let t: Vec<String> = ["关卡", "放出", "接待", "埋点", "留存", "数据"].map(String::from).to_vec();
        let one = |s: &str| alike(s, &t).into_iter().map(|x| format!("{}→{}", x.0, x.1)).collect::<Vec<_>>();
        assert_eq!(one("如果有一些观察数据比较差"), ["观察→关卡"]);
        assert_eq!(one("广告方初率只有一半"), ["方初→放出"]);
        assert_eq!(one("把几代的消息分开"), ["几代→接待"]);
        assert_eq!(one("页面的买点报了没有"), ["买点→埋点"]);
        assert!(one("关卡的数据看一下").is_empty());
        assert!(one("open the file").is_empty());
    }
}
