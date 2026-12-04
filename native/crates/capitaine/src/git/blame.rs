//! Who last changed each line of a file, as saved on disk: one `git blame --porcelain` for the whole
//! file. Port of the Electron app's `blameFile` (`git-repo.ts`).

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameCommit {
    /// All zeros for lines not committed yet.
    pub hash: String,
    pub author: String,
    /// The author is the repo's configured `user.email`.
    pub mine: bool,
    /// Seconds since the epoch.
    pub time: u64,
    pub summary: String,
}

impl BlameCommit {
    pub fn uncommitted(&self) -> bool {
        self.hash.bytes().all(|b| b == b'0')
    }

    /// "Toi, il y a 3 jours · Le message".
    pub fn label(&self, now: SystemTime) -> String {
        if self.uncommitted() {
            return "Pas encore commité".into();
        }
        let who = if self.mine { "Toi" } else { self.author.as_str() };
        format!("{who}, {} · {}", relative_time(self.time, now), self.summary)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileBlame {
    pub commits: Vec<BlameCommit>,
    /// `lines[n]`: index in `commits` of line n + 1.
    pub lines: Vec<usize>,
}

impl FileBlame {
    /// The commit of a 0-based line.
    pub fn at(&self, line: usize) -> Option<&BlameCommit> {
        self.commits.get(*self.lines.get(line)?)
    }
}

/// None when git can't blame the file (outside a repo, untracked, binary…).
pub fn blame(path: &Path) -> Option<FileBlame> {
    // From the file's own folder: it may live in a nested repo or a submodule.
    let dir = path.parent()?.to_string_lossy().into_owned();
    let name = path.file_name()?.to_string_lossy().into_owned();
    let out = super::run(&dir, &["blame", "--porcelain", "--", &name], &[], Duration::from_secs(30));
    if !out.ok {
        return None;
    }
    let email = super::git(&dir, &["config", "user.email"]).unwrap_or_default();
    Some(parse(&out.stdout, email.trim()))
}

fn is_header(row: &str) -> Option<(&str, usize)> {
    let mut parts = row.split(' ');
    let hash = parts.next()?;
    if !(hash.len() == 40 || hash.len() == 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let _original: usize = parts.next()?.parse().ok()?;
    let line: usize = parts.next()?.parse().ok()?;
    Some((hash, line))
}

/// Porcelain: a header per group of lines; a commit's details only the first time it shows up;
/// then the line itself, behind a tab.
pub fn parse(output: &str, my_email: &str) -> FileBlame {
    let my_email = my_email.to_lowercase();
    let mut blame = FileBlame::default();
    let mut index_of: HashMap<String, usize> = HashMap::new();
    let mut current: Option<usize> = None;
    let mut line = 0usize;
    for row in output.lines() {
        if row.starts_with('\t') {
            if let Some(commit) = current
                && line > 0
            {
                if blame.lines.len() < line {
                    blame.lines.resize(line, 0);
                }
                blame.lines[line - 1] = commit;
            }
            continue;
        }
        if let Some((hash, number)) = is_header(row) {
            line = number;
            let index = *index_of.entry(hash.to_string()).or_insert_with(|| {
                blame.commits.push(BlameCommit { hash: hash.to_string(), ..Default::default() });
                blame.commits.len() - 1
            });
            current = Some(index);
            continue;
        }
        let Some(commit) = current.map(|i| &mut blame.commits[i]) else { continue };
        let (key, value) = row.split_once(' ').unwrap_or((row, ""));
        match key {
            "author" => commit.author = value.to_string(),
            "author-mail" => commit.mine = !my_email.is_empty() && value.trim_start_matches('<').trim_end_matches('>').to_lowercase() == my_email,
            "author-time" => commit.time = value.parse().unwrap_or(0),
            "summary" => commit.summary = value.to_string(),
            _ => {}
        }
    }
    blame
}

/// "il y a 3 jours", like the Electron app's `relativeTime`.
pub fn relative_time(seconds: u64, now: SystemTime) -> String {
    let now = now.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let ago = now.saturating_sub(seconds);
    let plural = |n: u64, one: &str, many: &str| format!("il y a {n} {}", if n > 1 { many } else { one });
    match ago {
        0..60 => "à l’instant".into(),
        60..3600 => plural(ago / 60, "minute", "minutes"),
        3600..86_400 => plural(ago / 3600, "heure", "heures"),
        86_400..2_592_000 => plural(ago / 86_400, "jour", "jours"),
        2_592_000..31_536_000 => plural(ago / 2_592_000, "mois", "mois"),
        _ => plural(ago / 31_536_000, "an", "ans"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH_A: &str = "1111111111111111111111111111111111111111";
    const HASH_0: &str = "0000000000000000000000000000000000000000";

    #[test]
    fn parses_porcelain() {
        let output = format!(
            "{HASH_A} 1 1 2\nauthor Ada\nauthor-mail <ada@x.io>\nauthor-time 1000\nsummary First\nfilename a.rs\n\tfn a() {{}}\n{HASH_A} 2 2\n\tfn b() {{}}\n{HASH_0} 3 3 1\nauthor Not Committed Yet\nauthor-mail <not.committed.yet>\nauthor-time 2000\nsummary Version of a.rs from a.rs\n\tnew\n"
        );
        let blame = parse(&output, "ADA@x.io");
        assert_eq!(blame.lines, vec![0, 0, 1]);
        let first = blame.at(0).unwrap();
        assert_eq!((first.author.as_str(), first.mine, first.time, first.summary.as_str()), ("Ada", true, 1000, "First"));
        assert!(blame.at(2).unwrap().uncommitted());
        assert!(blame.at(3).is_none());
    }

    #[test]
    fn says_how_long_ago() {
        let now = UNIX_EPOCH + Duration::from_secs(10 * 86_400);
        assert_eq!(relative_time(10 * 86_400 - 30, now), "à l’instant");
        assert_eq!(relative_time(10 * 86_400 - 7200, now), "il y a 2 heures");
        assert_eq!(relative_time(9 * 86_400, now), "il y a 1 jour");
    }
}
