//! Client-side persistence of per-tab layout ratios.
//!
//! Ratios are a client detail: the daemon only knows flat sessions. This file
//! stores one entry per tab that has a valid split, keyed by workspace and tab
//! names. Reading is always safe: a bad file or a single bad entry is ignored
//! so the mux can still start with the live sessions and the saved layout.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout::{LayoutMode, Split};
use crate::workspaces::Workspaces;

/// Declared schema of the on-disk ratios. A different version is rejected
/// instead of guessed at; entries with a bad shape are dropped one by one.
pub const SCHEMA: &str = "harpe-mux-ratios/v1";
pub const FILE_NAME: &str = "mux-ratios.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatiosFile {
    pub schema: String,
    pub tabs: Vec<TabRatios>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabRatios {
    pub workspace: String,
    pub tab: String,
    pub mode: LayoutMode,
    pub widths: Vec<u16>,
    pub heights: Vec<u16>,
}

/// Path of the ratios file under a workflow root.
pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

/// A split is usable only for its own mode, with exactly the slots that mode
/// consumes and no zero weight. `count` is the pane count of the live tab.
pub fn valid(mode: LayoutMode, widths: &[u16], heights: &[u16], count: usize) -> bool {
    if count < 2 || !shape_valid(mode, widths, heights) {
        return false;
    }
    match mode {
        LayoutMode::EvenHorizontal => widths.len() == count,
        LayoutMode::EvenVertical => heights.len() == count,
        LayoutMode::MainHorizontal | LayoutMode::MainVertical => true,
        LayoutMode::Tiled => false,
    }
}

/// Mode-level shape, before a live pane count is known. Used by `load` so a
/// hand-edited entry with the wrong axis, a zero weight or an unusable length
/// is dropped while its siblings survive.
fn shape_valid(mode: LayoutMode, widths: &[u16], heights: &[u16]) -> bool {
    match mode {
        LayoutMode::EvenHorizontal => {
            heights.is_empty() && widths.len() >= 2 && !widths.contains(&0)
        }
        LayoutMode::EvenVertical => {
            widths.is_empty() && heights.len() >= 2 && !heights.contains(&0)
        }
        LayoutMode::MainHorizontal => {
            heights.is_empty() && widths.len() == 2 && !widths.contains(&0)
        }
        LayoutMode::MainVertical => {
            widths.is_empty() && heights.len() == 2 && !heights.contains(&0)
        }
        LayoutMode::Tiled => false,
    }
}

/// Freeze every tab that has a split valid for its own layout and pane count.
/// Tabs without ratios are omitted; with none, the file is written empty.
pub fn capture(tree: &Workspaces) -> RatiosFile {
    let mut tabs = Vec::new();
    for workspace in &tree.workspaces {
        for tab in &workspace.tabs {
            let state = &tab.state;
            let Some(split) = state.split.as_ref() else {
                continue;
            };
            if split.mode != state.layout
                || !valid(split.mode, &split.widths, &split.heights, state.panes.len())
            {
                continue;
            }
            tabs.push(TabRatios {
                workspace: workspace.name.clone(),
                tab: tab.name.clone(),
                mode: state.layout,
                widths: split.widths.clone(),
                heights: split.heights.clone(),
            });
        }
    }
    RatiosFile {
        schema: SCHEMA.to_owned(),
        tabs,
    }
}

/// Read the ratios. A missing file is normal and yields `None`; a present file
/// must declare the current schema. Individual entries that do not deserialize
/// are dropped, so one hand-edited tab cannot discard the rest.
pub fn load(root: &Path) -> Result<Option<RatiosFile>> {
    let target = path(root);
    let raw = match fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("read {}", target.display())),
    };
    let value: Value =
        serde_json::from_str(&raw).with_context(|| format!("parse {}", target.display()))?;
    let Some(object) = value.as_object() else {
        bail!("el archivo de ratios no es un objeto");
    };
    let schema = object
        .get("schema")
        .and_then(Value::as_str)
        .context("el archivo de ratios no declara schema")?;
    if schema != SCHEMA {
        bail!("unsupported mux ratios schema {schema:?}; expected {SCHEMA}");
    }
    let Some(entries) = object.get("tabs").and_then(Value::as_array) else {
        bail!("el archivo de ratios no tiene una lista tabs");
    };
    let tabs = entries
        .iter()
        .filter_map(|entry| serde_json::from_value::<TabRatios>(entry.clone()).ok())
        .filter(|entry| shape_valid(entry.mode, &entry.widths, &entry.heights))
        .collect();
    Ok(Some(RatiosFile {
        schema: SCHEMA.to_owned(),
        tabs,
    }))
}

