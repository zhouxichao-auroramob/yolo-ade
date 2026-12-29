//! 手机看对话里的图、视频、文档：路径在电脑上，手机拿不到，由这里查权限、缩小、分段给。
//! 视频：先给一张封面；点开才传。大的、手机放不了的（mov）先用系统自带的 avconvert 转成 540p 的 mp4，边转边让手机等。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};

use crate::{err, Shared};

const IMG: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "heic"];
const VID: [&str; 6] = ["mp4", "mov", "m4v", "webm", "3gp", "mkv"];
/// 原样传过去、交给手机上的应用打开的
const DOC: [&str; 13] = ["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "zip", "mp3", "m4a", "wav", "aac", "ogg"];
/// 小于这么大的 mp4 不转，直接传
const AS_IS: u64 = 6 << 20;
const MAX: u64 = 100 << 20;
const CHUNK: u64 = 2 << 20;

fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default()
}

/// 对话里写的路径 → 真实文件。相对路径从任务目录算起；
/// 只给这个任务对话里出现过的、ADE 收的上传、消息渠道里发来的（不能拿它读电脑上随便哪个文件）
fn locate(app: &Shared, id: &str, path: &str, kinds: &[&str]) -> Result<PathBuf, String> {
    let full = match path.strip_prefix("~/") {
        Some(rest) => yade_core::home().join(rest),
        None => PathBuf::from(path),
    };
    let full = if full.is_absolute() { full } else { PathBuf::from(crate::mobile::task_dir(app, id).ok_or("不知道这个任务在哪个目录")?).join(full) };
    if !kinds.contains(&ext_of(&full).as_str()) {
        return Err("这种文件手机上打不开".into());
    }
    let real = full.canonicalize().map_err(|_| "文件已经不在电脑上了")?;
    // 链接可能指到别的类型上去
    if !real.is_file() || !kinds.contains(&ext_of(&real).as_str()) {
        return Err("这种文件手机上打不开".into());
    }
    // 你传上来的，和别人在消息渠道里发来的（桥下到自己的目录里）
    let ours = |d: &str| yade_core::store::workspace_root().join(d).canonicalize().is_ok_and(|u| real.starts_with(u));
    let received = ours("uploads") || ours("bridge-data/media");
    let in_chat = || app.scanner.detail_n(&app.store, id, 600).is_some_and(|d| d.messages.iter().any(|m| m.text.contains(path)));
    if !received && !in_chat() {
        return Err("这个文件不在这个任务的对话里".into());
    }
    Ok(real)
}

/// 同一个文件、没改过 → 同一个编号
fn key_of(real: &Path, size: u64) -> Result<(String, u64), String> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(real).map_err(err)?;
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (real.to_string_lossy().as_ref(), stamp, meta.len(), size).hash(&mut h);
    Ok((format!("{:016x}", h.finish()), meta.len()))
}

/// 跑一个系统工具，超时就停掉（qlmanage 碰上不认识的格式会一直不退）
fn run(cmd: &mut Command, limit: Duration) -> bool {
    let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// 视频的一帧画面（系统「快速查看」出的图）；webm、mkv 系统不认识，没有封面
fn poster(real: &Path, dir: &Path, key: &str) -> Option<PathBuf> {
    if matches!(ext_of(real).as_str(), "webm" | "mkv") {
        return None;
    }
    let tmp = dir.join(format!("{key}.ql"));
    let _ = std::fs::create_dir_all(&tmp);
    let ok = run(Command::new("/usr/bin/qlmanage").args(["-t", "-s", "1600", "-o"]).arg(&tmp).arg(real), Duration::from_secs(6));
    let png = std::fs::read_dir(&tmp).ok()?.flatten().map(|e| e.path()).find(|p| ext_of(p) == "png");
    if !ok || png.is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    png.filter(|_| ok)
}

/// 图片、视频封面：用系统自带的 sips 缩成 JPEG（缩略图 480、点开看 1600，放大 3200），按路径 + 修改时间缓存，返回 base64
pub fn image_for(app: &Shared, id: &str, path: &str, size: u64) -> Result<Value, String> {
    let real = locate(app, id, path, &[&IMG[..], &VID[..]].concat())?;
    thumb(&real, size, &yade_core::store::workspace_root().join("thumbs"))
}

/// 图的长边多少像素
fn longest(real: &Path) -> Option<u64> {
    let o = Command::new("/usr/bin/sips").args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(real).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split_once(": ")?.1.trim().parse().ok()).max()
}

