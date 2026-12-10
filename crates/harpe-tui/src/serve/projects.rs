//! Read-only project tree and file viewer for `/projects`.
//!
//! The list of projects belongs to the run: `--project`, the parent of `--dir`
//! and the `repo` of live sessions, deduplicated by canonical root. Every path
//! from the client is resolved component by component, symlinks are refused,
//! and the canonical target must stay inside the canonical root.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

pub const PAGE: &str = include_str!("assets/projects.html");
pub const CSS: &str = include_str!("assets/projects.css");
pub const JS: &str = include_str!("assets/projects.js");

/// Directory listing cap; a bigger directory is an error, not a page.
pub const MAX_ENTRIES: usize = 500;
/// File viewer cap.
pub const MAX_FILE: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Project {
    /// Short stable hash of the canonical root, stable for the run.
    pub id: String,
    pub name: String,
    pub root: PathBuf,
    /// Where it came from: `project`, `dir` or `session:<id8>`.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub name: String,
    /// Relative to the project root, `/` separated.
    pub path: String,
    pub dir: bool,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub project: String,
    pub path: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileView {
    pub project: String,
    pub path: String,
    pub size: u64,
    pub binary: bool,
    pub content: Option<String>,
}

/// A refused request: `status` is 403, 404 or 413 and the text is short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub status: u16,
    pub error: &'static str,
    pub detail: String,
}

impl Problem {
    fn forbidden(detail: impl Into<String>) -> Self {
        Self {
            status: 403,
            error: "ruta no permitida",
            detail: detail.into(),
        }
    }

    fn not_found(detail: impl Into<String>) -> Self {
        Self {
            status: 404,
            error: "no encontrado",
            detail: detail.into(),
        }
    }
}

/// Builds the project list for one run. Invalid `--project` paths become
/// Windows `canonicalize` returns a `\\?\` verbatim path; the API and the UI
/// show a normal one. UNC shares keep their form.
pub(crate) fn share_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

/// Builds the project list for one run. Invalid `--project` paths become
/// warnings; the run never fails because of them.
pub fn roots(
    dir: &Path,
    requested: &[PathBuf],
    session_repos: &[PathBuf],
) -> (Vec<Project>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut found: Vec<(PathBuf, Vec<String>)> = Vec::new();

    let mut add = |candidate: &Path, source: String, warnings: &mut Vec<String>| {
        let canonical = match fs::canonicalize(candidate) {
            Ok(canonical) => share_path(canonical),
            Err(_) => {
                warnings.push(format!(
                    "proyecto ignorado: {} no existe",
                    candidate.display()
                ));
                return;
            }
        };
        if !canonical.is_dir() {
            warnings.push(format!(
                "proyecto ignorado: {} no es un directorio",
                candidate.display()
            ));
            return;
        }
        match found.iter_mut().find(|(root, _)| root == &canonical) {
            Some((_, sources)) => {
                if !sources.contains(&source) {
                    sources.push(source);
                }
            }
            None => found.push((canonical, vec![source])),
        }
    };

    for path in requested {
        add(path, "project".to_owned(), &mut warnings);
    }
    // The project of `--dir` is its parent: `.harpe` next to the checkout.
    if let Some(parent) = dir.parent() {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        add(parent, "dir".to_owned(), &mut warnings);
    }
    for repo in session_repos {
        add(repo, "session".to_owned(), &mut warnings);
    }

    let projects = found
        .into_iter()
        .map(|(root, sources)| {
            let name = root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("proyecto")
                .to_owned();
            Project {
                id: short_id(&root),
                name,
                root,
                sources,
            }
        })
        .collect();
    (projects, warnings)
}

/// FNV-1a over the canonical path: stable, dependency-free, short.
fn short_id(root: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in root.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:012x}", hash & 0x0000_ffff_ffff_ffff)
}

/// Windows ignores trailing dots/spaces and case, so `.GIT`, `.git.` and
/// `.git..` all resolve to `.git`. The comparison is lexical first; the
/// canonical check in `resolve`/`listing` covers 8.3 aliases too.
pub(crate) fn is_git_component(name: &str) -> bool {
    name.trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(".git")
}

