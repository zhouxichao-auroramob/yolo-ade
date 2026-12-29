//! 两台电脑之间传大文件：对话文件动辄几百 MB，网又可能很慢。
//! 只传对方没有的那段；断了、这一轮时间到了，下一轮接着传；传的时候留空档，不把线路占满。
//! 换上之前核对整份的哈希，对不上就重来。

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 在那台上跑一段脚本；带数据时可以传到某个时刻为止，返回（输出, 这次喂进去多少）
pub type Run<'a> = &'a dyn Fn(&str, Option<&[u8]>, Option<Instant>) -> Result<(Vec<u8>, usize), String>;

/// 小于这么多的直接写，不绕这一套
pub const SMALL: usize = 512 * 1024;
const PULL: usize = 2 * 1024 * 1024;

/// 一轮同步里传大文件最多用多久：到点就停，让别的任务、检测也能用上线路
static UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
pub fn start_round() {
    *UNTIL.lock().unwrap() = Some(Instant::now() + Duration::from_secs(90));
}
pub fn until() -> Instant {
    UNTIL.lock().unwrap().unwrap_or_else(|| Instant::now() + Duration::from_secs(90))
}

fn sha(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref().iter().map(|x| format!("{x:02x}")).collect()
}

fn not_done(have: usize, all: usize) -> String {
    format!("大文件传了 {}/{} MB，下一轮接着传", have / 1_000_000, all / 1_000_000)
}

/// 把 data 写成那边的 $P。`guard`：换上之前的检查；`before`：换上之前要做的（留备份），真换的时候才做一次
pub fn send(run: Run, pvar: &str, data: &[u8], guard: &str, before: &str, until: Instant) -> Result<(), String> {
    if Instant::now() >= until {
        return Err("这一轮时间到了，下一轮再传".into());
    }
    let look = format!(
        "{pvar}; mkdir -p \"$(dirname \"$P\")\"; for F in \"$P.ade-part\" \"$P\"; do if [ -f \"$F\" ]; then echo \"$(stat -f %z \"$F\") $(shasum -a 256 < \"$F\" | cut -d' ' -f1)\"; else echo '0 -'; fi; done"
    );
    let out = String::from_utf8_lossy(&run(&look, None, None)?.0).into_owned();
    // 那边已有的（上次没传完的、现在用的那份）是不是正好是 data 的开头
    let mut good = out.lines().map(|l| {
        let (n, h) = l.split_once(' ').unwrap_or(("0", "-"));
        n.parse::<usize>().ok().filter(|n| *n > 0 && *n <= data.len() && sha(&data[..*n]) == h.trim()).unwrap_or(0)
    });
    let (part, whole) = (good.next().unwrap_or(0), good.next().unwrap_or(0));
    let mut have = part.max(whole);
    let seed = if part >= whole && part > 0 {
        "true"
    } else if whole > 0 {
        "rm -f \"$P.ade-part\"; cp -c \"$P\" \"$P.ade-part\" 2>/dev/null || cp \"$P\" \"$P.ade-part\""
    } else {
        ": > \"$P.ade-part\""
    };
    if have < data.len() || seed != "true" {
        let put = format!("{pvar}; {{ {seed}; }} && [ \"$(stat -f %z \"$P.ade-part\")\" = {have} ] || {{ echo '那边的半份变了，下一轮再传' >&2; exit 5; }}; cat >> \"$P.ade-part\"");
        have += run(&put, Some(&data[have..]), Some(until))?.1;
    }
    if have < data.len() {
        return Err(not_done(have, data.len()));
    }
    let done = format!(
        "{pvar}; [ \"$(shasum -a 256 < \"$P.ade-part\" | cut -d' ' -f1)\" = {} ] || {{ rm -f \"$P.ade-part\"; echo '传过去的对不上，下一轮重传' >&2; exit 7; }}; {{ {guard}; }} && {{ {before}; }} && mv \"$P.ade-part\" \"$P\"",
        sha(data)
    );
    run(&done, None, None).map(|_| ())
}

