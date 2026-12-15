//! Secret scanning without a model: whole files, or only the lines a diff
//! adds. Used by `fixloop scan secrets` (CI and pre-commit hooks) and by the
//! Reviewer.
//!
//! A line containing [`ALLOW_MARKER`] is skipped, for test fixtures and
//! documented example values. Obvious placeholders (environment variable
//! references, masked values, `user:password@` in docs, AWS's `…EXAMPLE`
//! keys) are not reported either. This filter applies to reports only:
//! redaction before model calls still removes them.

use fixloop_core::domain::Finding;
use fixloop_core::secrets;

use crate::diff::{self, LineKind};
use crate::reviewer::review::secret_finding;

/// Put this text on a line (usually in a comment) to stop it being reported.
pub const ALLOW_MARKER: &str = "fixloop:allow-secret";

/// Files larger than this are not scanned.
pub const MAX_FILE_BYTES: usize = 1_000_000;

fn scan_line(path: &str, line_no: u32, text: &str) -> Option<Finding> {
    if text.contains(ALLOW_MARKER) {
        return None;
    }
    secrets::scan(text)
        .into_iter()
        .find(|m| !is_placeholder(m.kind, &text[m.range.clone()]))
        .map(|m| secret_finding(path, line_no, m.kind))
}

/// Whether a matched value is clearly not a real credential.
fn is_placeholder(kind: &str, value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    const WORDS: &[&str] = &[
        "example",
        "placeholder",
        "changeme",
        "dummy",
        "xxxxxxxx",
        "***",
        "your_",
        "your-",
        "<",
    ];
    if WORDS.iter().any(|w| lower.contains(w)) {
        return true;
    }
    // `"$VAR"` / `"${VAR}"`: a reference, not a value.
    if let Some(i) = value.find('$')
        && value[i + 1..]
            .chars()
            .next()
            .is_some_and(|c| c == '{' || c.is_ascii_uppercase())
    {
        return true;
    }
    if kind == "url-credentials"
        && let Some(userinfo) = value.split("://").nth(1).and_then(|r| r.split('@').next())
        && let Some((_, pass)) = userinfo.split_once(':')
    {
        return matches!(
            pass.to_ascii_lowercase().as_str(),
            "pass" | "password" | "passwd" | "pwd" | "secret"
        );
    }
    false
}

/// Scan every line of a file's text. Binary-looking or very large text is
/// skipped.
pub fn scan_text(path: &str, text: &str) -> Vec<Finding> {
    if text.len() > MAX_FILE_BYTES || text.contains('\0') {
        return Vec::new();
    }
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| scan_line(path, u32::try_from(i + 1).ok()?, l))
        .collect()
}

/// Scan only the lines a unified diff adds (for pre-commit and PR gates).
pub fn scan_diff(diff_text: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    for f in diff::parse(diff_text) {
        if f.binary || f.new_path.is_none() {
            continue;
        }
        for h in &f.hunks {
            for l in &h.lines {
                if l.kind == LineKind::Added
                    && let Some(n) = l.new_line
                    && let Some(found) = scan_line(f.path(), n, &l.text)
                {
                    out.push(found);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    // Assembled at run time so this file does not trip scanners itself.
    fn token() -> String {
        format!("ghp_{}", "a".repeat(36))
    }

    #[test]
    fn finds_secret_with_line_number() {
        let text = format!("fn main() {{}}\nlet t = \"{}\";\n", token());
        let f = scan_text("src/main.rs", &text);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line, 2);
        assert_eq!(f[0].path, "src/main.rs");
        assert!(f[0].title.contains("github-token"));
    }

    #[test]
    fn allow_marker_suppresses() {
        let text = format!("let t = \"{}\"; // {ALLOW_MARKER}\n", token());
        assert!(scan_text("a.rs", &text).is_empty());
    }

    #[test]
    fn placeholders_are_not_reported() {
        for line in [
            "key = \"AKIAIOSFODNN7EXAMPLE\"",
            "--from-literal=api-key=\"$ANTHROPIC_API_KEY\"",
            "password = \"${DB_PASSWORD}\"",
            "url: postgres://user:password@host:5432/db",
            "url: postgres://u:***@h/db",
            "token = \"<your-token-here>\"",
        ] {
            assert!(scan_text("x", line).is_empty(), "{line}");
        }
        // A real-looking URL credential is still reported.
        assert_eq!(
            scan_text("x", &format!("postgres://app:{}@db:5432/x", "Zq8vT2mWk")).len(),
            1
        );
    }

    #[test]
    fn skips_binary() {
        let text = format!("\0{}", token());
        assert!(scan_text("a.bin", &text).is_empty());
    }

    #[test]
    fn diff_scans_only_added_lines() {
        let t = token();
        let d = format!(
            "diff --git a/x.env b/x.env\n--- a/x.env\n+++ b/x.env\n@@ -1,2 +1,2 @@\n-OLD={t}\n+NEW={t}\n keep\n"
        );
        let f = scan_diff(&d);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line, 1);
        assert_eq!(f[0].path, "x.env");
    }
}
