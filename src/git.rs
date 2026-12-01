use std::path::Path;
use std::process::{Command, Stdio};

use crate::util::hide_console;

pub struct Git {
    pub branch: String,
    pub dirty: bool,
    pub ahead: u32,
    pub behind: u32,
    /// 位于 linked worktree 时的 worktree 名。
    pub worktree: Option<String>,
    /// 位于 linked worktree 时的主仓库目录名。
    pub main_repo: Option<String>,
}

fn run(cwd: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("--no-optional-locks")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut cmd);
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn file_name(p: &Path) -> Option<String> {
    p.file_name().map(|s| s.to_string_lossy().into_owned())
}

pub fn info(cwd: &str) -> Option<Git> {
    if cwd.is_empty() {
        return None;
    }
    let dirs = run(
        cwd,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ],
    )?;
    let mut lines = dirs.lines();
    let (git_dir, common_dir, toplevel) = (lines.next()?, lines.next()?, lines.next()?);

    // linked worktree：git-dir 是 <common>/worktrees/<name>，与 common-dir 不同。
    let (worktree, main_repo) = if git_dir != common_dir {
        let common = Path::new(common_dir);
        let main = if common.file_name().is_some_and(|n| n == ".git") {
            common.parent().and_then(file_name)
        } else {
            // bare 仓库（如 repo.git）挂 worktree 的布局。
            file_name(common).map(|n| n.trim_end_matches(".git").to_string())
        };
        (file_name(Path::new(toplevel)), main)
    } else {
        (None, None)
    };

    let mut git = Git {
        branch: String::new(),
        dirty: false,
        ahead: 0,
        behind: 0,
        worktree,
        main_repo,
    };

    let status = run(cwd, &["status", "--porcelain=v2", "--branch"]).unwrap_or_default();
    let mut oid = "";
    for line in status.lines() {
        if let Some(v) = line.strip_prefix("# branch.head ") {
            git.branch = v.to_string();
        } else if let Some(v) = line.strip_prefix("# branch.oid ") {
            oid = v;
        } else if let Some(v) = line.strip_prefix("# branch.ab ") {
            let mut it = v.split_whitespace();
            git.ahead = it
                .next()
                .and_then(|s| s.trim_start_matches('+').parse().ok())
                .unwrap_or(0);
            git.behind = it
                .next()
                .and_then(|s| s.trim_start_matches('-').parse().ok())
                .unwrap_or(0);
        } else if !line.starts_with('#') {
            git.dirty = true;
        }
    }
    if git.branch.is_empty() || git.branch == "(detached)" {
        git.branch = match oid.get(..7) {
            Some(short) if oid != "(initial)" => short.to_string(),
            _ => "HEAD".to_string(),
        };
    }
    Some(git)
}

impl Git {
    /// `worktree` 为调用方最终确定的 worktree 名（Claude Code 传入的优先）。
    pub fn label(&self, worktree: Option<&str>) -> String {
        let mut s = match worktree {
            // Claude Code 创建的 worktree 分支名为 worktree-<name>，重复信息不再显示。
            Some(wt) if self.branch == wt || self.branch == format!("worktree-{wt}") => {
                format!("⎇ {wt}")
            }
            Some(wt) => format!("⎇ {wt} · {}", self.branch),
            None => self.branch.clone(),
        };
        if self.dirty {
            s.push_str(" ●");
        }
        if self.ahead > 0 {
            s.push_str(&format!(" ↑{}", self.ahead));
        }
        if self.behind > 0 {
            s.push_str(&format!(" ↓{}", self.behind));
        }
        s
    }
}
