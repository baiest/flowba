//! What changed in a working folder, read from `git diff`. Git is the source
//! of truth, so nothing is stored: the diff is asked for when it is shown.

use std::fmt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Binary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// `@@ -a,b +c,d @@ …`
    Hunk,
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    pub added: u32,
    pub removed: u32,
    pub lines: Vec<DiffLine>,
}

impl FileChange {
    fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            kind: ChangeKind::Modified,
            added: 0,
            removed: 0,
            lines: Vec::new(),
        }
    }
}

/// Why the changes of a folder could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesError {
    /// `git` is not installed or not on PATH.
    GitNotFound,
    /// The folder is not inside a git repository.
    NotARepo,
    /// Git ran but failed.
    Failed(String),
}

impl fmt::Display for ChangesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GitNotFound => f.write_str("the `git` command was not found on PATH"),
            Self::NotARepo => f.write_str("the folder is not a git repository"),
            Self::Failed(e) => write!(f, "git failed: {e}"),
        }
    }
}

impl std::error::Error for ChangesError {}

/// What asking for the changes of a folder gives back.
pub type ChangesResult = Result<Vec<FileChange>, ChangesError>;

/// Where the changes of a folder come from.
pub trait ChangeSource: Send + Sync {
    /// Every file that differs from the last commit, untracked ones included.
    fn changes(&self, cwd: &Path) -> ChangesResult;
}

/// Parses the output of `git diff` (unified, no color).
pub fn parse_diff(diff: &str) -> Vec<FileChange> {
    let mut files: Vec<FileChange> = Vec::new();
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let mut in_hunk = false;

    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            // "a/x b/x": the new path is the last "b/…" token.
            let path = rest.rsplit_once(" b/").map_or(rest, |(_, p)| p);
            files.push(FileChange::new(path));
            in_hunk = false;
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if !in_hunk {
            if line.starts_with("new file mode") {
                file.kind = ChangeKind::Added;
            } else if line.starts_with("deleted file mode") {
                file.kind = ChangeKind::Deleted;
            } else if line.starts_with("rename to ") {
                file.kind = ChangeKind::Renamed;
            } else if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                file.kind = ChangeKind::Binary;
            }
        }
        if line.starts_with("@@") {
            if let Some((o, n)) = hunk_start(line) {
                old_no = o;
                new_no = n;
            }
            in_hunk = true;
            file.lines.push(DiffLine {
                kind: LineKind::Hunk,
                old_no: None,
                new_no: None,
                text: line.to_string(),
            });
            continue;
        }
        if !in_hunk {
            continue;
        }
        match line.chars().next() {
            Some('+') => {
                file.added += 1;
                file.lines.push(DiffLine {
                    kind: LineKind::Added,
                    old_no: None,
                    new_no: Some(new_no),
                    text: line[1..].to_string(),
                });
                new_no += 1;
            }
            Some('-') => {
                file.removed += 1;
                file.lines.push(DiffLine {
                    kind: LineKind::Removed,
                    old_no: Some(old_no),
                    new_no: None,
                    text: line[1..].to_string(),
                });
                old_no += 1;
            }
            Some(' ') => {
                file.lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_no: Some(old_no),
                    new_no: Some(new_no),
                    text: line[1..].to_string(),
                });
                old_no += 1;
                new_no += 1;
            }
            // "\ No newline at end of file" and anything else: skip.
            _ => {}
        }
    }
    files
}

/// `@@ -10,4 +10,5 @@` -> (10, 10)
fn hunk_start(header: &str) -> Option<(u32, u32)> {
    let mut parts = header.split_whitespace().skip(1);
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let first = |s: &str| s.split(',').next()?.parse().ok();
    Some((first(old)?, first(new)?))
}

/// A file git does not track yet: all of it is new.
pub fn untracked_file(path: &str, content: &str) -> FileChange {
    let mut file = FileChange::new(path);
    file.kind = ChangeKind::Added;
    for (i, text) in content.lines().enumerate() {
        file.added += 1;
        file.lines.push(DiffLine {
            kind: LineKind::Added,
            old_no: None,
            new_no: Some(u32::try_from(i + 1).unwrap_or(u32::MAX)),
            text: text.to_string(),
        });
    }
    file
}