fn thumb(real: &Path, size: u64, dir: &Path) -> Result<Value, String> {
    let video = VID.contains(&ext_of(real).as_str());
    // 3200：手机上放大看时要的；原图没这么大就按原图，不硬撑
    let size = match size {
        0..=480 => 480,
        481..=1600 => 1600,
        _ if video => 1600,
        _ => longest(real).unwrap_or(1600).clamp(1600, 3200),
    };
    let (key, _) = key_of(real, size)?;
    let out = dir.join(format!("{key}.jpg"));
    if !out.is_file() {
        std::fs::create_dir_all(dir).map_err(err)?;
        let src = if video { poster(real, dir, &key) } else { Some(real.to_path_buf()) };
        // 出不了封面也说一声文件在：手机照样摆一个能点开的框
        let Some(src) = src else { return Ok(json!({"mime": "", "data": "", "video": true})) };
        let tmp = dir.join(format!("{key}.{}.tmp.jpg", std::process::id()));
        let ok = run(Command::new("/usr/bin/sips").args(["-Z", &size.to_string(), "-s", "format", "jpeg", "-s", "formatOptions", "72"]).arg(&src).arg("--out").arg(&tmp), Duration::from_secs(30));
        if video {
            let _ = std::fs::remove_dir_all(dir.join(format!("{key}.ql")));
        }
        if !ok || std::fs::rename(&tmp, &out).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err("这张图转不了".into());
        }
    }
    let bytes = std::fs::read(&out).map_err(err)?;
    if bytes.len() > 3 << 20 {
        return Err("图太大了".into());
    }
    Ok(json!({"mime": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(&bytes), "video": video}))
}

/// 码率本来就不高（每秒不到 300KB）的 mp4：手机边下边放跟得上，转了也小不了多少，不用等转码
fn light(real: &Path, len: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let secs = (|| {
        let mut f = std::fs::File::open(real).ok()?;
        // 时长写在 mvhd 里，在文件头上或者末尾
        for at in [0, len.saturating_sub(4 << 20)] {
            let mut b = vec![];
            f.seek(SeekFrom::Start(at)).ok()?;
            (&mut f).take(4 << 20).read_to_end(&mut b).ok()?;
            let Some(i) = b.windows(4).position(|w| w == b"mvhd") else { continue };
            let h = b.get(i + 4..i + 36)?;
            let n = |o: usize| u32::from_be_bytes(h[o..o + 4].try_into().unwrap()) as u64;
            let (scale, dur) = if h[0] == 1 { (n(20), (n(24) << 32) | n(28)) } else { (n(12), n(16)) };
            return (scale > 0).then(|| dur / scale);
        }
        None
    })();
    secs.is_some_and(|s| s > 0 && len / s < 300_000)
}

enum Job {
    Running,
    Done(PathBuf),
}

/// 要传给手机的那一份：能直接放的小 mp4、文档就是原文件；其他视频转小。还在转返回 None
fn ready(real: &Path, dir: &Path) -> Result<Option<PathBuf>, String> {
    static JOBS: Mutex<Option<HashMap<String, Job>>> = Mutex::new(None);
    let (key, len) = key_of(real, 0)?;
    let ext = ext_of(real);
    let whole = || if len > MAX { Err("文件太大（超过 100MB），在电脑上看".to_string()) } else { Ok(Some(real.to_path_buf())) };
    // webm、mkv 系统转不了，安卓自己能放
    if !VID.contains(&ext.as_str()) || matches!(ext.as_str(), "webm" | "mkv") || (ext != "mov" && (len <= AS_IS || (len <= MAX && light(real, len)))) {
        return whole();
    }
    let out = dir.join(format!("{key}.mp4"));
    let mut g = JOBS.lock().unwrap();
    let jobs = g.get_or_insert_with(HashMap::new);
    match jobs.get(&key) {
        Some(Job::Running) => return Ok(None),
        Some(Job::Done(p)) if p.is_file() => return if p == real { whole() } else { Ok(Some(p.clone())) },
        _ if out.is_file() => return Ok(Some(out)),
        _ => {}
    }
    jobs.insert(key.clone(), Job::Running);
    drop(g);
    let (real, dir) = (real.to_path_buf(), dir.to_path_buf());
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        // 三天没人看的转码结果清掉
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 3 * 86400)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        let tmp = dir.join(format!("{key}.part.mp4"));
        let ok = run(Command::new("/usr/bin/avconvert").args(["--preset", "Preset960x540", "--replace", "--source"]).arg(&real).arg("--output").arg(&tmp), Duration::from_secs(600));
        let small = ok && std::fs::metadata(&tmp).is_ok_and(|m| m.len() > 0 && (m.len() < len || ext == "mov"));
        // 转不了、转了反而更大：传原来的
        let got = if small && std::fs::rename(&tmp, &out).is_ok() { out } else { real };
        let _ = std::fs::remove_file(&tmp);
        JOBS.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, Job::Done(got));
    });
    Ok(None)
}

