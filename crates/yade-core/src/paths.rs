use std::path::PathBuf;

/// 数据目录：默认 ~/.yade，可用 YADE_HOME 覆盖（测试用）。
pub fn home() -> PathBuf {
    if let Ok(h) = std::env::var("YADE_HOME") {
        return PathBuf::from(h);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".yade")
}
pub fn db_path() -> PathBuf { home().join("yade.db") }
pub fn sock_path() -> PathBuf { home().join("yade.sock") }
pub fn runs_dir() -> PathBuf { home().join("runs") }
pub fn worktrees_dir() -> PathBuf { home().join("worktrees") }
pub fn log_path() -> PathBuf { home().join("daemon.log") }

pub fn ensure() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    std::fs::create_dir_all(&h)?;
    std::fs::set_permissions(&h, std::fs::Permissions::from_mode(0o700))?;
    std::fs::create_dir_all(runs_dir())?;
    std::fs::create_dir_all(worktrees_dir())?;
    Ok(())
}
