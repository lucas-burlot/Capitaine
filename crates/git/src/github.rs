//! GitHub pull requests through the GitHub CLI (`gh`), with the user's own login: the branch's pull
//! request (its checks, its review), opening one, merging it, and what to hand Claude when a check
//! fails or a reviewer comments.

use serde_json::Value;

use super::*;

const GH_TIMEOUT: Duration = Duration::from_secs(60);
/// A failed check's log, from its end: where the error is.
const MAX_LOG_CHARS: usize = 15_000;
const PR_FIELDS: &str = "number,title,url,state,isDraft,baseRefName,headRefName,mergeable,reviewDecision,statusCheckRollup,comments,reviews";

fn gh(repo_root: &str, args: &[&str]) -> Output {
    let Some(program) = agents::cli::resolve_gh() else {
        return Output { ok: false, stdout: String::new(), stderr: "gh est introuvable".into() };
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(repo_root)
        .envs(NON_INTERACTIVE_ENV)
        .envs(remote::batch_ssh(repo_root).iter().copied())
        .envs([("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1"), ("NO_COLOR", "1"), ("CLICOLOR", "0")]);
    exec(command, GH_TIMEOUT, "gh est introuvable")
}

fn gh_or_err(repo_root: &str, args: &[&str]) -> GitResult<String> {
    let out = gh(repo_root, args);
    if out.ok { Ok(out.stdout) } else { Err(gh_error(&out)) }
}

fn gh_error(out: &Output) -> String {
    let text = format!("{}{}", out.stderr, out.stdout);
    let lower = text.to_lowercase();
    if lower.contains("gh auth login") || lower.contains("not logged") || lower.contains("authentication") {
        return "gh n’est pas connecté à GitHub : lance `gh auth login` dans un terminal.".into();
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(4).collect();
    if lines.is_empty() { "gh a échoué".into() } else { lines.join("\n") }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Commit de merge",
            Self::Squash => "Squash",
            Self::Rebase => "Rebase",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Merge => "--merge",
            Self::Squash => "--squash",
            Self::Rebase => "--rebase",
        }
    }
}

/// The repository on GitHub, as far as merging goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub default_branch: String,
    /// The methods the repository allows, the user's usual one first.
    pub merge_methods: Vec<MergeMethod>,
    pub delete_branch_on_merge: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GitHub {
    /// No GitHub remote: nothing to show.
    Absent,
    /// A GitHub remote, but `gh` is missing or logged out: what to do about it.
    Unavailable(String),
    Ready(Repo),
}

fn has_github_remote(repo_root: &str) -> bool {
    git(repo_root, &["remote", "-v"]).is_some_and(|remotes| remotes.contains("github.com"))
}

/// Whether pull requests can be managed here, and how the repository merges them.
pub fn github(repo_root: &str) -> GitHub {
    if !has_github_remote(repo_root) {
        return GitHub::Absent;
    }
    if agents::cli::resolve_gh().is_none() {
        return GitHub::Unavailable(
            "Installe GitHub CLI (https://cli.github.com) puis lance `gh auth login` pour gérer tes pull requests ici."
                .into(),
        );
    }
    let fields = "defaultBranchRef,viewerDefaultMergeMethod,mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed,deleteBranchOnMerge";
    match gh_or_err(repo_root, &["repo", "view", "--json", fields]) {
        Ok(json) => match serde_json::from_str::<Value>(&json) {
            Ok(value) => GitHub::Ready(parse_repo(&value)),
            Err(error) => GitHub::Unavailable(format!("Réponse de gh illisible : {error}")),
        },
        Err(error) => GitHub::Unavailable(error),
    }
}