/// 把那边的 $P（size 这么大）取回来。`seed`：这边已有的内容按那边的写法是什么样；`part` 存没取完的
pub fn fetch(run: Run, pvar: &str, size: usize, seed: &[u8], part: &Path, until: Instant) -> Result<Vec<u8>, String> {
    let same = |b: &[u8]| -> Result<bool, String> {
        if b.is_empty() || b.len() > size {
            return Ok(false);
        }
        let out = run(&format!("{pvar}; head -c {} \"$P\" | shasum -a 256 | cut -d' ' -f1", b.len()), None, None)?.0;
        Ok(String::from_utf8_lossy(&out).trim() == sha(b))
    };
    let old = std::fs::read(part).unwrap_or_default();
    let mut got = if old.len() > seed.len() && same(&old)? { old } else if same(seed)? { seed.to_vec() } else { vec![] };
    while got.len() < size {
        if Instant::now() >= until {
            std::fs::write(part, &got).map_err(|e| e.to_string())?;
            return Err(not_done(got.len(), size));
        }
        let n = PULL.min(size - got.len());
        match run(&format!("{pvar}; tail -c +{} \"$P\" | head -c {n}", got.len() + 1), None, None) {
            Ok((b, _)) if b.len() == n => got.extend(b),
            r => {
                std::fs::write(part, &got).map_err(|e| e.to_string())?;
                return Err(r.err().unwrap_or_else(|| "那边刚又变了，下一轮再取".into()));
            }
        }
    }
    let _ = std::fs::remove_file(part);
    Ok(got)
}

/// 一段一段喂，每段之间歇一会儿；到点就停，返回喂了多少
pub fn feed(to: &mut dyn std::io::Write, data: &[u8], until: Option<Instant>) -> std::io::Result<usize> {
    let mut n = 0;
    for c in data.chunks(64 * 1024) {
        let t = Instant::now();
        if until.is_some_and(|u| t >= u) {
            break;
        }
        to.write_all(c)?;
        n += c.len();
        let spent = t.elapsed();
        if until.is_some() && spent > Duration::from_millis(20) {
            std::thread::sleep((spent / 2).min(Duration::from_secs(3)));
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::process::{Command, Stdio};

    /// 拿本机 bash 当「那台」；cap：这次最多喂进去多少（装作断了）
    fn sh(script: &str, data: Option<&[u8]>, cap: usize) -> Result<(Vec<u8>, usize), String> {
        let mut c = Command::new("bash").arg("-c").arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let d = data.unwrap_or_default();
        let n = feed(&mut c.stdin.take().unwrap(), &d[..d.len().min(cap)], None).unwrap_or(0);
        let o = c.wait_with_output().unwrap();
        if o.status.success() { Ok((o.stdout, n)) } else { Err(String::from_utf8_lossy(&o.stderr).trim().into()) }
    }

    #[test]
    fn sends_only_what_is_missing_and_picks_up_where_it_stopped() {
        let dir = std::env::temp_dir().join(format!("ade-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("中 文.jsonl");
        let pvar = format!("P='{}'", p.display());
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let (cap, fed) = (Cell::new(1_000_000), Cell::new(0));
        let run = |s: &str, d: Option<&[u8]>, _: Option<Instant>| {
            let r = sh(s, d, cap.get());
            if let Ok((_, n)) = &r {
                fed.set(fed.get() + n);
            }
            r
        };
        let far = Instant::now() + Duration::from_secs(60);
        std::fs::write(&p, &data[..500_000]).unwrap();
        // 对方有开头 0.5 MB；第一次只传成 1 MB，原来那份不动
        assert!(send(&run, &pvar, &data, "true", "true", far).unwrap_err().contains("接着传"));
        assert_eq!(std::fs::read(&p).unwrap().len(), 500_000);
        cap.set(usize::MAX);
        send(&run, &pvar, &data, "true", &format!("cp \"$P\" '{}'", dir.join("bak").display()), far).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), data);
        assert_eq!(fed.get(), 2_500_000, "一共只传了缺的");
        assert_eq!(std::fs::read(dir.join("bak")).unwrap().len(), 500_000, "备份的是换之前的");
        // 变短、内容不同：整份重来；检查没过就不换
        assert!(send(&run, &pvar, &data[1..], "false", "true", far).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), data);
        send(&run, &pvar, &data[1..], "true", "true", far).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), data[1..]);

        // 取回来：有开头的接着取，没时间了留着下次
        std::fs::write(&p, &data).unwrap();
        let part = dir.join("part");
        assert!(fetch(&run, &pvar, data.len(), &data[..100], &part, Instant::now()).is_err());
        assert_eq!(fetch(&run, &pvar, data.len(), &data[..100], &part, far).unwrap(), data);
        assert_eq!(fetch(&run, &pvar, data.len(), b"xx", &part, far).unwrap(), data);
        assert!(!part.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
