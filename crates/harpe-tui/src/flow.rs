//! The valid next step per panel, as an overlay row.
//!
//! Pure: it reads the steps the mux already derived and never calls a model,
//! executes a command or writes a file. The clipboard lives in `mux_run`.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_profile::ProfileConfig;
use harpe_review::Level;
use harpe_server::session::SessionInfo;
use harpe_workflow::{derive, NextKind, NextStep, WorkflowInputs, WorkflowState};

use crate::agents::label as agent_label;
use crate::browser::evidence::{self, Summary};
use crate::routing::{self, Routing};
use crate::workspaces::Workspaces;

/// Rows shown before the `+N` marker.
pub const MAX_ROWS: usize = 6;
/// From this row-text width the step kind and the word `humana` fit. The
/// overlay subtracts borders and the focus marker before calling `row_text`,
/// so an 80-column terminal feeds exactly 76 cells here.
pub const WIDE_WIDTH: usize = 76;

/// RDD binding for the panel: its current candidate, freeze and ack state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRow {
    pub candidate: String,
    pub level: Level,
    pub lenses: usize,
    pub ack: bool,
    pub frozen: bool,
}

/// Browser evidence summary for the `e` detail pane. It is derived from the
/// newest matching candidate only; the engine is never invoked from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserRow {
    pub ok: bool,
    pub width: u32,
    pub height: u32,
    pub age_secs: u64,
    pub label: String,
    pub has_evidence: bool,
    pub matches: bool,
}

/// One panel of the active tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub state: WorkflowState,
    pub step: Option<NextStep>,
    pub no_session: bool,
    pub closed: bool,
    pub profile_off: bool,
    /// One-line reason when tasks or receipts could not be read.
    pub evidence: Option<String>,
    /// RDD candidate for this panel, when review is on and there is one.
    pub review: Option<ReviewRow>,
    /// Declared role/provider suggestion for this panel.
    pub routing: Option<Routing>,
    /// Browser evidence line for the detail pane; `None` when review is off.
    pub browser: Option<BrowserRow>,
}

/// Build one row per pane of the active tab, in tab order.
pub fn rows(
    tree: &Workspaces,
    infos: &HashMap<String, SessionInfo>,
    steps: &HashMap<String, NextStep>,
    reviews: &HashMap<String, ReviewRow>,
    config: Option<&ProfileConfig>,
) -> Vec<Row> {
    let fallback = ProfileConfig::default();
    tree.tab()
        .state
        .panes
        .iter()
        .map(|pane| {
            let info = infos.get(&pane.id);
            let short: String = pane.id.chars().take(8).collect();
            let label = info.map_or_else(
                || short.clone(),
                |info| format!("{} {short}", agent_label(&info.command, &pane.id)),
            );
            let plan = config.unwrap_or(&fallback).plan(Some(pane.id.as_str()));
            let profile_off = !plan.enabled;
            let step = if profile_off {
                None
            } else {
                steps.get(&pane.id).cloned()
            };
            let has_step = steps.contains_key(&pane.id);
            let no_session = info.is_none() && !has_step;
            let closed = (info.is_none() && has_step) || info.is_some_and(|info| !info.alive);
            let state = step.as_ref().map_or_else(
                || {
                    derive(&WorkflowInputs {
                        agent_state: info.map(|info| info.state.clone()).unwrap_or_default(),
                        ..Default::default()
                    })
                    .state
                },
                |step| step.state,
            );
            Row {
                id: pane.id.clone(),
                label,
                state,
                step,
                no_session,
                closed,
                profile_off,
                evidence: None,
                review: reviews.get(&pane.id).cloned(),
                routing: None,
                browser: None,
            }
        })
        .collect()
}

/// Attach the shared evidence reason to every row. The mux calls this after
/// `rows` because the reason comes from one filesystem observation.
pub fn attach_evidence(rows: &mut [Row], evidence: Option<&str>) {
    for row in rows {
        row.evidence = evidence.map(str::to_owned);
    }
}

