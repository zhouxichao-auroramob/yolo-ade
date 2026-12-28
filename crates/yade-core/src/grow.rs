//! 只会往后长的记录文件（对话记录最大的有一两 GB）：记住读到哪儿了，下次只读新长出来的，存盘后重开 ADE 也不用从头读。
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// 读到哪儿了
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Mark {
    pub len: u64,
    /// 读到的位置前面那一小段的指纹：文件被换成另一份时对不上，要从头读
    sig: u64,
}

impl Mark {
    /// 不是一行行长的文件：len 里记它现在的样子
    pub fn of(look: u64) -> Self {
        Mark { len: look, sig: 0 }
    }
}

fn sig_at(f: &mut std::fs::File, at: u64) -> Option<u64> {
    let n = at.min(256);
    f.seek(SeekFrom::Start(at - n)).ok()?;
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b).ok()?;
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    Some(h.finish())
}

/// 从记着的地方往后读，一行一行交给 `line`（最后没写完的半行留到下次）。
/// 文件变小了、换了一份：先调 `reset`，再从头读。`pause` 每读 1 MB 歇多久（后台慢慢读的用）。返回有没有新东西
pub fn read<T>(mark: &mut Mark, path: &Path, st: &mut T, pause: std::time::Duration, reset: impl Fn(&mut T), mut line: impl FnMut(&mut T, &[u8])) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let len = f.metadata().map_or(0, |m| m.len());
    if len == mark.len {
        return false;
    }
    if len < mark.len || (mark.len > 0 && sig_at(&mut f, mark.len) != Some(mark.sig)) {
        *mark = Mark::default();
        reset(st);
    }
    if f.seek(SeekFrom::Start(mark.len)).is_err() {
        return false;
    }
    let mut r = BufReader::with_capacity(1 << 20, f.take(len - mark.len));
    let (mut buf, mut since) = (Vec::with_capacity(1 << 16), 0usize);
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(n) if n > 0 && buf.ends_with(b"\n") => {
                mark.len += n as u64;
                line(st, &buf);
                since += n;
                if !pause.is_zero() && since >= 1 << 20 {
                    std::thread::sleep(pause * (since >> 20) as u32);
                    since = 0;
                }
                if buf.capacity() > 8 << 20 {
                    buf = Vec::with_capacity(1 << 16);
                }
            }
            _ => break,
        }
    }
    mark.sig = sig_at(&mut r.into_inner().into_inner(), mark.len).unwrap_or(0);
    true
}

/// 存一份到 ~/.yolo/ade/run/ 下面
pub fn load<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read(file(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save<T: Serialize>(name: &str, v: &T) {
    let (p, tmp) = (file(name), file(&format!("{name}.tmp")));
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec(v) {
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

fn file(name: &str) -> std::path::PathBuf {
    crate::home().join(".yolo/ade/run").join(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_only_what_is_new() {
        let p = std::env::temp_dir().join(format!("yade-grow-{}", std::process::id()));
        let go = |m: &mut Mark, v: &mut Vec<String>| read(m, &p, v, Default::default(), |v| v.clear(), |v, l| v.push(String::from_utf8_lossy(l).trim().into()));
        let (mut m, mut v) = (Mark::default(), vec![]);
        std::fs::write(&p, "a\nb\nhal").unwrap();
        assert!(go(&mut m, &mut v));
        assert_eq!(v, ["a", "b"]);
        std::fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(b"f\nc\n").unwrap();
        assert!(go(&mut m, &mut v));
        assert_eq!(v, ["a", "b", "half", "c"]);
        assert!(!go(&mut m, &mut v));
        // 换成了更长的另一份：从头读
        std::fs::write(&p, "x\ny\nz and something longer\n").unwrap();
        assert!(go(&mut m, &mut v));
        assert_eq!(v, ["x", "y", "z and something longer"]);
        let _ = std::fs::remove_file(&p);
    }
}
