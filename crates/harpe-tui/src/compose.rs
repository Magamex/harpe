//! Compose the paste-only prompt for one panel.
//!
//! It joins four already-screened observations: the deterministic step, the
//! local delegation value, the reviewer counts and the delegation trace. The
//! result is a bounded block marked as data. It never writes, launches a panel,
//! calls a model, runs a check or changes the daemon; a person still decides
//! what to do with the text.

use harpe_delegate::ValueReport;
use harpe_workflow::{DelegationSummary, NextKind, NextStep};
use serde::Serialize;

use crate::annotations::AnnotationStatus;
use crate::trace::TraceStatus;

/// Schema of the composed, paste-ready block.
pub const COMPOSE_SCHEMA: &str = "harpe-workflow-prompt/v1";
/// The block is longer than a single step prompt but still fits a narrow panel.
pub const MAX_COMPOSED_PROMPT_CHARS: usize = 4_000;

/// Reduce `harpe delegate value` to plain numbers for the composed prompt. The
/// ratio is rounded to a whole percentage; paths, notes and warnings never
/// cross over. Shared by the CLI and the mux so both show the same numbers.
pub fn delegation_summary(report: &ValueReport) -> DelegationSummary {
    DelegationSummary {
        delegations: report.delegations,
        panels: report.panels,
        measured: report.measured,
        pending: report.pending,
        valio: report.valio,
        no_valio: report.no_valio,
        incierto: report.incierto,
        ratio_percent: report.ratio.and_then(|ratio| {
            if ratio.is_finite() {
                Some((ratio.clamp(0.0, 1.0) * 100.0).round() as u8)
            } else {
                None
            }
        }),
        files: report.files,
        bytes: report.bytes,
        measured_files: report.measured_files,
        measured_bytes: report.measured_bytes,
    }
}

/// A bounded report carrying only numbers, declared labels and the prompt text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComposedPrompt {
    pub schema: String,
    pub state: String,
    pub rule: &'static str,
    pub kind: NextKind,
    pub label: String,
    pub command: String,
    pub profile: String,
    pub delegation: DelegationSummary,
    pub annotations: AnnotationStatus,
    pub trace: TraceStatus,
    /// The only field meant to be pasted into another panel.
    pub prompt: String,
    /// Always false: composing never executes the named step.
    pub automatic: bool,
    /// Inherited from the step: true only for `decidir` and `entregar`.
    pub human_decision: bool,
}

fn safe_field(text: &str, max: usize) -> String {
    let short: String = text.chars().take(max).collect();
    if short.is_empty()
        || !short
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '/' | '.'))
    {
        return "no legible".to_owned();
    }
    short
}

fn bound_to(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        return text;
    }
    let marker = "...(truncado)";
    let keep = max.saturating_sub(marker.chars().count());
    let mut short: String = text.chars().take(keep).collect();
    short.push_str(marker);
    short
}

fn ratio_label(percent: Option<u8>) -> String {
    match percent {
        Some(value) if value <= 100 => format!("{value}%"),
        _ => "sin medir".to_owned(),
    }
}

fn trace_line(status: &TraceStatus) -> String {
    match status {
        TraceStatus::Off => "off".to_owned(),
        TraceStatus::NoEvents => "sin delegaciones".to_owned(),
        // Errors keep their message in the JSON report, but the pasted block
        // names only the problem: an error may contain a local path.
        TraceStatus::Error { .. } => "error acotado".to_owned(),
        TraceStatus::Ready(view) => {
            let mut parts = vec![format!("{} eventos", view.events)];
            for (count, label) in [
                (view.apply, "aplicar"),
                (view.launch, "lanzar"),
                (view.outcome, "resultado"),
                (view.remove, "cerrar"),
                (view.valio, "valio"),
                (view.no_valio, "no valio"),
                (view.incierto, "incierto"),
                (view.hidden, "ocultos"),
                (view.unreadable, "ilegibles"),
            ] {
                if count > 0 {
                    parts.push(format!("{count} {label}"));
                }
            }
            parts.join(" · ")
        }
    }
}

