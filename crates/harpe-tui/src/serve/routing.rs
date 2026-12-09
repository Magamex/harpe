//! Routing suggestion for the web: the same table as `e`, without endpoints.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use harpe_review::Level;
use serde::Serialize;

use crate::providers::{self, Providers, Status};
use crate::routing::{self, Size};

pub const REFRESH: Duration = Duration::from_secs(5);
pub const CACHE_ENTRIES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderView {
    pub kind: String,
    pub model: String,
    pub class: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub role: String,
    pub provider: Option<ProviderView>,
    pub level: Option<String>,
    pub size: Option<String>,
    /// Task the size came from, when routing knows one: the audit task of a
    /// delegated worktree or the only open task of the project.
    pub task: Option<String>,
    /// Where that task came from (`proyecto` or `delegación`).
    pub source: Option<String>,
    pub same_model: bool,
    pub note: Option<String>,
}

/// Size cache for `size_for_worktree`/`size_from_project`: 5 s, 16 entries.
#[derive(Default)]
pub struct SizeCache {
    entries: HashMap<PathBuf, (Instant, Size)>,
    order: VecDeque<PathBuf>,
}

impl SizeCache {
    pub fn current(&mut self, dir: &Path, worktree: Option<&Path>, now: Instant) -> Size {
        let key = worktree.map_or_else(|| PathBuf::from("<proyecto>"), Path::to_path_buf);
        if let Some((at, size)) = self.entries.get(&key) {
            if now.saturating_duration_since(*at) < REFRESH {
                return size.clone();
            }
        }
        let size = match worktree {
            Some(worktree) => routing::size_for_worktree(dir, worktree),
            None => routing::size_from_project(dir),
        };
        if self
            .entries
            .insert(key.clone(), (now, size.clone()))
            .is_none()
        {
            self.order.push_back(key);
            while self.order.len() > CACHE_ENTRIES {
                if let Some(old) = self.order.pop_front() {
                    self.entries.remove(&old);
                }
            }
        }
        size
    }
}

/// One JSON suggestion. The endpoint never crosses; `provider:null` means the
/// UI says `sin proveedor`.
pub fn view(
    dir: &Path,
    worktree: Option<&Path>,
    level: Option<Level>,
    providers: &Providers,
    panel: &str,
    now: Instant,
    sizes: &mut SizeCache,
) -> View {
    let size = sizes.current(dir, worktree, now);
    let plan = routing::plan(level, size, providers, panel);
    let mut note = None;
    let provider = match &plan.status {
        Status::Declared {
            declaration, class, ..
        } => Some(ProviderView {
            kind: providers::kind_label(&declaration.kind).to_owned(),
            model: declaration.model.clone(),
            class: class.label().to_owned(),
        }),
        Status::Invalid { reason } => {
            note = Some(format!("inválido: {reason}"));
            None
        }
        Status::Undeclared => None,
    };
    let size_text = match &plan.size {
        Size::Known { size, .. } => Some(size.to_string()),
        Size::Unknown { reason } => {
            if note.is_none() {
                note = Some(reason.clone());
            }
            None
        }
    };
    // The link already existed inside `Size::Known`; the page needs it to jump
    // from a task to its session.
    let (task, source) = match &plan.size {
        Size::Known { task, source, .. } => (Some(task.clone()), Some((*source).to_owned())),
        Size::Unknown { .. } => (None, None),
    };
    if plan.same_model {
        note = Some("mismo modelo que el worker".to_owned());
    }
    View {
        role: plan.role.label().to_owned(),
        provider,
        level: level.map(|level| level.label().to_owned()),
        size: size_text,
        task,
        source,
        same_model: plan.same_model,
        note,
    }
}

/// `level` for the routing table from a review view.
pub fn level_of(review: Option<&crate::review::ReviewView>) -> Option<Level> {
    review.map(|view| view.level)
}
