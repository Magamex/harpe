//! Proportional routing: one declared role/provider suggestion for `e`.
//!
//! The level comes from review, the size from the task linked to the panel (a
//! delegated worktree) or from the project when exactly one task is open. The
//! table is deterministic and local: no model is called, no file is written and
//! nothing is executed. The role and the level/size are never cut; only the
//! model (and, at the last resort, the provider) gives way.

use std::path::Path;

use harpe_review::Level;
use harpe_tasks::{TaskSize, TaskStore};

use crate::providers::{Providers, Status};

/// From this width the line names the provider class and endpoint.
pub const WIDE_WIDTH: usize = 76;
const PREFIX: &str = "routing: ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Worker,
    Reviewer,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Reviewer => "reviewer",
        }
    }
}

/// Where the size came from. Unknown carries the exact bounded reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Size {
    Known {
        size: TaskSize,
        task: String,
        source: &'static str,
    },
    Unknown {
        reason: String,
    },
}

impl Size {
    pub fn task_size(&self) -> Option<TaskSize> {
        match self {
            Self::Known { size, .. } => Some(*size),
            Self::Unknown { .. } => None,
        }
    }

    fn unknown(reason: impl Into<String>) -> Self {
        Self::Unknown {
            reason: reason.into(),
        }
    }
}

/// One resolved suggestion: the role, its declared provider and the evidence
/// that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routing {
    pub role: Role,
    pub status: Status,
    /// The reviewer declares exactly the worker's kind, model and endpoint.
    pub same_model: bool,
    pub level: Option<Level>,
    pub size: Size,
}

/// The table. The level rules; the size only tilts `medio` and the no-level
/// case. `pasivo` is never a reviewer.
pub fn suggest(level: Option<Level>, size: Option<TaskSize>) -> Role {
    match level {
        Some(Level::Alto) => Role::Reviewer,
        Some(Level::Medio) if size == Some(TaskSize::Large) => Role::Reviewer,
        Some(_) => Role::Worker,
        None if size == Some(TaskSize::Large) => Role::Reviewer,
        None => Role::Worker,
    }
}

/// Resolve the role and its provider. Workers keep panel precedence; reviewers
/// never inherit the default.
pub fn plan(level: Option<Level>, size: Size, providers: &Providers, panel: &str) -> Routing {
    let role = suggest(level, size.task_size());
    let worker = providers.worker(panel);
    let status = providers.role(role, panel);
    let same_model = role == Role::Reviewer
        && matches!(
            (&worker, &status),
            (
                Status::Declared {
                    declaration: worker,
                    ..
                },
                Status::Declared {
                    declaration: reviewer,
                    ..
                }
            ) if worker.kind == reviewer.kind
                && worker.model == reviewer.model
                && worker.endpoint == reviewer.endpoint
        );
    Routing {
        role,
        status,
        same_model,
        level,
        size,
    }
}

fn clip(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(width.saturating_sub(1)).collect();
    short.push('…');
    short
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// Task id and where it came from.
    Source,
    /// Task id only.
    Task,
    /// Neither.
    None,
}

fn level_part(level: Option<Level>, compact: bool) -> String {
    match level {
        Some(level) => {
            if compact {
                level.label().to_owned()
            } else {
                format!("nivel {}", level.label())
            }
        }
        None => {
            if compact {
                "sin nivel".to_owned()
            } else {
                "sin nivel declarado".to_owned()
            }
        }
    }
}

/// The level/size tail. `compact` drops the `nivel`/`tamaño` words for narrow
/// panels, never the values. A known large size can also name its task and the
/// source (`delegación`/`proyecto`).
fn descriptor(level: Option<Level>, size: &Size, compact: bool, origin: Origin) -> String {
    let mut parts = vec![level_part(level, compact)];
    let show_size = level == Some(Level::Medio) || level.is_none();
    match size {
        Size::Known {
            size: TaskSize::Large,
            task,
            source,
        } if show_size => {
            let base = if compact { "grande" } else { "tamaño grande" };
            parts.push(match origin {
                Origin::Source if compact => format!("{base} ({task}, {source})"),
                Origin::Source => format!("{base} (tarea {task}, {source})"),
                Origin::Task if compact => format!("{base} ({task})"),
                Origin::Task => format!("{base} (tarea {task})"),
                Origin::None => base.to_owned(),
            });
        }
        Size::Unknown { reason } if show_size => parts.push(reason.clone()),
        _ => {}
    }
    parts.join(", ")
}

