//! Git through its CLI. For now: the branch summary the sidebar shows under each project.

use std::process::Command;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchInfo {
    /// None: detached HEAD.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Files with changes (staged, unstaged or untracked).
    pub changes: u32,
}

pub fn git(cwd: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.args(["-c", "core.quotepath=false"]).args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// None when the folder isn't in a git repository.
pub fn branch_info(cwd: &str) -> Option<BranchInfo> {
    let output = git(cwd, &["status", "--porcelain=v2", "--branch", "--untracked-files=normal"])?;
    Some(parse_status(&output))
}

fn parse_status(output: &str) -> BranchInfo {
    let mut info = BranchInfo::default();
    for line in output.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            info.branch = (head != "(detached)").then(|| head.to_string());
        } else if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
            info.upstream = Some(upstream.to_string());
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            for part in ab.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    info.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    info.behind = n.parse().unwrap_or(0);
                }
            }
        } else if !line.starts_with('#') && !line.is_empty() {
            info.changes += 1;
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2() {
        let output = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 a b src/x.rs\n? new.txt\n";
        let info = parse_status(output);
        assert_eq!(info, BranchInfo { branch: Some("main".into()), upstream: Some("origin/main".into()), ahead: 2, behind: 1, changes: 2 });
        assert_eq!(parse_status("# branch.head (detached)\n").branch, None);
    }
}
