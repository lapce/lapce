use floem::{
    View,
    event::listener,
    peniko::Color,
    style::CursorStyle,
    views::{Decorators, Label},
};
use url::Url;

use crate::{command::InternalCommand, listener::Listener, tracing::*};

fn strip_web_scheme(s: &str) -> Option<&str> {
    for prefix in ["https://", "http://"] {
        if let Some((head, tail)) = s.split_at_checked(prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            return Some(tail);
        }
    }
    None
}

/// Validates and canonicalizes a web URL, allowing only `http://` and `https://`
/// URLs with an explicit non-empty host and no control characters.
pub fn parse_web_uri(raw: &str) -> Option<Url> {
    // Reject control characters before parsing because WHATWG URL parsing
    // silently strips ASCII tab, CR, and LF anywhere in the input.
    if raw.chars().any(char::is_control) {
        return None;
    }

    let trimmed = raw.trim();
    // Require an explicit `http://` or `https://` authority prefix with a
    // non-slash start so WHATWG special-scheme recovery cannot accept
    // `http:example.com`, `https:///foo`, or `https://\server\share`.
    let rest = strip_web_scheme(trimmed)?;
    if rest.is_empty() || rest.starts_with(['/', '\\']) {
        return None;
    }

    let url = Url::parse(trimmed).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
        return None;
    }

    Some(url)
}

/// Opens `uri` with `open` only if it is a valid `http://` or `https://` web URL.
pub(crate) fn open_web_uri_with<E: std::fmt::Display>(
    uri: &str,
    open: impl FnOnce(&str) -> Result<(), E>,
) -> bool {
    if let Some(url) = parse_web_uri(uri) {
        match open(url.as_str()) {
            Ok(_) => {
                trace!(TraceLevel::TRACE, "opened web uri: {url:?}");
            }
            Err(e) => {
                trace!(
                    TraceLevel::ERROR,
                    "failed to open web uri: {url:?}, error: {e}"
                );
            }
        }
        return true;
    }

    if !uri.is_empty() {
        tracing::warn!("refusing to open non-web uri: {uri:?}");
    }
    false
}

pub fn web_link(
    text: impl Fn() -> String + 'static,
    uri: impl Fn() -> String + 'static,
    color: impl Fn() -> Color + 'static,
    internal_command: Listener<InternalCommand>,
) -> impl View {
    Label::new(text)
        .on_event_stop(listener::Click, move |_, _| {
            internal_command.send(InternalCommand::OpenWebUri { uri: uri() });
        })
        .style(move |s| {
            s.color(color())
                .hover(move |s| s.cursor(CursorStyle::Pointer))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened_uri(raw: &str) -> Option<String> {
        let mut opened = None;
        let called = open_web_uri_with(raw, |uri| -> Result<(), &'static str> {
            opened = Some(uri.to_string());
            Ok(())
        });
        assert_eq!(called, opened.is_some());
        opened
    }

    #[test]
    fn open_web_uri_opens_valid_http_and_https_urls() {
        let cases = [
            (
                "https://github.com/lapce/lapce",
                "https://github.com/lapce/lapce",
            ),
            (
                "http://localhost:8080/docs?a=1#top",
                "http://localhost:8080/docs?a=1#top",
            ),
            (
                "HTTPS://Example.COM/org/repo",
                "https://example.com/org/repo",
            ),
            ("http://127.0.0.1:3000", "http://127.0.0.1:3000/"),
            ("http://[::1]:8080/", "http://[::1]:8080/"),
            (
                "  https://github.com/lapce/lapce  ",
                "https://github.com/lapce/lapce",
            ),
            (
                "https://github.com/org/repo/blob/abc/my file.txt#L1",
                "https://github.com/org/repo/blob/abc/my%20file.txt#L1",
            ),
        ];

        for (input, expected) in cases {
            assert_eq!(
                opened_uri(input).as_deref(),
                Some(expected),
                "expected valid web URI for {input:?}"
            );
        }
    }

    #[test]
    fn open_web_uri_rejects_non_web_schemes_and_paths() {
        let cases = [
            "file:///etc/passwd",
            "file://localhost/etc/passwd",
            "FILE:///C:/Windows/System32/calc.exe",
            "/etc/passwd",
            "./script.sh",
            "../secret.txt",
            r"C:\Windows\System32\calc.exe",
            r"\\attacker\share\payload.exe",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "ssh://host",
            "vscode://file/etc/passwd",
            "ms-msdt:/id PCWDiagnostic",
            "cmd:/c calc",
            "ftp://example.com/file",
            "mailto:user@example.com",
        ];

        for input in cases {
            assert_eq!(
                opened_uri(input),
                None,
                "expected non-web URI to be rejected: {input:?}"
            );
        }
    }

    #[test]
    fn open_web_uri_rejects_empty_and_malformed_web_urls() {
        let cases = [
            "",
            "   ",
            "http://",
            "https://",
            "https:///foo",
            "https:///etc/passwd",
            r"https://\attacker\share",
            r"http://\\attacker\share",
            "http:example.com",
            "http:foo",
            "https:example.com",
            "http:/example.com",
            r"http:\\example.com",
            "https://:8080/path",
            "https://?query=1",
            "https://#fragment",
            "https://user@",
            "https://user:pass@\\foo",
            "https://example .com",
            "https://example.com:99999",
            "🦀",
            "é://example.com",
        ];

        for input in cases {
            assert_eq!(
                opened_uri(input),
                None,
                "expected malformed URI to be rejected: {input:?}"
            );
        }
    }

    #[test]
    fn parse_web_uri_returns_normalized_http_or_https_url() {
        let parsed = parse_web_uri("HTTPS://Example.COM:8443/a/b?x=1#y")
            .expect("expected valid https url");
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("example.com"));
        assert_eq!(parsed.port(), Some(8443));
        assert_eq!(parsed.as_str(), "https://example.com:8443/a/b?x=1#y");
    }

    #[test]
    fn open_web_uri_rejects_control_characters() {
        let cases = [
            "ht\ttp://example.com",
            "https://example.com/\r\nfoo",
            "https://example.com/\n",
            "https://example.com/\r",
            "https://example.com/\0foo",
            "\thttps://example.com",
            "https://example.com\t",
            "\nhttps://example.com",
            "https://example.com\x7f",
            "https://\x01example.com",
        ];

        for input in cases {
            assert_eq!(
                opened_uri(input),
                None,
                "expected control-character URI to be rejected: {input:?}"
            );
        }
    }
}