/// 分段取：{wait:true} 是还在转；否则给这一段、总大小、编号（编号变了说明文件改过，手机从头取）
pub fn part_for(app: &Shared, id: &str, path: &str, offset: u64) -> Result<Value, String> {
    let real = locate(app, id, path, &[&VID[..], &DOC[..]].concat())?;
    part(&real, offset, &yade_core::store::workspace_root().join("run/phone-media"))
}

fn part(real: &Path, offset: u64, dir: &Path) -> Result<Value, String> {
    use std::io::{Read, Seek, SeekFrom};
    let Some(file) = ready(real, dir)? else { return Ok(json!({"wait": true})) };
    let (tag, len) = key_of(&file, 0)?;
    let mut f = std::fs::File::open(&file).map_err(err)?;
    f.seek(SeekFrom::Start(offset)).map_err(err)?;
    let mut buf = vec![];
    f.take(CHUNK).read_to_end(&mut buf).map_err(err)?;
    Ok(json!({"data": base64::engine::general_purpose::STANDARD.encode(buf), "size": len, "tag": tag, "ext": ext_of(&file)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoomed_picture_is_as_sharp_as_the_original_allows() {
        let dir = std::env::temp_dir().join(format!("ade-sharp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons/icon.png");
        for (side, want) in [(2400u64, 2400), (4000, 3200), (900, 1600)] {
            let src = dir.join(format!("{side}.png"));
            assert!(run(Command::new("/usr/bin/sips").args(["-Z", &side.to_string()]).arg(&icon).arg("--out").arg(&src), Duration::from_secs(30)));
            let p = thumb(&src, 3200, &dir).unwrap();
            let out = dir.join("out.jpg");
            std::fs::write(&out, base64::engine::general_purpose::STANDARD.decode(p["data"].as_str().unwrap()).unwrap()).unwrap();
            assert_eq!(longest(&out), Some(want));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 要真视频：ADE_VIDEO=/路径 cargo test media -- --ignored
    #[test]
    #[ignore]
    fn a_real_video_gets_a_poster_and_arrives_whole() {
        let real = PathBuf::from(std::env::var("ADE_VIDEO").unwrap());
        let dir = std::env::temp_dir().join(format!("ade-media-{}", std::process::id()));
        let t = Instant::now();
        let p = thumb(&real, 480, &dir).unwrap();
        println!("封面 {} 字节 {:?}", p["data"].as_str().unwrap().len(), t.elapsed());
        let (mut got, t) = (vec![], Instant::now());
        let size = loop {
            let r = part(&real, got.len() as u64, &dir).unwrap();
            if r["wait"] == true {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            got.extend(base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap());
            if got.len() as u64 >= r["size"].as_u64().unwrap() {
                break r["size"].as_u64().unwrap();
            }
        };
        println!("原来 {} → 传 {size}，{:?}", std::fs::metadata(&real).unwrap().len(), t.elapsed());
        if let Ok(o) = std::env::var("ADE_VIDEO_OUT") {
            std::fs::write(o, &got).unwrap();
        }
        assert_eq!(got.len() as u64, size);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_hung_tool_is_stopped() {
        let t = Instant::now();
        assert!(!run(Command::new("/bin/sleep").arg("30"), Duration::from_millis(200)));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(run(&mut Command::new("/usr/bin/true"), Duration::from_secs(5)));
    }

    #[test]
    fn small_mp4_and_documents_go_as_they_are() {
        let dir = std::env::temp_dir().join(format!("ade-media-b-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.mp4", "b.webm", "c.pdf"] {
            let f = dir.join(n);
            std::fs::write(&f, b"0123456789").unwrap();
            let r = part(&f, 4, &dir.join("x")).unwrap();
            assert_eq!((r["size"].as_u64(), r["data"].as_str()), (Some(10), Some("NDU2Nzg5")));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