fn parse_repo(value: &Value) -> Repo {
    let allowed = [
        (MergeMethod::Merge, "mergeCommitAllowed", "MERGE"),
        (MergeMethod::Squash, "squashMergeAllowed", "SQUASH"),
        (MergeMethod::Rebase, "rebaseMergeAllowed", "REBASE"),
    ];
    let preferred = value["viewerDefaultMergeMethod"].as_str().unwrap_or_default();
    let mut merge_methods: Vec<MergeMethod> =
        allowed.iter().filter(|(_, key, _)| value[*key].as_bool().unwrap_or(true)).map(|(m, _, _)| *m).collect();
    if let Some(at) = allowed.iter().position(|(_, _, name)| *name == preferred)
        && let Some(i) = merge_methods.iter().position(|m| *m == allowed[at].0)
    {
        let method = merge_methods.remove(i);
        merge_methods.insert(0, method);
    }
    if merge_methods.is_empty() {
        merge_methods.push(MergeMethod::Merge);
    }
    Repo {
        default_branch: value["defaultBranchRef"]["name"].as_str().unwrap_or("main").to_string(),
        merge_methods,
        delete_branch_on_merge: value["deleteBranchOnMerge"].as_bool().unwrap_or(false),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    /// No review asked for, none given.
    None,
    Required,
    Approved,
    ChangesRequested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Pending,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    /// `CI / test`: the workflow, then the job.
    pub name: String,
    pub state: CheckState,
    pub url: String,
    /// The GitHub Actions run and job, whose log can be read.
    pub job: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    pub base: String,
    pub head: String,
    pub checks: Vec<Check>,
    pub review: Review,
    /// GitHub found conflicts with the base branch.
    pub conflicts: bool,
    /// Comments and reviews (each review may hold comments on lines).
    pub comments: usize,
}

impl PullRequest {
    pub fn count(&self, state: CheckState) -> usize {
        self.checks.iter().filter(|c| c.state == state).count()
    }
}

/// The pull request of `branch` (open first, else its latest); None when it has none.
pub fn pull_request(repo_root: &str, branch: &str) -> GitResult<Option<PullRequest>> {
    let out = gh(repo_root, &["pr", "view", branch, "--json", PR_FIELDS]);
    if !out.ok {
        let text = format!("{}{}", out.stderr, out.stdout).to_lowercase();
        if text.contains("no pull requests found") || text.contains("no open pull requests") {
            return Ok(None);
        }
        return Err(gh_error(&out));
    }
    let value: Value = serde_json::from_str(&out.stdout).map_err(|e| format!("Réponse de gh illisible : {e}"))?;
    Ok(Some(parse_pull_request(&value)))
}

fn parse_pull_request(value: &Value) -> PullRequest {
    let s = |key: &str| value[key].as_str().unwrap_or_default().to_string();
    let state = match (value["state"].as_str(), value["isDraft"].as_bool()) {
        (Some("MERGED"), _) => PrState::Merged,
        (Some("CLOSED"), _) => PrState::Closed,
        (_, Some(true)) => PrState::Draft,
        _ => PrState::Open,
    };
    let review = match value["reviewDecision"].as_str() {
        Some("APPROVED") => Review::Approved,
        Some("CHANGES_REQUESTED") => Review::ChangesRequested,
        Some("REVIEW_REQUIRED") => Review::Required,
        _ => Review::None,
    };
    let checks = value["statusCheckRollup"].as_array().map(|a| a.iter().map(parse_check).collect()).unwrap_or_default();
    let reviews = value["reviews"].as_array().map(|r| r.iter().filter(|r| r["state"] != "PENDING").count());
    let comments = value["comments"].as_array().map(Vec::len).unwrap_or(0) + reviews.unwrap_or(0);
    PullRequest {
        number: value["number"].as_u64().unwrap_or(0),
        title: s("title"),
        url: s("url"),
        state,
        base: s("baseRefName"),
        head: s("headRefName"),
        checks,
        review,
        conflicts: value["mergeable"] == "CONFLICTING",
        comments,
    }
}

fn parse_check(value: &Value) -> Check {
    let s = |key: &str| value[key].as_str().unwrap_or_default();
    if value["__typename"] == "StatusContext" {
        let state = match s("state") {
            "SUCCESS" => CheckState::Passed,
            "FAILURE" | "ERROR" => CheckState::Failed,
            _ => CheckState::Pending,
        };
        return Check { name: s("context").to_string(), state, url: s("targetUrl").to_string(), job: None };
    }
    let state = if s("status") != "COMPLETED" {
        CheckState::Pending
    } else {
        match s("conclusion") {
            "SUCCESS" => CheckState::Passed,
            "NEUTRAL" | "SKIPPED" => CheckState::Skipped,
            _ => CheckState::Failed,
        }
    };
    let name = match s("workflowName") {
        "" => s("name").to_string(),
        workflow => format!("{workflow} / {}", s("name")),
    };
    let url = s("detailsUrl").to_string();
    Check { name, state, job: job_of(&url), url }
}

/// The run and job ids in a GitHub Actions link (`…/actions/runs/<run>/job/<job>`).
fn job_of(url: &str) -> Option<(String, String)> {
    let (_, rest) = url.split_once("/actions/runs/")?;
    let (run, job) = rest.split_once("/job/")?;
    let job: String = job.chars().take_while(char::is_ascii_digit).collect();
    let numeric = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (numeric(run) && numeric(&job)).then(|| (run.to_string(), job))
}

/// Opens a pull request of the current branch into `base`, publishing the branch first if needed.
pub fn create_pull_request(repo_root: &str, base: &str, title: &str, body: &str, draft: bool) -> GitResult<String> {
    let info = branch_info(repo_root).ok_or("Pas de dépôt git")?;
    let branch = info.branch.clone().ok_or("HEAD détachée : crée une branche avant d’ouvrir une pull request")?;
    if title.trim().is_empty() {
        return Err("Donne un titre à la pull request".into());
    }
    if info.upstream.is_none() || info.ahead > 0 {
        push(repo_root)?;
    }
    let mut args = vec!["pr", "create", "--base", base, "--head", &branch, "--title", title.trim(), "--body", body];
    if draft {
        args.push("--draft");
    }
    let url = gh_or_err(repo_root, &args)?;
    let number = url.trim().rsplit('/').next().unwrap_or_default().to_string();
    Ok(format!("Pull request #{number} ouverte vers {base}"))
}

/// Merges pull request `number` on GitHub; with `delete_branch`, its branch goes, here and there.
pub fn merge_pull_request(repo_root: &str, number: u64, method: MergeMethod, delete_branch: bool) -> GitResult<String> {
    let number_arg = number.to_string();
    let mut args = vec!["pr", "merge", &number_arg, method.flag()];
    if delete_branch {
        args.push("--delete-branch");
    }
    let out = gh(repo_root, &args);
    if out.ok {
        return Ok(format!("Pull request #{number} fusionnée"));
    }
    // Merged on GitHub, but the local follow-up failed (the base branch is checked out in another
    // worktree, say): still a merge.
    let merged = gh_or_err(repo_root, &["pr", "view", &number_arg, "--json", "state"])
        .ok()
        .and_then(|json| serde_json::from_str::<Value>(&json).ok())
        .is_some_and(|v| v["state"] == "MERGED");
    if merged {
        return Ok(format!("Pull request #{number} fusionnée (la branche locale est restée : {})", gh_error(&out)));
    }
    Err(gh_error(&out))
}

/// The end of a failed GitHub Actions job's log: the steps that failed.
pub fn failed_log(repo_root: &str, check: &Check) -> GitResult<String> {
    let (run, job) =
        check.job.as_ref().ok_or("Ce check ne vient pas de GitHub Actions : son journal n’est pas lisible ici")?;
    let log = gh_or_err(repo_root, &["run", "view", run, "--job", job, "--log-failed"])?;
    Ok(tail(&clean_log(&log), MAX_LOG_CHARS))
}

/// `<job>\t<step>\t<timestamp> <line>` lines: the line is what matters, without the runner's
/// grouping markers.
fn clean_log(log: &str) -> String {
    log.lines()
        .map(|l| l.splitn(3, '\t').last().unwrap_or(l).trim_start_matches('\u{feff}'))
        .map(strip_timestamp)
        .filter(|l| !l.is_empty() && !l.starts_with("##[group]") && !l.starts_with("##[endgroup]"))
        .map(|l| l.strip_prefix("##[error]").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_timestamp(line: &str) -> &str {
    match line.split_once(' ') {
        Some((stamp, rest)) if stamp.len() >= 20 && stamp.as_bytes().get(4) == Some(&b'-') && stamp.ends_with('Z') => {
            rest
        }
        _ => line,
    }
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("… (début du journal coupé)\n{}", &text[start..])
}

/// A reviewer's words: on the pull request, in a review, or on a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub author: String,
    /// `src/app.rs:42` for a comment on a line.
    pub place: Option<String>,
    pub body: String,
}

/// Everything reviewers wrote on pull request `number`.
pub fn comments(repo_root: &str, number: u64) -> GitResult<Vec<Comment>> {
    let number_arg = number.to_string();
    let json = gh_or_err(repo_root, &["pr", "view", &number_arg, "--json", "comments,reviews"])?;
    let value: Value = serde_json::from_str(&json).map_err(|e| format!("Réponse de gh illisible : {e}"))?;
    let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/comments");
    let inline = gh_or_err(repo_root, &["api", &path, "--paginate"])
        .ok()
        .and_then(|json| serde_json::from_str::<Value>(&json).ok())
        .unwrap_or(Value::Null);
    Ok(parse_comments(&value, &inline))
}

fn parse_comments(pr: &Value, inline: &Value) -> Vec<Comment> {
    let author = |v: &Value| v["author"]["login"].as_str().or(v["user"]["login"].as_str()).unwrap_or("?").to_string();
    let mut out = Vec::new();
    for review in pr["reviews"].as_array().into_iter().flatten() {
        let body = review["body"].as_str().unwrap_or_default().trim();
        let body = match (body.is_empty(), review["state"].as_str()) {
            (false, _) => body.to_string(),
            (true, Some("CHANGES_REQUESTED")) => "(demande des changements)".to_string(),
            _ => continue,
        };
        out.push(Comment { author: author(review), place: None, body });
    }
    for comment in pr["comments"].as_array().into_iter().flatten() {
        let body = comment["body"].as_str().unwrap_or_default().trim();
        if !body.is_empty() {
            out.push(Comment { author: author(comment), place: None, body: body.to_string() });
        }
    }
    for comment in inline.as_array().into_iter().flatten() {
        let body = comment["body"].as_str().unwrap_or_default().trim();
        if body.is_empty() {
            continue;
        }
        let line = comment["line"].as_u64().or(comment["original_line"].as_u64());
        let place = comment["path"].as_str().map(|p| match line {
            Some(line) => format!("{p}:{line}"),
            None => p.to_string(),
        });
        out.push(Comment { author: author(comment), place, body: body.to_string() });
    }
    out
}

/// The open issues, the most recent first: (number, title).
pub fn open_issues(repo_root: &str) -> GitResult<Vec<(u64, String)>> {
    let json = gh_or_err(repo_root, &["issue", "list", "--state", "open", "--limit", "50", "--json", "number,title"])?;
    let value: Value = serde_json::from_str(&json).map_err(|e| format!("Réponse de gh illisible : {e}"))?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["number"].as_u64()?, i["title"].as_str().unwrap_or_default().to_string())))
        .collect())
}

