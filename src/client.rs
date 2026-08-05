//! The async Overpass client: endpoints, retry policy, status endpoint.

use std::time::Duration;

use tracing::{debug, warn};

use crate::error::{Error, Result, html_error_messages, snippet};
use crate::model::OverpassResponse;

/// Public Overpass endpoints tried in order by the default client.
///
/// Note: mirrors have different data staleness and rate rules; if data
/// currency matters to you, configure a single endpoint explicitly.
pub const DEFAULT_ENDPOINTS: &[&str] = &[
    "https://overpass-api.de/api/interpreter",
    "https://overpass.kumi.systems/api/interpreter",
    "https://overpass.openstreetmap.fr/api/interpreter",
];

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(200);
const DEFAULT_MAX_ATTEMPTS: u32 = 3;
const DEFAULT_BASE_DELAY: Duration = Duration::from_secs(1);
const DEFAULT_MAX_DELAY: Duration = Duration::from_secs(60);
/// Never sleep longer than this, even when a `Retry-After` header asks for it.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(120);

/// Client for talking to an Overpass API instance.
///
/// Construct with [`OverpassClient::new`] for sensible defaults, or
/// [`OverpassClient::builder`] for full control:
///
/// ```no_run
/// use std::time::Duration;
/// use overpass_rs::OverpassClient;
///
/// # fn main() -> overpass_rs::Result<()> {
/// let client = OverpassClient::builder()
///     .endpoint("https://overpass.example.com/api/interpreter")
///     .timeout(Duration::from_secs(300))
///     .max_attempts(5)
///     .user_agent("my-app/1.0 (contact@example.com)")
///     .build()?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct OverpassClient {
    http: reqwest::Client,
    endpoints: Vec<String>,
    timeout: Duration,
    max_attempts: u32,
    base_delay: Duration,
    max_delay: Duration,
}

impl Default for OverpassClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OverpassClient {
    /// Construct a client with the public Overpass endpoints (with fallback)
    /// and default retry settings.
    pub fn new() -> Self {
        // With rustls and a static, ASCII user agent the reqwest builder has
        // no failure path in practice; builder() is the fallible route.
        OverpassClientBuilder::new()
            .build()
            .expect("default reqwest client construction cannot fail")
    }

    /// Start configuring a client.
    pub fn builder() -> OverpassClientBuilder {
        OverpassClientBuilder::new()
    }

    /// The configured endpoint list.
    pub fn endpoints(&self) -> &[String] {
        &self.endpoints
    }

