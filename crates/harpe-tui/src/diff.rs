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
pub struct DiffFile {
    pub path: String,
    pub status: Status,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<(DiffLine, String)>,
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
        .arg("-C")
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
                .any(|(kind, text)| *kind == DiffLine::Meta && text.starts_with('…'))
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
fn is_operational_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    !harpe_delegate::is_candidate_path(path) || normalized == ".harpe-annotations.md"
}

fn run_diff(dir: &Path, head: bool) -> Option<String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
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
    let mut lines: Vec<(DiffLine, String)> = text
        .lines()
        .take(PREVIEW_LINES)
        .map(|line| (DiffLine::Add, line.to_owned()))
        .collect();
    let added = lines.len();
    if bytes.len() > PREVIEW_BYTES || text.lines().count() > PREVIEW_LINES {
        lines.push((DiffLine::Meta, "… preview recortado".to_owned()));
    }
    DiffFile {
        path: path.to_owned(),
        status: Status::Added,
        added,
        removed: 0,
        lines,
    }
}

/// Parse a unified diff. `+++`/`---` headers never count as content, binary
/// files have no hunks and a rename takes the new path.
pub fn parse_patch(text: &str) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut current: Option<DiffFile> = None;
    let mut stored = 0usize;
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
            push_line(file, DiffLine::Meta, "binario".to_owned(), &mut stored);
            continue;
        }
        if let Some(path) = line.strip_prefix("+++ b/") {
            file.path = path.to_owned();
            push_line(file, DiffLine::Meta, line.to_owned(), &mut stored);
            continue;
        }
        if line.starts_with("+++ ") || line.starts_with("--- ") {
            push_line(file, DiffLine::Meta, line.to_owned(), &mut stored);
            continue;
        }
        let (kind, counted) = if line.starts_with("@@") {
            (DiffLine::Hunk, false)
        } else if line.starts_with('+') {
            file.added += 1;
            (DiffLine::Add, true)
        } else if line.starts_with('-') {
            file.removed += 1;
            (DiffLine::Del, true)
        } else if line.starts_with(' ') {
            (DiffLine::Context, true)
        } else {
            (DiffLine::Meta, false)
        };
        let _ = counted;
        push_line(file, kind, line.to_owned(), &mut stored);
        if stored >= MAX_PATCH_LINES {
            file.lines
                .push((DiffLine::Meta, "… parche recortado".to_owned()));
            break;
        }
    }
    if let Some(file) = current.take() {
        files.push(file);
    }
    files
}

fn push_line(file: &mut DiffFile, kind: DiffLine, text: String, stored: &mut usize) {
    if file.lines.len() >= MAX_FILE_LINES {
        if !file
            .lines
            .iter()
            .any(|(kind, text)| *kind == DiffLine::Meta && text.starts_with('…'))
        {
            file.lines
                .push((DiffLine::Meta, "… archivo recortado".to_owned()));
        }
        return;
    }
    file.lines.push((kind, text));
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
            .any(|(kind, text)| *kind == DiffLine::Hunk && text.starts_with("@@")));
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
        assert!(files[0]
            .lines
            .iter()
            .all(|(kind, _)| *kind == DiffLine::Meta));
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
            .any(|(kind, text)| *kind == DiffLine::Meta && text.starts_with('…'))));
    }
}
