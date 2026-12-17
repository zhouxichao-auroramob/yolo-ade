//! 只用 git 命令行，不引 libgit2：行为和用户终端里一致。
use crate::util::sh_out;
use anyhow::{bail, Result};
use std::path::Path;
use std::process::Command;

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir)
        .arg("-c").arg("user.name=YOLO ADE").arg("-c").arg("user.email=yade@localhost")
        .arg("-c").arg("commit.gpgsign=false");
    c.env("PATH", crate::util::rich_path());
    c
}

pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    let (code, out, err) = sh_out(git(dir).args(args))?;
    if code != 0 {
        bail!("git {} 失败：{}", args.join(" "), err.trim());
    }
    Ok(out)
}

fn run_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<String> {
    let mut c = git(dir);
    for (k, v) in env { c.env(k, v); }
    let (code, out, err) = sh_out(c.args(args))?;
    if code != 0 { bail!("git {} 失败：{}", args.join(" "), err.trim()); }
    Ok(out)
}

pub fn toplevel(dir: &Path) -> Result<String> { Ok(run(dir, &["rev-parse", "--show-toplevel"])?.trim().to_string()) }
pub fn head(dir: &Path) -> Result<String> { Ok(run(dir, &["rev-parse", "HEAD"])?.trim().to_string()) }
pub fn branch(dir: &Path) -> Result<String> { Ok(run(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?.trim().to_string()) }
pub fn is_clean(dir: &Path) -> Result<bool> { Ok(run(dir, &["status", "--porcelain"])?.trim().is_empty()) }
pub fn has_changes(dir: &Path) -> Result<bool> { Ok(!is_clean(dir)?) }

/// 不动用户的工作区和暂存区，把「当前工作区（含未跟踪、遵守 .gitignore）」冻结成一个提交。
/// 用临时 index：GIT_INDEX_FILE → add -A → write-tree → commit-tree。再挂一个 ref 防止被 gc。
pub fn snapshot_working_tree(repo: &Path, refname: &str) -> Result<String> {
    let tmp = std::env::temp_dir().join(format!("yade-index-{}-{}", std::process::id(), crate::util::now()));
    let idx = tmp.to_string_lossy().to_string();
    let head = head(repo)?;
    // 以 HEAD 的 tree 为起点，避免 add -A 把整个仓库重新 hash 一遍时漏掉删除
    run_env(repo, &["read-tree", "HEAD"], &[("GIT_INDEX_FILE", &idx)])?;
    run_env(repo, &["add", "-A"], &[("GIT_INDEX_FILE", &idx)])?;
    let tree = run_env(repo, &["write-tree"], &[("GIT_INDEX_FILE", &idx)])?.trim().to_string();
    let _ = std::fs::remove_file(&tmp);
    let sha = run(repo, &["commit-tree", &tree, "-p", &head, "-m", "yade: 输入快照（未提交改动）"])?.trim().to_string();
    run(repo, &["update-ref", refname, &sha])?;
    Ok(sha)
}

pub fn worktree_add(repo: &Path, wt: &Path, branch: &str, base: &str) -> Result<()> {
    if wt.exists() { bail!("worktree 目录已存在：{}", wt.display()); }
    run(repo, &["worktree", "add", "-b", branch, &wt.to_string_lossy(), base])?;
    Ok(())
}

/// 把快照里的文件内容铺到 worktree（作为未提交改动），用于「接管已有改动」。
pub fn overlay(wt: &Path, sha: &str) -> Result<()> {
    run(wt, &["checkout", sha, "--", "."])?;
    run(wt, &["reset", "-q"])?;
    Ok(())
}

pub fn commit_all(wt: &Path, msg: &str) -> Result<String> {
    run(wt, &["add", "-A"])?;
    run(wt, &["commit", "-q", "--allow-empty", "--no-verify", "-m", msg])?;
    head(wt)
}

pub fn diff(repo: &Path, a: &str, b: &str) -> Result<String> {
    let stat = run(repo, &["diff", "--stat", a, b])?;
    let full = run(repo, &["diff", "--no-color", "-U5", a, b])?;
    Ok(format!("{stat}\n{full}"))
}

pub fn diff_stat(repo: &Path, a: &str, b: &str) -> Result<String> {
    Ok(run(repo, &["diff", "--shortstat", a, b])?.trim().to_string())
}

pub fn line_count_at(repo: &Path, sha: &str, path: &str) -> Option<usize> {
    let p = path.trim_start_matches("./");
    run(repo, &["show", &format!("{sha}:{p}")]).ok().map(|s| s.lines().count())
}

pub fn merge(repo: &Path, branch: &str, msg: &str) -> Result<()> {
    run(repo, &["merge", "--no-ff", "--no-edit", "-m", msg, branch])?;
    Ok(())
}

pub fn worktree_remove(repo: &Path, wt: &Path) -> Result<()> {
    if wt.exists() {
        run(repo, &["worktree", "remove", "--force", &wt.to_string_lossy()])?;
    }
    let _ = run(repo, &["worktree", "prune"]);
    Ok(())
}

pub fn branch_delete(repo: &Path, b: &str) -> Result<()> {
    let _ = run(repo, &["branch", "-D", b]);
    Ok(())
}