/// Descriptors from the most detailed to the least, so `line` can give up the
/// task/source before cutting the role or the level.
fn descriptor_variants(level: Option<Level>, size: &Size) -> Vec<(String, String)> {
    let detailed = matches!(
        size,
        Size::Known {
            size: TaskSize::Large,
            ..
        }
    ) && (level == Some(Level::Medio) || level.is_none());
    if !detailed {
        return vec![(
            descriptor(level, size, false, Origin::None),
            descriptor(level, size, true, Origin::None),
        )];
    }
    [Origin::Source, Origin::Task, Origin::None]
        .into_iter()
        .map(|origin| {
            (
                descriptor(level, size, false, origin),
                descriptor(level, size, true, origin),
            )
        })
        .collect()
}

fn role_text(routing: &Routing) -> String {
    if routing.role == Role::Reviewer && matches!(routing.status, Status::Undeclared) {
        "reviewer sin declarar".to_owned()
    } else {
        routing.role.label().to_owned()
    }
}

/// An invalid declared entry keeps its reason. The reason is the last thing to
/// give way: the descriptor loses its task/source and size first, and only then
/// the reason is clipped with `…`. The role and the level are never cut.
fn invalid_line(
    role: &str,
    reason: &str,
    level: Option<Level>,
    variants: &[(String, String)],
    width: usize,
) -> String {
    let prefix = format!("{PREFIX}{role} inválido: ");
    let mut descriptors: Vec<String> = Vec::new();
    for (full, compact) in variants {
        descriptors.push(full.clone());
        descriptors.push(compact.clone());
    }
    descriptors.push(level_part(level, false));
    descriptors.push(level_part(level, true));

    let reason_len = reason.chars().count();
    for descriptor in &descriptors {
        let fixed = prefix.chars().count() + " · ".chars().count() + descriptor.chars().count();
        if fixed + reason_len <= width {
            return format!("{prefix}{reason} · {descriptor}");
        }
    }
    // Even the plain level leaves no room for the whole reason: clip the reason,
    // never the role or the level.
    let descriptor = descriptors.last().expect("at least the level");
    let fixed = prefix.chars().count() + " · ".chars().count() + descriptor.chars().count();
    let room = width.saturating_sub(fixed).max(1);
    format!("{prefix}{} · {descriptor}", clip(reason, room))
}

/// Assemble `head + kind/model + tail`, clipping only the model. A cut model
/// needs at least four cells; otherwise the caller tries a shorter line instead
/// of showing an empty `kind/`.
fn with_model(head: &str, kind: &str, model: &str, tail: &str, width: usize) -> Option<String> {
    let fixed = head.chars().count() + kind.chars().count() + 1 + tail.chars().count();
    if fixed > width {
        return None;
    }
    let room = width - fixed;
    if model.chars().count() > room && room < 4 {
        return None;
    }
    Some(format!("{head}{kind}/{}{tail}", clip(model, room)))
}

fn plain(text: String, width: usize) -> Option<String> {
    (text.chars().count() <= width).then_some(text)
}

