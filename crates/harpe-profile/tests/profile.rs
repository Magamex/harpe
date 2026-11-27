//! Contracts for project profiles, per-panel overrides and file-derived cost.
//! Nothing here starts a daemon, calls a model or writes outside a temp dir.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_profile::{panel_path, CostReport, PanelMode, Profile, ProfileConfig, FILE_NAME, SCHEMA};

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
            "harpe-profile-test-{label}-{}-{nanos}",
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

#[test]
fn profiles_parse_and_display() {
    assert_eq!(Profile::parse("minimo").unwrap(), Profile::Minimal);
    assert_eq!(Profile::parse("mínimo").unwrap(), Profile::Minimal);
    assert_eq!(Profile::parse("equilibrado").unwrap(), Profile::Balanced);
    assert_eq!(Profile::parse("riguroso").unwrap(), Profile::Rigorous);
    assert!(Profile::parse("hiper").is_err());

    assert_eq!(Profile::Minimal.to_string(), "mínimo");
    assert_eq!(Profile::Balanced.to_string(), "equilibrado");
    assert_eq!(Profile::Rigorous.to_string(), "riguroso");
    assert_eq!(
        serde_json::to_string(&Profile::Minimal).unwrap(),
        "\"minimo\""
    );
    assert_eq!(
        serde_json::from_str::<Profile>("\"riguroso\"").unwrap(),
        Profile::Rigorous
    );
}

#[test]
fn panel_modes_parse_and_roundtrip() {
    assert_eq!(PanelMode::parse("inherit").unwrap(), PanelMode::Inherit);
    assert_eq!(PanelMode::parse("heredado").unwrap(), PanelMode::Inherit);
    assert_eq!(PanelMode::parse("off").unwrap(), PanelMode::Off);
    assert_eq!(
        PanelMode::parse("mínimo").unwrap(),
        PanelMode::Profile(Profile::Minimal)
    );
    assert!(PanelMode::parse("tal vez").is_err());

    assert_eq!(serde_json::to_string(&PanelMode::Off).unwrap(), "\"off\"");
    assert_eq!(
        serde_json::to_string(&PanelMode::Inherit).unwrap(),
        "\"inherit\""
    );
    assert_eq!(
        serde_json::to_string(&PanelMode::Profile(Profile::Balanced)).unwrap(),
        "\"equilibrado\""
    );
    assert_eq!(
        serde_json::from_str::<PanelMode>("\"riguroso\"").unwrap(),
        PanelMode::Profile(Profile::Rigorous)
    );
}

#[test]
fn missing_config_defaults_to_balanced() {
    let dir = TempDir::new("missing");
    let config = ProfileConfig::load(dir.path()).unwrap();

    assert_eq!(config.project, Profile::Balanced);
    assert!(config.panels.is_empty());
    let plan = config.plan(None);
    assert!(plan.enabled);
    assert_eq!(plan.resolved, Some(Profile::Balanced));
    assert_eq!(plan.memory_entries, 5);
    assert_eq!(plan.memory_chars, 1_200);
}

#[test]
fn config_loads_project_and_panel_overrides() {
    let dir = TempDir::new("load");
    fs::write(
        panel_path(dir.path()),
        format!(
            "{{\"schema\":\"{SCHEMA}\",\"project\":\"minimo\",\"panels\":{{\"s1\":\"off\",\"s2\":\"riguroso\"}}}}"
        ),
    )
    .unwrap();

    let config = ProfileConfig::load(dir.path()).unwrap();
    assert_eq!(config.project, Profile::Minimal);

    let off = config.plan(Some("s1"));
    assert!(!off.enabled);
    assert_eq!(off.resolved, None);
    assert!(off.guard, "the fast switch never disables the guard");

    let rigorous = config.plan(Some("s2"));
    assert_eq!(rigorous.resolved, Some(Profile::Rigorous));
    assert_eq!(rigorous.memory_entries, 10);
    assert_eq!(rigorous.memory_chars, 2_000);

    assert_eq!(
        config.plan(Some("unknown")).resolved,
        Some(Profile::Minimal)
    );
}

#[test]
fn config_rejects_unknown_schema_and_values() {
    let bad_schema = TempDir::new("schema");
    fs::write(
        panel_path(bad_schema.path()),
        "{\"schema\":\"other/v1\",\"project\":\"minimo\"}",
    )
    .unwrap();
    assert!(ProfileConfig::load(bad_schema.path()).is_err());

    let bad_profile = TempDir::new("value");
    fs::write(
        panel_path(bad_profile.path()),
        format!("{{\"schema\":\"{SCHEMA}\",\"project\":\"rapido\"}}"),
    )
    .unwrap();
    assert!(ProfileConfig::load(bad_profile.path()).is_err());
}

