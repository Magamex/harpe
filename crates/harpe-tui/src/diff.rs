//! Read-only git diff for one panel's directory.
//!
//! The mux never writes the index or the working tree here: it only runs
//! `git status` and `git diff`, then degrades with bounded notes when git or a
//! HEAD is missing. Rendering lives in the mux so this module stays pure.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MAX_PATCH_LINES: usize = 6_000;
pub const MAX_PATCH_BYTES: usize = 512 * 1024;
pub const MAX_FILE_LINES: usize = 1_500;
pub const PREVIEW_LINES: usize = 120;
pub const PREVIEW_BYTES: usize = 16 * 1024;
pub const MAX_UNTRACKED_FILES: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Modified,
    Added,
    Deleted,
    Renamed,
    Binary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLine {
    Meta,
    Hunk,
    Add,
    Del,
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffLine,
    pub text: String,
    /// Real file line: new for Add/Context, old for Del. Meta/Hunk carry none.
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffFile {
    pub path: String,
    pub status: Status,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<DiffRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffView {
    pub dir: PathBuf,
    pub files: Vec<DiffFile>,
    pub notes: Vec<String>,
    pub truncated: bool,
}

/// Collect one directory without failing: errors become notes and an empty or
/// partial view.
pub fn collect(dir: &Path) -> DiffView {
    let mut view = DiffView {
        dir: dir.to_path_buf(),
        files: Vec::new(),
        notes: Vec::new(),
        truncated: false,
    };
    let status = Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "-C"])
        .arg(dir)
        .args([
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
        ])
        .output();
    let status_text = match status {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).into_owned()
        }
        _ => {
            view.notes.push("no es un repositorio git".to_owned());
            return view;
        }
    };

    let mut patch = match run_diff(dir, true) {
        Some(text) => text,
        None => match run_diff(dir, false) {
            Some(text) => text,
            None => {
                view.notes.push("sin HEAD".to_owned());
                String::new()
            }
        },
    };
    let original_lines = patch.lines().count();
    if patch.len() > MAX_PATCH_BYTES {
        let mut cut = MAX_PATCH_BYTES;
        while !patch.is_char_boundary(cut) {
            cut -= 1;
        }
        patch.truncate(cut);
        view.truncated = true;
    }
    let kept_lines = patch.lines().count();
    if original_lines > kept_lines {
        view.notes
            .push(format!("recortado: {} líneas", original_lines - kept_lines));
    }
    if original_lines > MAX_PATCH_LINES {
        view.truncated = true;
        if !view.notes.iter().any(|note| note.starts_with("recortado:")) {
            view.notes.push(format!(
                "recortado: {} líneas",
                original_lines - MAX_PATCH_LINES
            ));
        }
    }

    let mut patched: HashMap<String, DiffFile> = parse_patch(&patch)
        .into_iter()
        .filter(|file| !is_operational_path(&file.path))
        .map(|file| (file.path.clone(), file))
        .collect();
    if patched.values().any(|file| {
        file.lines.len() > MAX_FILE_LINES
            || file
                .lines
                .iter()
                .any(|row| row.kind == DiffLine::Meta && row.text.starts_with('…'))
    }) {
        view.truncated = true;
    }

    let mut untracked = 0usize;
    for line in status_text.lines() {
        if line.len() < 4 {
            continue;
        }
        let code = &line[..2];
        let mut path = line[3..].trim().to_owned();
        let mut status = match code.trim() {
            "??" => Status::Added,
            "R" => Status::Renamed,
            "D" => Status::Deleted,
            "A" => Status::Added,
            _ => Status::Modified,
        };
        if code.starts_with('R') {
            if let Some((_, next)) = path.split_once(" -> ") {
                path = next.to_owned();
            }
        } else if code.starts_with('D') {
            status = Status::Deleted;
        }
        if is_operational_path(&path) {
            continue;
        }

        if code == "??" {
            if is_operational_path(&path) {
                continue;
            }
            untracked += 1;
            let file = if untracked <= MAX_UNTRACKED_FILES {
                preview_file(dir, &path)
            } else {
                if !view
                    .notes
                    .iter()
                    .any(|note| note.starts_with("preview: máximo"))
                {
                    view.notes
                        .push(format!("preview: máximo {MAX_UNTRACKED_FILES} archivos"));
                }
                DiffFile {
                    path: path.clone(),
                    status: Status::Added,
                    added: 0,
                    removed: 0,
                    lines: Vec::new(),
                }
            };
            patched.insert(path, file);
            continue;
        }

        let mut file = patched.remove(&path).unwrap_or_else(|| DiffFile {
            path: path.clone(),
            status,
            added: 0,
            removed: 0,
            lines: Vec::new(),
        });
        file.status = if file.status == Status::Binary && status == Status::Modified {
            Status::Binary
        } else {
            status
        };
        view.files.push(file);
    }
    let mut leftover: Vec<DiffFile> = patched.into_values().collect();
    leftover.sort_by(|left, right| left.path.cmp(&right.path));
    view.files.extend(leftover);
    view
}

