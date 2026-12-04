//! Pull requests through the GitHub CLI, with the person's own sign-in.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::application::ports::{PrError, PullRequestSource};
use crate::application::pull_requests::{GH_FIELDS, PullRequest, parse_pull_request, tidy};

pub struct GhPullRequests;

fn gh(cwd: &Path, args: &[&str]) -> Result<Value, PrError> {
    let mut command = Command::new("gh");
    if cwd.is_dir() {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            PrError::GhNotFound
        } else {
            PrError::Failed(e.to_string())
        }
    })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.contains("gh auth login") {
            PrError::NotSignedIn
        } else {
            PrError::Failed(err)
        });
    }
    serde_json::from_slice(&output.stdout).map_err(|e| PrError::Failed(e.to_string()))
}

impl PullRequestSource for GhPullRequests {
    fn find(
        &self,
        cwd: &Path,
        urls: &[String],
        branch: Option<&str>,
    ) -> Result<Vec<PullRequest>, PrError> {
        let mut found = Vec::new();
        let mut last_error = None;
        for url in urls {
            match gh(cwd, &["pr", "view", url, "--json", GH_FIELDS]) {
                Ok(v) => found.extend(parse_pull_request(&v)),
                Err(e @ (PrError::GhNotFound | PrError::NotSignedIn)) => return Err(e),
                // A link to a repository it cannot see: skip it.
                Err(e) => last_error = Some(e),
            }
        }
        if let Some(branch) = branch.filter(|b| !b.is_empty()) {
            let args = [
                "pr", "list", "--head", branch, "--state", "all", "--json", GH_FIELDS,
            ];
            match gh(cwd, &args) {
                Ok(Value::Array(items)) => {
                    found.extend(items.iter().filter_map(parse_pull_request))
                }
                Ok(_) => {}
                Err(e @ (PrError::GhNotFound | PrError::NotSignedIn)) => return Err(e),
                Err(e) => last_error = Some(e),
            }
        }
        match last_error {
            Some(e) if found.is_empty() => Err(e),
            _ => Ok(tidy(found)),
        }
    }
}