#[test]
fn set_panel_persists_without_a_temporary_file() {
    let dir = TempDir::new("write");
    let mut config = ProfileConfig::default();
    config.set_project(Profile::Rigorous);
    assert!(config.set_panel("s1", PanelMode::Off));
    assert!(!config.set_panel("s1", PanelMode::Off), "no-op is visible");
    let path = config.write(dir.path()).unwrap();

    assert_eq!(path, dir.path().join(FILE_NAME));
    assert!(fs::read_to_string(&path).unwrap().ends_with('\n'));
    assert!(!dir.path().join(format!(".{FILE_NAME}.harpe-tmp")).exists());
    assert_eq!(ProfileConfig::load(dir.path()).unwrap(), config);
}

#[test]
fn cost_counts_only_flow_artifacts() {
    let dir = TempDir::new("cost");
    for (name, body) in [
        ("memory/a.md", "memory text"),
        ("memory/.gitkeep", ""),
        ("tasks/t.md", "task text"),
        ("tasks/note.txt", "ignored"),
        ("receipts/r.json", "{}"),
        ("receipts/ignored.md", "ignored"),
    ] {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    let cost = CostReport::read(dir.path()).unwrap();
    assert_eq!(cost.lines[0].piece, "memory");
    assert_eq!(cost.lines[0].files, 1);
    assert_eq!(cost.lines[0].bytes, 11);
    assert_eq!(cost.lines[1].piece, "tasks");
    assert_eq!(cost.lines[1].bytes, 9);
    assert_eq!(cost.lines[2].piece, "receipts");
    assert_eq!(cost.lines[2].bytes, 2);
    assert_eq!(cost.files, 3);
    assert_eq!(cost.bytes, 22);

    let minimal = Profile::Minimal.plan_for(PanelMode::Inherit);
    assert_eq!(minimal.enabled_bytes(&cost), 0);
    let balanced = Profile::Balanced.plan_for(PanelMode::Inherit);
    assert_eq!(balanced.enabled_bytes(&cost), 22);
    let off = Profile::Balanced.plan_for(PanelMode::Off);
    assert_eq!(off.enabled_bytes(&cost), 0);
}

#[test]
fn memory_budget_uses_profile_defaults_but_explicit_flags_win() {
    let fast = Profile::Minimal.plan_for(PanelMode::Inherit);
    assert_eq!(fast.memory_budget(None, None), (0, 0));
    assert_eq!(fast.memory_budget(Some(9), Some(900)), (0, 0));

    let balanced = Profile::Balanced.plan_for(PanelMode::Inherit);
    assert_eq!(balanced.memory_budget(None, None), (5, 1_200));
    assert_eq!(balanced.memory_budget(Some(9), Some(900)), (9, 900));

    let off = Profile::Balanced.plan_for(PanelMode::Off);
    assert_eq!(off.memory_budget(Some(9), Some(900)), (0, 0));
}

#[test]
fn fast_switch_disables_flow_pieces_but_not_the_guard() {
    let plan = Profile::Balanced.plan_for(PanelMode::Off);
    let settings = plan.pieces();
    let guard = settings
        .iter()
        .find(|piece| piece.piece == "guard")
        .unwrap();
    assert!(guard.enabled);
    assert!(settings
        .iter()
        .filter(|piece| piece.piece != "guard")
        .all(|piece| !piece.enabled));
    assert_eq!(plan.label(), "off");
}

#[test]
fn review_is_a_declared_piece_that_profiles_can_turn_off() {
    let balanced = Profile::Balanced.plan_for(PanelMode::Inherit);
    assert!(balanced.review_required);
    let settings = balanced.pieces();
    let review = settings
        .iter()
        .find(|piece| piece.piece == "review")
        .unwrap();
    assert!(review.enabled);

    let minimal = Profile::Minimal.plan_for(PanelMode::Inherit);
    assert!(!minimal.review_required);
    assert!(
        !minimal
            .pieces()
            .iter()
            .find(|piece| piece.piece == "review")
            .unwrap()
            .enabled
    );

    let off = Profile::Balanced.plan_for(PanelMode::Off);
    assert!(!off.review_required);
}
