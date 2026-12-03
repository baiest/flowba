//! Reading `git diff` output into something that can be drawn green and red.

use flowba::application::changes::{ChangeKind, LineKind, parse_diff, untracked_file};

const DIFF: &str = "\
diff --git a/src/auth.rs b/src/auth.rs
index 111..222 100644
--- a/src/auth.rs
+++ b/src/auth.rs
@@ -10,4 +10,5 @@ fn login() {
     let a = 1;
-    let b = 2;
+    let b = 3;
+    let c = 4;
     done();
diff --git a/old.txt b/new.txt
similarity index 90%
rename from old.txt
rename to new.txt
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-x
-y
diff --git a/img.png b/img.png
Binary files a/img.png and b/img.png differ
";

#[test]
fn a_diff_becomes_files_with_numbered_green_and_red_lines() {
    let files = parse_diff(DIFF);
    assert_eq!(files.len(), 4);

    let auth = &files[0];
    assert_eq!(auth.path, "src/auth.rs");
    assert_eq!(auth.kind, ChangeKind::Modified);
    assert_eq!((auth.added, auth.removed), (2, 1));
    let kinds: Vec<LineKind> = auth.lines.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        [
            LineKind::Hunk,
            LineKind::Context,
            LineKind::Removed,
            LineKind::Added,
            LineKind::Added,
            LineKind::Context
        ]
    );
    // numbers follow the hunk header: old starts at 10, new at 10
    assert_eq!(auth.lines[1].old_no, Some(10));
    assert_eq!(auth.lines[1].new_no, Some(10));
    assert_eq!(auth.lines[2].old_no, Some(11));
    assert_eq!(auth.lines[2].new_no, None);
    assert_eq!(auth.lines[3].new_no, Some(11));
    assert_eq!(auth.lines[3].text, "    let b = 3;");
    assert_eq!(auth.lines[5].new_no, Some(13));

    assert_eq!(files[1].path, "new.txt");
    assert_eq!(files[1].kind, ChangeKind::Renamed);
    assert_eq!(files[2].kind, ChangeKind::Deleted);
    assert_eq!((files[2].added, files[2].removed), (0, 2));
    assert_eq!(files[3].kind, ChangeKind::Binary);
    assert!(files[3].lines.is_empty());
}

#[test]
fn an_empty_diff_has_no_files() {
    assert!(parse_diff("").is_empty());
}

#[test]
fn a_new_untracked_file_is_all_green() {
    let f = untracked_file("notes.md", "uno\ndos\n");
    assert_eq!(f.kind, ChangeKind::Added);
    assert_eq!((f.added, f.removed), (2, 0));
    assert_eq!(f.lines.len(), 2);
    assert_eq!(f.lines[1].new_no, Some(2));
    assert!(f.lines.iter().all(|l| l.kind == LineKind::Added));
}
