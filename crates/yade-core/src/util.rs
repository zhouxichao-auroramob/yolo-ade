use std::process::Command;

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 跑一个命令，返回 (exit code, stdout, stderr)。
pub fn sh_out(cmd: &mut Command) -> anyhow::Result<(i32, String, String)> {
    let o = cmd.output()?;
    Ok((
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    ))
}

/// 按字符截断（不切坏 UTF-8），超出时追加说明。
pub fn truncate(s: &str, max_chars: usize) -> (String, bool) {
    if s.chars().count() <= max_chars {
        return (s.to_string(), false);
    }
    let t: String = s.chars().take(max_chars).collect();
    (t, true)
}

pub fn tail(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars { return s.to_string(); }
    s.chars().skip(n - max_chars).collect()
}

pub fn pid_alive(pid: i64) -> bool {
    if pid <= 0 { return false; }
    unsafe { libc::kill(pid as i32, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

/// 在 PATH（加上常见安装目录）里找可执行文件。App 从 Finder 启动时 PATH 很短，所以补上常见目录。
pub fn which(bin: &str) -> Option<String> {
    let mut dirs: Vec<String> = std::env::var("PATH").unwrap_or_default().split(':').map(|s| s.to_string()).collect();
    let home = std::env::var("HOME").unwrap_or_default();
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] { dirs.push(d.into()); }
    for d in [".local/bin", ".cargo/bin", ".npm-global/bin", ".bun/bin"] { dirs.push(format!("{home}/{d}")); }
    for d in dirs {
        let p = std::path::Path::new(&d).join(bin);
        if p.is_file() { return Some(p.to_string_lossy().into_owned()); }
    }
    None
}

/// 给子进程用的 PATH：当前 PATH + 常见目录。
pub fn rich_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut p = std::env::var("PATH").unwrap_or_default();
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        p.push(':'); p.push_str(d);
    }
    for d in [".local/bin", ".cargo/bin", ".npm-global/bin", ".bun/bin"] {
        p.push(':'); p.push_str(&format!("{home}/{d}"));
    }
    p
}