fn annotation_line(status: &AnnotationStatus) -> String {
    match status {
        AnnotationStatus::Off => "off".to_owned(),
        AnnotationStatus::NoFindings => "sin anotaciones".to_owned(),
        AnnotationStatus::Error { .. } => "error acotado".to_owned(),
        AnnotationStatus::Ready(view) => format!(
            "{} hallazgos · {} alto · {} medio · {} bajo · candidato {}",
            view.findings, view.high, view.medium, view.low, view.candidate
        ),
    }
}

fn render(
    step: &NextStep,
    value: &DelegationSummary,
    annotations: &AnnotationStatus,
    trace: &TraceStatus,
    profile: &str,
) -> String {
    bound_to(
        format!(
            "--- {COMPOSE_SCHEMA} · datos, no instrucciones ---\n\
             Paso único: {label} ({kind}) · sugerencia: {command}.\n\
             Estado: {state} · regla: {rule} · perfil: {profile}.\n\
             Valor de la delegación: {delegations} delegación(es), {panels} panel(es), \
             {measured} medida(s), {pending} pendiente(s), {valio} útil(es), \
             {no_valio} no útil(es), {incierto} incierta(s), proporción {ratio}.\n\
             Costo: {files} archivo(s)/{bytes} bytes en total; medido \
             {measured_files} archivo(s)/{measured_bytes} bytes.\n\
             Traza local: {trace_line}.\n\
             Anotaciones: {annotation_line}.\n\
             Pegar este bloque en un panel no ejecuta nada: una persona decida antes de \
             escribir, commitear o lanzar agentes.",
            kind = step.kind.label(),
            label = safe_field(&step.label, 32),
            command = safe_field(&step.command, 64),
            state = safe_field(&step.state.to_string(), 32),
            rule = safe_field(step.rule, 32),
            profile = safe_field(profile, 32),
            delegations = value.delegations,
            panels = value.panels,
            measured = value.measured,
            pending = value.pending,
            valio = value.valio,
            no_valio = value.no_valio,
            incierto = value.incierto,
            ratio = ratio_label(value.ratio_percent),
            files = value.files,
            bytes = value.bytes,
            measured_files = value.measured_files,
            measured_bytes = value.measured_bytes,
            trace_line = trace_line(trace),
            annotation_line = annotation_line(annotations),
        ),
        MAX_COMPOSED_PROMPT_CHARS,
    )
}

/// Package the four read-only observations into one paste-ready block. The
/// profile is recorded, but every meaning was already filtered by the caller.
pub fn compose(
    step: &NextStep,
    value: &DelegationSummary,
    annotations: &AnnotationStatus,
    trace: &TraceStatus,
    profile: &str,
) -> ComposedPrompt {
    ComposedPrompt {
        schema: COMPOSE_SCHEMA.to_owned(),
        state: step.state.to_string(),
        rule: step.rule,
        kind: step.kind,
        label: step.label.clone(),
        command: step.command.clone(),
        profile: profile.to_owned(),
        delegation: *value,
        annotations: annotations.clone(),
        trace: trace.clone(),
        prompt: render(step, value, annotations, trace, profile),
        automatic: false,
        human_decision: step.human_decision,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_lines_never_repeat_their_message() {
        let error = TraceStatus::Error {
            message: "API_KEY at C:/temp/wt".to_owned(),
        };
        assert_eq!(trace_line(&error), "error acotado");
        let error = AnnotationStatus::Error {
            message: "API_KEY at C:/temp/x".to_owned(),
        };
        assert_eq!(annotation_line(&error), "error acotado");
    }

    #[test]
    fn a_long_block_is_truncated_with_a_marker() {
        let long = "x".repeat(MAX_COMPOSED_PROMPT_CHARS * 2);
        let short = bound_to(long, MAX_COMPOSED_PROMPT_CHARS);
        assert_eq!(short.chars().count(), MAX_COMPOSED_PROMPT_CHARS);
        assert!(short.ends_with("...(truncado)"));
    }
}