    /// Run a raw Overpass-QL query and return the parsed JSON response.
    ///
    /// Retry/failover policy: transient errors (transport failures, HTTP 429,
    /// 5xx and "server too busy" pages) are retried across the configured
    /// endpoints with exponential backoff and jitter, up to the global
    /// attempt budget (`max_attempts`). Permanent errors — QL syntax errors
    /// (HTTP 400), `runtime error:` remarks and JSON errors — are returned
    /// immediately without hitting any further endpoint.
    ///
    /// An HTTP 200 with a `remark` starting with `runtime error:` (query
    /// timeout / out-of-memory) is returned as [`Error::Runtime`], with the
    /// partial payload preserved; a non-fatal `runtime remark:` is logged and
    /// kept on [`OverpassResponse::warning`].
    pub async fn query(&self, query: &str) -> Result<OverpassResponse> {
        // Hand-rolled backoff loop instead of a retry crate: we rotate
        // through *multiple endpoints* under a single global attempt budget,
        // which per-operation retry combinators don't model well.
        let mut attempts: Vec<(String, Error)> = Vec::new();
        let mut delay = self.base_delay;
        let budget = self.max_attempts.max(1);

        'budget: while (attempts.len() as u32) < budget {
            for endpoint in &self.endpoints {
                debug!(endpoint = %endpoint, attempt = attempts.len() + 1, "Overpass query");
                let err = match self.query_endpoint(endpoint, query).await {
                    Ok(response) => return Ok(response),
                    Err(e) if e.is_retryable() => e,
                    Err(e) => return Err(e),
                };
                warn!(endpoint = %endpoint, error = %err, "Overpass attempt failed");

                // A Retry-After header (rare, but honored) acts as a floor
                // for the next delay, capped so a bogus value cannot hang us.
                let retry_after = match &err {
                    Error::TooManyRequests {
                        retry_after: Some(d),
                    } => Some((*d).min(MAX_RETRY_AFTER)),
                    _ => None,
                };
                attempts.push((endpoint.clone(), err));
                if attempts.len() as u32 >= budget {
                    break 'budget;
                }

                let mut wait = jittered(delay);
                if let Some(floor) = retry_after {
                    wait = wait.max(floor);
                }
                tokio::time::sleep(wait).await;
                delay = (delay * 2).min(self.max_delay);
            }
        }
        Err(Error::AllEndpointsFailed { attempts })
    }

    async fn query_endpoint(&self, endpoint: &str, query: &str) -> Result<OverpassResponse> {
        // Form-encoded `data=<query>` is the documented interface all
        // reference clients use (overpy, osmnx, overpass turbo).
        let response = self
            .http
            .post(endpoint)
            .form(&[("data", query)])
            .timeout(self.timeout)
            .send()
            .await?;
        let status = response.status();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after);
        let body = response.text().await?;

        match status.as_u16() {
            400 => {
                return Err(Error::Syntax {
                    messages: messages_or_snippet(&body),
                });
            }
            429 => return Err(Error::TooManyRequests { retry_after }),
            s if !status.is_success() => {
                return Err(Error::Server {
                    status: s,
                    messages: messages_or_snippet(&body),
                });
            }
            _ => {}
        }

        let trimmed = body.trim_start();
        if !trimmed.starts_with('{') {
            // 2xx with a non-JSON body: mirrors have been observed serving
            // HTML error pages ("server too busy", even syntax errors) with
            // HTTP 200. Classify from the extracted messages.
            let messages = html_error_messages(&body);
            if messages.iter().any(|m| m.contains("parse error")) {
                return Err(Error::Syntax { messages });
            }
            return Err(Error::Server {
                status: status.as_u16(),
                messages: if messages.is_empty() {
                    vec![snippet(&body)]
                } else {
                    messages
                },
            });
        }

        let parsed: OverpassResponse = serde_json::from_str(trimmed).map_err(|e| Error::Json {
            message: e.to_string(),
            snippet: snippet(&body),
        })?;

        if let Some(remark) = &parsed.remark {
            if remark.starts_with("runtime error:") {
                return Err(Error::Runtime {
                    remark: remark.clone(),
                    partial: Box::new(parsed),
                });
            }
            warn!(remark = %remark, "Overpass returned a remark");
        }
        Ok(parsed)
    }

    /// Fetch and parse `/api/status` from the first configured endpoint.
    ///
    /// The status text tells you your rate limit and how many request slots
    /// are free (or when the next one frees up). Treat it as advisory: on
    /// load-balanced instances the status backend may differ from the one
    /// your query lands on, and the format has changed between server
    /// versions — the parser is deliberately lenient.
    pub async fn status(&self) -> Result<ApiStatus> {
        let url = sibling_url(self.first_endpoint()?, "status");
        let response = self.http.get(&url).timeout(self.timeout).send().await?;
        let status = response.status();
        let body = response.text().await?;
        if !status.is_success() {
            return Err(Error::Server {
                status: status.as_u16(),
                messages: vec![snippet(&body)],
            });
        }
        Ok(ApiStatus::parse(&body))
    }

    /// Ask the server to kill all queries currently running for your IP
    /// (`/api/kill_my_queries` on the first configured endpoint).
    ///
    /// Useful after a client-side timeout: the abandoned query keeps burning
    /// one of your rate-limit slots server-side until it finishes or is
    /// killed.
    pub async fn kill_my_queries(&self) -> Result<()> {
        let url = sibling_url(self.first_endpoint()?, "kill_my_queries");
        let response = self.http.get(&url).timeout(self.timeout).send().await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Server {
                status: status.as_u16(),
                messages: vec![snippet(&body)],
            });
        }
        Ok(())
    }

    fn first_endpoint(&self) -> Result<&str> {
        self.endpoints
            .first()
            .map(String::as_str)
            .ok_or_else(|| Error::Config("no endpoints configured".into()))
    }
}

