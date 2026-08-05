//! HTTP-level integration tests against an in-process wiremock server.
//! These must never contact real Overpass instances.

use std::time::Duration;

use overpass_rs::{Error, OverpassClient};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const OK_BODY: &str = r#"{
    "version": 0.6,
    "generator": "Overpass API 0.7.62.11 87bfad18",
    "osm3s": {
        "timestamp_osm_base": "2026-08-05T20:32:36Z",
        "copyright": "The data included in this document is from www.openstreetmap.org. The data is made available under ODbL."
    },
    "elements": [
        {"type": "node", "id": 1, "lat": 42.7957187, "lon": 13.5690032, "tags": {"name": "Foo"}}
    ]
}"#;

const SYNTAX_400_BODY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html><head><title>OSM3S Response</title></head>
<body>
<p>The data included in this document is from www.openstreetmap.org.</p>
<p><strong style="color:#FF0000">Error</strong>: line 1: parse error: ')' expected - ';' found. </p>
<p><strong style="color:#FF0000">Error</strong>: line 2: parse error: Unexpected end of input. </p>
</body></html>"#;

const BUSY_HTML_BODY: &str = r#"<html><body>
<p><strong style="color:#FF0000">Error</strong>: runtime error: open64: 0 Success /osm3s_osm_base Dispatcher_Client::request_read_and_idx::timeout. The server is probably too busy to handle your request. </p>
</body></html>"#;

/// A client with millisecond backoff so tests stay fast.
fn client_for(endpoints: Vec<String>, max_attempts: u32) -> OverpassClient {
    OverpassClient::builder()
        .endpoints(endpoints)
        .max_attempts(max_attempts)
        .base_delay(Duration::from_millis(1))
        .max_delay(Duration::from_millis(4))
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client builds")
}

fn interpreter_url(server: &MockServer) -> String {
    format!("{}/api/interpreter", server.uri())
}

#[tokio::test]
async fn success_path_sends_form_data_and_parses() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/interpreter"))
        .and(body_string_contains("data="))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let response = client.query("[out:json];node(1);out;").await.unwrap();
    assert_eq!(response.elements.len(), 1);
    assert_eq!(response.elements[0].name(), Some("Foo"));
    assert_eq!(
        response.osm3s.unwrap().timestamp_osm_base.as_deref(),
        Some("2026-08-05T20:32:36Z")
    );
}

#[tokio::test]
async fn runtime_error_remark_on_200_is_an_error_with_partial_payload() {
    let body = r#"{
        "version": 0.6,
        "generator": "Overpass API 0.7.62.11 87bfad18",
        "osm3s": {"timestamp_osm_base": "2026-08-05T20:32:36Z", "copyright": "ODbL"},
        "elements": [{"type": "node", "id": 7, "lat": 1.0, "lon": 2.0}],
        "remark": "runtime error: Query timed out in \"query\" at line 1 after 2 seconds."
    }"#;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .expect(1) // permanent: no retry
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let err = client.query("[out:json][timeout:1];...").await.unwrap_err();
    match err {
        Error::Runtime { remark, partial } => {
            assert!(remark.starts_with("runtime error: Query timed out"));
            assert_eq!(partial.elements.len(), 1);
            assert_eq!(partial.elements[0].id(), Some(7));
        }
        other => panic!("expected Runtime error, got: {other:?}"),
    }
}

#[tokio::test]
async fn runtime_remark_is_kept_as_warning_not_error() {
    let body = r#"{"elements": [], "remark": "runtime remark: area creation is pending"}"#;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let response = client.query("q").await.unwrap();
    assert_eq!(
        response.warning(),
        Some("runtime remark: area creation is pending")
    );
}

#[tokio::test]
async fn html_400_is_syntax_error_and_never_fails_over() {
    let bad = MockServer::start().await;
    let never_hit = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_raw(SYNTAX_400_BODY, "text/html"))
        .expect(1) // exactly one attempt: no retry on 400
        .mount(&bad)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(0) // the second endpoint must never be contacted
        .mount(&never_hit)
        .await;

    let client = client_for(vec![interpreter_url(&bad), interpreter_url(&never_hit)], 5);
    let err = client.query("[out:json];node(1;out;").await.unwrap_err();
    match err {
        Error::Syntax { messages } => {
            assert_eq!(messages.len(), 2);
            assert!(messages[0].contains("')' expected"));
            assert!(messages[1].contains("Unexpected end of input"));
        }
        other => panic!("expected Syntax error, got: {other:?}"),
    }
}

