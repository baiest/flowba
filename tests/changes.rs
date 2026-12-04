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

// ---- a change Claude is asking permission for ----

use flowba::application::changes::proposed_change;

fn nothing(_: &str) -> Option<String> {
    None
}

#[test]
fn an_edit_shows_what_it_would_remove_and_add_at_its_real_line() {
    let file = "uno\ndos\ntres\ncuatro\nfn a() {\n    old();\n}\n";
    let input = r#"{"file_path":"src/a.rs","old_string":"fn a() {\n    old();\n}","new_string":"fn a() {\n    new();\n}"}"#;
    let c = proposed_change("Edit", input, &|_| Some(file.to_string())).unwrap();
    assert_eq!(c.path, "src/a.rs");
    assert_eq!(c.kind, ChangeKind::Modified);
    assert_eq!((c.added, c.removed), (1, 1));
    let kinds: Vec<LineKind> = c.lines.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        [
            LineKind::Context,
            LineKind::Removed,
            LineKind::Added,
            LineKind::Context
        ]
    );
    // the fragment starts at line 5 of the file
    assert_eq!(c.lines[0].old_no, Some(5));
    assert_eq!(c.lines[1].old_no, Some(6));
    assert_eq!(c.lines[2].new_no, Some(6));
}

#[test]
fn writing_over_a_file_shows_only_what_differs_and_a_new_file_is_all_green() {
    let input = r#"{"file_path":"a.txt","content":"x\nz\n"}"#;
    let over = proposed_change("Write", input, &|_| Some("x\ny\n".into())).unwrap();
    assert_eq!((over.added, over.removed), (1, 1));
    assert_eq!(over.kind, ChangeKind::Modified);

    let fresh = proposed_change("Write", input, &nothing).unwrap();
    assert_eq!(fresh.kind, ChangeKind::Added);
    assert_eq!((fresh.added, fresh.removed), (2, 0));
}

#[test]
fn a_long_untouched_stretch_is_folded() {
    let old: String = (1..=40).map(|i| format!("l{i}\n")).collect();
    let new = old.replace("l20\n", "cambiado\n");
    let input = serde_json_input(&new);
    let c = proposed_change("Write", &input, &|_| Some(old.clone())).unwrap();
    // 3 lines of context each side, the change and two folds, not all 40
    assert!(c.lines.len() <= 10, "{}", c.lines.len());
    assert_eq!((c.added, c.removed), (1, 1));
}

fn serde_json_input(content: &str) -> String {
    format!(
        r#"{{"file_path":"f.txt","content":{}}}"#,
        serde_json::to_string(content).unwrap()
    )
}

#[test]
fn several_edits_are_separated_and_other_tools_have_no_diff() {
    let input = r#"{"file_path":"m.rs","edits":[
        {"old_string":"a","new_string":"b"},
        {"old_string":"c","new_string":"d"}]}"#;
    let c = proposed_change("MultiEdit", input, &nothing).unwrap();
    assert_eq!((c.added, c.removed), (2, 2));
    assert_eq!(
        c.lines.iter().filter(|l| l.kind == LineKind::Hunk).count(),
        1
    );
    assert!(proposed_change("Bash", r#"{"command":"ls"}"#, &nothing).is_none());
    assert!(proposed_change("Edit", "no json", &nothing).is_none());
}

#[test]
fn a_windows_file_still_gets_its_real_line_number() {
    // CRLF on disk, LF in what Claude sends.
    let file = "uno\r\ndos\r\ntres\r\ncuatro\r\ncinco\r\nseis\r\n";
    let input =
        r#"{"file_path":"demo.txt","old_string":"tres\ncuatro","new_string":"TRES\ncuatro"}"#;
    let c = proposed_change("Edit", input, &|_| Some(file.to_string())).unwrap();
    assert_eq!(c.lines[0].old_no, Some(3));
    assert_eq!(c.lines[0].kind, LineKind::Removed);
}
