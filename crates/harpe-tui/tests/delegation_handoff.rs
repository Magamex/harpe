//! Contracts for injecting a delegation handoff into the child command.
//! Nothing creates a worktree or a session here.

use harpe_tui::delegation::{is_candidate_path, with_handoff, HANDOFF_PLACEHOLDER};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn a_generic_command_receives_the_handoff_at_its_placeholder() {
    let command = args(&["cmd.exe", "/c", "echo", HANDOFF_PLACEHOLDER]);
    let injected = with_handoff(command, "HANDOFF").unwrap();
    assert_eq!(injected.last().unwrap(), "HANDOFF");
    assert!(!injected.iter().any(|arg| arg.contains(HANDOFF_PLACEHOLDER)));
}

#[test]
fn opencode_gets_or_extends_prompt_and_run_is_rejected() {
    let injected = with_handoff(args(&["opencode", "--prompt", "hola"]), "HANDOFF").unwrap();
    assert_eq!(injected[1], "--prompt");
    assert!(injected[2].starts_with("HANDOFF"));
    assert!(injected[2].ends_with("hola"));

    assert!(with_handoff(args(&["opencode", "run", "hola"]), "HANDOFF").is_err());
}

#[test]
fn a_missing_placeholder_is_an_error_not_a_silent_append() {
    assert!(with_handoff(args(&["cmd.exe", "/c", "echo", "hola"]), "HANDOFF").is_err());
    assert!(with_handoff(
        args(&["cmd.exe", "/c", "echo", "@harpe-memory@"]),
        "HANDOFF"
    )
    .is_err());
    assert!(with_handoff(Vec::new(), "HANDOFF").is_err());
}

#[test]
fn harpe_state_is_never_part_of_the_candidate() {
    assert!(is_candidate_path("src/main.rs"));
    assert!(is_candidate_path("README.md"));
    assert!(is_candidate_path("crates\\harpe-tui\\src\\picker.rs"));
    assert!(!is_candidate_path(".harpe/delegations.jsonl"));
    assert!(!is_candidate_path(".harpe\\delegations.jsonl"));
    assert!(!is_candidate_path(".harpe-delegation.md"));
}
