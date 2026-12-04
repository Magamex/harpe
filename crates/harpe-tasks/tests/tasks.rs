//! Contracts for proportional tasks: small work runs direct, large work gets
//! exactly one hand-editable document that handoffs point to.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harpe_tasks::{
    classify, Risk, TaskRequest, TaskSize, TaskStore, Understanding, MAX_SPEC, MAX_TITLE,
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
            "harpe-tasks-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn fixed_now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_795_651_200)
}

fn request(title: &str, spec: &str) -> TaskRequest {
    TaskRequest {
        title: title.to_owned(),
        understanding: Understanding::Clear,
        risk: Risk::Low,
        resumable_from_diff: true,
        spec: spec.to_owned(),
        now: fixed_now(),
    }
}

#[test]
fn a_small_task_runs_direct_without_a_document() {
    let dir = TempDir::new("small");
    let store = TaskStore::new(dir.path());
    let plan = store
        .create(&request("Corregir un typo", "Cambiar Colour por Color."))
        .unwrap();

    assert_eq!(plan.size, TaskSize::Small);
    assert!(plan.id.is_none(), "{plan:?}");
    assert!(plan.path.is_none(), "{plan:?}");
    assert!(store.list().unwrap().is_empty());
    assert!(plan.prompt.contains("Corregir un typo"), "{plan:?}");
    assert!(
        plan.prompt.contains("Cambiar Colour por Color."),
        "{plan:?}"
    );
}

#[test]
fn unclear_risky_or_unresumable_tasks_get_one_document() {
    for (label, mutate) in [("unclear", 0), ("risky", 1), ("unresumable", 2)] {
        let dir = TempDir::new(label);
        let store = TaskStore::new(dir.path());
        let mut task = request("Migrar el esquema", "Hay que decidir el formato.");
        match mutate {
            0 => task.understanding = Understanding::Unclear,
            1 => task.risk = Risk::Medium,
            _ => task.resumable_from_diff = false,
        }

        let plan = store.create(&task).unwrap();
        assert_eq!(plan.size, TaskSize::Large, "{label}: {plan:?}");
        let id = plan.id.as_ref().unwrap();
        let path = dir.path().join(format!("{id}.md"));
        assert!(path.is_file(), "{label}");
        assert_eq!(store.list().unwrap().len(), 1, "{label}");
        assert!(
            plan.prompt.contains(&path.to_string_lossy().to_string()),
            "{label}: {}",
            plan.prompt
        );
        assert!(
            !plan.prompt.contains("Hay que decidir el formato."),
            "{label}"
        );
    }
}

#[test]
fn classification_depends_on_understanding_risk_and_diff_not_on_text_size() {
    let short = request("Cambiar un texto", "x");
    let long = request("Cambiar un texto", &"x".repeat(MAX_SPEC));
    assert_eq!(classify(&short).size, classify(&long).size);

    let mut unclear = request("Cambiar un texto", "x");
    unclear.understanding = Understanding::Unclear;
    assert_eq!(classify(&unclear).size, TaskSize::Large);
    assert!(classify(&unclear).reason.contains("comprensión"));

    let mut high = request("Cambiar un texto", "x");
    high.risk = Risk::High;
    assert_eq!(classify(&high).size, TaskSize::Large);
    assert!(classify(&high).reason.contains("riesgo"));

    let mut unresumable = request("Cambiar un texto", "x");
    unresumable.resumable_from_diff = false;
    assert_eq!(classify(&unresumable).size, TaskSize::Large);
    assert!(classify(&unresumable).reason.contains("diff"));
}

#[test]
fn a_large_task_document_has_one_spec_and_hand_editable_sections() {
    let dir = TempDir::new("format");
    let store = TaskStore::new(dir.path());
    let mut task = request("Migrar el esquema", "Especificación con detalle.");
    task.risk = Risk::High;
    let plan = store.create(&task).unwrap();
    let path = dir.path().join(format!("{}.md", plan.id.unwrap()));
    let raw = std::fs::read_to_string(&path).unwrap();

    assert!(raw.starts_with("# Migrar el esquema\n"), "{raw}");
    assert!(raw.contains("- fecha: 2026-11-26"), "{raw}");
    assert!(raw.contains("- tamaño: grande"), "{raw}");
    assert!(raw.contains("- riesgo: alto"), "{raw}");
    assert!(
        raw.contains("## Especificación\n\nEspecificación con detalle."),
        "{raw}"
    );
    assert!(raw.contains("## Avance"), "{raw}");
    assert!(raw.contains("## Pendiente"), "{raw}");
}

