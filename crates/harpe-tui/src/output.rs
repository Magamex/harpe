//! On-demand filter for a panel's scrollback.
//!
//! Read-only: it never changes the emulator or the live PTY stream. The window
//! is bounded by lines and bytes, and the filter only removes noise (blank
//! runs, consecutive duplicates, trailing spaces) and clips long lines.

use std::fs;
use std::path::{Path, PathBuf};

use harpe_emulator::Emulator;

pub const NO_SESSION: &str = "(sin sesión)";
pub const SECRETS: &str = "la salida puede contener secretos";
pub const LOG_WARNING: &str = "log crudo, puede contener secretos";
pub const MAX_WINDOW_LINES: usize = 2_000;
pub const MAX_WINDOW_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub lines: Vec<String>,
    /// Grid index of the first retained line (negative for history).
    pub first: i32,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub max_cols: usize,
    pub blanks: bool,
    pub dedupe: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_cols: 60,
            blanks: true,
            dedupe: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub lines_in: usize,
    pub lines_out: usize,
    pub blanks_omitted: usize,
    pub dupes_merged: usize,
    pub long_cut: usize,
    pub bytes_in: usize,
    pub bytes_out: usize,
}

fn window_bytes(lines: &[(i32, String)]) -> usize {
    let text: usize = lines.iter().map(|(_, line)| line.len()).sum();
    text + lines.len().saturating_sub(1)
}

fn truncate_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Last bounded window of emulator lines, including the visible rows. Empty
/// rows at the bottom are padding and are dropped; interior blanks stay.
pub fn tail(
    emu: &Emulator,
    rows: u16,
    total_scrollback: usize,
    max_lines: usize,
    max_bytes: usize,
) -> Window {
    if rows == 0 || max_lines == 0 {
        return Window {
            lines: Vec::new(),
            first: 0,
            truncated: rows > 0 && total_scrollback > 0,
        };
    }
    let last = i32::from(rows) - 1;
    let earliest = -(i32::try_from(total_scrollback).unwrap_or(i32::MAX));
    // Leave room for the visible blank rows before applying the line cap.
    let wanted = max_lines.saturating_add(usize::from(rows));
    let start = (last - i32::try_from(wanted).unwrap_or(i32::MAX) + 1).max(earliest);
    let mut lines: Vec<(i32, String)> = (start..=last)
        .filter_map(|line| emu.line_text(line).map(|text| (line, text)))
        .collect();
    while lines.last().is_some_and(|(_, line)| line.trim().is_empty()) {
        lines.pop();
    }
    let mut truncated = start > earliest;
    while lines.len() > max_lines {
        lines.remove(0);
        truncated = true;
    }
    while lines.len() > 1 && window_bytes(&lines) > max_bytes {
        lines.remove(0);
        truncated = true;
    }
    if let Some((line, text)) = lines.first_mut() {
        if window_bytes(std::slice::from_ref(&(*line, text.clone()))) > max_bytes {
            *text = truncate_bytes(text, max_bytes);
            truncated = true;
        }
    }
    Window {
        first: lines.first().map(|(line, _)| *line).unwrap_or(0),
        truncated,
        lines: lines.into_iter().map(|(_, line)| line).collect(),
    }
}

