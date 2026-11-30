//! Bounded command-line splitting for the mux's new-session form.
//!
//! This is deliberately not a shell: there is no expansion, no variable
//! substitution and no escape processing. Double quotes group whitespace,
//! backslashes stay literal (Windows paths keep their separators), and single
//! quotes are ordinary characters. The daemon receives the resulting argv.

/// Longest command the picker form accepts before it starts ignoring keys.
pub const MAX_COMMAND_CHARS: usize = 400;

/// Split a hand-written command into the argv the daemon will spawn. An empty
/// command and an unterminated double quote are actionable errors; nothing is
/// executed here.
pub fn split_command_line(text: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;

    for ch in text.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ch if ch.is_whitespace() && !quoted => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            ch => {
                current.push(ch);
                started = true;
            }
        }
    }

    if quoted {
        return Err("comillas sin cerrar".to_owned());
    }
    if started {
        tokens.push(current);
    }
    if tokens.is_empty() {
        return Err("comando vacío".to_owned());
    }
    Ok(tokens)
}
