//! Error taxonomy for this crate.

use std::time::Duration;

use crate::model::OverpassResponse;

/// Result type used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// All errors this crate produces.
///
/// The retry/failover machinery in
/// [`OverpassClient::query`](crate::OverpassClient::query) only retries
/// *transient* errors — see [`Error::is_retryable`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The query was rejected as malformed (HTTP 400, or a `parse error`
    /// reported in an HTML error page). Permanent — never retried and never
    /// failed over to another endpoint.
    #[error("Overpass QL syntax error: {}", .messages.join("; "))]
    Syntax {
        /// One message per parse-error line reported by the server.
        messages: Vec<String>,
    },

    /// Rate limited (HTTP 429): all request slots for your IP are in use.
    /// Transient — retried with backoff / failed over.
    #[error("Overpass rate limit hit (HTTP 429)")]
    TooManyRequests {
        /// Parsed `Retry-After` header (delta-seconds or HTTP-date form),
        /// if present. Overpass does not reliably send one.
        retry_after: Option<Duration>,
    },

    /// Server-side failure: 5xx (a 504 "dispatcher too busy" is the most
    /// common), or an HTML "server too busy" page served with a 2xx status
    /// (observed live from public mirrors). Transient — retried with
    /// backoff / failed over.
    #[error("Overpass server error (HTTP {status}): {}", .messages.join("; "))]
    Server {
        /// HTTP status code the body arrived with.
        status: u16,
        /// Human-readable messages extracted from the error page.
        messages: Vec<String>,
    },

    /// The server reported a `runtime error:` remark on an HTTP 200 response
    /// (query timeout, out-of-memory, …). The result is incomplete;
    /// whatever the server emitted before dying is preserved in `partial`.
    /// Permanent for this query — not retried.
    #[error("Overpass runtime error: {remark}")]
    Runtime {
        /// The full remark message from the server.
        remark: String,
        /// The (possibly partially filled) response body.
        partial: Box<OverpassResponse>,
    },

    /// HTTP transport error (connect failure, client-side timeout, …).
    /// Transient — retried / failed over.
    #[error("http transport error: {0}")]
    Http(#[from] reqwest::Error),

    /// The server sent a 2xx JSON body that failed to deserialize.
    /// Permanent — not retried.
    #[error("invalid JSON from Overpass: {message}; body starts with: {snippet}")]
    Json {
        /// The underlying serde error message.
        message: String,
        /// The first few hundred bytes of the offending body.
        snippet: String,
    },

    /// Invalid client configuration (e.g. an empty endpoint list).
    #[error("configuration error: {0}")]
    Config(String),

    /// The global attempt budget was exhausted without any endpoint
    /// succeeding. Contains every `(endpoint, error)` attempt in order.
    #[error("all Overpass endpoints failed after {} attempt(s); last error: {}",
        .attempts.len(),
        .attempts.last().map(|(ep, e)| format!("{ep}: {e}")).unwrap_or_else(|| "none".into()))]
    AllEndpointsFailed {
        /// Every attempt made, as `(endpoint URL, error)` pairs.
        attempts: Vec<(String, Error)>,
    },
}

impl Error {
    /// Whether this error is transient, i.e. worth retrying or failing over
    /// to another endpoint.
    ///
    /// Transport errors, HTTP 429 and 5xx (and HTML "too busy" pages served
    /// with a 2xx status) are transient. Syntax errors, runtime errors and
    /// JSON errors are permanent: they would fail identically on every
    /// mirror, so retrying them only wastes donated server capacity.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Http(_) | Error::TooManyRequests { .. } => true,
            Error::Server { status, .. } => *status >= 500 || (200..300).contains(status),
            _ => false,
        }
    }
}