/// Configures and builds an [`OverpassClient`].
#[derive(Debug, Clone)]
pub struct OverpassClientBuilder {
    endpoints: Vec<String>,
    timeout: Duration,
    max_attempts: u32,
    base_delay: Duration,
    max_delay: Duration,
    user_agent: Option<String>,
    http: Option<reqwest::Client>,
}

impl Default for OverpassClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl OverpassClientBuilder {
    /// Start from the defaults (public mirrors, 200 s timeout, 3 attempts).
    pub fn new() -> Self {
        Self {
            endpoints: DEFAULT_ENDPOINTS.iter().map(|s| s.to_string()).collect(),
            timeout: DEFAULT_TIMEOUT,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            base_delay: DEFAULT_BASE_DELAY,
            max_delay: DEFAULT_MAX_DELAY,
            user_agent: None,
            http: None,
        }
    }

    /// Use a single endpoint (replaces the default mirror list).
    pub fn endpoint(self, url: impl Into<String>) -> Self {
        self.endpoints([url.into()])
    }

    /// Replace the endpoint list. Endpoints are tried in order on transient
    /// failures.
    pub fn endpoints<I, S>(mut self, endpoints: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.endpoints = endpoints.into_iter().map(Into::into).collect();
        self
    }

    /// Per-request HTTP timeout (default: 200 s).
    ///
    /// Keep it *above* your query's `[timeout:n]` setting (server default
    /// 180 s) plus ~15 s of server-side queueing, otherwise the client gives
    /// up while the server keeps burning one of your rate-limit slots.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Global attempt budget per [`OverpassClient::query`] call, counting
    /// every request to every endpoint (default: 3, minimum 1).
    pub fn max_attempts(mut self, max_attempts: u32) -> Self {
        self.max_attempts = max_attempts;
        self
    }

    /// Initial backoff delay before the first retry (default: 1 s). The
    /// delay doubles per attempt with jitter applied.
    pub fn base_delay(mut self, base_delay: Duration) -> Self {
        self.base_delay = base_delay;
        self
    }

    /// Upper bound on the backoff delay (default: 60 s).
    pub fn max_delay(mut self, max_delay: Duration) -> Self {
        self.max_delay = max_delay;
        self
    }

    /// Custom `User-Agent`. OSMF policy asks applications to identify
    /// *themselves* (with contact info), not just the library — please set
    /// this in anything you deploy. Ignored when a custom HTTP client is
    /// injected via [`http_client`](Self::http_client).
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = Some(user_agent.into());
        self
    }

    /// Inject a pre-configured `reqwest::Client` (proxies, TLS settings,
    /// connection pools, …). The builder's `user_agent` is not applied to an
    /// injected client; per-request timeouts still are.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.http = Some(client);
        self
    }

    /// Build the client. Fails on invalid configuration (empty endpoint
    /// list) or if the underlying HTTP client cannot be constructed.
    pub fn build(self) -> Result<OverpassClient> {
        if self.endpoints.is_empty() {
            return Err(Error::Config("endpoint list must not be empty".into()));
        }
        let http = match self.http {
            Some(client) => client,
            None => reqwest::Client::builder()
                .user_agent(self.user_agent.unwrap_or_else(|| {
                    concat!(
                        "overpass-rs/",
                        env!("CARGO_PKG_VERSION"),
                        " (https://github.com/Liohtml/overpass-rs)"
                    )
                    .to_string()
                }))
                .build()
                .map_err(Error::Http)?,
        };
        Ok(OverpassClient {
            http,
            endpoints: self.endpoints,
            timeout: self.timeout,
            max_attempts: self.max_attempts,
            base_delay: self.base_delay,
            max_delay: self.max_delay,
        })
    }
}

