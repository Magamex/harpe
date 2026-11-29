//! The paste gate shows a bounded preview of the block before y/N.
//!
//! The excerpt comes from the same flattened text that will be pasted, so it
//! cannot suggest a newline the panel will never receive. The counts describe
//! the full composed block and the bytes actually written. These contracts are
//! pure: no terminal, daemon, config write or model call is involved.

use harpe_tui::mux_run::{prompt_preview, PromptPreview, PREVIEW_MAX_CHARS};

#[test]
fn the_excerpt_is_a_bounded_single_line_of_the_text_that_will_be_pasted() {
    let source = "--- harpe-workflow-prompt/v1 ---\nPaso único: continuar\nEstado: trabajando\n";
    let flat = "--- harpe-workflow-prompt/v1 --- Paso único: continuar Estado: trabajando";
    let preview = prompt_preview(source, flat);

    assert!(!preview.excerpt.contains('\n'));
    assert!(!preview.excerpt.contains('\r'));
    assert!(preview.excerpt.starts_with("--- harpe-workflow-prompt/v1"));
    assert!(preview.truncated);
    assert!(preview.excerpt.chars().count() <= PREVIEW_MAX_CHARS + 1);
    assert!(preview.excerpt.ends_with('…'));
}

#[test]
fn counts_describe_the_whole_block_and_the_bytes_actually_pasted() {
    let source = "linea uno\nlinea dos\nlinea tres\n";
    let flat = "linea uno linea dos linea tres";
    let preview = prompt_preview(source, flat);

    assert_eq!(preview.lines, 3);
    assert_eq!(preview.bytes, source.len());
    assert_eq!(preview.pasted_bytes, flat.len());
    assert!(!preview.truncated);
    assert_eq!(preview.excerpt, flat);
}

#[test]
fn a_short_block_is_shown_complete_without_an_ellipsis() {
    let flat = "--- harpe-workflow-prompt/v1 ---";
    let preview = prompt_preview(flat, flat);

    assert!(!preview.truncated);
    assert_eq!(preview.excerpt, flat);
    assert!(!preview.excerpt.ends_with('…'));
}

#[test]
fn a_secret_beyond_the_cap_never_reaches_the_preview() {
    let filler = "texto ".repeat(12);
    let secret = "API_KEY=abcdef0123456789 C:/temp/worktree full-hash-0123456789abcdef";
    let source = format!("--- harpe-workflow-prompt/v1 ---\n{filler}{secret}\n");
    let flat = format!("--- harpe-workflow-prompt/v1 --- {filler}{secret}");
    let preview = prompt_preview(&source, &flat);

    assert!(preview.truncated);
    assert!(!preview.excerpt.contains("API_KEY"));
    assert!(!preview.excerpt.contains("C:/temp/worktree"));
    assert!(!preview.excerpt.contains("full-hash"));
    assert_eq!(
        preview,
        PromptPreview {
            excerpt: preview.excerpt.clone(),
            truncated: true,
            lines: 2,
            bytes: source.len(),
            pasted_bytes: flat.len(),
        }
    );
}

#[test]
fn the_cap_lands_on_a_char_boundary_for_non_ascii_text() {
    let flat = "á".repeat(PREVIEW_MAX_CHARS + 10);
    let preview = prompt_preview(&flat, &flat);

    assert!(preview.excerpt.chars().count() <= PREVIEW_MAX_CHARS + 1);
    assert!(preview.excerpt.ends_with('…'));
    assert!(preview.excerpt.is_char_boundary(preview.excerpt.len()));
}
