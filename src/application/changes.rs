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

/// A line-by-line difference (longest common subsequence). Past this many
/// lines on either side it gives up on matching and shows all out, all in.
const MAX_LCS_LINES: usize = 2000;

fn line_diff(old: &str, new: &str, old_start: u32, new_start: u32) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let line = |kind, o: Option<u32>, n: Option<u32>, text: &str| DiffLine {
        kind,
        old_no: o,
        new_no: n,
        text: text.to_string(),
    };
    let mut out = Vec::new();
    let (mut o, mut n) = (old_start, new_start);
    if a.len() > MAX_LCS_LINES || b.len() > MAX_LCS_LINES {
        for t in &a {
            out.push(line(LineKind::Removed, Some(o), None, t));
            o += 1;
        }
        for t in &b {
            out.push(line(LineKind::Added, None, Some(n), t));
            n += 1;
        }
        return out;
    }
    // table[i][j]: length of the common run of a[i..] and b[j..]
    let mut table = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push(line(LineKind::Context, Some(o), Some(n), a[i]));
            (i, j, o, n) = (i + 1, j + 1, o + 1, n + 1);
        } else if i < a.len() && (j == b.len() || table[i + 1][j] >= table[i][j + 1]) {
            // removals first, so a changed line reads "red, then green"
            out.push(line(LineKind::Removed, Some(o), None, a[i]));
            (i, o) = (i + 1, o + 1);
        } else {
            out.push(line(LineKind::Added, None, Some(n), b[j]));
            (j, n) = (j + 1, n + 1);
        }
    }
    out
}

/// Keeps `keep` lines around every change and folds the rest into one `…`.
fn fold_context(lines: Vec<DiffLine>, keep: usize) -> Vec<DiffLine> {
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind != LineKind::Context)
        .map(|(i, _)| i)
        .collect();
    let shown = |i: usize| changed.iter().any(|&c| c.abs_diff(i) <= keep);
    let mut out = Vec::new();
    let mut folded = false;
    for (i, l) in lines.into_iter().enumerate() {
        if shown(i) {
            out.push(l);
            folded = false;
        } else if !folded {
            folded = true;
            out.push(DiffLine {
                kind: LineKind::Hunk,
                old_no: None,
                new_no: None,
                text: "…".into(),
            });
        }
    }
    out
}

/// The 1-based line where `fragment` starts in `file`, whatever the line
/// endings of either (Windows files are CRLF, what Claude sends is LF).
fn start_line(file: &str, fragment: &str) -> u32 {
    let file = file.replace("\r\n", "\n");
    let fragment = fragment.replace("\r\n", "\n");
    file.find(&fragment).map_or(1, |at| {
        u32::try_from(file[..at].matches('\n').count() + 1).unwrap_or(1)
    })
}

/// What a file-changing tool call would do, drawn like a diff, before it runs.
/// `input` is the tool's JSON input; `read` returns a file's current text.
/// `None` for tools that do not change a file.
pub fn proposed_change(
    tool: &str,
    input: &str,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<FileChange> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    let path = v["file_path"].as_str()?;
    let current = read(path);
    let text = |x: &serde_json::Value| x.as_str().unwrap_or_default().to_string();
    let mut file = FileChange::new(path);
    match tool {
        "Edit" | "MultiEdit" => {
            let edits: Vec<(String, String)> = if tool == "Edit" {
                vec![(text(&v["old_string"]), text(&v["new_string"]))]
            } else {
                v["edits"]
                    .as_array()?
                    .iter()
                    .map(|e| (text(&e["old_string"]), text(&e["new_string"])))
                    .collect()
            };
            for (i, (old, new)) in edits.iter().enumerate() {
                if i > 0 {
                    file.lines.push(DiffLine {
                        kind: LineKind::Hunk,
                        old_no: None,
                        new_no: None,
                        text: "…".into(),
                    });
                }
                let start = current.as_deref().map_or(1, |c| start_line(c, old));
                file.lines.extend(line_diff(old, new, start, start));
            }
        }
        "Write" => {
            let content = text(&v["content"]);
            file.kind = if current.is_some() {
                ChangeKind::Modified
            } else {
                ChangeKind::Added
            };
            let full = line_diff(current.as_deref().unwrap_or(""), &content, 1, 1);
            file.lines = fold_context(full, 3);
        }
        _ => return None,
    }
    for l in &file.lines {
        match l.kind {
            LineKind::Added => file.added += 1,
            LineKind::Removed => file.removed += 1,
            _ => {}
        }
    }
    Some(file)
}