/// Parsed `/api/status` output. All fields are optional because the text
/// format has changed across server versions; unparseable lines are simply
/// skipped and the full text is kept in [`ApiStatus::raw`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ApiStatus {
    /// Your (hashed) client identity, from `Connected as:`.
    pub connected_as: Option<String>,
    /// Server clock, from `Current time:`.
    pub current_time: Option<String>,
    /// Backend actually answering, from `Announced endpoint:` — on
    /// load-balanced instances this may differ per request.
    pub announced_endpoint: Option<String>,
    /// Concurrent request slots per IP; `Some(0)` means unlimited.
    pub rate_limit: Option<u32>,
    /// Slots free right now, from `N slots available now.`.
    pub slots_available: Option<u32>,
    /// Seconds until busy slots free up, one entry per
    /// `Slot available after: …, in N seconds.` line.
    pub slot_available_in: Vec<u64>,
    /// The unparsed status text.
    pub raw: String,
}

impl ApiStatus {
    /// Leniently parse `/api/status` text output.
    pub fn parse(text: &str) -> Self {
        let mut status = ApiStatus {
            raw: text.to_string(),
            ..ApiStatus::default()
        };
        for line in text.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("Connected as:") {
                status.connected_as = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Current time:") {
                status.current_time = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Announced endpoint:") {
                status.announced_endpoint = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("Rate limit:") {
                status.rate_limit = v.trim().parse().ok();
            } else if line.contains("slots available now") || line.contains("slot available now") {
                status.slots_available =
                    line.split_whitespace().next().and_then(|n| n.parse().ok());
            } else if line.starts_with("Slot available after:") {
                if let Some(rest) = line.split(", in ").nth(1) {
                    if let Some(secs) = rest.split_whitespace().next() {
                        if let Ok(secs) = secs.parse() {
                            status.slot_available_in.push(secs);
                        }
                    }
                }
            }
        }
        status
    }
}

/// Messages extracted from an HTML error page, or a body snippet as a
/// fallback so the error is never empty.
fn messages_or_snippet(body: &str) -> Vec<String> {
    let messages = html_error_messages(body);
    if messages.is_empty() {
        vec![snippet(body)]
    } else {
        messages
    }
}

/// Derive a sibling API URL (`…/api/status`, `…/api/kill_my_queries`) from an
/// interpreter endpoint URL.
fn sibling_url(endpoint: &str, name: &str) -> String {
    match endpoint.rfind("/interpreter") {
        Some(i) => format!("{}/{}", &endpoint[..i], name),
        None => format!("{}/{}", endpoint.trim_end_matches('/'), name),
    }
}

/// Parse a `Retry-After` header value in either RFC 9110 form:
/// delta-seconds (`120`) or an HTTP-date (`Wed, 05 Aug 2026 21:00:00 GMT`).
/// A date in the past yields `None`.
fn parse_retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(secs) = value.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let when = httpdate::parse_http_date(value).ok()?;
    when.duration_since(std::time::SystemTime::now()).ok()
}