/// Harpe's own operational files never appear in a panel diff.
pub(crate) fn is_operational_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    !harpe_delegate::is_candidate_path(path) || normalized == ".harpe-annotations.md"
}

fn run_diff(dir: &Path, head: bool) -> Option<String> {
    let mut command = Command::new("git");
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "-C"])
        .arg(dir)
        .args(["-c", "core.quotepath=false", "diff"]);
    if head {
        command.arg("HEAD");
    }
    command.args(["--no-color", "--no-ext-diff", "--no-textconv", "-M"]);
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn preview_file(dir: &Path, path: &str) -> DiffFile {
    let full = dir.join(path);
    let bytes = match std::fs::read(&full) {
        Ok(bytes) => bytes,
        Err(_) => {
            return DiffFile {
                path: path.to_owned(),
                status: Status::Added,
                added: 0,
                removed: 0,
                lines: Vec::new(),
            }
        }
    };
    let head = &bytes[..bytes.len().min(4 * 1024)];
    if head.contains(&0) {
        return DiffFile {
            path: path.to_owned(),
            status: Status::Binary,
            added: 0,
            removed: 0,
            lines: Vec::new(),
        };
    }
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(PREVIEW_BYTES)]);
    let mut lines: Vec<DiffRow> = text
        .lines()
        .take(PREVIEW_LINES)
        .enumerate()
        .map(|(index, line)| DiffRow {
            kind: DiffLine::Add,
            text: line.to_owned(),
            line: Some(index as u32 + 1),
        })
        .collect();
    let added = lines.len();
    if bytes.len() > PREVIEW_BYTES || text.lines().count() > PREVIEW_LINES {
        lines.push(DiffRow {
            kind: DiffLine::Meta,
            text: "… preview recortado".to_owned(),
            line: None,
        });
    }
    DiffFile {
        path: path.to_owned(),
        status: Status::Added,
        added,
        removed: 0,
        lines,
    }
}

/// Start lines from `@@ -old +new @@` (the counts after commas are optional).
fn parse_hunk(line: &str) -> Option<(u32, u32)> {
    let mut old = None;
    let mut new = None;
    for token in line.split_whitespace() {
        if let Some(value) = token.strip_prefix('-') {
            old = value.split(',').next()?.parse::<u32>().ok();
        } else if let Some(value) = token.strip_prefix('+') {
            new = value.split(',').next()?.parse::<u32>().ok();
        }
    }
    Some((old?, new?))
}

