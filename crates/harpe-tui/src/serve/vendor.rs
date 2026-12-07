//! Vendored xterm.js assets, embedded and integrity-checked.
//!
//! The files are the exact bytes from the adenda: xterm.js 5.5.0,
//! xterm.css 5.5.0 and addon-fit 0.10.0 plus their licenses. `include_str!`
//! keeps them in the binary; no runtime file read and no CDN.

pub const XTERM_JS: &str = include_str!("assets/vendor/xterm.js");
pub const XTERM_CSS: &str = include_str!("assets/vendor/xterm.css");
pub const ADDON_FIT_JS: &str = include_str!("assets/vendor/addon-fit.js");
pub const LICENSE_XTERM: &str = include_str!("assets/vendor/LICENSE-xterm");
pub const LICENSE_ADDON_FIT: &str = include_str!("assets/vendor/LICENSE-addon-fit");

pub const XTERM_JS_SHA256: &str =
    "1f991ac3b4b283ebf96e60ae23a00a52765dd3a2e46fa6fdda9f1aab032f7495";
pub const XTERM_CSS_SHA256: &str =
    "ba8e6985669488981ccf40c0cefe3aba80722cb6c92de7ad628b0bd717faf2b6";
pub const ADDON_FIT_SHA256: &str =
    "bdaefa370b1bfc42ee88d46fe6072400902a4d4b2d45cd93438dda9b23c97089";
pub const LICENSE_XTERM_SHA256: &str =
    "b569f629d00f2626a8100df2a1798210535621e42164dfd426a6fe5aac7b0ccd";
pub const LICENSE_ADDON_FIT_SHA256: &str =
    "e256f01188af527e4d06d21d06fbf785ae9c50d4b328bf03cbe0ba7f0aa4228f";

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn hex(text: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn embedded_vendor_bytes_match_the_declared_hashes() {
        assert!(!XTERM_JS.is_empty());
        assert_eq!(hex(XTERM_JS), XTERM_JS_SHA256);
        assert_eq!(hex(XTERM_CSS), XTERM_CSS_SHA256);
        assert_eq!(hex(ADDON_FIT_JS), ADDON_FIT_SHA256);
        assert_eq!(hex(LICENSE_XTERM), LICENSE_XTERM_SHA256);
        assert_eq!(hex(LICENSE_ADDON_FIT), LICENSE_ADDON_FIT_SHA256);
    }

    #[test]
    fn vendored_assets_keep_lf_bytes_after_checkout() {
        for (name, text) in [
            ("xterm.js", XTERM_JS),
            ("xterm.css", XTERM_CSS),
            ("addon-fit.js", ADDON_FIT_JS),
            ("LICENSE-xterm", LICENSE_XTERM),
            ("LICENSE-addon-fit", LICENSE_ADDON_FIT),
        ] {
            assert!(!text.contains('\r'), "{name} was checked out with CRLF");
        }
    }
}
