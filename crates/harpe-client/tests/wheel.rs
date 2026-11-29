//! Contracts for the wheel: Harpe scrolls its own history only when the child
//! did not ask for mouse reporting. Encoding of forwarded notches is covered by
//! the existing `input` mouse table.

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use harpe_client::input::{mouse_to_bytes, wheel_action, WheelAction, WHEEL_LINES};
use harpe_emulator::Modes;

fn wheel(kind: MouseEventKind) -> MouseEvent {
    MouseEvent {
        kind,
        column: 4,
        row: 2,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn wheel_scrolls_local_history_without_mouse_reporting() {
    let modes = Modes::default();
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollUp), modes),
        WheelAction::ScrollUp
    );
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollDown), modes),
        WheelAction::ScrollDown
    );
    assert_eq!(WHEEL_LINES, 3);
    assert!(mouse_to_bytes(wheel(MouseEventKind::ScrollUp), modes).is_empty());
}

#[test]
fn a_child_with_mouse_reporting_keeps_the_wheel() {
    let modes = Modes {
        sgr_mouse: true,
        mouse_click: true,
        ..Modes::default()
    };
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollUp), modes),
        WheelAction::Forward
    );
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollDown), modes),
        WheelAction::Forward
    );
    assert!(!mouse_to_bytes(wheel(MouseEventKind::ScrollUp), modes).is_empty());
}

#[test]
fn alt_screen_without_mouse_reporting_ignores_the_wheel() {
    let modes = Modes {
        alt_screen: true,
        ..Modes::default()
    };
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollUp), modes),
        WheelAction::Ignore
    );
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollDown), modes),
        WheelAction::Ignore
    );
}

#[test]
fn clicks_and_horizontal_wheels_keep_their_previous_path() {
    let modes = Modes::default();
    assert_eq!(
        wheel_action(wheel(MouseEventKind::Down(MouseButton::Left)), modes),
        WheelAction::Forward
    );
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollLeft), modes),
        WheelAction::Forward
    );
    assert_eq!(
        wheel_action(wheel(MouseEventKind::ScrollRight), modes),
        WheelAction::Forward
    );
}
