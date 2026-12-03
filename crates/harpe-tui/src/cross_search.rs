//! Search one tab's panels together, grouped by panel and fairly bounded.
//!
//! Matching and wrapping come from [`Emulator::search`]; this module only
//! redistributes the total cap, shortens previews and keeps tab order.

use harpe_emulator::Emulator;
use harpe_emulator::MAX_SEARCH_MATCHES;

pub const MAX_TEXT_CHARS: usize = 80;
pub const PANEL_GONE: &str = "ese panel ya no está";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub panel: usize,
    pub label: String,
    pub line: i32,
    pub column: usize,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub hits: Vec<Hit>,
    pub per_panel: Vec<usize>,
    pub total: usize,
    pub omitted: usize,
}

fn preview(text: &str) -> String {
    if text.chars().count() <= MAX_TEXT_CHARS {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(MAX_TEXT_CHARS - 1).collect();
    short.push('…');
    short
}

/// 1-based line number from the oldest retained line.
pub fn display_line(line: i32, history: usize) -> usize {
    let history = i32::try_from(history).unwrap_or(i32::MAX);
    (line.saturating_add(history).saturating_add(1)).max(1) as usize
}

/// Search `panes` in tab order. Each panel gets at least `max_total / n`
/// hits, the integer remainder goes to the first panels, and a panel that
/// returns fewer donates its unused quota to the next ones up to the cap.
pub fn collect(panes: &[(String, &Emulator)], query: &str, max_total: usize) -> Report {
    let count = panes.len();
    let mut per_panel = vec![0; count];
    if query.is_empty() || count == 0 || max_total == 0 {
        return Report {
            hits: Vec::new(),
            per_panel,
            total: 0,
            omitted: 0,
        };
    }
    let base = max_total / count;
    let extra = max_total % count;
    let mut found = Vec::with_capacity(count);
    for (_, emu) in panes {
        found.push(emu.search(query, MAX_SEARCH_MATCHES));
    }
    let mut quotas: Vec<usize> = found
        .iter()
        .enumerate()
        .map(|(index, matches)| matches.len().min(base + usize::from(index < extra)))
        .collect();
    let used: usize = quotas.iter().sum();
    let mut leftover = max_total.saturating_sub(used);
    if leftover > 0 {
        for (index, matches) in found.iter().enumerate() {
            let spare = matches.len().saturating_sub(quotas[index]);
            let take = spare.min(leftover);
            quotas[index] += take;
            leftover -= take;
            if leftover == 0 {
                break;
            }
        }
    }
    let mut hits = Vec::new();
    let mut omitted = 0usize;
    for (index, matches) in found.into_iter().enumerate() {
        let quota = quotas[index];
        let taken = matches.len().min(quota);
        per_panel[index] = taken;
        omitted += matches.len().saturating_sub(taken);
        for found in matches.into_iter().take(quota) {
            let text = panes[index]
                .1
                .line_text(found.line)
                .map(|line| preview(&line))
                .unwrap_or_default();
            hits.push(Hit {
                panel: index,
                label: panes[index].0.clone(),
                line: found.line,
                column: found.column,
                text,
            });
        }
    }
    Report {
        total: hits.len(),
        hits,
        per_panel,
        omitted,
    }
}

/// Resolve a hit for the mux jump. `available` marks panels that still have a
/// `Pane`; a missing panel reports the same notice without moving focus.
pub fn jump<'a>(
    report: &'a Report,
    cursor: usize,
    available: &[bool],
) -> Result<&'a Hit, &'static str> {
    let hit = report.hits.get(cursor).ok_or(PANEL_GONE)?;
    if available.get(hit.panel).copied().unwrap_or(false) {
        Ok(hit)
    } else {
        Err(PANEL_GONE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emu(lines: &[&str]) -> Emulator {
        let mut emu = Emulator::new(120, 10, 10_000);
        for line in lines {
            emu.process(format!("{line}\r\n").as_bytes()).unwrap();
        }
        emu
    }

    fn panes<'a>(items: &[(&str, &'a Emulator)]) -> Vec<(String, &'a Emulator)> {
        items
            .iter()
            .map(|(label, emu)| ((*label).to_owned(), *emu))
            .collect()
    }

    #[test]
    fn two_emulators_are_grouped_in_tab_order() {
        let first = emu(&["hola", "mundo"]);
        let second = emu(&["otra hola", "nada"]);
        let report = collect(&panes(&[("fan1", &first), ("fan2", &second)]), "hola", 200);
        assert_eq!(report.per_panel, vec![1, 1]);
        assert_eq!(report.total, 2);
        assert_eq!(report.hits[0].label, "fan1");
        assert_eq!(report.hits[1].label, "fan2");
        assert_eq!(report.hits[0].panel, 0);
        assert_eq!(report.hits[1].panel, 1);
    }

    #[test]
    fn matching_is_case_insensitive_and_empty_queries_scan_nothing() {
        let first = emu(&["HOLA"]);
        let panes = panes(&[("fan1", &first)]);
        assert_eq!(collect(&panes, "hola", 200).total, 1);
        assert_eq!(collect(&panes, "HOLA", 200).total, 1);
        let empty = collect(&panes, "", 200);
        assert_eq!(empty.total, 0);
        assert_eq!(empty.per_panel, vec![0]);
        assert_eq!(empty.omitted, 0);
    }

    #[test]
    fn a_chatty_panel_does_not_take_a_quiet_panels_share() {
        let chatty = emu(&["hit"; 300]);
        let quiet = emu(&["hit"; 4]);
        let report = collect(&panes(&[("fan1", &chatty), ("fan2", &quiet)]), "hit", 200);
        assert_eq!(report.per_panel, vec![196, 4]);
        assert_eq!(report.total, 200);
        assert_eq!(report.omitted, 104);
    }

    #[test]
    fn three_hundred_hits_are_capped_at_two_hundred_and_count_the_rest() {
        let first = emu(&["hit"; 100]);
        let second = emu(&["hit"; 100]);
        let third = emu(&["hit"; 100]);
        let report = collect(
            &panes(&[("fan1", &first), ("fan2", &second), ("fan3", &third)]),
            "hit",
            200,
        );
        assert_eq!(report.per_panel, vec![67, 67, 66]);
        assert_eq!(report.total, 200);
        assert_eq!(report.omitted, 100);
    }

    #[test]
    fn previews_are_cut_with_an_ellipsis_and_same_line_hits_stay() {
        let long = format!("{} needle needle {}", "x".repeat(100), "y".repeat(100));
        let first = emu(&[&long]);
        let report = collect(&panes(&[("fan1", &first)]), "needle", 200);
        assert_eq!(report.total, 2);
        assert_eq!(report.hits[0].line, report.hits[1].line);
        assert!(report.hits[0].text.ends_with('…'));
        assert!(report.hits[0].text.chars().count() <= MAX_TEXT_CHARS);
    }

    #[test]
    fn negative_history_lines_keep_the_emulator_line_and_display_one_based() {
        let mut emu = Emulator::new(40, 3, 10_000);
        for index in 0..20 {
            emu.process(format!("line{index}\r\n").as_bytes()).unwrap();
        }
        let report = collect(&panes(&[("fan1", &emu)]), "line0", 200);
        assert_eq!(report.total, 1);
        let hit = &report.hits[0];
        assert!(hit.line < 0, "expected scrollback line, got {}", hit.line);
        let history = emu.snapshot().scrollback.total_lines;
        assert_eq!(display_line(hit.line, history), 1);
    }
}
