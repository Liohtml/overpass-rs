# Changelog

All notable changes to this project will be documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0] - 2026-08-05

### Added
- `Area` and `Count` element variants, plus an `Element::Unknown(serde_json::Value)`
  catch-all: one unexpected element kind no longer fails the whole response.
  `Count` values (which Overpass sends as strings) get typed accessors
  (`total()`, `nodes()`, `ways()`, `relations()`, `areas()`).
- Full field coverage for all `out` modes: `center` and `bounds` on ways and
  relations, way `geometry` with possibly-`null` clipped entries, relation-member
  `lat`/`lon`/`geometry`, and `out meta` fields
  (`timestamp`/`version`/`changeset`/`user`/`uid`) on every element.
- `osm3s` response metadata (`timestamp_osm_base`, `timestamp_areas_base`,
  `copyright`).
- Typed error taxonomy (`thiserror` 2, `#[non_exhaustive]`): `Syntax` (400,
  messages extracted from the XHTML error page), `TooManyRequests` (429),
  `Server` (5xx / busy pages), `Runtime` (a `runtime error:` remark on HTTP 200,
  with the partial payload preserved), `Json` (with a body snippet), `Config`,
  and `AllEndpointsFailed` (with every attempt recorded).
- Retry with exponential backoff and jitter under a global attempt budget;
  `Retry-After` honored as a floor. Only transient errors (transport, 429, 5xx,
  busy pages) are retried or failed over — 400/syntax, runtime and JSON errors
  fail fast without hitting further mirrors.
- `OverpassClient::builder()` with `endpoint(s)`, `timeout`, `max_attempts`,
  `base_delay`, `max_delay`, `user_agent`, and `http_client` (inject your own
  `reqwest::Client`); building is fallible instead of panicking.
- `client.status()` — leniently parsed `/api/status` (rate limit, free slots,
  slot wait times) — and `client.kill_my_queries()`.
- Typed, injection-safe `QueryBuilder` (bbox/area scoping, tag
  equality/inequality/regex/existence filters, all `out` modes) and a public
  `escape_ql` helper.
- Response accessors: `nodes()`, `ways()`, `relations()`, `areas()`, `count()`,
  `warning()`; element accessors `name()`, `center()`, `bounds()`, `meta()`.
- Integration test suite against a local `wiremock` server (success, remark
  handling, no-retry-on-400, 429 failover, 504 retry, busy-HTML-on-200, attempt
  budget) plus fixture-based parser unit tests. No test contacts real Overpass
  servers.
- New example `query_builder_center`.

### Changed
- Crate restructured into `client` / `error` / `model` / `query` modules with a
  flat public API re-exported from the crate root.
- Queries are sent as form data (`data=<query>`), the documented Overpass
  interface used by all reference clients.
- A `remark` starting with `runtime error:` on HTTP 200 is now an error
  (`Error::Runtime`) instead of being silently dropped with a truncated result;
  `runtime remark:` messages are logged and exposed via
  `OverpassResponse::warning()`.
- Element variants now wrap named structs (`Element::Node(Node)` instead of
  inline fields); `Element::id()` returns `Option<i64>`; tags are `BTreeMap`
  (deterministic ordering); `NodeGeom` replaced by `Coord`.
- `ql_country_tag_query` escapes quotes/backslashes in tag keys and values
  (previously quote-injectable).
- Default HTTP timeout raised to 200 s so it exceeds the server-side default
  `[timeout:180]` plus queueing time.
- `thiserror` upgraded to v2; dropped the unused `json` feature of `reqwest`;
  library `tokio` dependency reduced to the `time` feature.

### Removed
- The chained `OverpassClient::endpoints()` / `timeout()` setters (use the
  builder).
- The untyped `Error::Server { body }` / `Error::AllEndpointsFailed(String)`
  shapes (replaced by the typed taxonomy above).

## [0.1.0] - 2026-05-02

### Added
- Initial release: async `OverpassClient` with public-mirror fallback, typed
  `Node`/`Way`/`Relation` elements, and the `ql_country_tag_query` helper.
