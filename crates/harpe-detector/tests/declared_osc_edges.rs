//! AC-1 (OSC 7501): a malformed sequence that ends with `ESC BEL` or with
//! `ESC X` plus a BEL that closes the discard must not declare anything, and
//! the output that follows must still reach the emulator.
//!
//! These cases are not covered by the in-module tests: those cover a body too
//! long closed with BEL, and BEL/ST as valid terminators, but not the
//! `ESC BEL` branch (BodyEsc + BEL) nor the discard closed by BEL after
//! `ESC X`.

use harpe_detector::detector::Detector;
use harpe_detector::state::DeclaredState;

fn detector() -> Detector {
    Detector::with_default_config(80, 24)
}

#[test]
fn an_esc_bel_report_aborts_and_the_next_output_reaches_the_emulator() {
    let mut detector = detector();
    detector.feed_bytes(b"\x1b]7501;state=done\x1b\\");
    assert_eq!(
        detector.declared().map(|declared| declared.state),
        Some(DeclaredState::Done),
        "la declaración base no entró"
    );
    let before = detector.snapshot().bytes_processed;
    // `ESC BEL` no es un terminador: el reporte se descarta (no declara), pero
    // el BEL cierra la secuencia y la salida siguiente tiene que llegar.
    detector.feed_bytes(b"\x1b]7501;state=working\x1b\x07");
    assert_eq!(
        detector.declared().map(|declared| declared.state),
        Some(DeclaredState::Done),
        "ESC BEL no puede reemplazar la declaración anterior"
    );
    assert_eq!(
        detector.snapshot().bytes_processed,
        before,
        "el reporte malformado no llega al emulador"
    );
    detector.feed_bytes(b"hola");
    assert_eq!(
        detector.snapshot().bytes_processed,
        before + 4,
        "la salida posterior a ESC BEL llega al emulador"
    );
}

#[test]
fn an_esc_x_report_aborts_and_a_bel_closes_the_discard() {
    let mut detector = detector();
    let before = detector.snapshot().bytes_processed;
    // `ESC X` aborta; el BEL cierra el descarte y deja pasar lo que sigue.
    detector.feed_bytes(b"\x1b]7501;state=working\x1bX\x07");
    assert!(
        detector.declared().is_none(),
        "ESC X no puede declarar: {:?}",
        detector.declared()
    );
    detector.feed_bytes(b"hola");
    assert_eq!(
        detector.snapshot().bytes_processed,
        before + 4,
        "la salida posterior al descarte llega al emulador"
    );
}