/// The routing line for `e`. Wide names class and endpoint; narrow keeps role,
/// provider and level/size. The role and the level/size survive every width.
pub fn line(routing: &Routing, width: usize) -> String {
    let role = role_text(routing);
    let head = format!("{PREFIX}{role} · ");
    let variants = descriptor_variants(routing.level, &routing.size);
    let full = &variants[0].0;

    let declared = match &routing.status {
        Status::Declared { declaration, class } => Some((declaration, class)),
        _ => None,
    };

    if let Status::Invalid { reason } = &routing.status {
        return invalid_line(
            routing.role.label(),
            reason,
            routing.level,
            &variants,
            width,
        );
    }

    let Some((declaration, class)) = declared else {
        if routing.role == Role::Reviewer {
            // `reviewer sin declarar` already carries the missing provider.
            for (full, compact) in &variants {
                for descriptor in [full, compact] {
                    if let Some(text) = plain(format!("{head}{descriptor}"), width) {
                        return text;
                    }
                }
            }
            return format!("{head}{full}");
        }
        for (full, compact) in &variants {
            for descriptor in [full, compact] {
                if let Some(text) = plain(format!("{head}sin declarar · {descriptor}"), width) {
                    return text;
                }
            }
        }
        return format!("{head}sin declarar · {full}");
    };

    if routing.same_model {
        for (full, compact) in &variants {
            for descriptor in [full, compact] {
                if let Some(text) = plain(
                    format!("{head}mismo modelo que el worker · {descriptor}"),
                    width,
                ) {
                    return text;
                }
            }
        }
    } else {
        let kind = crate::providers::kind_label(&declaration.kind);
        let endpoint = declaration.endpoint.as_deref();
        if width >= WIDE_WIDTH {
            for (full, compact) in &variants {
                for descriptor in [full, compact] {
                    if let Some(endpoint) = endpoint {
                        let tail = format!(" · {} ({endpoint}) · {descriptor}", class.label());
                        if let Some(text) =
                            with_model(&head, kind, &declaration.model, &tail, width)
                        {
                            return text;
                        }
                    }
                    let tail = format!(" · {} · {descriptor}", class.label());
                    if let Some(text) = with_model(&head, kind, &declaration.model, &tail, width) {
                        return text;
                    }
                }
            }
        }
        for (full, compact) in &variants {
            for descriptor in [full, compact] {
                let tail = format!(" · {descriptor}");
                if let Some(text) = with_model(&head, kind, &declaration.model, &tail, width) {
                    return text;
                }
            }
        }
    }

    // Last resort: keep the role and the level/size, drop the provider.
    for (full, compact) in &variants {
        for descriptor in [full, compact] {
            if let Some(text) = plain(format!("{PREFIX}{role} · {descriptor}"), width) {
                return text;
            }
        }
    }
    format!("{PREFIX}{role} · {full}")
}

/// Exactly one open task (`pending` non-empty) gives its size; zero or several
/// stay `sin dato` instead of guessing.
pub fn size_from_project(dir: &Path) -> Size {
    let docs = match TaskStore::new(dir.join("tasks")).list() {
        Ok(docs) => docs,
        Err(_) => return Size::unknown("sin dato"),
    };
    let open: Vec<_> = docs
        .into_iter()
        .filter(|doc| !doc.pending.is_empty())
        .collect();
    match open.as_slice() {
        [] => Size::unknown("sin dato"),
        [doc] => Size::Known {
            size: doc.size,
            task: doc.id.clone(),
            source: "proyecto",
        },
        docs => Size::unknown(format!("sin dato ({} tareas abiertas)", docs.len())),
    }
}

/// A delegated worktree follows its audit `task`; without one it reads the
/// project like a human panel.
pub fn size_for_worktree(dir: &Path, worktree: &Path) -> Size {
    let Ok(inventory) = harpe_delegate::list(dir) else {
        return size_from_project(dir);
    };
    let Some(row) = inventory
        .rows
        .iter()
        .find(|row| same_route(&row.worktree, worktree))
    else {
        return size_from_project(dir);
    };
    let Some(task) = row.task.as_deref() else {
        return size_from_project(dir);
    };
    match TaskStore::new(dir.join("tasks")).get(task) {
        Ok(doc) => Size::Known {
            size: doc.size,
            task: doc.id,
            source: "delegación",
        },
        Err(_) => Size::unknown(format!("sin dato (tarea {task} no encontrada)")),
    }
}

/// Compare routes as absolute, slash-separated, lowercase text so Windows
/// spellings of the same worktree match.
fn same_route(left: &str, right: &Path) -> bool {
    route_key(Path::new(left)) == route_key(right)
}

