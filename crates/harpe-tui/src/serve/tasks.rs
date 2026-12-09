//! Read-only task index for `/api/state`.
//!
//! Tasks are Markdown files under `.harpe/tasks`, edited by hand or by
//! `harpe tasks`; the daemon knows nothing about them. This module turns them
//! into a bounded index for the home page: no spec, no paths, no writes. The
//! link to sessions is the one routing already computes (a delegated panel's
//! audit task or the only open task of a project), exposed here as a reverse
//! map.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use harpe_tasks::{TaskDoc, TaskStore};
use serde::Serialize;

use super::state::Session;

/// The list never carries more than this many tasks; the rest is `truncated`.
pub const MAX_TASKS: usize = 50;
/// The files change at human pace: five seconds, like diff and routing.
pub const CACHE: Duration = Duration::from_secs(5);
const MAX_ADVANCE_CHARS: usize = 120;
const MAX_ERROR_CHARS: usize = 160;
/// Up to this many sessions per task, as the decision asks.
pub const MAX_LINKS: usize = 4;

/// One row of the index. `open` is the only state a task has; the workflow
/// step stays on the session (`flow`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskRow {
    pub id: String,
    pub title: String,
    pub size: String,
    pub risk: String,
    pub open: bool,
    pub date: String,
    /// Days since `date`, or `null` when the date is not a valid calendar day.
    pub age_days: Option<u64>,
    pub pending: usize,
    /// Last line of `## Avance`, bounded; `null` when there is none.
    pub advance: Option<String>,
    /// Labels of the linked sessions, up to `MAX_LINKS`.
    pub sessions: Vec<String>,
    /// Ids of those sessions, same order, so the page can jump to them.
    pub session_ids: Vec<String>,
}

/// A session tied to a task by routing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub label: String,
    pub id: String,
}

#[derive(Debug, Default)]
struct Loaded {
    docs: Vec<TaskDoc>,
    truncated: bool,
    error: Option<String>,
}

/// Parsed task documents, kept for `CACHE` so a 5 s poll does not re-read every
/// file. Only the documents are cached: the age is computed per call.
#[derive(Debug, Default)]
pub struct TaskCache {
    at: Option<Instant>,
    loaded: Option<Loaded>,
}

impl TaskCache {
    fn current(&mut self, dir: &Path, now: Instant) -> &Loaded {
        let due = self
            .at
            .is_none_or(|at| now.saturating_duration_since(at) >= CACHE);
        if due {
            self.loaded = Some(load(dir));
            self.at = Some(now);
        }
        self.loaded.get_or_insert_with(Loaded::default)
    }
}

/// The index for one build: rows, whether the cap dropped files, and a bounded
/// reason when some file could not be read or parsed.
pub fn list(
    cache: &mut TaskCache,
    dir: &Path,
    now: Instant,
    links: &HashMap<String, Vec<Link>>,
) -> (Vec<TaskRow>, bool, Option<String>) {
    let loaded = cache.current(dir, now);
    let today = today_days();
    let rows = loaded
        .docs
        .iter()
        .map(|doc| row(doc, today, links))
        .collect();
    (rows, loaded.truncated, loaded.error.clone())
}

/// Reverse map task -> sessions, from the routing each view already carries.
pub fn link_map(views: &[Session]) -> HashMap<String, Vec<Link>> {
    let mut links: HashMap<String, Vec<Link>> = HashMap::new();
    for view in views {
        let Some(routing) = &view.routing else {
            continue;
        };
        let Some(task) = &routing.task else {
            continue;
        };
        let entry = links.entry(task.clone()).or_default();
        if entry.len() < MAX_LINKS && !entry.iter().any(|link| link.id == view.id) {
            entry.push(Link {
                label: format!("{} {}", view.label, view.id8),
                id: view.id.clone(),
            });
        }
    }
    links
}