/// Parse a unified diff. `+++`/`---` headers never count as content, binary
/// files have no hunks and a rename takes the new path.
pub fn parse_patch(text: &str) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut current: Option<DiffFile> = None;
    let mut stored = 0usize;
    let mut old = 0u32;
    let mut new = 0u32;
    let mut numbered = false;
    for line in text.lines() {
        if line.starts_with("diff --git ") {
            if let Some(file) = current.take() {
                files.push(file);
            }
            let path = line
                .split_whitespace()
                .last()
                .and_then(|token| token.strip_prefix("b/"))
                .unwrap_or("")
                .to_owned();
            current = Some(DiffFile {
                path,
                status: Status::Modified,
                added: 0,
                removed: 0,
                lines: Vec::new(),
            });
            numbered = false;
            continue;
        }
        let Some(file) = current.as_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            file.status = Status::Added;
            continue;
        }
        if line.starts_with("deleted file mode") {
            file.status = Status::Deleted;
            continue;
        }
        if let Some(path) = line.strip_prefix("rename to ") {
            file.path = path.to_owned();
            file.status = Status::Renamed;
            continue;
        }
        if line.starts_with("rename from ") {
            file.status = Status::Renamed;
            continue;
        }
        if line.starts_with("Binary files ") {
            file.status = Status::Binary;
            push_line(
                file,
                DiffLine::Meta,
                "binario".to_owned(),
                None,
                &mut stored,
            );
            continue;
        }
        if let Some(path) = line.strip_prefix("+++ b/") {
            file.path = path.to_owned();
            push_line(file, DiffLine::Meta, line.to_owned(), None, &mut stored);
            continue;
        }
        if line.starts_with("+++ ") || line.starts_with("--- ") {
            push_line(file, DiffLine::Meta, line.to_owned(), None, &mut stored);
            continue;
        }
        if line.starts_with("@@") {
            if let Some((old_start, new_start)) = parse_hunk(line) {
                old = old_start;
                new = new_start;
                numbered = true;
            } else {
                numbered = false;
            }
            push_line(file, DiffLine::Hunk, line.to_owned(), None, &mut stored);
            continue;
        }
        let (kind, line_number) = if line.starts_with('+') {
            file.added += 1;
            let number = numbered.then_some(new);
            if numbered {
                new += 1;
            }
            (DiffLine::Add, number)
        } else if line.starts_with('-') {
            file.removed += 1;
            let number = numbered.then_some(old);
            if numbered {
                old += 1;
            }
            (DiffLine::Del, number)
        } else if line.starts_with(' ') {
            let number = numbered.then_some(new);
            if numbered {
                old += 1;
                new += 1;
            }
            (DiffLine::Context, number)
        } else {
            (DiffLine::Meta, None)
        };
        push_line(file, kind, line.to_owned(), line_number, &mut stored);
        if stored >= MAX_PATCH_LINES {
            file.lines.push(DiffRow {
                kind: DiffLine::Meta,
                text: "… parche recortado".to_owned(),
                line: None,
            });
            break;
        }
    }
    if let Some(file) = current.take() {
        files.push(file);
    }
    files
}

fn push_line(
    file: &mut DiffFile,
    kind: DiffLine,
    text: String,
    line: Option<u32>,
    stored: &mut usize,
) {
    if file.lines.len() >= MAX_FILE_LINES {
        if !file
            .lines
            .iter()
            .any(|row| row.kind == DiffLine::Meta && row.text.starts_with('…'))
        {
            file.lines.push(DiffRow {
                kind: DiffLine::Meta,
                text: "… archivo recortado".to_owned(),
                line: None,
            });
        }
        return;
    }
    file.lines.push(DiffRow { kind, text, line });
    *stored += 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_patch_groups_files_and_ignores_headers() {
        let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,2 +1,2 @@
-old
+new
 context
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1 +1,2 @@
 same
+added
";
        let files = parse_patch(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "a.rs");
        assert_eq!((files[0].added, files[0].removed), (1, 1));
        assert_eq!(files[1].path, "b.rs");
        assert_eq!((files[1].added, files[1].removed), (1, 0));
        assert!(files[0]
            .lines
            .iter()
            .any(|row| row.kind == DiffLine::Hunk && row.text.starts_with("@@")));
    }

    #[test]
    fn a_binary_patch_has_no_hunks() {
        let patch = "\
diff --git a/img.png b/img.png
index 1111111..2222222 100644
Binary files a/img.png and b/img.png differ
";
        let files = parse_patch(patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, Status::Binary);
        assert!(files[0].lines.iter().all(|row| row.kind == DiffLine::Meta));
    }

    #[test]
    fn a_rename_keeps_the_new_path() {
        let patch = "\
diff --git a/old.rs b/new.rs
similarity index 90%
rename from old.rs
rename to new.rs
--- a/old.rs
+++ b/new.rs
@@ -1 +1 @@
-a
+b
";
        let files = parse_patch(patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, Status::Renamed);
        assert_eq!(files[0].path, "new.rs");
    }

    #[test]
    fn two_hunks_restart_old_and_new_and_keep_real_lines() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -1,2 +1,2 @@
 ctx
-old
+new
@@ -10,2 +10,2 @@
 ctx2
-old2
+new2
";
        let file = &parse_patch(patch)[0];
        let context: Vec<_> = file
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Context)
            .map(|row| row.line)
            .collect();
        let added: Vec<_> = file
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Add)
            .map(|row| row.line)
            .collect();
        let deleted: Vec<_> = file
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Del)
            .map(|row| row.line)
            .collect();
        assert_eq!(context, vec![Some(1), Some(10)]);
        assert_eq!(deleted, vec![Some(2), Some(11)]);
        assert_eq!(added, vec![Some(2), Some(11)]);
    }

    #[test]
    fn a_deletion_uses_the_old_side_line() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -5,2 +4,1 @@