#[test]
fn hand_edits_and_updates_are_visible_without_an_index() {
    let dir = TempDir::new("edit");
    let store = TaskStore::new(dir.path());
    let mut task = request("Migrar el esquema", "Detalle.");
    task.understanding = Understanding::Unclear;
    let plan = store.create(&task).unwrap();
    let id = plan.id.unwrap();
    let path = dir.path().join(format!("{id}.md"));
    let raw = std::fs::read_to_string(&path).unwrap();

    let edited = raw.replace("## Avance", "## Avance\n\n- ya revisé el formato");
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(edited.as_bytes());
    std::fs::write(&path, bytes).unwrap();

    let doc = store.get(&id).unwrap();
    assert_eq!(doc.advance, vec!["ya revisé el formato"]);

    let updated = store
        .update(
            &id,
            Some("probé la migración"),
            Some("falta revisar el rollback"),
        )
        .unwrap();
    assert_eq!(updated.advance.len(), 2);
    assert_eq!(updated.pending, vec!["falta revisar el rollback"]);
    let reread = std::fs::read_to_string(&path).unwrap();
    assert!(reread.contains("## Avance"), "{reread}");
    assert!(reread.contains("- probé la migración"), "{reread}");
}

#[test]
fn updates_refuse_likely_secrets_and_leave_the_document_intact() {
    let dir = TempDir::new("update-secret");
    let store = TaskStore::new(dir.path());
    let mut task = request("Migrar el esquema", "Detalle.");
    task.understanding = Understanding::Unclear;
    let plan = store.create(&task).unwrap();
    let id = plan.id.unwrap();
    let path = dir.path().join(format!("{id}.md"));
    let before = std::fs::read(&path).unwrap();

    let advance = store
        .update(&id, Some("API_KEY=abc123"), None)
        .unwrap_err()
        .to_string();
    assert!(
        advance.contains("refusing to store a likely secret"),
        "{advance}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let pending = store
        .update(&id, None, Some("API_KEY=abc123"))
        .unwrap_err()
        .to_string();
    assert!(
        pending.contains("refusing to store a likely secret"),
        "{pending}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let updated = store
        .update(&id, Some("probé la migración"), Some("falta rollback"))
        .unwrap();
    assert_eq!(updated.advance, vec!["probé la migración"]);
    assert_eq!(updated.pending, vec!["falta rollback"]);
}

#[test]
fn ids_are_safe_and_only_markdown_entries_are_listed() {
    let dir = TempDir::new("ids");
    let store = TaskStore::new(dir.path());
    let mut task = request("Migrar el esquema", "Detalle.");
    task.risk = Risk::Low;
    task.understanding = Understanding::Unclear;
    let plan = store.create(&task).unwrap();
    let id = plan.id.unwrap();

    assert!(id.starts_with("20261126-"), "{id}");
    assert!(store.get(&id).is_ok());
    assert!(store.get("../secreto").is_err());
    assert!(store.get("sub/tarea").is_err());

    std::fs::write(dir.path().join("notas.txt"), "otro archivo").unwrap();
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
}

#[test]
fn limits_are_enforced_before_writing() {
    let dir = TempDir::new("limits");
    let store = TaskStore::new(dir.path());

    let mut too_long = request("Tarea", "Detalle.");
    too_long.title = "x".repeat(MAX_TITLE + 1);
    assert!(store.create(&too_long).is_err());

    let mut too_big = request("Tarea", "Detalle.");
    too_big.spec = "x".repeat(MAX_SPEC + 1);
    assert!(store.create(&too_big).is_err());

    assert!(store.list().unwrap().is_empty());
}