/// Days since `1970-01-01` for a `YYYY-MM-DD` date, or `None` when it is not a
/// real calendar day. No dependencies: the civil-date arithmetic is inline.
pub fn days_since_epoch(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    if day > days_in_month(year, month) {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = i64::from((month + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

fn today_days() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    (seconds / 86_400) as i64
}

fn row(doc: &TaskDoc, today: i64, links: &HashMap<String, Vec<Link>>) -> TaskRow {
    let linked = links.get(&doc.id).cloned().unwrap_or_default();
    TaskRow {
        id: doc.id.clone(),
        title: doc.title.clone(),
        size: doc.size.to_string(),
        risk: doc.risk.to_string(),
        open: !doc.pending.is_empty(),
        date: doc.date.clone(),
        age_days: days_since_epoch(&doc.date).map(|days| today.saturating_sub(days).max(0) as u64),
        pending: doc.pending.len(),
        advance: doc.advance.last().map(|line| bound(line)),
        sessions: linked.iter().map(|link| link.label.clone()).collect(),
        session_ids: linked.into_iter().map(|link| link.id).collect(),
    }
}

fn load(dir: &Path) -> Loaded {
    let root = dir.join("tasks");
    let mut paths = Vec::new();
    match std::fs::read_dir(&root) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) == Some("md") && path.is_file() {
                    paths.push(path);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Loaded::default(),
        Err(error) => {
            return Loaded {
                error: Some(error_bound(&format!("tareas: {error}"))),
                ..Loaded::default()
            }
        }
    }
    paths.sort();
    let store = TaskStore::new(&root);
    let mut docs = Vec::new();
    let mut error = None;
    for path in paths {
        let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        match store.get(id) {
            Ok(doc) => docs.push(doc),
            Err(reason) => {
                if error.is_none() {
                    // One broken file is skipped; the rest is still listed. The
                    // root cause has no path: `/api/state` never exposes one.
                    error = Some(error_bound(&format!("tarea {id}: {}", reason.root_cause())));
                }
            }
        }
    }
    // Oldest first: the cap keeps the oldest and the page shows them in order.
    docs.sort_by(|left, right| (&left.date, &left.id).cmp(&(&right.date, &right.id)));
    let truncated = docs.len() > MAX_TASKS;
    docs.truncate(MAX_TASKS);
    Loaded {
        docs,
        truncated,
        error,
    }
}

fn bound(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= MAX_ADVANCE_CHARS {
        return flat;
    }
    let mut short: String = flat.chars().take(MAX_ADVANCE_CHARS - 1).collect();
    short.push('…');
    short
}

fn error_bound(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= MAX_ERROR_CHARS {
        return flat;
    }
    let mut short: String = flat.chars().take(MAX_ERROR_CHARS - 1).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "harpe-serve-tasks-{label}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(path.join("tasks")).expect("temp");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn document(title: &str, date: &str, pending: &str, advance: &str) -> String {
        format!(
            "# {title}\n\n- fecha: {date}\n- tamaño: grande\n- riesgo: alto\n- comprensión: clara\n- retomable: no\n\n## Especificación\n\nspec\n\n## Avance\n\n{advance}\n\n## Pendiente\n\n{pending}\n"
        )
    }

    fn write(dir: &TempDir, id: &str, text: &str) {
        fs::write(dir.path.join("tasks").join(format!("{id}.md")), text).expect("task");
    }

    fn docs(dir: &TempDir) -> Vec<TaskRow> {
        let mut cache = TaskCache::default();
        list(&mut cache, &dir.path, Instant::now(), &HashMap::new()).0
    }

    #[test]
    fn open_and_closed_are_read_from_pending() {
        let dir = TempDir::new("states");
        write(
            &dir,
            "abierta",
            &document(
                "Corregir el parser",
                "2026-12-06",
                "- uno\n- dos\n- tres",
                "probé el caso vacío",
            ),
        );
        write(
            &dir,
            "cerrada",
            &document(
                "Otra cosa",
                "2026-12-07",
                "- (sin pendiente)",
                "- (sin avance)",
            ),
        );
        let rows = docs(&dir);
        assert_eq!(rows.len(), 2);
        let open = &rows[0];
        assert_eq!(open.id, "abierta");
        assert!(open.open);
        assert_eq!(open.pending, 3);
        assert_eq!(open.size, "grande");
        assert_eq!(open.risk, "alto");
        assert_eq!(open.advance.as_deref(), Some("probé el caso vacío"));
        let closed = &rows[1];
        assert!(!closed.open);
        assert_eq!(closed.pending, 0);
        assert!(closed.advance.is_none());
    }

    #[test]
    fn the_cap_keeps_the_oldest_and_says_truncated() {
        let dir = TempDir::new("cap");
        for index in 0..(MAX_TASKS + 2) {
            let date = if index < 2 {
                "2026-01-01"
            } else {
                "2026-12-01"
            };
            let (id, date) = if index == 0 {
                ("vieja-a".to_owned(), date)
            } else if index == 1 {
                ("vieja-b".to_owned(), date)
            } else {
                (format!("nueva-{index:02}"), date)
            };
            write(&dir, &id, &document("t", date, "- uno", "- avance"));
        }
        let mut cache = TaskCache::default();
        let (rows, truncated, error) = list(&mut cache, &dir.path, Instant::now(), &HashMap::new());
        assert!(error.is_none(), "{error:?}");
        assert!(truncated);
        assert_eq!(rows.len(), MAX_TASKS);
        assert_eq!(rows[0].id, "vieja-a");
        assert_eq!(rows[1].id, "vieja-b");
        assert!(
            rows.windows(2).all(|pair| pair[0].date <= pair[1].date),
            "orden ascendente por fecha"
        );
    }

    #[test]
    fn the_age_is_days_and_an_invalid_date_is_null() {
        let today = today_days();
        assert_eq!(days_since_epoch("1970-01-01"), Some(0));
        assert_eq!(days_since_epoch("1970-01-03"), Some(2));
        assert_eq!(days_since_epoch("2026-02-29"), None, "2026 no es bisiesto");
        assert_eq!(days_since_epoch("2024-02-29"), Some(19_782));
        assert_eq!(days_since_epoch("2026-13-01"), None);
        assert_eq!(days_since_epoch("2026-12-32"), None);
        assert_eq!(days_since_epoch("ayer"), None);
        assert_eq!(days_since_epoch(""), None);
        assert_eq!(
            today.saturating_sub(days_since_epoch("1970-01-01").expect("epoch")),
            today
        );

        let dir = TempDir::new("age");
        write(
            &dir,
            "hoy",
            &document(
                "hoy",
                &harpe_tasks::date_utc(SystemTime::now()),
                "- uno",
                "- a",
            ),
        );
        write(
            &dir,
            "rota",
            &document("rota", "2026-02-31", "- uno", "- a"),
        );
        let rows = docs(&dir);
        let hoy = rows.iter().find(|row| row.id == "hoy").expect("hoy");
        assert_eq!(hoy.age_days, Some(0));
        let rota = rows.iter().find(|row| row.id == "rota").expect("rota");
        assert_eq!(rota.age_days, None);
    }

    #[test]
    fn the_cache_does_not_reread_inside_five_seconds() {
        let dir = TempDir::new("cache");
        write(&dir, "una", &document("una", "2026-12-01", "- uno", "- a"));
        let mut cache = TaskCache::default();
        let start = Instant::now();
        let first = list(&mut cache, &dir.path, start, &HashMap::new()).0;
        assert_eq!(first.len(), 1);
        fs::remove_file(dir.path.join("tasks").join("una.md")).expect("remove");
        let second = list(
            &mut cache,
            &dir.path,
            start + Duration::from_secs(1),
            &HashMap::new(),
        )
        .0;
        assert_eq!(second.len(), 1, "dentro de 5 s no se relee");
        let third = list(
            &mut cache,
            &dir.path,
            start + CACHE + Duration::from_secs(1),
            &HashMap::new(),
        )
        .0;
        assert!(
            third.is_empty(),
            "pasado el TTL, el archivo borrado no está"
        );
    }

    #[test]
    fn a_corrupt_file_is_skipped_with_a_bounded_reason() {
        let dir = TempDir::new("corrupt");
        write(
            &dir,
            "buena",
            &document("buena", "2026-12-01", "- uno", "- a"),
        );
        fs::write(dir.path.join("tasks").join("rota.md"), "no es una tarea").expect("corrupt");
        let mut cache = TaskCache::default();
        let (rows, _, error) = list(&mut cache, &dir.path, Instant::now(), &HashMap::new());
        assert_eq!(rows.len(), 1);
        let error = error.expect("aviso");
        assert!(error.contains("rota"), "{error}");
        assert!(error.chars().count() <= MAX_ERROR_CHARS);
    }
}