#[tokio::test]
async fn rate_limited_429_fails_over_to_next_endpoint() {
    let limited = MockServer::start().await;
    let healthy = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).set_body_raw("rate limited", "text/html"))
        .expect(1)
        .mount(&limited)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(1)
        .mount(&healthy)
        .await;

    let client = client_for(
        vec![interpreter_url(&limited), interpreter_url(&healthy)],
        3,
    );
    let response = client.query("q").await.unwrap();
    assert_eq!(response.elements.len(), 1);
}

#[tokio::test]
async fn retry_after_delta_seconds_is_honored() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "1")
                .set_body_raw("rate limited", "text/plain"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let started = std::time::Instant::now();
    client.query("q").await.unwrap();
    // The 1 ms backoff config must be floored by the 1 s Retry-After.
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "retried after only {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn retry_after_http_date_is_honored() {
    let retry_at = std::time::SystemTime::now() + Duration::from_secs(2);
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", httpdate::fmt_http_date(retry_at))
                .set_body_raw("rate limited", "text/plain"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let started = std::time::Instant::now();
    client.query("q").await.unwrap();
    // fmt_http_date truncates to whole seconds: a now+2s date is 1–2 s away.
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "retried after only {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn gateway_timeout_504_is_retried_then_succeeds() {
    let server = MockServer::start().await;
    // First request: 504 dispatcher-busy page; afterwards: success.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(504).set_body_raw(BUSY_HTML_BODY, "text/html"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let response = client.query("q").await.unwrap();
    assert_eq!(response.elements.len(), 1);
}

#[tokio::test]
async fn busy_html_body_on_200_is_retried_not_a_json_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(BUSY_HTML_BODY, "text/html"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(OK_BODY, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let response = client.query("q").await.unwrap();
    assert_eq!(response.elements.len(), 1);
}

#[tokio::test]
async fn all_endpoints_failing_exhausts_the_attempt_budget() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_raw("boom", "text/plain"))
        .expect(3) // exactly the attempt budget, no more
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let err = client.query("q").await.unwrap_err();
    match err {
        Error::AllEndpointsFailed { attempts } => {
            assert_eq!(attempts.len(), 3);
            assert!(matches!(attempts[0].1, Error::Server { status: 500, .. }));
        }
        other => panic!("expected AllEndpointsFailed, got: {other:?}"),
    }
}

#[tokio::test]
async fn invalid_json_on_200_is_a_permanent_json_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("{not json", "application/json"))
        .expect(1) // permanent: no retry
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let err = client.query("q").await.unwrap_err();
    match err {
        Error::Json { snippet, .. } => assert!(snippet.contains("{not json")),
        other => panic!("expected Json error, got: {other:?}"),
    }
}

#[tokio::test]
async fn status_endpoint_is_fetched_and_parsed() {
    let server = MockServer::start().await;
    let status_text = "Connected as: 2689559040\n\
                       Current time: 2026-08-05T20:36:00Z\n\
                       Announced endpoint: lambert.openstreetmap.de/\n\
                       Rate limit: 2\n\
                       2 slots available now.\n\
                       Currently running queries (pid, space limit, time limit, start time):\n";
    Mock::given(method("GET"))
        .and(path("/api/status"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(status_text, "text/plain"))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    let status = client.status().await.unwrap();
    assert_eq!(status.rate_limit, Some(2));
    assert_eq!(status.slots_available, Some(2));
    assert_eq!(status.connected_as.as_deref(), Some("2689559040"));
}

#[tokio::test]
async fn kill_my_queries_hits_the_right_path() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/kill_my_queries"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let client = client_for(vec![interpreter_url(&server)], 3);
    client.kill_my_queries().await.unwrap();
}
