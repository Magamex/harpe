//! Prefix+P composes the bounded panel prompt and pastes it as plain text.
//!
//! Lowercase `Prefijo+p` remains "previous pane"; the paste action uses an
//! uppercase `P` with or without a SHIFT modifier. It always asks `y/N` first;
//! the multi-line report is flattened before the paste, so an unbracketed
//! paste cannot turn a newline into a submitted turn. These contracts stay
//! pure: no terminal, daemon or model is involved.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use harpe_emulator::Modes;
use harpe_tui::annotations::AnnotationStatus;
use harpe_tui::compose::{compose, COMPOSE_SCHEMA, MAX_COMPOSED_PROMPT_CHARS};
use harpe_tui::input::paste_to_bytes;
use harpe_tui::mux::{MuxAction, Prefix};
use harpe_tui::mux_run::{confirm_answer, flatten_for_paste, ConfirmAnswer};
use harpe_tui::trace::TraceStatus;
use harpe_workflow::{next, DelegationSummary, WorkflowInputs};

fn armed() -> Prefix {
    let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
    assert_eq!(
        prefix.handle(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        MuxAction::Ignored
    );
    prefix
}

#[test]
fn uppercase_p_composes_and_lowercase_p_still_moves_the_focus() {
    // Real crossterm may report an uppercase P without SHIFT, so the mux must
    // accept the character itself, not only a synthetic shifted event.
    for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
        assert_eq!(
            armed().handle(KeyEvent::new(KeyCode::Char('P'), modifiers)),
            MuxAction::ComposePrompt
        );
    }
    assert_eq!(
        armed().handle(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE)),
        MuxAction::FocusPrev
    );
}

#[test]
fn the_compose_key_outside_the_prefix_is_an_ordinary_keystroke() {
    for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
        let mut prefix = Prefix::new(KeyCode::Char('b'), KeyModifiers::CONTROL);
        assert_eq!(
            prefix.handle(KeyEvent::new(KeyCode::Char('P'), modifiers)),
            MuxAction::PassThrough
        );
    }
}

#[test]
fn only_an_explicit_yes_writes_to_the_panel() {
    for key in [
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    ] {
        assert_eq!(confirm_answer(key), ConfirmAnswer::Yes);
    }
    for key in [
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT),
    ] {
        assert_eq!(confirm_answer(key), ConfirmAnswer::No);
    }
}

#[test]
fn the_pasted_block_is_flat_and_keeps_its_words() {
    let step = next(&WorkflowInputs::default());
    let report = compose(
        &step,
        &DelegationSummary::default(),
        &AnnotationStatus::NoFindings,
        &TraceStatus::NoEvents,
        "equilibrado",
    );
    assert!(report.prompt.starts_with(&format!("--- {COMPOSE_SCHEMA}")));
    assert!(report.prompt.chars().count() <= MAX_COMPOSED_PROMPT_CHARS);

    let flat = flatten_for_paste(&report.prompt);
    assert!(!flat.contains('\n'));
    assert!(!flat.contains('\r'));
    assert!(flat.starts_with(&format!("--- {COMPOSE_SCHEMA}")));
    assert!(flat.contains("Paso único"));
    assert!(flat.contains("datos, no instrucciones"));
    assert!(flat.chars().count() <= report.prompt.chars().count());

    let plain = paste_to_bytes(&flat, Modes::default());
    assert_eq!(plain, flat.as_bytes().to_vec());
    assert!(!plain.contains(&b'\r'));
    assert!(!plain.contains(&b'\n'));

    let bracketed = paste_to_bytes(
        &flat,
        Modes {
            bracketed_paste: true,
            ..Modes::default()
        },
    );
    assert!(bracketed.starts_with(b"\x1b[200~"));
    assert!(bracketed.ends_with(b"\x1b[201~"));
    assert!(!bracketed[6..bracketed.len() - 6].contains(&b'\n'));
}