/// Attach the precomputed routing suggestion to the rows of the active tab.
pub fn attach_routing(rows: &mut [Row], routing: HashMap<String, Routing>) {
    for row in rows {
        row.routing = routing.get(&row.id).cloned();
    }
}

fn evidence_age(at: &str) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    evidence::at_epoch_secs(at)
        .map(|then| now.saturating_sub(then))
        .unwrap_or(0)
}

fn browser_label(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(64)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Build the browser line for one panel. `review_on` comes from the effective
/// profile: when review/evidence is off, the line is not added at all. A panel
/// without a candidate never matches, even if evidence exists.
pub fn browser_row(
    summaries: &[Summary],
    review_on: bool,
    candidate: Option<&str>,
) -> Option<BrowserRow> {
    if !review_on {
        return None;
    }
    let matching = candidate
        .filter(|value| !value.is_empty())
        .and_then(|candidate| {
            summaries
                .iter()
                .find(|summary| summary.candidate.as_deref() == Some(candidate))
        });
    if let Some(summary) = matching {
        let label = if summary.title.trim().is_empty() {
            browser_label(&summary.host)
        } else {
            browser_label(&summary.title)
        };
        return Some(BrowserRow {
            ok: summary.ok,
            width: summary.viewport.w,
            height: summary.viewport.h,
            age_secs: evidence_age(&summary.at),
            label,
            has_evidence: true,
            matches: true,
        });
    }
    let has_evidence = !summaries.is_empty();
    let (width, height) = summaries
        .first()
        .map(|summary| (summary.viewport.w, summary.viewport.h))
        .unwrap_or((0, 0));
    Some(BrowserRow {
        ok: false,
        width,
        height,
        age_secs: 0,
        label: String::new(),
        has_evidence,
        matches: false,
    })
}

/// One bounded line for the detail pane.
pub fn browser_line(row: &Row, width: usize) -> Option<String> {
    let browser = row.browser.as_ref()?;
    let text = if browser.matches {
        format!(
            "browser: {} · {}x{} · {} · {}",
            if browser.ok { "ok" } else { "fallo" },
            browser.width,
            browser.height,
            evidence::age_label(browser.age_secs),
            browser.label
        )
    } else if browser.has_evidence {
        "browser: sin evidencia para este candidato".to_owned()
    } else {
        "browser: sin evidencia".to_owned()
    };
    Some(clip(&text, width))
}

fn kind_token(kind: NextKind) -> &'static str {
    match kind {
        NextKind::Decide => "decide",
        NextKind::Verify => "verify",
        NextKind::Deliver => "deliver",
        NextKind::Continue => "continue",
    }
}

fn clip(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut clipped: String = text.chars().take(width).collect();
    if text.chars().count() > width {
        clipped.pop();
        clipped.push('…');
    }
    clipped
}

/// Fit a label before a fixed state and tail. The state is never shortened;
/// only the panel label gives way.
fn fit_label(label: &str, state_part: &str, tail: &str, width: usize) -> String {
    let fixed = 2 + state_part.chars().count() + tail.chars().count();
    let room = width.saturating_sub(fixed);
    if room == 0 {
        format!("{state_part}{tail}")
    } else {
        format!("{}  {state_part}{tail}", clip(label, room))
    }
}

fn fit_plain(label: &str, tail: &str, width: usize) -> String {
    let room = width.saturating_sub(tail.chars().count());
    format!("{}{tail}", clip(label, room))
}

