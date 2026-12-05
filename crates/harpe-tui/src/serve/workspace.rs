//! `/workspace`: base terminal plus floating layers. Same strict CSP; the
//! layout lives only in the browser's `localStorage`.

pub const PAGE: &str = include_str!("assets/workspace.html");
pub const CSS: &str = include_str!("assets/workspace.css");
pub const JS: &str = include_str!("assets/workspace.js");
pub const CORE: &str = include_str!("assets/terminal-core.js");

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
    fn the_workspace_page_and_script_are_self_contained() {
        let page = page(true, false);
        assert!(page.contains("/workspace.js"));
        assert!(page.contains("/terminal-core.js"));
        assert!(page.contains("<noscript>"));
        assert!(!page.contains("http://"));
        assert!(!page.contains("https://"));
        for forbidden in ["eval(", "new Function", "http://", "https://"] {
            assert!(!JS.contains(forbidden), "{forbidden}");
        }
        assert!(JS.contains("harpe-web-layout/v1"));
        assert!(JS.contains("localStorage"));
        assert!(CORE.contains("HarpeTerminal"));
    }
}