/// Issue `number` as Markdown, for Claude: its title, state, labels, text and comments.
pub fn issue(repo_root: &str, number: u64) -> GitResult<String> {
    let number_arg = number.to_string();
    let fields = "number,title,state,url,author,labels,body,comments";
    let json = gh_or_err(repo_root, &["issue", "view", &number_arg, "--json", fields])?;
    let value: Value = serde_json::from_str(&json).map_err(|e| format!("Réponse de gh illisible : {e}"))?;
    Ok(format_issue(&value))
}

fn format_issue(issue: &Value) -> String {
    let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
    let mut out = format!(
        "# #{} {}\n\nÉtat : {} · auteur : {} · {}\n",
        issue["number"].as_u64().unwrap_or_default(),
        text(&issue["title"]),
        text(&issue["state"]),
        issue["author"]["login"].as_str().unwrap_or("?"),
        text(&issue["url"]),
    );
    let labels: Vec<&str> =
        issue["labels"].as_array().into_iter().flatten().filter_map(|l| l["name"].as_str()).collect();
    if !labels.is_empty() {
        out.push_str(&format!("Labels : {}\n", labels.join(", ")));
    }
    let body = text(&issue["body"]);
    out.push_str(&format!("\n{}\n", if body.is_empty() { "(pas de description)" } else { &body }));
    for comment in issue["comments"].as_array().into_iter().flatten() {
        let body = text(&comment["body"]);
        if !body.is_empty() {
            out.push_str(&format!(
                "\n## Commentaire de {}\n\n{body}\n",
                comment["author"]["login"].as_str().unwrap_or("?")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_pull_request() {
        let pr = parse_pull_request(&json!({
            "number": 12, "title": "Ajoute les PR", "url": "https://github.com/o/r/pull/12",
            "state": "OPEN", "isDraft": false, "baseRefName": "main", "headRefName": "feat/pr",
            "mergeable": "CONFLICTING", "reviewDecision": "CHANGES_REQUESTED",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "name": "test", "workflowName": "CI", "status": "COMPLETED",
                 "conclusion": "FAILURE", "detailsUrl": "https://github.com/o/r/actions/runs/48/job/149?pr=12"},
                {"__typename": "CheckRun", "name": "lint", "workflowName": "", "status": "IN_PROGRESS",
                 "conclusion": "", "detailsUrl": "https://example.com"},
                {"__typename": "StatusContext", "context": "deploy", "state": "SUCCESS", "targetUrl": "https://x"}
            ],
            "comments": [{"author": {"login": "ana"}, "body": "Merci"}],
            "reviews": [{"author": {"login": "bob"}, "body": "", "state": "CHANGES_REQUESTED"}]
        }));
        assert_eq!(pr.number, 12);
        assert_eq!(pr.state, PrState::Open);
        assert_eq!(pr.review, Review::ChangesRequested);
        assert!(pr.conflicts);
        assert_eq!(pr.comments, 2);
        assert_eq!(pr.checks[0].name, "CI / test");
        assert_eq!(pr.checks[0].state, CheckState::Failed);
        assert_eq!(pr.checks[0].job, Some(("48".into(), "149".into())));
        assert_eq!(pr.checks[1].state, CheckState::Pending);
        assert_eq!(pr.checks[1].job, None);
        assert_eq!(pr.checks[2].state, CheckState::Passed);
        assert_eq!(pr.count(CheckState::Failed), 1);
    }

    #[test]
    fn a_draft_and_a_merged_one() {
        assert_eq!(parse_pull_request(&json!({"state": "OPEN", "isDraft": true})).state, PrState::Draft);
        assert_eq!(parse_pull_request(&json!({"state": "MERGED", "isDraft": false})).state, PrState::Merged);
    }

    #[test]
    fn the_usual_merge_method_comes_first() {
        let repo = parse_repo(&json!({
            "defaultBranchRef": {"name": "develop"}, "viewerDefaultMergeMethod": "SQUASH",
            "mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": false,
            "deleteBranchOnMerge": true
        }));
        assert_eq!(repo.default_branch, "develop");
        assert_eq!(repo.merge_methods, vec![MergeMethod::Squash, MergeMethod::Merge]);
        assert!(repo.delete_branch_on_merge);
    }

    #[test]
    fn reviewers_words_with_their_place() {
        let comments = parse_comments(
            &json!({
                "reviews": [{"author": {"login": "bob"}, "body": "", "state": "COMMENTED"},
                            {"author": {"login": "bob"}, "body": "Revois le nommage", "state": "CHANGES_REQUESTED"}],
                "comments": [{"author": {"login": "ana"}, "body": "Bien vu"}]
            }),
            &json!([{"user": {"login": "bob"}, "path": "src/app.rs", "line": 42, "body": "Pas d’unwrap ici"}]),
        );
        assert_eq!(comments.len(), 3);
        assert_eq!(comments[0].body, "Revois le nommage");
        assert_eq!(comments[2].place.as_deref(), Some("src/app.rs:42"));
        assert_eq!(comments[2].author, "bob");
    }

    #[test]
    fn a_log_line_without_its_timestamp() {
        assert_eq!(
            strip_timestamp("2026-12-11T11:05:44.1234567Z error[E0308]: mismatched types"),
            "error[E0308]: mismatched types"
        );
        assert_eq!(strip_timestamp("plain line"), "plain line");
        assert!(tail(&"x".repeat(100), 10).ends_with("xxxxxxxxxx"));
        let log = "test\tRun tests\t\u{feff}2026-12-11T11:04:53.2789113Z ##[group]Run cargo test\ntest\tRun tests\t2026-12-11T11:04:54.1Z ##[error]test foo failed\ntest\tRun tests\t2026-12-11T11:04:54.2Z \tat src/a.rs:3";
        assert_eq!(clean_log(log), "test foo failed\n\tat src/a.rs:3");
    }

    #[test]
    fn formats_an_issue() {
        let text = format_issue(&json!({
            "number": 42, "title": "Le chat plante", "state": "OPEN", "url": "https://github.com/o/r/issues/42",
            "author": {"login": "ana"}, "labels": [{"name": "bug"}], "body": "Il plante au démarrage.",
            "comments": [{"author": {"login": "bob"}, "body": "Pareil ici."}, {"author": {"login": "eve"}, "body": " "}]
        }));
        assert!(text.starts_with("# #42 Le chat plante\n"));
        assert!(text.contains("Labels : bug"));
        assert!(text.contains("Il plante au démarrage."));
        assert!(text.contains("## Commentaire de bob\n\nPareil ici."));
        assert!(!text.contains("eve"));
    }
}