fn route_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    resolved
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{load, SCHEMA, SCHEMA_V2};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            // Several tests share the `declared` label; pid plus a counter keeps
            // the directory unique when two threads read the same clock value.
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "harpe-routing-{label}-{}-{id}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("temp");
            Self { path }
        }

        fn write(&self, name: &str, body: &str) {
            fs::write(self.path.join(name), body).expect("write");
        }

        fn task(&self, id: &str, size: &str, pending: bool) {
            let tasks = self.path.join("tasks");
            fs::create_dir_all(&tasks).expect("tasks");
            let pendiente = if pending {
                "- algo"
            } else {
                "- (sin pendiente)"
            };
            fs::write(
                tasks.join(format!("{id}.md")),
                format!(
                    "# Tarea {id}\n\n- fecha: 2026-12-04\n- tamaño: {size}\n- riesgo: alto\n- comprensión: clara\n- retomable: sí\n\n## Especificación\n\nx\n\n## Avance\n\n- (sin avance)\n\n## Pendiente\n\n{pendiente}\n"
                ),
            )
            .expect("task");
        }

        fn audit(&self, worktree: &Path, task: Option<&str>) {
            let candidate = "e".repeat(64);
            let route = worktree.to_string_lossy().replace('\\', "/");
            let task = task
                .map(|task| format!(",\"task\":\"{task}\""))
                .unwrap_or_default();
            self.write(
                "delegations.jsonl",
                &format!(
                    "{{\"schema\":\"harpe-delegate/v1\",\"action\":\"apply\",\"date\":\"2026-12-04\",\"worktree\":\"{route}\",\"candidate\":\"{candidate}\"{task},\"approved\":true,\"reason\":\"explorar\",\"files\":1,\"bytes\":2}}\n"
                ),
            );
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn providers(dir: &TempDir, body: &str) -> Providers {
        dir.write("providers.json", body);
        load(&dir.path).expect("providers")
    }

    fn declared(body: &str) -> Providers {
        let dir = TempDir::new("declared");
        providers(&dir, body)
    }

    #[test]
    fn the_table_covers_every_level_and_size() {
        assert_eq!(suggest(Some(Level::Alto), None), Role::Reviewer);
        assert_eq!(
            suggest(Some(Level::Medio), Some(TaskSize::Large)),
            Role::Reviewer
        );
        assert_eq!(
            suggest(Some(Level::Medio), Some(TaskSize::Small)),
            Role::Worker
        );
        assert_eq!(suggest(Some(Level::Medio), None), Role::Worker);
        assert_eq!(
            suggest(Some(Level::Pasivo), Some(TaskSize::Large)),
            Role::Worker
        );
        assert_eq!(suggest(None, Some(TaskSize::Large)), Role::Reviewer);
        assert_eq!(suggest(None, Some(TaskSize::Small)), Role::Worker);
        assert_eq!(suggest(None, None), Role::Worker);
    }

    #[test]
    fn a_reviewer_without_declaration_never_inherits_the_default() {
        let loaded = declared(
            r#"{"schema":"harpe-providers/v2","default":{"kind":"ollama","model":"base"}}"#,
        );
        let plan = plan(
            Some(Level::Alto),
            Size::Known {
                size: TaskSize::Small,
                task: "t1".to_owned(),
                source: "proyecto",
            },
            &loaded,
            "panel",
        );
        assert_eq!(plan.role, Role::Reviewer);
        assert_eq!(plan.status, Status::Undeclared);
        let text = line(&plan, 118);
        assert!(text.contains("reviewer sin declarar"), "{text}");
        assert!(!text.contains("ollama"), "{text}");
    }

    #[test]
    fn worker_resolution_is_panel_then_role_then_default() {
        let loaded = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "default": {"kind":"ollama","model":"base"},
                "panels": {"aaaaaaaa": {"kind":"lmstudio","model":"panel"}},
                "roles": {"worker": {"kind":"llamacpp","model":"role"}}
            }"#,
        );
        assert!(matches!(
            loaded.worker("aaaaaaaa"),
            Status::Declared { declaration, .. } if declaration.model == "panel"
        ));
        assert!(matches!(
            loaded.worker("bbbbbbbb"),
            Status::Declared { declaration, .. } if declaration.model == "role"
        ));
        let plain = declared(
            r#"{"schema":"harpe-providers/v1","default":{"kind":"ollama","model":"base"}}"#,
        );
        assert!(matches!(
            plain.worker("anything"),
            Status::Declared { declaration, .. } if declaration.model == "base"
        ));
        let empty = Providers::empty();
        assert_eq!(empty.worker("anything"), Status::Undeclared);
    }

    #[test]
    fn the_same_model_is_flagged_and_a_different_endpoint_is_not() {
        let same = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "roles": {
                    "worker": {"kind":"ollama","model":"qwen","endpoint":"127.0.0.1:11434"},
                    "reviewer": {"kind":"ollama","model":"qwen","endpoint":"127.0.0.1:11434"}
                }
            }"#,
        );
        let plan_same = plan(Some(Level::Alto), Size::unknown("sin dato"), &same, "p");
        assert!(plan_same.same_model);
        let text = line(&plan_same, 118);
        assert!(text.contains("mismo modelo que el worker"), "{text}");

        let different = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "roles": {
                    "worker": {"kind":"ollama","model":"qwen","endpoint":"127.0.0.1:11434"},
                    "reviewer": {"kind":"ollama","model":"qwen","endpoint":"127.0.0.1:8080"}
                }
            }"#,
        );
        let plan_different = plan(
            Some(Level::Alto),
            Size::unknown("sin dato"),
            &different,
            "p",
        );
        assert!(!plan_different.same_model);
        assert!(!line(&plan_different, 118).contains("mismo modelo"));
    }

    #[test]
    fn v1_and_v2_load_and_v3_is_rejected() {
        let dir = TempDir::new("schemas");
        dir.write("providers.json", r#"{"schema":"harpe-providers/v1"}"#);
        assert!(load(&dir.path).is_ok());
        dir.write(
            "providers.json",
            r#"{"schema":"harpe-providers/v2","roles":{}}"#,
        );
        assert!(load(&dir.path).is_ok());
        dir.write("providers.json", r#"{"schema":"harpe-providers/v3"}"#);
        assert_eq!(load(&dir.path), Err("schema".to_owned()));
        assert_eq!(SCHEMA, "harpe-providers/v1");
        assert_eq!(SCHEMA_V2, "harpe-providers/v2");
    }

    #[test]
    fn size_comes_from_the_audit_task_or_the_single_open_task() {
        let dir = TempDir::new("sizes");
        let worktree = dir.path.join("repo-harpe-tarea");
        fs::create_dir_all(&worktree).expect("worktree");
        dir.task("t1", "grande", true);
        dir.audit(&worktree, Some("t1"));
        assert_eq!(
            size_for_worktree(&dir.path, &worktree),
            Size::Known {
                size: TaskSize::Large,
                task: "t1".to_owned(),
                source: "delegación",
            }
        );

        // Without a task in the audit, the project's single open task is used.
        dir.audit(&worktree, None);
        assert_eq!(
            size_for_worktree(&dir.path, &worktree),
            Size::Known {
                size: TaskSize::Large,
                task: "t1".to_owned(),
                source: "proyecto",
            }
        );
        assert_eq!(
            size_from_project(&dir.path),
            Size::Known {
                size: TaskSize::Large,
                task: "t1".to_owned(),
                source: "proyecto",
            }
        );

        dir.task("t2", "chica", true);
        dir.task("t3", "chica", true);
        assert_eq!(
            size_from_project(&dir.path),
            Size::unknown("sin dato (3 tareas abiertas)")
        );
        // A missing task keeps the explicit reason instead of guessing.
        dir.audit(&worktree, Some("nope"));
        assert_eq!(
            size_for_worktree(&dir.path, &worktree),
            Size::unknown("sin dato (tarea nope no encontrada)")
        );

        let empty = TempDir::new("empty");
        assert_eq!(size_from_project(&empty.path), Size::unknown("sin dato"));
    }

    #[test]
    fn pasivo_is_never_a_reviewer_even_for_a_large_task() {
        assert_eq!(
            suggest(Some(Level::Pasivo), Some(TaskSize::Large)),
            Role::Worker
        );
        let loaded = declared(
            r#"{"schema":"harpe-providers/v2","roles":{"reviewer":{"kind":"ollama","model":"r"}}}"#,
        );
        let plan = plan(
            Some(Level::Pasivo),
            Size::Known {
                size: TaskSize::Large,
                task: "t1".to_owned(),
                source: "proyecto",
            },
            &loaded,
            "p",
        );
        assert_eq!(plan.role, Role::Worker);
        assert!(!line(&plan, 62).contains("reviewer"));
    }

    #[test]
    fn lines_fit_sixty_two_eighty_and_one_hundred_eighteen() {
        let loaded = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "roles": {
                    "worker": {"kind":"ollama","model":"qwen2.5-coder","endpoint":"127.0.0.1:11434"},
                    "reviewer": {"kind":"llamacpp","model":"qwen2.5-coder-32b-instruct-q8","endpoint":"127.0.0.1:8080"}
                }
            }"#,
        );
        let reviewer = plan(Some(Level::Alto), Size::unknown("sin dato"), &loaded, "p");
        for width in [62, 80, 118] {
            let text = line(&reviewer, width);
            assert!(text.chars().count() <= width, "{width}: {text}");
            assert!(text.starts_with("routing: reviewer · "), "{text}");
            assert!(text.ends_with("nivel alto"), "{width}: {text}");
            if width == 62 {
                assert!(!text.contains("127.0.0.1"), "{width}: {text}");
                assert!(text.contains('…'), "the long model is clipped: {text}");
            }
        }
        let wide = line(&reviewer, 118);
        assert!(wide.contains("loopback (127.0.0.1:8080)"), "{wide}");

        let worker = plan(
            Some(Level::Medio),
            Size::Known {
                size: TaskSize::Small,
                task: "t1".to_owned(),
                source: "proyecto",
            },
            &loaded,
            "p",
        );
        for width in [62, 80, 118] {
            let text = line(&worker, width);
            assert!(text.chars().count() <= width, "{width}: {text}");
            assert!(text.starts_with("routing: worker · "), "{text}");
            assert!(text.contains("nivel medio"), "{width}: {text}");
            if width == 62 {
                assert!(!text.contains("127.0.0.1"), "{width}: {text}");
            }
        }

        let large = plan(
            Some(Level::Medio),
            Size::Known {
                size: TaskSize::Large,
                task: "t1".to_owned(),
                source: "proyecto",
            },
            &loaded,
            "p",
        );
        assert_eq!(large.role, Role::Reviewer);
        let narrow_large = line(&large, 62);
        assert!(narrow_large.chars().count() <= 62, "{narrow_large}");
        assert!(narrow_large.contains("medio, grande (t1"), "{narrow_large}");
        let wide_large = line(&large, 118);
        assert!(wide_large.chars().count() <= 118, "{wide_large}");
        assert!(
            wide_large.contains("nivel medio, tamaño grande (tarea t1, proyecto)"),
            "{wide_large}"
        );
    }

    #[test]
    fn a_known_size_names_the_task_and_its_source() {
        let loaded = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "roles": {
                    "worker": {"kind":"ollama","model":"qwen"},
                    "reviewer": {"kind":"vllm","model":"qwen-32b"}
                }
            }"#,
        );
        let size = |task: &str, source: &'static str| Size::Known {
            size: TaskSize::Large,
            task: task.to_owned(),
            source,
        };

        let medium = plan(Some(Level::Medio), size("t1", "delegación"), &loaded, "p");
        let wide = line(&medium, 118);
        assert!(
            wide.contains("grande (tarea t1, delegación)")
                || wide.contains("grande (t1, delegación)"),
            "{wide}"
        );
        let narrow = line(&medium, 62);
        assert!(narrow.chars().count() <= 62, "{narrow}");
        assert!(
            narrow.contains("medio, grande (t1, delegación)"),
            "{narrow}"
        );
        let practical = line(&medium, 80);
        assert!(practical.chars().count() <= 80, "{practical}");
        assert!(
            practical.contains("medio, grande (t1, delegación)"),
            "{practical}"
        );

        let none = plan(None, size("t2", "proyecto"), &loaded, "p");
        let wide = line(&none, 118);
        assert!(
            wide.contains("grande (tarea t2, proyecto)") || wide.contains("grande (t2, proyecto)"),
            "{wide}"
        );

        let unknown = plan(
            Some(Level::Medio),
            Size::unknown("sin dato (3 tareas abiertas)"),
            &loaded,
            "p",
        );
        let text = line(&unknown, 62);
        assert!(text.contains("sin dato (3 tareas abiertas)"), "{text}");
        assert!(!text.contains("tarea t1"), "{text}");
    }

    #[test]
    fn an_invalid_reason_wins_over_the_size_descriptor() {
        let loaded = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "roles": {
                    "worker": {"kind":"ollama","model":"ok"},
                    "reviewer": {"kind":"vllm","model":"x","label":"raro"}
                }
            }"#,
        );
        let large = Size::Known {
            size: TaskSize::Large,
            task: "t1".to_owned(),
            source: "proyecto",
        };
        let suggestion = plan(Some(Level::Medio), large, &loaded, "p");
        assert!(matches!(suggestion.status, Status::Invalid { .. }));

        let text = line(&suggestion, 80);
        assert!(text.contains("campo no permitido"), "{text}");
        assert!(text.chars().count() <= 80, "{text}");
        assert!(text.starts_with("routing: reviewer inválido: "), "{text}");
        assert!(text.contains("reviewer"), "{text}");
        assert!(text.contains("medio"), "{text}");
        assert!(!text.contains("sin declarar"), "{text}");

        let narrow = line(&suggestion, 62);
        assert!(narrow.contains("campo no permitido"), "{narrow}");
        assert!(narrow.chars().count() <= 62, "{narrow}");
    }

    #[test]
    fn a_long_unknown_size_drops_the_provider_instead_of_an_empty_kind() {
        let loaded = declared(
            r#"{
                "schema": "harpe-providers/v2",
                "default": {"kind":"ollama","model":"qwen2.5-coder","endpoint":"127.0.0.1:11434"}
            }"#,
        );
        let suggestion = plan(
            None,
            Size::unknown("sin dato (3 tareas abiertas)"),
            &loaded,
            "p",
        );
        for width in [62, 80] {
            let text = line(&suggestion, width);
            assert!(text.chars().count() <= width, "{width}: {text}");
            assert!(!text.contains("ollama/ "), "{width}: {text}");
            assert!(!text.ends_with("ollama/"), "{width}: {text}");
            assert!(
                text.contains("sin dato (3 tareas abiertas)"),
                "{width}: {text}"
            );
            assert!(text.contains("sin nivel"), "{width}: {text}");
        }
        let wide = line(&suggestion, 80);
        assert!(wide.contains("ollama/qwen"), "{wide}");
        let narrow = line(&suggestion, 62);
        assert!(
            !narrow.contains("ollama/"),
            "better no provider than an empty kind: {narrow}"
        );
    }

    #[test]
    fn invalid_roles_name_the_reason_and_never_fall_to_the_default() {
        let loaded = declared(
            r#"{
            "schema": "harpe-providers/v2",
            "default": {"kind":"ollama","model":"base"},
            "roles": {
                "worker": {"kind":"ollama","model":""},
                "reviewer": {"kind":"vllm","model":"x","label":"raro"}
            }
        }"#,
        );

        let reviewer = plan(Some(Level::Alto), Size::unknown("sin dato"), &loaded, "p");
        assert!(matches!(reviewer.status, Status::Invalid { .. }));
        for width in [62, 76] {
            let text = line(&reviewer, width);
            assert_eq!(
                text, "routing: reviewer inválido: campo no permitido · nivel alto",
                "{width}"
            );
            assert!(text.chars().count() <= width, "{width}: {text}");
            assert!(!text.contains("sin declarar"), "{text}");
            assert!(!text.contains("vllm"), "{text}");
            assert!(!text.contains("base"), "{text}");
        }

        let worker = plan(
            Some(Level::Medio),
            Size::Known {
                size: TaskSize::Small,
                task: "t1".to_owned(),
                source: "proyecto",
            },
            &loaded,
            "p",
        );
        assert!(matches!(worker.status, Status::Invalid { .. }));
        let text = line(&worker, 62);
        assert_eq!(
            text, "routing: worker inválido: modelo vacío · nivel medio",
            "{text}"
        );
        assert!(!text.contains("base"), "{text}");
    }

    #[test]
    fn an_invalid_reason_is_clipped_before_the_role_and_the_level() {
        let loaded = declared(
            r#"{
            "schema": "harpe-providers/v2",
            "roles": {"reviewer": {"kind":"vllm","model":"x","endpoint":"ftp://host"}}
        }"#,
        );
        let reviewer = plan(Some(Level::Alto), Size::unknown("sin dato"), &loaded, "p");
        let text = line(&reviewer, 45);
        assert!(text.chars().count() <= 45, "{text}");
        assert!(text.starts_with("routing: reviewer inválido: "), "{text}");
        assert!(text.ends_with(" · alto"), "{text}");
        assert!(text.contains('…'), "{text}");
        assert!(!text.contains("sin declarar"), "{text}");
    }
}
