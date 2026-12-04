//! Contracts for resolving junctions, symlinks and trailing-name tricks.
//!
//! These tests touch the real filesystem only inside a unique temporary
//! directory. Windows uses `mklink /J` for directories (no privileges needed);
//! Unix uses directory and file symlinks.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_guard::check_target;

const BOUNDARY: &str = "la ruta queda fuera del repositorio; usa --allow-outside si es deliberado";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("harpe-guard-links-{label}-{nanos}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn pair(label: &str) -> (TempDir, PathBuf, PathBuf) {
    let temp = TempDir::new(label);
    let repo = temp.path.join("repo");
    let outside = temp.path.join("fuera");
    fs::create_dir_all(&repo).expect("repo");
    fs::create_dir_all(&outside).expect("outside");
    (temp, repo, outside)
}

#[cfg(windows)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(unix)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn make_file_link(link: &Path, target: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[cfg(unix)]
fn make_file_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[test]
fn a_directory_link_to_outside_is_rejected_but_allow_outside_passes() {
    let (_temp, repo, outside) = pair("dir-outside");
    if !make_dir_link(&repo.join(".harpe"), &outside) {
        eprintln!("skip: no se pudo crear el enlace de directorio");
        return;
    }
    let target = repo.join(".harpe").join("x.md");
    let check = check_target(&repo, &target, false).expect("check");
    assert!(!check.allowed);
    assert_eq!(check.reason.as_deref(), Some(BOUNDARY));
    // The caller still writes through the lexical path it asked for.
    assert_eq!(check.path, target);

    let allowed = check_target(&repo, &target, true).expect("check allowed");
    assert!(allowed.allowed);
    assert!(allowed.reason.is_none());
}

#[test]
fn a_directory_link_with_an_innocent_name_is_rejected_too() {
    let (_temp, repo, outside) = pair("dir-innocent");
    if !make_dir_link(&repo.join("notas"), &outside) {
        eprintln!("skip: no se pudo crear el enlace de directorio");
        return;
    }
    let check = check_target(&repo, &repo.join("notas").join("x.md"), false).expect("check");
    assert!(!check.allowed);
    assert_eq!(check.reason.as_deref(), Some(BOUNDARY));
}

#[test]
fn trailing_spaces_and_dots_are_denied_even_with_allow_outside() {
    let (_temp, repo, _outside) = pair("trailing");
    let space = check_target(&repo, &repo.join(".env "), true).expect("check");
    assert!(!space.allowed);
    assert_eq!(space.reason.as_deref(), Some("variables de entorno (.env)"));

    let dot = check_target(&repo, &repo.join("credentials."), true).expect("check");
    assert!(!dot.allowed);
    assert_eq!(dot.reason.as_deref(), Some("credenciales (credentials)"));
}

#[test]
fn a_file_link_outside_is_rejected_and_one_inside_is_allowed() {
    let (_temp, repo, outside) = pair("file-link");
    let secret = outside.join("secreto.md");
    fs::write(&secret, "no").expect("write outside");
    if !make_file_link(&repo.join("link.md"), &secret) {
        eprintln!("skip: no se pudo crear el enlace de archivo");
        return;
    }
    let check = check_target(&repo, &repo.join("link.md"), false).expect("check");
    assert!(!check.allowed);
    assert_eq!(check.reason.as_deref(), Some(BOUNDARY));

    let real = repo.join("real.md");
    fs::write(&real, "si").expect("write inside");
    if !make_file_link(&repo.join("link2.md"), &real) {
        eprintln!("skip: no se pudo crear el segundo enlace de archivo");
        return;
    }
    let inside = check_target(&repo, &repo.join("link2.md"), false).expect("check");
    assert!(inside.allowed, "{:?}", inside.reason);
    assert!(inside.reason.is_none());
}

#[test]
fn a_broken_link_is_an_error_not_an_inside_path() {
    let (_temp, repo, outside) = pair("broken-link");
    let missing = outside.join("todavia-no.md");
    if !make_file_link(&repo.join("roto.md"), &missing) {
        eprintln!("skip: no se pudo crear el enlace roto");
        return;
    }
    assert!(check_target(&repo, &repo.join("roto.md"), false).is_err());
}

#[test]
fn legitimate_paths_still_pass() {
    let (_temp, repo, _outside) = pair("legit");
    fs::create_dir_all(repo.join(".harpe")).expect("dot harpe");
    fs::write(repo.join(".harpe").join("anotaciones.md"), "ok").expect("write");
    let real =
        check_target(&repo, &repo.join(".harpe").join("anotaciones.md"), false).expect("check");
    assert!(real.allowed, "{:?}", real.reason);

    fs::create_dir_all(repo.join("docs")).expect("docs");
    let nested = check_target(&repo, &repo.join("docs").join("notas").join("x.md"), false)
        .expect("check nested");
    assert!(nested.allowed, "{:?}", nested.reason);

    fs::write(repo.join("real.md"), "ok").expect("real");
    let dots_inside = check_target(&repo, &repo.join("docs").join("..").join("real.md"), false)
        .expect("check dots");
    assert!(dots_inside.allowed, "{:?}", dots_inside.reason);

    let escaped = check_target(&repo, &repo.join("..").join("fuera").join("x.md"), false)
        .expect("check escaped");
    assert!(!escaped.allowed);
    assert_eq!(escaped.reason.as_deref(), Some(BOUNDARY));
}

#[test]
fn a_relative_repo_is_resolved_too() {
    let check = check_target(Path::new("."), Path::new("Cargo.toml"), false).expect("check");
    assert!(check.allowed, "{:?}", check.reason);
}

#[test]
fn allow_outside_never_bypasses_the_deny_list() {
    let check = check_target(Path::new("."), Path::new(".ssh/id_rsa"), true).expect("check");
    assert!(!check.allowed);
    assert_eq!(check.reason.as_deref(), Some("claves SSH (.ssh)"));
}

#[test]
fn a_missing_repository_is_an_error_not_a_silent_fallback() {
    let temp = TempDir::new("missing-repo");
    assert!(check_target(&temp.path.join("missing"), Path::new("x.md"), false).is_err());
}
