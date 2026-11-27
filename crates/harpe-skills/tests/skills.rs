//! Contracts for the skill library: hand-editable sources, a generated
//! SKILL.md with only the verified frontmatter, and a compact index that
//! leaves the full body to be loaded on demand.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_skills::{
    apply_skill, check_skill, index, registry, render_skill, resolve_root, select, validate_id,
    AddRequest, SkillStore,
};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-skills-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn request(title: &str, description: &str, context: &str, body: &str) -> AddRequest {
    AddRequest {
        title: title.to_owned(),
        description: description.to_owned(),
        why: "Se reutiliza entre sesiones".to_owned(),
        contexts: vec![context.to_owned()],
        body: body.to_owned(),
    }
}

#[test]
fn entries_round_trip_as_hand_editable_markdown() {
    let dir = TempDir::new("store");
    let store = SkillStore::new(dir.path().join("skills"));
    assert_eq!(store.init().unwrap(), dir.path().join("skills"));
    assert!(dir.path().join("skills/.gitkeep").exists());

    let skill = store
        .add(&request(
            "Revisar diff",
            "Revisa un cambio congelado",
            "review",
            "Lee el diff completo antes de opinar.",
        ))
        .unwrap();
    assert!(validate_id(&skill.id).is_ok());
    let path = dir.path().join("skills").join(format!("{}.md", skill.id));
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.starts_with("# Revisar diff"));
    assert!(raw.contains("- description: Revisa un cambio congelado"));
    assert!(raw.contains("- motivo: Se reutiliza entre sesiones"));
    assert!(raw.contains("- contextos: review"));

    // A Windows editor may save UTF-8 with BOM; the entry stays readable.
    let with_bom = [
        &[0xef, 0xbb, 0xbf][..],
        raw.replace("completo", "íntegro").as_bytes(),
    ]
    .concat();
    fs::write(&path, with_bom).unwrap();
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, skill.id);
    assert!(listed[0].body.contains("íntegro"));
    assert_eq!(store.get(&skill.id).unwrap().title, "Revisar diff");
}

#[test]
fn generated_skill_has_only_the_verified_frontmatter() {
    let dir = TempDir::new("frontmatter");
    let skill = SkillStore::new(dir.path().join("skills"))
        .add(&request(
            "Revisión: diff",
            "Revisa un cambio congelado antes de aprobarlo",
            "review",
            "Lee el diff completo.\nNo commitees.",
        ))
        .unwrap();
    let text = render_skill(&skill).unwrap();
    let head: Vec<&str> = text.lines().take(4).collect();
    assert_eq!(head[0], "---");
    assert_eq!(head[1], "name: \"Revisión: diff\"");
    assert_eq!(
        head[2],
        "description: \"Revisa un cambio congelado antes de aprobarlo\""
    );
    assert_eq!(head[3], "---");
    assert!(!text.contains("- fecha:"));
    assert!(!text.contains("- motivo:"));
    assert!(!text.contains("- contextos:"));
    assert!(text.contains("Lee el diff completo."));
    assert!(text.contains("No commitees."));
    assert!(text.contains(&format!("<!-- harpe:skills:{}:", skill.id)));
    assert!(check_skill(&text, &skill).is_ok());
}

#[test]
fn the_registry_index_omits_bodies() {
    let dir = TempDir::new("registry");
    let store = SkillStore::new(dir.path().join("skills"));
    let first = store
        .add(&request(
            "Uno",
            "Hace una cosa",
            "general",
            &"cuerpo uno ".repeat(40),
        ))
        .unwrap();
    let second = store
        .add(&request(
            "Dos",
            "Hace otra cosa",
            "review",
            &"cuerpo dos ".repeat(40),
        ))
        .unwrap();
    assert_eq!(index(&first).body_chars, first.body.chars().count());
    let rows = registry(&[first.clone(), second.clone()]);
    let json = serde_json::to_string(&rows).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "Uno");
    assert_eq!(rows[1].description, "Hace otra cosa");
    assert!(rows.iter().all(|item| item.body_chars >= 400));
    assert!(!json.contains("cuerpo uno"));
    assert!(json.len() < first.body.len() + second.body.len());
}

#[test]
fn a_seal_detects_hand_edits_and_force_replaces_them() {
    let dir = TempDir::new("seal");
    let skill = SkillStore::new(dir.path().join("skills"))
        .add(&request(
            "Sello",
            "Con sello",
            "general",
            "Cuerpo original.",
        ))
        .unwrap();
    let generated = render_skill(&skill).unwrap();
    assert!(check_skill(&generated, &skill).is_ok());
    assert!(check_skill(&generated.replace("original", "editado"), &skill).is_err());
    assert!(check_skill("# SKILL.md ajeno", &skill).is_err());
    assert!(apply_skill(Some(&generated), &skill, false).unwrap() == generated);
    let replaced = apply_skill(
        Some(&generated.replace("original", "editado")),
        &skill,
        true,
    )
    .unwrap();
    assert_eq!(replaced, generated);
    assert_eq!(apply_skill(None, &skill, false).unwrap(), generated);
}

#[test]
fn general_entries_are_always_selected() {
    let dir = TempDir::new("context");
    let store = SkillStore::new(dir.path().join("skills"));
    let always = store
        .add(&request("General", "Siempre", "general", "Regla general."))
        .unwrap();
    let review = store
        .add(&request(
            "Revisión",
            "A veces",
            "review",
            "Regla de revisión.",
        ))
        .unwrap();
    let entries = [always.clone(), review];
    let chosen = select(&entries, "review");
    assert_eq!(chosen.len(), 2);
    let chosen = select(&entries, "rust");
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].id, always.id);
}

#[test]
fn ids_and_scalars_are_validated_before_writing() {
    assert!(validate_id("20261127-nombre-abcdef12").is_ok());
    for id in ["../fuera", "a/b", "con espacio", "", ".."] {
        assert!(validate_id(id).is_err(), "{id} should be rejected");
    }
    let dir = TempDir::new("validation");
    let store = SkillStore::new(dir.path().join("skills"));
    let mut bad = request("Mal", "Con\nlinea", "general", "Cuerpo.");
    assert!(store.add(&bad).is_err());
    bad.description = "Descripción".to_owned();
    bad.body = "HARPE_API_KEY=abc123".to_owned();
    assert!(store.add(&bad).is_err());
    assert!(!dir.path().join("skills").exists());
}

#[test]
fn only_the_verified_agent_has_a_default_root() {
    assert_eq!(
        resolve_root("opencode", None).unwrap(),
        PathBuf::from(".opencode/skills")
    );
    assert!(resolve_root("claude", None).is_err());
    assert_eq!(
        resolve_root("claude", Some(Path::new("skills"))).unwrap(),
        PathBuf::from("skills")
    );
}
