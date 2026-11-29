//! Pure translation of crossterm events into bytes for the child PTY.
//!
//! No terminal I/O and no hidden state: callers pass the `Modes` from a
//! [`harpe_emulator::ScreenSnapshot`], so the mapping is table-testable.
//! This is the single copy used by both `harpe-tui` and the daemon viewer.

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use harpe_emulator::Modes;

/// Reserved viewer exit chord. `Esc` stays with the child because agents use it.
pub const EXIT_HINT: &str = "Ctrl+Shift+Q";

/// Same chord name used by the daemon-side viewer.
pub const DETACH_HINT: &str = EXIT_HINT;

/// Lines moved by one wheel notch when Harpe owns the scrollback.
pub const WHEEL_LINES: usize = 3;

/// Meaning of a wheel event for a viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelAction {
    /// Scroll Harpe's own history towards older lines.
    ScrollUp,
    /// Scroll Harpe's own history towards the cursor.
    ScrollDown,
    /// Send the encoded notch to the child; it asked for mouse reporting.
    Forward,
    /// Nothing to do: alternate screen without mouse reporting has no history.
    Ignore,
}

/// Decide who owns a wheel event before encoding it.
///
/// Mouse reporting wins: agents such as OpenCode scroll their own UI with the
/// wheel and must keep receiving it. Without reporting, the wheel belongs to
/// the viewer's scrollback, except in the alternate screen where there is no
/// history to walk. Clicks, drags and horizontal wheels are unchanged.
pub fn wheel_action(event: MouseEvent, modes: Modes) -> WheelAction {
    match event.kind {
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            if modes.mouse() {
                WheelAction::Forward
            } else if modes.alt_screen {
                WheelAction::Ignore
            } else if event.kind == MouseEventKind::ScrollUp {
                WheelAction::ScrollUp
            } else {
                WheelAction::ScrollDown
            }
        }
        _ => WheelAction::Forward,
    }
}

/// True for Ctrl+Shift+Q (or Ctrl+Shift+q), excluding key releases.
pub fn is_exit_key(key: KeyEvent) -> bool {
    if matches!(key.kind, KeyEventKind::Release) {
        return false;
    }
    matches!(key.code, KeyCode::Char('q' | 'Q'))
        && key
            .modifiers
            .contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
}

/// Events that must not be forwarded: releases would duplicate actions on
/// Windows, and lock/print keys have no useful PTY representation.
pub fn is_ignored(key: KeyEvent) -> bool {
    matches!(key.kind, KeyEventKind::Release)
        || matches!(
            key.code,
            KeyCode::Null
                | KeyCode::CapsLock
                | KeyCode::ScrollLock
                | KeyCode::NumLock
                | KeyCode::PrintScreen
                | KeyCode::Pause
                | KeyCode::Menu
        )
}

fn modifier_param(modifiers: KeyModifiers) -> u8 {
    let mut value = 1u8;
    if modifiers.contains(KeyModifiers::SHIFT) {
        value += 1;
    }
    if modifiers.contains(KeyModifiers::ALT) {
        value += 2;
    }
    if modifiers.contains(KeyModifiers::CONTROL) {
        value += 4;
    }
    if modifiers.contains(KeyModifiers::SUPER) {
        value += 8;
    }
    value
}

fn csi_sequence(final_byte: u8, modifiers: KeyModifiers, app_cursor: bool) -> Vec<u8> {
    let parameter = modifier_param(modifiers);
    if app_cursor && parameter == 1 {
        vec![0x1b, b'O', final_byte]
    } else if parameter == 1 {
        vec![0x1b, b'[', final_byte]
    } else {
        format!("\x1b[1;{parameter}{}", final_byte as char).into_bytes()
    }
}

fn tilde_sequence(number: u8, modifiers: KeyModifiers) -> Vec<u8> {
    let parameter = modifier_param(modifiers);
    if parameter == 1 {
        format!("\x1b[{number}~").into_bytes()
    } else {
        format!("\x1b[{number};{parameter}~").into_bytes()
    }
}