/// Apply jitter: scale a delay to a pseudo-random 50–100 % of its value.
/// Derived from sub-microsecond clock noise to avoid a `rand` dependency —
/// crypto-quality randomness is unnecessary for backoff spreading.
fn jittered(delay: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let fraction = f64::from(nanos % 1_000) / 1_000.0;
    delay.mul_f64(0.5 + 0.5 * fraction)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_configures_client() {
        let c = OverpassClient::builder()
            .endpoints(["https://example.com/api/interpreter"])
            .timeout(Duration::from_secs(60))
            .max_attempts(7)
            .build()
            .unwrap();
        assert_eq!(c.endpoints(), ["https://example.com/api/interpreter"]);
        assert_eq!(c.timeout, Duration::from_secs(60));
        assert_eq!(c.max_attempts, 7);
    }

    #[test]
    fn builder_rejects_empty_endpoints() {
        let err = OverpassClient::builder()
            .endpoints(Vec::<String>::new())
            .build()
            .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
    }

    #[test]
    fn default_client_does_not_panic() {
        let c = OverpassClient::new();
        assert_eq!(c.endpoints().len(), DEFAULT_ENDPOINTS.len());
    }

    #[test]
    fn sibling_url_derivation() {
        assert_eq!(
            sibling_url("https://overpass-api.de/api/interpreter", "status"),
            "https://overpass-api.de/api/status"
        );
        assert_eq!(
            sibling_url("https://example.com/overpass/", "kill_my_queries"),
            "https://example.com/overpass/kill_my_queries"
        );
    }

    #[test]
    fn retry_after_parses_delta_seconds_and_http_date() {
        assert_eq!(parse_retry_after(" 120 "), Some(Duration::from_secs(120)));
        assert_eq!(parse_retry_after("0"), Some(Duration::ZERO));

        let future = std::time::SystemTime::now() + Duration::from_secs(30);
        let parsed =
            parse_retry_after(&httpdate::fmt_http_date(future)).expect("future HTTP-date parses");
        // fmt_http_date truncates to whole seconds, so allow that slack.
        assert!(parsed > Duration::from_secs(28) && parsed <= Duration::from_secs(30));

        let past = std::time::SystemTime::now() - Duration::from_secs(30);
        assert_eq!(parse_retry_after(&httpdate::fmt_http_date(past)), None);
        assert_eq!(parse_retry_after("not a date"), None);
    }

    #[test]
    fn jitter_stays_within_bounds() {
        for _ in 0..100 {
            let d = jittered(Duration::from_secs(10));
            assert!(d >= Duration::from_secs(5));
            assert!(d <= Duration::from_secs(10));
        }
    }

    #[test]
    fn parses_idle_status() {
        let text = "Connected as: 2689559040\n\
                    Current time: 2026-08-05T20:36:00Z\n\
                    Announced endpoint: lambert.openstreetmap.de/\n\
                    Rate limit: 2\n\
                    2 slots available now.\n\
                    Currently running queries (pid, space limit, time limit, start time):\n";
        let s = ApiStatus::parse(text);
        assert_eq!(s.connected_as.as_deref(), Some("2689559040"));
        assert_eq!(s.current_time.as_deref(), Some("2026-08-05T20:36:00Z"));
        assert_eq!(
            s.announced_endpoint.as_deref(),
            Some("lambert.openstreetmap.de/")
        );
        assert_eq!(s.rate_limit, Some(2));
        assert_eq!(s.slots_available, Some(2));
        assert!(s.slot_available_in.is_empty());
    }

    #[test]
    fn parses_busy_status_with_slot_waits() {
        let text = "Rate limit: 2\n\
                    Slot available after: 2026-08-05T20:40:12Z, in 137 seconds.\n\
                    Slot available after: 2026-08-05T20:41:00Z, in 185 seconds.\n";
        let s = ApiStatus::parse(text);
        assert_eq!(s.rate_limit, Some(2));
        assert_eq!(s.slots_available, None);
        assert_eq!(s.slot_available_in, vec![137, 185]);
    }

    #[test]
    fn parses_unlimited_rate_limit_and_garbage() {
        let s = ApiStatus::parse("Rate limit: 0\n1 slot available now.\n");
        assert_eq!(s.rate_limit, Some(0));
        assert_eq!(s.slots_available, Some(1));

        let s = ApiStatus::parse("completely unexpected ✨ output\n\nRate limit: soon");
        assert_eq!(s.rate_limit, None);
        assert_eq!(s.slots_available, None);
        assert!(s.raw.contains("unexpected"));
    }
}
