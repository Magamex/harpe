//! Contracts for the bounded command line used by the mux's new-session form.
//! It is a local parser: no shell, no expansion and no process is started here.

use harpe_tui::command::split_command_line;

#[test]
fn splits_a_command_and_its_arguments() {
    assert_eq!(
        split_command_line("cmd.exe /c echo hola").unwrap(),
        vec!["cmd.exe", "/c", "echo", "hola"]
    );
    assert_eq!(
        split_command_line("  cmd.exe\t/c  ").unwrap(),
        vec!["cmd.exe", "/c"]
    );
}

#[test]
fn double_quotes_group_spaces_and_keep_windows_backslashes() {
    assert_eq!(
        split_command_line(r#""C:\Program Files\harpe.exe" --flag "echo hola mundo""#).unwrap(),
        vec![r"C:\Program Files\harpe.exe", "--flag", "echo hola mundo"]
    );
}

#[test]
fn single_quotes_are_literal_and_do_not_group() {
    assert_eq!(
        split_command_line("echo 'hola mundo'").unwrap(),
        vec!["echo", "'hola", "mundo'"]
    );
}

#[test]
fn empty_and_unbalanced_commands_are_rejected() {
    assert_eq!(split_command_line("   ").unwrap_err(), "comando vacío");
    assert_eq!(
        split_command_line(r#"cmd.exe /c "echo hola"#).unwrap_err(),
        "comillas sin cerrar"
    );
}

#[test]
fn an_empty_quoted_program_is_still_visible_to_the_caller() {
    assert_eq!(split_command_line("\"\"").unwrap(), vec![""]);
}