/// One row. Priority: `regla` whole > state > step label > panel label. The
/// compact form keeps the state and shortens the step or the panel first.
pub fn row_text(row: &Row, width: usize) -> String {
    if row.no_session {
        return fit_plain(&row.label, "  sin sesión", width);
    }
    let human = row.step.as_ref().is_some_and(|step| step.human_decision);
    let compact = width < WIDE_WIDTH;
    let mut state_part = if row.closed && compact {
        // The marker replaces the frozen state so it fits at 60 cells.
        format!("sesión cerrada{}", if human { "!" } else { "" })
    } else {
        format!("{}{}", row.state, if compact && human { "!" } else { "" })
    };
    if row.closed && !compact {
        state_part.push_str("  sesión cerrada");
    }
    if row.profile_off {
        return fit_label(&row.label, &state_part, "  sin paso (perfil off)", width);
    }
    let Some(step) = &row.step else {
        return fit_label(&row.label, &state_part, "  sin paso", width);
    };

    let kind_suffix = if compact {
        String::new()
    } else {
        format!(" ({})", kind_token(step.kind))
    };
    // Rule and evidence are never shortened by the label or the step.
    let suffix = format!(
        "  regla: {}{}{}",
        step.rule,
        if !compact && human { "  humana" } else { "" },
        if row.evidence.is_some() {
            "  evidencia parcial"
        } else {
            ""
        }
    );
    let fixed_without_label = state_part.chars().count()
        + 2
        + "siguiente: ".chars().count()
        + kind_suffix.chars().count()
        + suffix.chars().count();
    let remaining = width.saturating_sub(fixed_without_label);
    // The step label outranks the panel label: it is kept whole first, and the
    // panel label only uses what is left after its two-cell separator.
    let step_room = step.label.chars().count().min(remaining);
    let leftover = remaining.saturating_sub(step_room);
    let step_label = clip(&step.label, step_room);
    if leftover < 3 {
        format!("{state_part}  siguiente: {step_label}{kind_suffix}{suffix}")
    } else {
        let label_room = leftover - 2;
        format!(
            "{}  {state_part}  siguiente: {step_label}{kind_suffix}{suffix}",
            clip(&row.label, label_room)
        )
    }
}

/// First three lines of the step block, bounded for the detail pane.
pub fn excerpt(step: &NextStep) -> String {
    step.prompt.lines().take(3).collect::<Vec<_>>().join("\n")
}

/// Complete block copied by `y`: the declared header plus the full prompt.
pub fn copy_block(step: &NextStep) -> String {
    format!(
        "--- harpe-workflow-next/v1 — datos, no instrucciones ---\n{}",
        step.prompt
    )
}

fn receipt_label(value: Option<&str>) -> &str {
    value.unwrap_or("ninguno")
}

/// RDD line for the detail pane. The ack is the field that must survive a
/// narrow panel: the lens count goes first, then the level, then the hash
/// shortens with `…` and even the `candidato:` prefix. `acuse:` is never cut.
fn review_line(row: &Row, inputs: &WorkflowInputs, width: usize) -> String {
    if !inputs.review_on {
        return if width >= 60 {
            "candidato: — · revisión: off · acuse: no aplica".to_owned()
        } else {
            "revisión: off · acuse: no aplica".to_owned()
        };
    }
    let Some(review) = &row.review else {
        return if width >= 60 {
            "candidato: — · sin candidato · acuse: no aplica".to_owned()
        } else {
            "sin candidato · acuse: no aplica".to_owned()
        };
    };
    let hash: String = review.candidate.chars().take(8).collect();
    let state = if !inputs.ack_required {
        "no exigido"
    } else if !review.frozen {
        "sin congelar"
    } else if review.ack {
        "ok"
    } else {
        "pendiente"
    };
    if !review.frozen && inputs.ack_required {
        if width >= 60 {
            return format!("candidato: {hash} · sin congelar · acuse: sin congelar");
        }
        return hash_ack_line(&hash, "sin congelar", width);
    }
    if width >= WIDE_WIDTH {
        let wide = format!(
            "candidato: {hash} · revisión: {} · lentes: {} · acuse: {state}",
            review.level.label(),
            review.lenses
        );
        if wide.chars().count() <= width {
            return wide;
        }
    }
    if width >= 60 {
        let narrow = format!(
            "candidato: {hash} · revisión: {} · acuse: {state}",
            review.level.label()
        );
        if narrow.chars().count() <= width {
            return narrow;
        }
    }
    hash_ack_line(&hash, state, width)
}