/// Canonical `.git` of the project, when it exists: belt and braces for any
/// name Windows resolves to that same directory (`GIT~1`, `.git.`, `.GIT`).
pub(crate) fn git_root(project: &Project) -> Option<PathBuf> {
    fs::canonicalize(project.root.join(".git"))
        .ok()
        .map(share_path)
}

/// Lists one directory of the project: directories first, then by name.
pub fn listing(project: &Project, rel: &str) -> Result<Listing, Problem> {
    let path = resolve(project, rel)?;
    let meta = fs::metadata(&path).map_err(|_| Problem::not_found("no existe"))?;
    if !meta.is_dir() {
        return Err(Problem::not_found("no es un directorio"));
    }
    let git = git_root(project);
    let mut entries = Vec::new();
    let read = fs::read_dir(&path).map_err(|_| Problem::not_found("no se pudo leer"))?;
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if is_git_component(&name) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(item.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        // A short-name alias (`GIT~1`) does not match the name rule: compare
        // the canonical directory with the canonical `.git`.
        if meta.is_dir() {
            if let Some(git) = &git {
                let Ok(canonical) = fs::canonicalize(item.path()) else {
                    continue;
                };
                let canonical = share_path(canonical);
                if canonical == *git || canonical.starts_with(git) {
                    continue;
                }
            }
        }
        entries.push(Entry {
            path: join_rel(rel, &name),
            name,
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
        });
        if entries.len() > MAX_ENTRIES {
            return Err(Problem {
                status: 413,
                error: "demasiadas entradas",
                detail: format!("el directorio supera {MAX_ENTRIES} entradas"),
            });
        }
    }
    entries.sort_by(|left, right| {
        (!left.dir, left.name.to_lowercase(), &left.name).cmp(&(
            !right.dir,
            right.name.to_lowercase(),
            &right.name,
        ))
    });
    Ok(Listing {
        project: project.id.clone(),
        path: normalized(rel),
        entries,
    })
}

/// Reads one file of the project for the viewer.
pub fn file(project: &Project, rel: &str) -> Result<FileView, Problem> {
    let path = resolve(project, rel)?;
    let meta = fs::metadata(&path).map_err(|_| Problem::not_found("no existe"))?;
    if meta.is_dir() {
        return Err(Problem::not_found("es un directorio"));
    }
    if meta.len() > MAX_FILE {
        return Err(too_large());
    }
    let bytes = fs::read(&path).map_err(|_| Problem::not_found("no se pudo leer"))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(too_large());
    }
    let binary = bytes.contains(&0) || std::str::from_utf8(&bytes).is_err();
    let content = if binary {
        None
    } else {
        Some(String::from_utf8(bytes).expect("checked UTF-8"))
    };
    Ok(FileView {
        project: project.id.clone(),
        path: normalized(rel),
        size: meta.len(),
        binary,
        content,
    })
}

fn too_large() -> Problem {
    Problem {
        status: 413,
        error: "archivo demasiado grande",
        detail: format!("el visor está limitado a {} KiB", MAX_FILE / 1024),
    }
}

fn normalized(rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    let mut parts = Vec::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        parts.push(part);
    }
    parts.join("/")
}

/// Resolves a client path inside the project without ever leaving it or
/// following a symlink. Every component is checked with `symlink_metadata`, the
/// canonical target must start with the canonical root, and `.git` is refused.
fn resolve(project: &Project, rel: &str) -> Result<PathBuf, Problem> {
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') || Path::new(&rel).is_absolute() {
        return Err(Problem::forbidden("la ruta es absoluta"));
    }
    let mut parts = Vec::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(Problem::forbidden("la ruta sale del proyecto"));
        }
        if part.contains(':') {
            return Err(Problem::forbidden("componente de ruta inválido"));
        }
        if is_git_component(part) {
            return Err(Problem::forbidden("`.git` no se expone"));
        }
        parts.push(part);
    }
    let mut current = project.root.clone();
    for part in &parts {
        current.push(part);
        let meta = fs::symlink_metadata(&current)
            .map_err(|_| Problem::not_found(format!("no existe: {part}")))?;
        if meta.file_type().is_symlink() {
            return Err(Problem::forbidden("no se siguen symlinks"));
        }
    }
    let canonical = fs::canonicalize(&current).map_err(|_| Problem::not_found("no existe"))?;
    let canonical = share_path(canonical);
    if !canonical.starts_with(&project.root) {
        return Err(Problem::forbidden("la ruta sale del proyecto"));
    }
    // Belt and braces: any alias that resolves inside the canonical `.git`
    // (`GIT~1`, a case variant) is refused even if its name looks harmless.
    if let Some(git) = git_root(project) {
        if canonical.starts_with(&git) {
            return Err(Problem::forbidden("`.git` no se expone"));
        }
    }
    Ok(canonical)
}