/// Apply every entry that still matches a live workspace, tab, layout mode and
/// pane count. Names changed since saving leave the entry orphaned and ignored;
/// returns how many tabs received ratios.
pub fn apply(tree: &mut Workspaces, file: &RatiosFile) -> usize {
    let mut applied = 0usize;
    for entry in &file.tabs {
        let Some(workspace) = tree
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.name == entry.workspace)
        else {
            continue;
        };
        let Some(tab) = workspace.tabs.iter_mut().find(|tab| tab.name == entry.tab) else {
            continue;
        };
        if entry.mode != tab.state.layout
            || !valid(
                entry.mode,
                &entry.widths,
                &entry.heights,
                tab.state.panes.len(),
            )
        {
            continue;
        }
        tab.state.split = Some(Split {
            mode: entry.mode,
            widths: entry.widths.clone(),
            heights: entry.heights.clone(),
        });
        applied += 1;
    }
    applied
}

/// Replace the ratios file atomically. The caller applies the guardrail and
/// keeps one backup before calling this.
pub fn write(root: &Path, file: &RatiosFile) -> Result<PathBuf> {
    let target = path(root);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let temporary = root.join(format!(".{FILE_NAME}.harpe-tmp"));
    let text = format!("{}\n", serde_json::to_string_pretty(file)?);
    fs::write(&temporary, &text).with_context(|| format!("write {}", temporary.display()))?;
    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", target.display()));
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_store;
    use crate::workspaces::parse_tab_spec;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("harpe-ratios-{label}-{nanos}"));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn tree() -> Workspaces {
        let mut tree = Workspaces::from_specs(vec![
            parse_tab_spec("repo/tab1:aaa,bbb", 1).expect("spec"),
            parse_tab_spec("repo/tab2:ccc,ddd,eee", 2).expect("spec"),
        ])
        .expect("tree");
        tree.tab_mut().state.layout = LayoutMode::EvenHorizontal;
        tree.tab_mut().state.split = Some(Split {
            mode: LayoutMode::EvenHorizontal,
            widths: vec![3, 1],
            heights: Vec::new(),
        });
        tree.next_tab();
        tree.tab_mut().state.layout = LayoutMode::MainVertical;
        tree.tab_mut().state.split = Some(Split {
            mode: LayoutMode::MainVertical,
            widths: Vec::new(),
            heights: vec![2, 1],
        });
        tree.select_tab(0);
        tree
    }

    #[test]
    fn roundtrip_capture_write_load_apply() {
        let dir = TempDir::new("roundtrip");
        let original = tree();
        let file = capture(&original);
        assert_eq!(file.tabs.len(), 2);
        write(&dir.path, &file).expect("write");
        let loaded = load(&dir.path).expect("load").expect("file");
        assert_eq!(loaded, file);
        let mut restored = tree();
        for workspace in &mut restored.workspaces {
            for tab in &mut workspace.tabs {
                tab.state.split = None;
            }
        }
        assert_eq!(apply(&mut restored, &loaded), 2);
        assert_eq!(restored.tab().state.split, original.tab().state.split);
        assert_eq!(
            restored.workspaces[0].tabs[1].state.split,
            original.workspaces[0].tabs[1].state.split
        );
    }

    #[test]
    fn an_empty_capture_clears_old_ratios() {
        let dir = TempDir::new("empty");
        let mut tree = tree();
        for workspace in &mut tree.workspaces {
            for tab in &mut workspace.tabs {
                tab.state.split = None;
            }
        }
        write(&dir.path, &capture(&tree)).expect("write");
        let loaded = load(&dir.path).expect("load").expect("file");
        assert!(loaded.tabs.is_empty());
        assert_eq!(apply(&mut tree, &loaded), 0);
    }

    #[test]
    fn broken_json_or_schema_is_an_error_without_panicking() {
        let dir = TempDir::new("broken");
        fs::write(path(&dir.path), "{").expect("write");
        assert!(load(&dir.path).is_err());
        fs::write(
            path(&dir.path),
            r#"{"schema":"harpe-mux-ratios/v9","tabs":[]}"#,
        )
        .expect("write");
        assert!(load(&dir.path).is_err());
        fs::write(path(&dir.path), r#"{"schema":"harpe-mux-ratios/v1"}"#).expect("write");
        assert!(load(&dir.path).is_err());
    }

    #[test]
    fn a_bad_entry_is_ignored_and_the_rest_applied() {
        let dir = TempDir::new("partial");
        fs::write(
            path(&dir.path),
            r#"{
                "schema": "harpe-mux-ratios/v1",
                "tabs": [
                    {"workspace":"repo","tab":"tab1","mode":"even-horizontal","widths":[3,1],"heights":[]},
                    {"workspace":"repo","tab":"tab2","mode":"no-existe","widths":[1,1],"heights":[]},
                    {"workspace":"repo","tab":"tab2","mode":"main-vertical","widths":[],"heights":"x"},
                    {"workspace":"repo","tab":"tab2","mode":"main-horizontal","widths":[1],"heights":[]},
                    {"workspace":"repo","tab":"tab2","mode":"even-horizontal","widths":[1,0],"heights":[]},
                    {"workspace":"repo","tab":"tab2","mode":"even-horizontal","widths":[1,1],"heights":[1,1]}
                ]
            }"#,
        )
        .expect("write");
        let loaded = load(&dir.path).expect("load").expect("file");
        assert_eq!(loaded.tabs.len(), 1);
        let mut tree = tree();
        assert_eq!(apply(&mut tree, &loaded), 1);
    }

    #[test]
    fn mismatched_mode_length_tiled_or_zero_weight_do_not_apply() {
        let mut tree = tree();
        tree.select_tab(1);
        let before = tree.tab().state.split.clone();
        let file = RatiosFile {
            schema: SCHEMA.to_owned(),
            tabs: vec![
                TabRatios {
                    workspace: "repo".to_owned(),
                    tab: "tab2".to_owned(),
                    mode: LayoutMode::EvenVertical,
                    widths: Vec::new(),
                    heights: vec![1, 1, 1],
                },
                TabRatios {
                    workspace: "repo".to_owned(),
                    tab: "tab2".to_owned(),
                    mode: LayoutMode::MainVertical,
                    widths: Vec::new(),
                    heights: vec![1, 1, 1],
                },
                TabRatios {
                    workspace: "repo".to_owned(),
                    tab: "tab2".to_owned(),
                    mode: LayoutMode::MainVertical,
                    widths: Vec::new(),
                    heights: vec![0, 1],
                },
                TabRatios {
                    workspace: "repo".to_owned(),
                    tab: "tab2".to_owned(),
                    mode: LayoutMode::Tiled,
                    widths: vec![1, 1, 1],
                    heights: Vec::new(),
                },
            ],
        };
        assert_eq!(apply(&mut tree, &file), 0);
        assert_eq!(tree.tab().state.split, before);
    }

    #[test]
    fn orphaned_names_are_ignored() {
        let mut tree = tree();
        tree.workspaces[0].name = "otro".to_owned();
        tree.workspaces[0].tabs[0].name = "renombrado".to_owned();
        let file = RatiosFile {
            schema: SCHEMA.to_owned(),
            tabs: vec![TabRatios {
                workspace: "repo".to_owned(),
                tab: "tab1".to_owned(),
                mode: LayoutMode::EvenHorizontal,
                widths: vec![3, 1],
                heights: Vec::new(),
            }],
        };
        assert_eq!(apply(&mut tree, &file), 0);
    }

    #[test]
    fn writing_ratios_leaves_the_layout_file_byte_identical() {
        let dir = TempDir::new("layout-bytes");
        let tree = tree();
        layout_store::write(&dir.path, &layout_store::capture(&tree)).expect("layout");
        let layout_path = layout_store::path(&dir.path);
        let before = fs::read(&layout_path).expect("layout bytes");
        write(&dir.path, &capture(&tree)).expect("ratios");
        let after = fs::read(&layout_path).expect("layout bytes");
        assert_eq!(before, after);
    }
}