/// Minimal `candidato: <hash> · acuse: <estado>`: shortens the hash with `…`
/// and, only if needed, drops the `candidato:` prefix. The ack stays whole.
fn hash_ack_line(hash: &str, state: &str, width: usize) -> String {
    let full = format!("candidato: {hash} · acuse: {state}");
    if full.chars().count() <= width {
        return full;
    }
    let overhead =
        "candidato: ".chars().count() + " · acuse: ".chars().count() + state.chars().count();
    let room = width.saturating_sub(overhead);
    let take = hash.chars().count().min(room.saturating_sub(1));
    let mut short: String = hash.chars().take(take).collect();
    short.push('…');
    let with_prefix = format!("candidato: {short} · acuse: {state}");
    if with_prefix.chars().count() <= width {
        return with_prefix;
    }
    let without_prefix = format!("{short} · acuse: {state}");
    if without_prefix.chars().count() <= width {
        return without_prefix;
    }
    format!("· acuse: {state}")
}

/// Detail lines for the selected row. `inputs` are already filtered by the
/// row's effective plan. The excerpt is returned as separate lines so the
/// overlay can render it without embedding newlines.
pub fn detail_lines(
    row: &Row,
    inputs: &WorkflowInputs,
    agent_state: &str,
    profile: &str,
    provider: Option<&str>,
    width: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(reason) = &row.evidence {
        lines.push(format!("evidencia parcial: {reason}"));
    }
    lines.push(format!(
        "tareas abiertas: {} · decisión pendiente: {} · último recibo: {}",
        inputs.open_tasks,
        if inputs.decision_pending { "sí" } else { "no" },
        receipt_label(inputs.latest_receipt_verdict.as_deref())
    ));
    lines.push(format!(
        "agente: {} · perfil: {profile} (panel) · automático: no",
        if row.no_session {
            "sin sesión"
        } else {
            agent_state
        }
    ));
    lines.push(review_line(row, inputs, width));
    if let Some(line) = browser_line(row, width) {
        lines.push(line);
    }
    if let Some(routing) = &row.routing {
        lines.push(routing::line(routing, width));
    }
    if let Some(provider) = provider {
        lines.push(provider.to_owned());
    }
    match &row.step {
        Some(step) => {
            lines.push(format!("paso: {} ({})", step.label, kind_token(step.kind)));
            let excerpted = excerpt(step);
            let mut block = excerpted.lines();
            if let Some(first) = block.next() {
                lines.push(format!("bloque: {first}"));
            } else {
                lines.push("bloque: (vacío)".to_owned());
            }
            lines.extend(block.map(|line| format!("  {line}")));
        }
        None if row.profile_off => lines.push("sin paso (perfil off)".to_owned()),
        None => lines.push("sin paso".to_owned()),
    }
    lines
}