fn collapse_whitespace(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut space = false;
    for ch in line.chars() {
        if ch == ' ' || ch == '\t' {
            if !out.is_empty() {
                space = true;
            }
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn cut(line: &str, max_cols: usize) -> (String, bool) {
    let count = line.chars().count();
    if count <= max_cols {
        return (line.to_owned(), false);
    }
    if max_cols == 0 {
        return (String::new(), true);
    }
    let mut short: String = line.chars().take(max_cols - 1).collect();
    short.push('…');
    (short, true)
}

/// Filter plain text line by line. No ANSI, regex or progress heuristics.
pub fn filter(text: &str, options: &Options) -> (String, Stats) {
    let input: Vec<&str> = text.lines().collect();
    let mut stats = Stats {
        lines_in: input.len(),
        bytes_in: text.len(),
        ..Stats::default()
    };
    let mut groups: Vec<(String, usize)> = Vec::new();
    for raw in input {
        let line = collapse_whitespace(raw.trim_end_matches([' ', '\t', '\r']));
        if line.is_empty() {
            if options.blanks && groups.last().is_some_and(|(text, _)| text.is_empty()) {
                stats.blanks_omitted += 1;
            } else {
                groups.push((String::new(), 1));
            }
            continue;
        }
        if options.dedupe {
            if let Some((last, count)) = groups.last_mut() {
                if *last == line {
                    *count += 1;
                    stats.dupes_merged += 1;
                    continue;
                }
            }
        }
        groups.push((line, 1));
    }
    let mut out: Vec<String> = Vec::with_capacity(groups.len());
    for (line, count) in groups {
        let with_count = if count > 1 {
            format!("{line} [x{count}]")
        } else {
            line
        };
        let (short, cut) = cut(&with_count, options.max_cols);
        if cut {
            stats.long_cut += 1;
        }
        out.push(short);
    }
    let text = out.join("\n");
    stats.lines_out = out.len();
    stats.bytes_out = text.len();
    (text, stats)
}

/// Full text copied by `y`, independent of the visible viewport.
pub fn copy_text(filtered_mode: bool, window: &Window, filtered: &str) -> String {
    if filtered_mode {
        filtered.to_owned()
    } else {
        window.lines.join("\n")
    }
}

pub fn copy_notice(filtered_mode: bool) -> &'static str {
    if filtered_mode {
        "copiado: filtrado"
    } else {
        "copiado: crudo"
    }
}

/// Indices of raw window lines that contain `query`, literal and
/// case-insensitive. An empty query has no matches.
pub fn find_matches(lines: &[String], query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle = query.to_lowercase();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect()
}

fn thousands(value: usize) -> String {
    crate::message::format_count(value)
}

/// Exact footer for the current mode.
pub fn stats_line(filtered_mode: bool, stats: &Stats, raw_lines: usize) -> String {
    if filtered_mode {
        format!(
            "filtrado · {}/{} · {} dup · {} blancos · {} recorte",
            thousands(stats.lines_out),
            thousands(stats.lines_in),
            stats.dupes_merged,
            stats.blanks_omitted,
            stats.long_cut
        )
    } else {
        format!("crudo · {} líneas", thousands(raw_lines))
    }
}

/// Write the raw window with one guard backup and a temporary file + rename.
/// No id means no write at all.
pub fn write_raw_log(
    repo: &Path,
    profile_dir: &Path,
    id: Option<&str>,
    window: &Window,
) -> Result<Option<PathBuf>, String> {
    let Some(id) = id else {
        return Ok(None);
    };
    let dir = profile_dir.join("logs");
    let id8: String = id.chars().take(8).collect();
    let target = dir.join(format!("{id8}.log"));
    harpe_guard::require_safe(repo, &target, false).map_err(|error| error.to_string())?;
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let _ = harpe_guard::backup(&target).map_err(|error| error.to_string())?;
    let temporary = target.with_file_name(format!(".{id8}.harpe-log-tmp"));
    fs::write(&temporary, window.lines.join("\n")).map_err(|error| error.to_string())?;
    fs::rename(&temporary, &target).map_err(|error| error.to_string())?;
    Ok(Some(target))
}

pub fn log_notice(path: &Path, window: &Window) -> String {
    let bytes = window
        .lines
        .iter()
        .map(String::len)
        .sum::<usize>()
        .saturating_add(window.lines.len().saturating_sub(1));
    format!(
        "log crudo: {} ({} líneas, {:.1} KB)",
        path.display(),
        window.lines.len(),
        bytes as f64 / 1024.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_runs_collapse_to_one_and_count_the_rest() {
        let (text, stats) = filter("uno\n\n\n\ndos", &Options::default());
        assert_eq!(text, "uno\n\ndos");
        assert_eq!(stats.blanks_omitted, 2);
        assert_eq!(stats.lines_in, 5);
        assert_eq!(stats.lines_out, 3);
    }

    #[test]
    fn consecutive_duplicates_merge_but_far_ones_stay() {
        let (text, stats) = filter("a\na\na\nb", &Options::default());
        assert_eq!(text, "a [x3]\nb");
        assert_eq!(stats.dupes_merged, 2);
        let (text, stats) = filter("a\nb\na", &Options::default());
        assert_eq!(text, "a\nb\na");
        assert_eq!(stats.dupes_merged, 0);
    }

    #[test]
    fn a_long_line_is_cut_to_max_cols_and_counted() {
        let options = Options {
            max_cols: 60,
            ..Options::default()
        };
        let long = "x".repeat(300);
        let (text, stats) = filter(&long, &options);
        assert_eq!(text.chars().count(), 60);
        assert!(text.ends_with('…'));
        assert_eq!(stats.long_cut, 1);
    }

    #[test]
    fn everything_off_matches_except_trailing_spaces() {
        let options = Options {
            max_cols: usize::MAX,
            blanks: false,
            dedupe: false,
        };
        let (text, stats) = filter("uno   \n\n\ndos", &options);
        assert_eq!(text, "uno\n\n\ndos");
        assert_eq!(stats.dupes_merged, 0);
        assert_eq!(stats.blanks_omitted, 0);
        assert_eq!(stats.long_cut, 0);
    }

    #[test]
    fn stats_equation_and_bytes_are_exact() {
        let input = "uno\n\nuno\nuno\nlargo   ";
        let options = Options {
            max_cols: 4,
            ..Options::default()
        };
        let (text, stats) = filter(input, &options);
        assert_eq!(text, "uno\n\nuno…\nlar…");
        assert_eq!(stats.bytes_in, input.len());
        assert_eq!(stats.bytes_out, text.len());
        assert_eq!(
            stats.lines_in,
            stats.lines_out + stats.blanks_omitted + stats.dupes_merged
        );
        assert_eq!(stats.long_cut, 2);
    }

    #[test]
    fn tail_keeps_the_last_two_thousand_lines() {
        let mut emu = Emulator::new(40, 5, 10_000);
        for index in 0..5_000 {
            emu.process(format!("line{index}\r\n").as_bytes()).unwrap();
        }
        let window = tail(&emu, 5, 5_000, 2_000, MAX_WINDOW_BYTES);
        assert_eq!(window.lines.len(), 2_000);
        assert!(window.truncated);
        assert_eq!(window.lines.last().unwrap(), "line4999");
    }

    #[test]
    fn tail_trims_bottom_padding_but_keeps_interior_blanks() {
        let mut emu = Emulator::new(20, 5, 100);
        emu.process(b"uno\r\n\r\ndos\r\n").unwrap();
        let window = tail(&emu, 5, 0, 2_000, MAX_WINDOW_BYTES);
        assert_eq!(window.lines, vec!["uno", "", "dos"]);
    }

    #[test]
    fn search_matches_are_literal_and_case_insensitive() {
        let lines = vec!["Hola Mundo".to_owned(), "otra cosa".to_owned()];
        assert_eq!(find_matches(&lines, "hola"), vec![0]);
        assert_eq!(find_matches(&lines, "MUNDO"), vec![0]);
    }

    #[test]
    fn search_matches_are_substrings_with_raw_indices() {
        let lines = vec![
            "uno".to_owned(),
            "dos error".to_owned(),
            "tres".to_owned(),
            "error final".to_owned(),
        ];
        assert_eq!(find_matches(&lines, "error"), vec![1, 3]);
    }

    #[test]
    fn an_empty_query_has_no_matches() {
        let lines = vec!["uno".to_owned(), "dos".to_owned()];
        assert!(find_matches(&lines, "").is_empty());
        assert!(find_matches(&[], "x").is_empty());
    }

    #[test]
    fn several_lines_and_repeated_occurrences_are_listed_once_per_line() {
        let lines = vec![
            "aguja aguja".to_owned(),
            "sin nada".to_owned(),
            "otra AGUJA".to_owned(),
        ];
        assert_eq!(find_matches(&lines, "aguja"), vec![0, 2]);
    }

    #[test]
    fn the_footer_uses_the_exact_stats_format() {
        let stats = Stats {
            lines_in: 2_000,
            lines_out: 412,
            blanks_omitted: 12,
            dupes_merged: 3,
            long_cut: 1,
            ..Stats::default()
        };
        assert_eq!(
            stats_line(true, &stats, 0),
            "filtrado · 412/2.000 · 3 dup · 12 blancos · 1 recorte"
        );
        assert_eq!(stats_line(false, &stats, 17), "crudo · 17 líneas");
    }
}
