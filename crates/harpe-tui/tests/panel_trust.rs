//! Contracts for per-panel tokens in the mux.
//!
//! Tokens are supplied once on the command line, kept only in memory, and
//! never written to `session.list`. A delegated panel is foreign until a human
//! confirms the first keystroke; a human session keeps the old behaviour.

use std::collections::HashMap;
use std::process::Command;

use harpe_tui::panel_trust::{parse_token_bindings, InputDecision, PanelTrust, TextAction};

fn infos(delegated: &[&str]) -> HashMap<String, harpe_server::session::SessionInfo> {
    delegated
        .iter()
        .map(|id| {
            (
                (*id).to_owned(),
                harpe_server::session::SessionInfo {
                    id: (*id).to_owned(),
                    command: vec!["opencode".to_owned()],
                    alive: true,
                    cols: 80,
                    rows: 24,
                    state: "working".to_owned(),
                    needs_decision: false,
                    lines: 0,
                    bytes: 0,
                    limit_lines: 10_000,
                    pid: None,
                    usage: Default::default(),
                    delegated: true,
                    worktree: Some(std::path::PathBuf::from("C:/repo-harpe-t1")),
                    repo: Some(std::path::PathBuf::from("C:/repo")),
                },
            )
        })
        .collect()
}

#[test]
fn token_bindings_are_parsed_and_bounded() {
    let tokens =
        parse_token_bindings(&["panel-1=abc".to_owned(), "panel-2=def".to_owned()]).unwrap();
    assert_eq!(tokens.get("panel-1").map(String::as_str), Some("abc"));
    assert_eq!(tokens.get("panel-2").map(String::as_str), Some("def"));

    assert!(parse_token_bindings(&["sin-igual".to_owned()]).is_err());
    assert!(parse_token_bindings(&["=abc".to_owned()]).is_err());
    assert!(parse_token_bindings(&["panel=".to_owned()]).is_err());
    assert!(parse_token_bindings(&["a=b=c".to_owned()]).is_err());
    assert!(parse_token_bindings(&["id con espacio=abc".to_owned()]).is_err());
    let long = format!("id={}", "x".repeat(257));
    assert!(parse_token_bindings(&[long]).is_err());
    assert!(
        parse_token_bindings(&["id=abc".to_owned(), "id=def".to_owned()]).is_err(),
        "a duplicated panel must not silently overwrite its token"
    );
}

#[test]
fn malformed_token_errors_do_not_echo_the_secret() {
    let error = parse_token_bindings(&["id=secreto malformado".to_owned()])
        .unwrap_err()
        .to_string();
    assert!(!error.contains("secreto"), "error was: {error}");
}

#[test]
fn a_human_session_needs_no_confirmation() {
    let trust = PanelTrust::new(&infos(&[]));
    assert_eq!(
        trust.decision("humano", false),
        InputDecision::Allow,
        "human sessions keep the local-pipe contract"
    );
    assert_eq!(trust.label("humano", "humano", false), "humano");
}

#[test]
fn a_delegated_panel_is_confirmed_once_per_mux_session() {
    let mut trust = PanelTrust::new(&infos(&["delegado"]));
    let tokens = parse_token_bindings(&["delegado=token-secreto".to_owned()]).unwrap();

    assert_eq!(
        trust.decision("delegado", tokens.contains_key("delegado")),
        InputDecision::Confirm
    );
    assert_eq!(
        trust.label("delegado", "delegado", true),
        "delegado [ajeno]"
    );

    trust.confirm("delegado");
    assert_eq!(trust.decision("delegado", true), InputDecision::Allow);
    assert_eq!(
        trust.label("delegado", "delegado", true),
        "delegado [delegado]"
    );
}

#[test]
fn a_delegated_panel_without_a_token_is_not_attachable() {
    let mut trust = PanelTrust::new(&infos(&["delegado"]));
    assert_eq!(trust.decision("delegado", false), InputDecision::NoToken);
    assert_eq!(
        trust.label("delegado", "delegado", false),
        "delegado [sin token]"
    );
    trust.confirm("delegado");
    assert_eq!(
        trust.decision("delegado", false),
        InputDecision::NoToken,
        "confirmation must not bypass a missing token"
    );
}

#[test]
fn observing_sessions_refreshes_the_delegated_set() {
    let mut trust = PanelTrust::new(&infos(&["a"]));
    trust.confirm("a");
    assert_eq!(trust.decision("a", true), InputDecision::Allow);

    trust.observe(&infos(&["b"]));
    assert_eq!(
        trust.decision("b", true),
        InputDecision::Confirm,
        "a newly listed delegated panel starts foreign"
    );
    assert_eq!(
        trust.decision("a", true),
        InputDecision::Allow,
        "a panel no longer listed is simply unknown, not foreign"
    );

    trust.confirm("b");
    trust.observe(&infos(&["b"]));
    assert_eq!(
        trust.decision("b", true),
        InputDecision::Allow,
        "refreshing must keep confirmations for panels still present"
    );
}

#[test]
fn queued_text_uses_the_same_unlock_and_stays_while_blocked() {
    let mut trust = PanelTrust::new(&infos(&["delegado"]));
    let tokens = parse_token_bindings(&["delegado=token-secreto".to_owned()]).unwrap();
    assert_eq!(
        trust.text_decision("delegado", tokens.contains_key("delegado")),
        InputDecision::Confirm
    );
    assert_eq!(
        trust.text_action("delegado", true, true, false),
        TextAction::Confirm
    );
    assert_eq!(
        trust.text_action("delegado", true, true, true),
        TextAction::None,
        "a prompt already on screen must not repeat every poll"
    );

    trust.confirm("delegado");
    assert_eq!(
        trust.text_action("delegado", true, true, false),
        TextAction::Send
    );

    trust.observe(&infos(&["delegado", "nuevo"]));
    assert_eq!(
        trust.text_action("delegado", true, true, false),
        TextAction::Send,
        "a new delegation must not erase the previous unlock"
    );
    assert_eq!(
        trust.text_action("nuevo", true, true, false),
        TextAction::Confirm
    );
}

#[test]
fn mux_help_exposes_the_token_flag() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["mux", "--help"])
        .output()
        .expect("run harpe mux --help");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("--token"), "help was: {text}");
}

#[test]
fn mux_rejects_a_malformed_token_before_connecting() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args([
            "mux",
            "--pipe",
            "harpe-no-such-pipe",
            "--token",
            "sin-igual",
        ])
        .output()
        .expect("run harpe mux with a bad token");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("ID=TOKEN"), "output was: {text}");
    assert!(
        !text.contains("sin-igual"),
        "the bad value was echoed: {text}"
    );
}