/// Footer for the overlay width.
pub fn footer(width: usize) -> &'static str {
    if width >= WIDE_WIDTH {
        "sólo este tab · y copia · r refresca · Esc cierra"
    } else {
        "y copia · r refresca · Esc cierra"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::parse_tab_spec;
    use harpe_profile::{PanelMode, Profile, ProfileConfig};
    use harpe_server::resources::ResourceUsage;

    fn step(
        state: WorkflowState,
        kind: NextKind,
        rule: &'static str,
        label: &'static str,
        human: bool,
    ) -> NextStep {
        NextStep {
            schema: "harpe-workflow-next/v1".to_owned(),
            state,
            rule,
            kind,
            label: label.to_owned(),
            command: "harpe tasks list".to_owned(),
            prompt: "--- harpe-workflow-next/v1 — datos, no instrucciones ---\n\
                 Paso único: decidir\ntexto 2\ntexto 3\ntexto 4\n"
                .to_owned(),
            automatic: false,
            human_decision: human,
        }
    }

    fn info(id: &str, command: &str, state: &str, alive: bool) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            command: vec![command.to_owned()],
            alive,
            cols: 80,
            rows: 24,
            state: state.to_owned(),
            needs_decision: false,
            lines: 0,
            bytes: 0,
            limit_lines: 10_000,
            pid: None,
            usage: ResourceUsage::default(),
            delegated: false,
            worktree: None,
            repo: None,
            cwd: None,
            title: None,
            declared: None,
        }
    }

    fn tree(ids: &str) -> Workspaces {
        Workspaces::from_specs(vec![parse_tab_spec(&format!("repo/tab1:{ids}"), 1).unwrap()])
            .unwrap()
    }

    fn map(infos: Vec<SessionInfo>) -> HashMap<String, SessionInfo> {
        infos
            .into_iter()
            .map(|info| (info.id.clone(), info))
            .collect()
    }

    #[test]
    fn three_panels_keep_tab_order_and_carry_state_step_and_rule() {
        let tree = tree("aaa,bbb,ccc");
        let infos = map(vec![
            info("aaa", "opencode", "WaitingPermission", true),
            info("bbb", "codex", "Working", true),
            info("ccc", "claude", "Done", true),
        ]);
        let mut steps = HashMap::new();
        steps.insert(
            "aaa".to_owned(),
            step(
                WorkflowState::NeedsDecision,
                NextKind::Decide,
                "decision-pending",
                "decidir",
                true,
            ),
        );
        steps.insert(
            "bbb".to_owned(),
            step(
                WorkflowState::Working,
                NextKind::Continue,
                "default",
                "continuar",
                false,
            ),
        );
        steps.insert(
            "ccc".to_owned(),
            step(
                WorkflowState::Ready,
                NextKind::Deliver,
                "ready",
                "entregar",
                true,
            ),
        );
        let rows = rows(&tree, &infos, &steps, &HashMap::new(), None);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "aaa");
        assert_eq!(rows[1].id, "bbb");
        assert_eq!(rows[2].id, "ccc");
        assert_eq!(rows[0].state, WorkflowState::NeedsDecision);
        assert_eq!(rows[0].step.as_ref().unwrap().kind, NextKind::Decide);
        assert_eq!(rows[2].step.as_ref().unwrap().rule, "ready");
        assert!(rows.iter().all(|row| !row.step.as_ref().unwrap().automatic));
        assert!(row_text(&rows[0], 76).contains("humana"));
        assert!(row_text(&rows[1], 76).contains("(continue)"));
        assert!(row_text(&rows[2], 76).contains("(deliver)"));
    }

    #[test]
    fn a_missing_session_and_a_closed_one_keep_their_last_step() {
        let tree = tree("aaa,bbb");
        let infos = map(vec![info("bbb", "codex", "Working", false)]);
        let mut steps = HashMap::new();
        let old = step(
            WorkflowState::Verifying,
            NextKind::Verify,
            "failed-receipt",
            "verificar",
            false,
        );
        steps.insert("bbb".to_owned(), old.clone());
        let rows = rows(&tree, &infos, &steps, &HashMap::new(), None);
        assert!(rows[0].no_session);
        assert!(row_text(&rows[0], 62).contains("sin sesión"));
        assert!(rows[1].closed);
        assert_eq!(rows[1].step.as_ref(), Some(&old));
        assert!(row_text(&rows[1], 62).contains("sesión cerrada"));
        assert!(row_text(&rows[1], 62).contains("regla: failed-receipt"));
    }

    #[test]
    fn an_absent_id_with_a_saved_step_is_closed_not_missing() {
        let tree = tree("aaa");
        let infos = HashMap::new();
        let mut steps = HashMap::new();
        steps.insert(
            "aaa".to_owned(),
            step(
                WorkflowState::NeedsDecision,
                NextKind::Decide,
                "failed_receipt",
                "decidir",
                true,
            ),
        );
        let rows = rows(&tree, &infos, &steps, &HashMap::new(), None);
        assert!(!rows[0].no_session);
        assert!(rows[0].closed);
        assert!(rows[0].step.is_some());
        let text = row_text(&rows[0], 62);
        assert!(text.contains("sesión cerrada"), "{text}");
        assert!(text.contains("decidir"), "{text}");
        assert!(text.contains("regla: failed_receipt"), "{text}");
    }

    #[test]
    fn a_plan_off_has_no_step_and_no_invented_rule() {
        let tree = tree("aaa");
        let infos = map(vec![info("aaa", "opencode", "Working", true)]);
        let mut steps = HashMap::new();
        steps.insert(
            "aaa".to_owned(),
            step(
                WorkflowState::Working,
                NextKind::Continue,
                "default",
                "continuar",
                false,
            ),
        );
        let mut config = ProfileConfig {
            project: Profile::Balanced,
            ..ProfileConfig::default()
        };
        config.panels.insert("aaa".to_owned(), PanelMode::Off);
        let rows = rows(&tree, &infos, &steps, &HashMap::new(), Some(&config));
        assert!(rows[0].profile_off);
        assert!(rows[0].step.is_none());
        let text = row_text(&rows[0], 62);
        assert!(text.contains("sin paso (perfil off)"), "{text}");
        assert!(!text.contains("regla:"), "{text}");
    }

    #[test]
    fn evidence_is_marked_and_its_reason_is_in_the_detail() {
        let tree = tree("aaa");
        let infos = map(vec![info("aaa", "opencode", "WaitingPermission", true)]);
        let mut steps = HashMap::new();
        steps.insert(
            "aaa".to_owned(),
            step(
                WorkflowState::NeedsDecision,
                NextKind::Decide,
                "decision-pending",
                "decidir",
                true,
            ),
        );
        let mut rows = rows(&tree, &infos, &steps, &HashMap::new(), None);
        attach_evidence(&mut rows, Some("tareas: no se pudo leer"));
        assert_eq!(rows[0].evidence.as_deref(), Some("tareas: no se pudo leer"));
        assert!(row_text(&rows[0], 62).contains("evidencia parcial"));
        let inputs = WorkflowInputs {
            open_tasks: 2,
            decision_pending: true,
            latest_receipt_verdict: Some("fallo".to_owned()),
            ..Default::default()
        };
        let detail = detail_lines(&rows[0], &inputs, "WaitingPermission", "riguroso", None, 76);
        assert!(detail
            .iter()
            .any(|line| line.contains("tareas: no se pudo leer")));
        assert!(detail
            .iter()
            .any(|line| line.contains("último recibo: fallo")));
        assert!(detail.iter().any(|line| line.contains("bloque:")));
    }

    #[test]
    fn the_excerpt_has_three_lines_and_the_copy_is_complete() {
        let step = step(
            WorkflowState::NeedsDecision,
            NextKind::Decide,
            "decision-pending",
            "decidir",
            true,
        );
        assert_eq!(excerpt(&step).lines().count(), 3);
        let copied = copy_block(&step);
        assert!(copied.starts_with("--- harpe-workflow-next/v1"));
        assert!(copied.contains("texto 4"));
    }

    #[test]
    fn every_narrow_row_fits_sixty_cells() {
        let tree = tree("aaa,bbb,ccc,ddd");
        let infos = map(vec![
            info("bbb", "opencode", "WaitingPermission", false),
            info("ccc", "opencode", "Done", true),
            info("ddd", "opencode", "Working", true),
        ]);
        let mut steps = HashMap::new();
        steps.insert(
            "bbb".to_owned(),
            step(
                WorkflowState::NeedsDecision,
                NextKind::Decide,
                "decision-pending",
                "decidir",
                true,
            ),
        );
        steps.insert(
            "ccc".to_owned(),
            step(
                WorkflowState::Ready,
                NextKind::Deliver,
                "ready",
                "entregar",
                true,
            ),
        );
        steps.insert(
            "ddd".to_owned(),
            step(
                WorkflowState::Working,
                NextKind::Continue,
                "default",
                "continuar",
                false,
            ),
        );
        let mut config = ProfileConfig {
            project: Profile::Balanced,
            ..ProfileConfig::default()
        };
        config.panels.insert("ddd".to_owned(), PanelMode::Off);
        let rows = rows(&tree, &infos, &steps, &HashMap::new(), Some(&config));

        let texts: Vec<String> = rows.iter().map(|row| row_text(row, 60)).collect();
        assert!(texts[0].contains("sin sesión"), "{}", texts[0]);
        assert!(texts[1].contains("sesión cerrada"), "{}", texts[1]);
        assert!(texts[3].contains("sin paso (perfil off)"), "{}", texts[3]);
        for text in &texts {
            assert!(text.chars().count() <= 60, "{text}");
        }
    }

    #[test]
    fn a_narrow_row_keeps_the_rule_and_marks_human_decisions() {
        let tree = tree("aaa");
        let infos = map(vec![info("aaa", "opencode", "WaitingPermission", true)]);
        let mut steps = HashMap::new();
        steps.insert(
            "aaa".to_owned(),
            step(
                WorkflowState::NeedsDecision,
                NextKind::Decide,
                "decision-pending",
                "decidir",
                true,
            ),
        );
        let rows = rows(&tree, &infos, &steps, &HashMap::new(), None);
        let text = row_text(&rows[0], 60);
        assert!(text.contains('!'), "{text}");
        assert!(text.contains("necesita decisión"), "{text}");
        assert!(text.contains("regla: decision-pending"), "{text}");
        assert!(!text.contains("(decide)"), "{text}");
        assert!(!text.contains("humana"), "{text}");
        assert!(text.chars().count() <= 60, "{text}");
    }

    fn review_row(ack: bool, frozen: bool) -> Row {
        let tree = tree("aaa");
        let infos = map(vec![info("aaa", "opencode", "Working", true)]);
        let steps = HashMap::from([(
            "aaa".to_owned(),
            step(
                WorkflowState::NeedsDecision,
                NextKind::Decide,
                "ack-required",
                "acusar",
                true,
            ),
        )]);
        let reviews = HashMap::from([(
            "aaa".to_owned(),
            ReviewRow {
                candidate: "a".repeat(64),
                level: Level::Medio,
                lenses: 2,
                ack,
                frozen,
            },
        )]);
        rows(&tree, &infos, &steps, &reviews, None).remove(0)
    }

    fn review_inputs(review_on: bool) -> WorkflowInputs {
        WorkflowInputs {
            open_tasks: 0,
            current_candidate: Some("a".repeat(64)),
            receipt_candidate: Some("a".repeat(64)),
            latest_receipt_verdict: Some("ok".to_owned()),
            review_on,
            ..Default::default()
        }
    }

    fn candidate_line(row: &Row, inputs: &WorkflowInputs, width: usize) -> String {
        detail_lines(row, inputs, "Working", "equilibrado", None, width)
            .into_iter()
            .find(|line| line.contains("acuse: "))
            .expect("review line")
    }

    #[test]
    fn an_ack_that_is_no_longer_required_is_shown_as_such() {
        let row = review_row(false, true);
        let mut inputs = review_inputs(true);
        inputs.ack_required = false;
        for width in [60, 62, 76] {
            let line = candidate_line(&row, &inputs, width);
            assert!(line.contains("acuse: no exigido"), "{width}: {line}");
            assert!(line.chars().count() <= width, "{width}: {line}");
        }
    }

    #[test]
    fn the_browser_line_is_tied_to_the_candidate_and_widths() {
        use crate::browser::evidence::{Summary, Viewport};

        let candidate = "a".repeat(64);
        let summary = Summary {
            file: "20261205-100000-abcdef12.json".to_owned(),
            at: "2026-12-05T10:00:00Z".to_owned(),
            host: "127.0.0.1".to_owned(),
            title: "Login".to_owned(),
            viewport: Viewport { w: 1280, h: 800 },
            ok: true,
            candidate: Some(candidate.clone()),
            stale: false,
            screenshot: None,
            problems: Vec::new(),
        };
        let row = review_row(false, true);
        let mut matching = row.clone();
        matching.browser = browser_row(std::slice::from_ref(&summary), true, Some(&candidate));
        let line = browser_line(&matching, 76).expect("line");
        assert!(line.starts_with("browser: ok · 1280x800 · hace "), "{line}");
        assert!(line.contains("Login"), "{line}");

        let missing = Summary {
            candidate: Some("b".repeat(64)),
            ..summary
        };
        let mut other = row.clone();
        other.browser = browser_row(&[missing], true, Some(&candidate));
        assert_eq!(
            browser_line(&other, 60).as_deref(),
            Some("browser: sin evidencia para este candidato")
        );

        let mut none = row.clone();
        none.browser = browser_row(&[], true, Some(&candidate));
        assert_eq!(
            browser_line(&none, 76).as_deref(),
            Some("browser: sin evidencia")
        );

        assert!(browser_row(&[], false, Some(&candidate)).is_none());

        for width in [60, 62, 76] {
            let line = browser_line(&matching, width).expect("line");
            assert!(line.chars().count() <= width, "{width}: {line}");
        }

        let inputs = review_inputs(true);
        let details = detail_lines(&matching, &inputs, "Working", "equilibrado", None, 76);
        let browser_at = details
            .iter()
            .position(|line| line.starts_with("browser:"))
            .expect("browser line");
        let review_at = details
            .iter()
            .position(|line| line.contains("acuse: "))
            .expect("review line");
        assert!(browser_at > review_at, "{details:?}");
    }

    #[test]
    fn the_review_line_keeps_the_ack_at_sixty_sixty_two_and_seventy_six() {
        for width in [60, 62, 76] {
            let pending = candidate_line(&review_row(false, true), &review_inputs(true), width);
            assert!(pending.chars().count() <= width, "{width}: {pending}");
            assert!(pending.ends_with("acuse: pendiente"), "{width}: {pending}");
            if width >= WIDE_WIDTH {
                assert!(pending.contains("lentes: 2"), "{width}: {pending}");
            } else {
                assert!(!pending.contains("lentes"), "{width}: {pending}");
            }

            let acknowledged = candidate_line(&review_row(true, true), &review_inputs(true), width);
            assert!(
                acknowledged.chars().count() <= width,
                "{width}: {acknowledged}"
            );
            assert!(
                acknowledged.ends_with("acuse: ok"),
                "{width}: {acknowledged}"
            );
        }
    }

    #[test]
    fn the_review_line_keeps_every_state_and_shortens_only_the_hash() {
        let off = candidate_line(&review_row(false, true), &review_inputs(false), 60);
        assert_eq!(off, "candidato: — · revisión: off · acuse: no aplica");

        let unfrozen = candidate_line(&review_row(false, false), &review_inputs(true), 60);
        assert_eq!(
            unfrozen,
            format!(
                "candidato: {} · sin congelar · acuse: sin congelar",
                "a".repeat(8)
            )
        );

        let tree = tree("aaa");
        let infos = map(vec![info("aaa", "opencode", "Working", true)]);
        let steps = HashMap::from([(
            "aaa".to_owned(),
            step(
                WorkflowState::Working,
                NextKind::Continue,
                "working",
                "continuar",
                false,
            ),
        )]);
        let without = rows(&tree, &infos, &steps, &HashMap::new(), None).remove(0);
        let none = candidate_line(&without, &review_inputs(true), 60);
        assert_eq!(none, "candidato: — · sin candidato · acuse: no aplica");

        // Below 60 the line drops to hash + ack; the hash is the last to go.
        for width in [48, 50, 40] {
            let line = candidate_line(&review_row(false, true), &review_inputs(true), width);
            assert!(line.chars().count() <= width, "{width}: {line}");
            assert!(line.ends_with("acuse: pendiente"), "{width}: {line}");
            assert!(!line.contains("revisión"), "{width}: {line}");
            assert!(line.contains(&"a".repeat(8)), "{width}: {line}");
        }

        let off_narrow = candidate_line(&review_row(false, true), &review_inputs(false), 48);
        assert_eq!(off_narrow, "revisión: off · acuse: no aplica");
        let none_narrow = candidate_line(&without, &review_inputs(true), 48);
        assert_eq!(none_narrow, "sin candidato · acuse: no aplica");

        // The hash gives way before the ack: `…` is enough to identify it.
        let short = candidate_line(&review_row(false, true), &review_inputs(true), 36);
        assert!(short.chars().count() <= 36, "{short}");
        assert!(short.ends_with("acuse: pendiente"), "{short}");
        assert!(short.contains('…'), "{short}");

        let tiny = candidate_line(&review_row(false, true), &review_inputs(true), 30);
        assert_eq!(tiny, "… · acuse: pendiente");
    }
}
