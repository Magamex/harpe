//! `/terminal` page and its own assets. Same strict CSP as the dashboard: no
//! inline styles or scripts, no CDN.

pub const PAGE: &str = include_str!("assets/terminal.html");
pub const CSS: &str = include_str!("assets/terminal.css");
pub const JS: &str = include_str!("assets/terminal.js");

/// Render the page with the two feature flags. They only toggle data
/// attributes consumed by `terminal.js`; the server still enforces them.
pub fn page(allow_input: bool, allow_resize: bool) -> String {
    PAGE.replace(
        "__ALLOW_INPUT__",
        if allow_input { "true" } else { "false" },
    )
    .replace(
        "__ALLOW_RESIZE__",
        if allow_resize { "true" } else { "false" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_page_is_self_contained_and_flags_are_rendered() {
        let page = page(true, false);
        assert!(page.contains(r#"data-allow-input="true""#), "{page}");
        assert!(page.contains(r#"data-allow-resize="false""#));
        assert!(page.contains("/vendor/xterm.js"));
        assert!(page.contains("/vendor/addon-fit.js"));
        assert!(page.contains("/terminal.js"));
        assert!(page.contains("/terminal-core.js"));
        assert!(page.contains("<noscript>"));
        assert!(!page.contains("http://"));
        assert!(!page.contains("https://"));
        assert!(!JS.contains("unsafe-eval"));
        assert!(JS.contains("HarpeTerminal"));
        assert!(
            !JS.contains("new WebSocket"),
            "the WS lives in terminal-core.js"
        );
        assert!(CSS.contains(".terminal"));
    }
}
