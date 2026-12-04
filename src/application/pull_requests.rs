//! The pull requests a session opened or worked on, and how they stand:
//! found from the links it printed and its own branch, read with `gh`.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// How a pull request's checks stand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checks {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
    None,
    Required,
    Approved,
    ChangesRequested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    pub checks: Checks,
    /// It cannot be merged as it is: it conflicts with its base.
    pub conflicts: bool,
    pub review: Review,
    pub base: String,
}

/// The fields `gh pr view` / `gh pr list` are asked for.
pub const GH_FIELDS: &str =
    "number,title,url,state,isDraft,mergeable,statusCheckRollup,reviewDecision,baseRefName";

/// Most pull requests shown for one session.
pub const MAX_PER_SESSION: usize = 5;

/// Links to GitHub pull requests in `text`, in order, each once, without
/// anything after the number (`/files`, `#discussion`...).
pub fn pr_urls(text: &str) -> Vec<String> {
    const HOST: &str = "https://github.com/";
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(HOST) {
        let tail = &rest[at + HOST.len()..];
        let parts: Vec<&str> = tail.splitn(4, '/').collect();
        let path_ok = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        if parts.len() >= 4 && path_ok(parts[0]) && path_ok(parts[1]) && parts[2] == "pull" {
            let digits: String = parts[3].chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                let url = format!("{HOST}{}/{}/pull/{digits}", parts[0], parts[1]);
                if !out.contains(&url) {
                    out.push(url);
                }
            }
        }
        rest = tail;
    }
    out
}

/// One pull request as `gh --json` gives it (see [`GH_FIELDS`]).
pub fn parse_pull_request(v: &Value) -> Option<PullRequest> {
    let text = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or("");
    let state = match (text("state"), v.get("isDraft").and_then(Value::as_bool)) {
        ("MERGED", _) => PrState::Merged,
        ("CLOSED", _) => PrState::Closed,
        (_, Some(true)) => PrState::Draft,
        _ => PrState::Open,
    };
    Some(PullRequest {
        number: v.get("number")?.as_u64()?,
        title: text("title").to_string(),
        url: text("url").to_string(),
        state,
        checks: checks_of(v.get("statusCheckRollup")),
        conflicts: text("mergeable") == "CONFLICTING",
        review: match text("reviewDecision") {
            "APPROVED" => Review::Approved,
            "CHANGES_REQUESTED" => Review::ChangesRequested,
            "REVIEW_REQUIRED" => Review::Required,
            _ => Review::None,
        },
        base: text("baseRefName").to_string(),
    })
}

/// Check runs (`status` + `conclusion`) and commit statuses (`state`).
fn checks_of(rollup: Option<&Value>) -> Checks {
    let mut checks = Checks::default();
    for item in rollup.and_then(Value::as_array).into_iter().flatten() {
        let field = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or("");
        let outcome = if item.get("state").is_some() {
            field("state")
        } else if field("status") != "COMPLETED" {
            "PENDING"
        } else {
            field("conclusion")
        };
        match outcome {
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => checks.passed += 1,
            "PENDING" | "EXPECTED" | "QUEUED" | "IN_PROGRESS" | "WAITING" | "" => {
                checks.pending += 1;
            }
            _ => checks.failed += 1,
        }
    }
    checks
}

/// Newest first, each once, at most [`MAX_PER_SESSION`].
pub fn tidy(mut prs: Vec<PullRequest>) -> Vec<PullRequest> {
    prs.sort_by(|a, b| b.number.cmp(&a.number).then_with(|| a.url.cmp(&b.url)));
    prs.dedup_by(|a, b| a.url == b.url);
    prs.truncate(MAX_PER_SESSION);
    prs
}