/// Converts a key event to PTY bytes. Returns an empty vector for ignored,
/// reserved or otherwise unmappable events.
pub fn key_to_bytes(key: KeyEvent, modes: Modes) -> Vec<u8> {
    if is_ignored(key) || is_exit_key(key) {
        return Vec::new();
    }

    let modifiers = key.modifiers;
    let alt = modifiers.contains(KeyModifiers::ALT);
    let control = modifiers.contains(KeyModifiers::CONTROL);
    let mut prefixed_by_alt = false;

    let mut bytes = match key.code {
        KeyCode::Up => csi_sequence(b'A', modifiers, modes.app_cursor),
        KeyCode::Down => csi_sequence(b'B', modifiers, modes.app_cursor),
        KeyCode::Right => csi_sequence(b'C', modifiers, modes.app_cursor),
        KeyCode::Left => csi_sequence(b'D', modifiers, modes.app_cursor),
        KeyCode::Home => csi_sequence(b'H', modifiers, modes.app_cursor),
        KeyCode::End => csi_sequence(b'F', modifiers, modes.app_cursor),
        KeyCode::PageUp => tilde_sequence(5, modifiers),
        KeyCode::PageDown => tilde_sequence(6, modifiers),
        KeyCode::Insert => tilde_sequence(2, modifiers),
        KeyCode::Delete => tilde_sequence(3, modifiers),
        KeyCode::Tab | KeyCode::BackTab => {
            if modifiers.contains(KeyModifiers::SHIFT) || matches!(key.code, KeyCode::BackTab) {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        KeyCode::Enter => {
            prefixed_by_alt = true;
            b"\r".to_vec()
        }
        KeyCode::Backspace => {
            prefixed_by_alt = true;
            if control {
                vec![0x08]
            } else {
                vec![0x7f]
            }
        }
        KeyCode::Esc => vec![0x1b],
        KeyCode::F(number) => {
            let parameter = modifier_param(modifiers);
            match number {
                1..=4 => {
                    let final_byte = b"PQRS"[(number - 1) as usize];
                    if parameter == 1 {
                        vec![0x1b, b'O', final_byte]
                    } else {
                        format!("\x1b[1;{parameter}{}", final_byte as char).into_bytes()
                    }
                }
                5..=12 => {
                    let code = [15u8, 17, 18, 19, 20, 21, 23, 24][(number - 5) as usize];
                    tilde_sequence(code, modifiers)
                }
                _ => Vec::new(),
            }
        }
        KeyCode::Char(character) => {
            prefixed_by_alt = true;
            if control && character.is_ascii() {
                vec![(character as u8) & 0x1f]
            } else {
                character.to_string().into_bytes()
            }
        }
        _ => Vec::new(),
    };

    if alt && prefixed_by_alt && !bytes.is_empty() && !matches!(key.code, KeyCode::Esc) {
        let mut prefixed = vec![0x1b];
        prefixed.append(&mut bytes);
        bytes = prefixed;
    }
    bytes
}

/// Wraps pasted text in bracketed-paste markers when the child requested 2004.
pub fn paste_to_bytes(text: &str, modes: Modes) -> Vec<u8> {
    if modes.bracketed_paste {
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend_from_slice(text.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        bytes
    } else {
        text.as_bytes().to_vec()
    }
}

/// Reports focus changes only when the child requested mode 1004.
pub fn focus_to_bytes(gained: bool, modes: Modes) -> Vec<u8> {
    if !modes.focus {
        return Vec::new();
    }
    if gained {
        b"\x1b[I".to_vec()
    } else {
        b"\x1b[O".to_vec()
    }
}

/// Encodes mouse events with SGR 1006 when available, X10 otherwise.
pub fn mouse_to_bytes(event: MouseEvent, modes: Modes) -> Vec<u8> {
    if !modes.mouse() {
        return Vec::new();
    }

    let mut code = match event.kind {
        MouseEventKind::Down(MouseButton::Left) => 0,
        MouseEventKind::Down(MouseButton::Middle) => 1,
        MouseEventKind::Down(MouseButton::Right) => 2,
        MouseEventKind::Up(_) => 3,
        MouseEventKind::Drag(MouseButton::Left) => 32,
        MouseEventKind::Drag(MouseButton::Middle) => 33,
        MouseEventKind::Drag(MouseButton::Right) => 34,
        MouseEventKind::Moved => 35,
        MouseEventKind::ScrollUp => 64,
        MouseEventKind::ScrollDown => 65,
        MouseEventKind::ScrollLeft => 66,
        MouseEventKind::ScrollRight => 67,
    };
    if event.modifiers.contains(KeyModifiers::SHIFT) {
        code += 4;
    }
    if event.modifiers.contains(KeyModifiers::ALT) {
        code += 8;
    }
    if event.modifiers.contains(KeyModifiers::CONTROL) {
        code += 16;
    }
    let column = event.column.saturating_add(1);
    let row = event.row.saturating_add(1);

    if modes.sgr_mouse {
        let terminator = if matches!(event.kind, MouseEventKind::Up(_)) {
            b'm'
        } else {
            b'M'
        };
        format!("\x1b[<{code};{column};{row}{}", terminator as char).into_bytes()
    } else {
        let encode = |value: u16| value.min(223).saturating_add(32) as u8;
        vec![0x1b, b'M', encode(code as u16), encode(column), encode(row)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventState;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn check(cases: &[(KeyEvent, Modes, &str)]) {
        for (event, modes, expected) in cases {
            assert_eq!(
                key_to_bytes(*event, *modes),
                expected.as_bytes().to_vec(),
                "{event:?}"
            );
        }
    }

    #[test]
    fn tabla_basica() {
        let normal = Modes::default();
        check(&[
            (key(KeyCode::Enter, KeyModifiers::NONE), normal, "\r"),
            (key(KeyCode::Backspace, KeyModifiers::NONE), normal, "\x7f"),
            (key(KeyCode::Tab, KeyModifiers::NONE), normal, "\t"),
            (key(KeyCode::BackTab, KeyModifiers::SHIFT), normal, "\x1b[Z"),
            (key(KeyCode::Tab, KeyModifiers::SHIFT), normal, "\x1b[Z"),
            (key(KeyCode::Esc, KeyModifiers::NONE), normal, "\x1b"),
            (key(KeyCode::Up, KeyModifiers::NONE), normal, "\x1b[A"),
            (key(KeyCode::Down, KeyModifiers::NONE), normal, "\x1b[B"),
            (key(KeyCode::Right, KeyModifiers::NONE), normal, "\x1b[C"),
            (key(KeyCode::Left, KeyModifiers::NONE), normal, "\x1b[D"),
            (key(KeyCode::Home, KeyModifiers::NONE), normal, "\x1b[H"),
            (key(KeyCode::End, KeyModifiers::NONE), normal, "\x1b[F"),
            (key(KeyCode::PageUp, KeyModifiers::NONE), normal, "\x1b[5~"),
            (
                key(KeyCode::PageDown, KeyModifiers::NONE),
                normal,
                "\x1b[6~",
            ),
            (key(KeyCode::Delete, KeyModifiers::NONE), normal, "\x1b[3~"),
            (key(KeyCode::F(1), KeyModifiers::NONE), normal, "\x1bOP"),
            (key(KeyCode::F(4), KeyModifiers::NONE), normal, "\x1bOS"),
            (key(KeyCode::F(5), KeyModifiers::NONE), normal, "\x1b[15~"),
            (key(KeyCode::F(12), KeyModifiers::NONE), normal, "\x1b[24~"),
        ]);
    }

    #[test]
    fn app_cursor_y_modificadores() {
        let app_cursor = Modes {
            app_cursor: true,
            ..Modes::default()
        };
        check(&[
            (key(KeyCode::Up, KeyModifiers::NONE), app_cursor, "\x1bOA"),
            (key(KeyCode::Down, KeyModifiers::NONE), app_cursor, "\x1bOB"),
            (
                key(KeyCode::Right, KeyModifiers::NONE),
                app_cursor,
                "\x1bOC",
            ),
            (key(KeyCode::Left, KeyModifiers::NONE), app_cursor, "\x1bOD"),
            (key(KeyCode::Home, KeyModifiers::NONE), app_cursor, "\x1bOH"),
            (key(KeyCode::End, KeyModifiers::NONE), app_cursor, "\x1bOF"),
            (
                key(KeyCode::Up, KeyModifiers::SHIFT),
                app_cursor,
                "\x1b[1;2A",
            ),
            (
                key(KeyCode::PageUp, KeyModifiers::ALT),
                Modes::default(),
                "\x1b[5;3~",
            ),
            (
                key(KeyCode::F(2), KeyModifiers::CONTROL),
                Modes::default(),
                "\x1b[1;5Q",
            ),
            (
                key(KeyCode::Char('a'), KeyModifiers::CONTROL),
                Modes::default(),
                "\u{1}",
            ),
            (
                key(KeyCode::Char('z'), KeyModifiers::CONTROL),
                Modes::default(),
                "\u{1a}",
            ),
            (
                key(KeyCode::Char('x'), KeyModifiers::ALT),
                Modes::default(),
                "\x1bx",
            ),
            (
                key(
                    KeyCode::Char('x'),
                    KeyModifiers::ALT | KeyModifiers::CONTROL,
                ),
                Modes::default(),
                "\x1b\u{18}",
            ),
        ]);
    }

    #[test]
    fn release_y_tecla_reservada_no_se_envian() {
        let release = KeyEvent {
            code: KeyCode::Char('a'),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Release,
            state: KeyEventState::NONE,
        };
        assert!(key_to_bytes(release, Modes::default()).is_empty());

        let reserved = key(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert!(is_exit_key(reserved));
        assert!(key_to_bytes(reserved, Modes::default()).is_empty());
    }

    #[test]
    fn paste_foco_raton() {
        let mut modes = Modes::default();
        assert_eq!(paste_to_bytes("hola", modes), b"hola".to_vec());
        modes.bracketed_paste = true;
        assert_eq!(
            paste_to_bytes("hola", modes),
            b"\x1b[200~hola\x1b[201~".to_vec()
        );
        modes.focus = true;
        assert_eq!(focus_to_bytes(true, modes), b"\x1b[I".to_vec());
        assert_eq!(focus_to_bytes(false, modes), b"\x1b[O".to_vec());
        assert!(mouse_to_bytes(left_click(2, 3), Modes::default()).is_empty());

        modes.sgr_mouse = true;
        modes.mouse_click = true;
        assert_eq!(
            mouse_to_bytes(left_click(2, 3), modes),
            b"\x1b[<0;3;4M".to_vec()
        );
    }

    fn left_click(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }
}

/// Tests that were originally in `harpe-server::client`, preserved verbatim so
/// the refactor does not drop coverage from either call site.
#[cfg(test)]
mod server_compat_tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn common_keys_map_to_ansi() {
        let normal = Modes::default();
        let cases = [
            (key(KeyCode::Enter, KeyModifiers::NONE), "\r"),
            (key(KeyCode::Backspace, KeyModifiers::NONE), "\x7f"),
            (key(KeyCode::Tab, KeyModifiers::NONE), "\t"),
            (key(KeyCode::BackTab, KeyModifiers::SHIFT), "\x1b[Z"),
            (key(KeyCode::Esc, KeyModifiers::NONE), "\x1b"),
            (key(KeyCode::Up, KeyModifiers::NONE), "\x1b[A"),
            (key(KeyCode::Left, KeyModifiers::NONE), "\x1b[D"),
            (key(KeyCode::PageUp, KeyModifiers::NONE), "\x1b[5~"),
            (key(KeyCode::Delete, KeyModifiers::NONE), "\x1b[3~"),
            (key(KeyCode::F(1), KeyModifiers::NONE), "\x1bOP"),
            (key(KeyCode::F(5), KeyModifiers::NONE), "\x1b[15~"),
        ];
        for (event, expected) in cases {
            assert_eq!(
                key_to_bytes(event, normal),
                expected.as_bytes(),
                "{event:?}"
            );
        }
    }

    #[test]
    fn modifiers_and_application_cursor() {
        let app_cursor = Modes {
            app_cursor: true,
            ..Modes::default()
        };
        assert_eq!(
            key_to_bytes(key(KeyCode::Up, KeyModifiers::NONE), app_cursor),
            b"\x1bOA"
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Up, KeyModifiers::SHIFT), app_cursor),
            b"\x1b[1;2A"
        );
        assert_eq!(
            key_to_bytes(
                key(KeyCode::Char('a'), KeyModifiers::CONTROL),
                Modes::default()
            ),
            b"\x01"
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Char('x'), KeyModifiers::ALT), Modes::default()),
            b"\x1bx"
        );
    }

    #[test]
    fn detach_chord_is_reserved() {
        let chord = key(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert!(is_exit_key(chord));
        assert!(key_to_bytes(chord, Modes::default()).is_empty());
        assert_eq!(DETACH_HINT, EXIT_HINT);
    }

    #[test]
    fn paste_focus_and_mouse() {
        let mut modes = Modes::default();
        assert_eq!(paste_to_bytes("hi", modes), b"hi");
        modes.bracketed_paste = true;
        assert_eq!(paste_to_bytes("hi", modes), b"\x1b[200~hi\x1b[201~");
        modes.focus = true;
        assert_eq!(focus_to_bytes(true, modes), b"\x1b[I");
        assert_eq!(focus_to_bytes(false, modes), b"\x1b[O");

        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 3,
            modifiers: KeyModifiers::NONE,
        };
        assert!(mouse_to_bytes(click, modes).is_empty());
        modes.mouse_click = true;
        modes.sgr_mouse = true;
        assert_eq!(mouse_to_bytes(click, modes), b"\x1b[<0;3;4M");
    }
}