-old one
-old two
+new one
";
        let file = &parse_patch(patch)[0];
        let rows: Vec<_> = file
            .lines
            .iter()
            .filter(|row| matches!(row.kind, DiffLine::Del | DiffLine::Add))
            .map(|row| (row.kind, row.line))
            .collect();
        assert_eq!(
            rows,
            vec![
                (DiffLine::Del, Some(5)),
                (DiffLine::Del, Some(6)),
                (DiffLine::Add, Some(4))
            ]
        );
    }

    #[test]
    fn a_short_hunk_and_a_new_file_number_from_one() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -5 +5,3 @@
 ctx
+added
+added two
diff --git a/new b/new
new file mode 100644
--- /dev/null
+++ b/new
@@ -0,0 +1,3 @@
+one
+two
+three
";
        let files = parse_patch(patch);
        let added: Vec<_> = files[0]
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Add)
            .map(|row| row.line)
            .collect();
        assert_eq!(added, vec![Some(6), Some(7)]);
        let fresh: Vec<_> = files[1]
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Add)
            .map(|row| row.line)
            .collect();
        assert_eq!(fresh, vec![Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn a_no_newline_marker_is_meta_and_does_not_increment() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -1 +1,2 @@
-old
+new
\\ No newline at end of file
+after
";
        let file = &parse_patch(patch)[0];
        let adds: Vec<_> = file
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Add)
            .map(|row| (row.line, row.text.as_str()))
            .collect();
        assert_eq!(adds, vec![(Some(1), "+new"), (Some(2), "+after")]);
        let marker = file
            .lines
            .iter()
            .find(|row| row.text.starts_with('\\'))
            .expect("no-newline marker missing");
        assert_eq!(marker.kind, DiffLine::Meta);
        assert_eq!(marker.line, None);
    }

    #[test]
    fn metadata_and_binary_rows_have_no_numbers() {
        let patch = "\
diff --git a/img.png b/img.png
index 1111111..2222222 100644
Binary files a/img.png and b/img.png differ
";
        let file = &parse_patch(patch)[0];
        assert!(file.lines.iter().all(|row| row.line.is_none()));
    }

    #[test]
    fn a_broken_hunk_degrades_to_none_and_the_next_hunk_recovers() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ nonsense @@
+sin numero
@@ -7 +7 @@
+con numero
";
        let file = &parse_patch(patch)[0];
        let added: Vec<_> = file
            .lines
            .iter()
            .filter(|row| row.kind == DiffLine::Add)
            .map(|row| (row.text.as_str(), row.line))
            .collect();
        assert_eq!(added, vec![("+sin numero", None), ("+con numero", Some(7))]);
    }

    #[test]
    fn seven_thousand_lines_stop_at_the_patch_cap_with_a_marker() {
        let mut patch = String::new();
        for file in 0..7 {
            patch.push_str(&format!(
                "diff --git a/f{file}.rs b/f{file}.rs\n--- a/f{file}.rs\n+++ b/f{file}.rs\n@@ -1 +1,1000 @@\n"
            ));
            for line in 0..1000 {
                patch.push_str(&format!("+line {file}-{line}\n"));
            }
        }
        let files = parse_patch(&patch);
        let stored: usize = files.iter().map(|file| file.lines.len()).sum();
        assert!(stored <= MAX_PATCH_LINES + 1, "{stored}");
        assert!(files.iter().any(|file| file
            .lines
            .iter()
            .any(|row| row.kind == DiffLine::Meta && row.text.starts_with('…'))));
    }
}