/// Extract the human-readable error messages from an Overpass XHTML error
/// page. Overpass reports errors (even for `[out:json]` queries) as
/// `<p><strong style="color:#FF0000">Error</strong>: message </p>` blocks,
/// one per error. Plain string scanning — the format is fixed enough that an
/// HTML parser would be overkill.
pub(crate) fn html_error_messages(body: &str) -> Vec<String> {
    let mut messages = Vec::new();
    for chunk in body.split("<p>").skip(1) {
        let paragraph = chunk.split("</p>").next().unwrap_or(chunk);
        let Some(close) = paragraph.find("</strong>") else {
            continue;
        };
        if !paragraph[..close].contains("Error") {
            continue;
        }
        let mut msg = paragraph[close + "</strong>".len()..].trim();
        msg = msg.strip_prefix(':').unwrap_or(msg).trim();
        if !msg.is_empty() {
            messages.push(decode_entities(msg));
        }
    }
    messages
}

/// Decode the XML/HTML entities Overpass emits in its XHTML error pages, so
/// server messages quoting tokens (e.g. `&quot;)&quot; found`) read cleanly.
fn decode_entities(s: &str) -> String {
    // `&amp;` last, so `&amp;quot;` decodes to the literal `&quot;`.
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A short prefix of a response body, for error context.
pub(crate) fn snippet(body: &str) -> String {
    body.trim().chars().take(240).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTAX_400: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html><head><title>OSM3S Response</title></head>
<body>
<p>The data included in this document is from www.openstreetmap.org. The data is made available under ODbL.</p>
<p><strong style="color:#FF0000">Error</strong>: line 1: parse error: ')' expected - ';' found. </p>
<p><strong style="color:#FF0000">Error</strong>: line 2: parse error: Unexpected end of input. </p>
</body></html>"#;

    #[test]
    fn extracts_all_error_lines_from_xhtml() {
        let msgs = html_error_messages(SYNTAX_400);
        assert_eq!(
            msgs,
            vec![
                "line 1: parse error: ')' expected - ';' found.",
                "line 2: parse error: Unexpected end of input.",
            ]
        );
    }

    #[test]
    fn extracts_busy_message_from_504_page() {
        let body = r#"<html><body>
<p><strong style="color:#FF0000">Error</strong>: runtime error: open64: 0 Success /osm3s_osm_base Dispatcher_Client::request_read_and_idx::timeout. The server is probably too busy to handle your request. </p>
</body></html>"#;
        let msgs = html_error_messages(body);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].contains("too busy"));
    }

    #[test]
    fn decodes_xml_entities_in_error_messages() {
        let body = r#"<p><strong style="color:#FF0000">Error</strong>: line 1: parse error: Value expected - &quot;)&quot; found. </p>"#;
        assert_eq!(
            html_error_messages(body),
            vec![r#"line 1: parse error: Value expected - ")" found."#]
        );

        // A double-escaped entity decodes exactly one level.
        assert_eq!(
            decode_entities("&amp;quot; &lt;x&gt; &apos;y&#39; &amp;"),
            r#"&quot; <x> 'y' &"#
        );
    }

    #[test]
    fn garbage_input_yields_no_messages_without_panicking() {
        assert!(html_error_messages("").is_empty());
        assert!(html_error_messages("<p>no strong here</p>").is_empty());
        assert!(html_error_messages("<p><strong>Warning</strong>: nope</p>").is_empty());
        assert!(html_error_messages("total garbage <strong> </p> <p>").is_empty());
    }

    #[test]
    fn retryability_classification() {
        assert!(!Error::Syntax { messages: vec![] }.is_retryable());
        assert!(Error::TooManyRequests { retry_after: None }.is_retryable());
        assert!(
            Error::Server {
                status: 504,
                messages: vec![]
            }
            .is_retryable()
        );
        assert!(
            // HTML "too busy" body served with HTTP 200
            Error::Server {
                status: 200,
                messages: vec![]
            }
            .is_retryable()
        );
        assert!(
            !Error::Server {
                status: 404,
                messages: vec![]
            }
            .is_retryable()
        );
        assert!(
            !Error::Json {
                message: String::new(),
                snippet: String::new()
            }
            .is_retryable()
        );
    }
}