fn join_rel(rel: &str, name: &str) -> String {
    let rel = normalized(rel);
    if rel.is_empty() {
        name.to_owned()
    } else {
        format!("{rel}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-projects-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp");
        path
    }

    fn project(root: &Path) -> Project {
        Project {
            id: short_id(root),
            name: "test".to_owned(),
            root: share_path(fs::canonicalize(root).expect("canonical")),
            sources: vec!["project".to_owned()],
        }
    }

    #[test]
    fn git_names_are_recognized_through_windows_aliases() {
        for name in [
            ".git", ".GIT", ".git.", ".git..", ".git ", ".GIT.", ".git...", ".git .",
        ] {
            assert!(is_git_component(name), "{name}");
        }
        for name in [".github", ".gitfoo", "git", "..git", ".gitx", "", "git."] {
            assert!(!is_git_component(name), "{name}");
        }
    }

    #[test]
    fn projects_dedupe_and_warn_without_failing() {
        let root = temp("roots");
        let nested = root.join("sub");
        fs::create_dir_all(&nested).expect("sub");
        let (projects, warnings) = roots(
            &nested,
            &[root.clone(), root.clone(), root.join("missing")],
            &[],
        );
        assert_eq!(projects.len(), 1, "{projects:?}");
        // `--project` and the parent of `--dir` are the same root: one project.
        assert_eq!(
            projects[0].sources,
            vec!["project".to_owned(), "dir".to_owned()]
        );
        assert!(warnings.iter().any(|warning| warning.contains("missing")));
        let (projects, _) = roots(&nested, &[], &[]);
        assert_eq!(projects[0].sources, vec!["dir".to_owned()]);
        assert_eq!(
            projects[0].root,
            share_path(fs::canonicalize(&root).unwrap())
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn listing_and_reads_stay_inside_the_root() {
        let root = temp("inside");
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("file");
        fs::create_dir_all(root.join(".git")).expect(".git");
        fs::write(root.join(".git/config"), "x").expect(".git file");
        let project = project(&root);

        let root_listing = listing(&project, "").expect("root");
        let names: Vec<&str> = root_listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(names.contains(&"src"), "{names:?}");
        assert!(!names.contains(&".git"), "{names:?}");

        let view = file(&project, "src/main.rs").expect("file");
        assert_eq!(view.content.as_deref(), Some("fn main() {}\n"));
        assert!(!view.binary);
        assert_eq!(view.size, 13);

        assert_eq!(resolve(&project, "../x").unwrap_err().status, 403);
        assert_eq!(resolve(&project, "/etc/passwd").unwrap_err().status, 403);
        assert_eq!(resolve(&project, ".git/config").unwrap_err().status, 403);
        assert_eq!(file(&project, "src").unwrap_err().status, 404);
        let binary = root.join("bin");
        fs::write(&binary, b"a\0b").expect("bin");
        assert!(file(&project, "bin").expect("binary").binary);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn caps_are_enforced() {
        let root = temp("caps");
        let project = project(&root);
        fs::write(root.join("big"), vec![b'a'; (MAX_FILE + 1) as usize]).expect("big");
        assert_eq!(file(&project, "big").unwrap_err().status, 413);
        for index in 0..=MAX_ENTRIES {
            fs::write(root.join(format!("f{index:04}")), b"x").expect("many");
        }
        assert_eq!(listing(&project, "").unwrap_err().status, 413);
        let _ = fs::remove_dir_all(&root);
    }
}
