//! Contracts for controlled memory injection at agent startup.
//!
//! Nothing is written to disk and no instruction file is touched: the digest
//! becomes an argument of the launched command, only when the caller opts in.

use harpe_memory::inject::{inject_prompt, prompt_with_context, CONTEXT_LABEL, PLACEHOLDER};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn a_placeholder_makes_injection_agent_agnostic() {
    let command = args(&["cmd.exe", "/c", "echo", PLACEHOLDER]);
    let injected = inject_prompt(&command, "MEM-DIGEST").unwrap();

    assert_eq!(injected, args(&["cmd.exe", "/c", "echo", "MEM-DIGEST"]));
    // The caller's vector is never mutated.
    assert_eq!(command[3], PLACEHOLDER);
}

#[test]
fn a_placeholder_can_share_an_argument_with_shell_text() {
    let command = args(&["cmd.exe", "/c", "echo @harpe-memory@"]);
    let injected = inject_prompt(&command, "MEM-DIGEST").unwrap();

    assert_eq!(injected[2], "echo MEM-DIGEST");
}

#[test]
fn every_placeholder_is_replaced() {
    let command = args(&["sh", "-c", "echo", PLACEHOLDER, PLACEHOLDER]);
    let injected = inject_prompt(&command, "MEM").unwrap();

    assert_eq!(injected[3], "MEM");
    assert_eq!(injected[4], "MEM");
}

#[test]
fn opencode_gets_a_prompt_flag_without_losing_its_arguments() {
    let injected = inject_prompt(&args(&["opencode"]), "MEM-DIGEST").unwrap();
    assert_eq!(injected, args(&["opencode", "--prompt", "MEM-DIGEST"]));

    let with_path = inject_prompt(
        &args(&[r"C:\tools\opencode.exe", "--standalone"]),
        "MEM-DIGEST",
    )
    .unwrap();
    assert_eq!(
        with_path,
        args(&[
            r"C:\tools\opencode.exe",
            "--standalone",
            "--prompt",
            "MEM-DIGEST"
        ])
    );
}

#[test]
fn an_existing_opencode_prompt_is_augmented_not_replaced() {
    let injected = inject_prompt(
        &args(&["opencode", "--prompt", "Haz la tarea."]),
        "MEM-DIGEST",
    )
    .unwrap();
    assert_eq!(
        injected,
        args(&["opencode", "--prompt", "MEM-DIGEST\n\nHaz la tarea."])
    );

    let inline =
        inject_prompt(&args(&["opencode", "--prompt=Haz la tarea."]), "MEM-DIGEST").unwrap();
    assert_eq!(
        inline,
        args(&["opencode", "--prompt=MEM-DIGEST\n\nHaz la tarea."])
    );
}

#[test]
fn unsupported_commands_fail_with_an_actionable_message() {
    let error = inject_prompt(&args(&["cmd.exe", "/c", "echo", "hola"]), "MEM").unwrap_err();
    assert!(error.to_string().contains(PLACEHOLDER), "{error:#}");

    let run = inject_prompt(&args(&["opencode", "run", "--standalone"]), "MEM").unwrap_err();
    assert!(run.to_string().contains("run"), "{run:#}");

    assert!(inject_prompt(&[], "MEM").is_err());
}

#[test]
fn the_prompt_labels_memory_as_data_and_stays_bounded() {
    let prompt = prompt_with_context(&"x".repeat(500), 80);

    assert!(prompt.starts_with(CONTEXT_LABEL), "{prompt}");
    assert!(prompt.chars().count() <= 80, "{prompt}");
    assert!(prompt.contains("Contexto de memoria"), "{prompt}");
}
