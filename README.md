# overpass-rs

[![crates.io](https://img.shields.io/crates/v/overpass-rs.svg)](https://crates.io/crates/overpass-rs)
[![docs.rs](https://docs.rs/overpass-rs/badge.svg)](https://docs.rs/overpass-rs)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Async Rust client for the [OpenStreetMap Overpass API](https://wiki.openstreetmap.org/wiki/Overpass_API). Query OSM by tag, geometry, area, name, etc., and get back typed results — **no API key required**.

## Features

- **Resilient element model** — typed `Node` / `Way` / `Relation` / `Area` / `Count`, plus an `Element::Unknown` catch-all so one unexpected element kind never fails the whole response. Covers every `out` mode: `ids`, `skel`, `tags`, `body`, `geom` (bounds + per-node geometry, including relation-member geometry), `center`, `meta` (timestamp/version/changeset/user/uid), and `count` (string counts parsed via typed accessors).
- **Honest error handling** — Overpass reports query timeouts as a `remark` field on HTTP 200 and syntax errors as XHTML pages; both become typed errors. `Error::Runtime` preserves the partial payload, `Error::Syntax` carries every extracted parse-error line.
- **Polite retry policy** — transient failures (transport errors, HTTP 429, 5xx, "server too busy" pages) are retried across the configured endpoints with exponential backoff + jitter under a global attempt budget. Permanent errors (400 syntax, runtime errors, bad JSON) are *never* retried — they would fail identically on every mirror.
- **Server tooling** — `client.status()` returns a parsed `/api/status` (rate limit, free slots, seconds until a slot frees), and `client.kill_my_queries()` frees your slots after a client-side timeout.
- **Injection-safe query building** — a small `QueryBuilder` for the common bbox/area + tag-filter shape; all keys/values are escaped. Raw QL strings stay first-class.
- Powered by `reqwest` (rustls, no native TLS deps) and `tracing` for structured logs.

## Installation

```toml
[dependencies]
overpass-rs = "0.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Quick start

```rust,no_run
use overpass_rs::OverpassClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = OverpassClient::new();

    let query = r#"
        [out:json][timeout:60];
        area["ISO3166-1"="DE"][admin_level=2]->.de;
        (
          node["amenity"="cafe"](area.de);
        );
        out tags;
    "#;

    let response = client.query(query).await?;
    println!("got {} cafes in Germany", response.elements.len());

    for el in response.elements.iter().take(5) {
        println!("  {}: {:?}", el.kind(), el.name());
    }
    Ok(())
}
```

## Typed query builder

```rust
use overpass_rs::{OutMode, QueryBuilder, TagFilter};

let query = QueryBuilder::new()
    .timeout(60)
    .area_name("Berlin")
    .node([TagFilter::eq("amenity", "cafe")])
    .way([TagFilter::regex("highway", "^(primary|secondary)$")])
    .out(OutMode::Center)
    .build();
```

Bounding boxes (`.bbox(south, west, north, east)`), area IDs (`.area_id(...)`, see `Area::id_for_relation`), `nwr` statements, `!=` / regex / existence filters and all `out` modes are supported. Anything fancier: write raw QL and pass it to `client.query(...)` — that is always first-class.

## Working with results

```rust
# use overpass_rs::Element;
# fn process(el: &Element) {
match el {
    Element::Node(n) => println!("Node {}: {:?},{:?}", n.id, n.lat, n.lon),
    Element::Way(w) => println!("Way {} has {} nodes", w.id, w.nodes.len()),
    Element::Relation(r) => println!("Relation {} has {} members", r.id, r.members.len()),
    Element::Area(a) => println!("Area {}", a.id),
    Element::Count(c) => println!("Count: {:?}", c.total()),
    _ => println!("something newer than this crate"),
}
# }
```

Convenience accessors:

```rust
# use overpass_rs::Element;
# fn accessors(el: &Element) {
let id     = el.id();          // Option<i64> (negative for derived elements)
let kind   = el.kind();        // "node" | "way" | "relation" | "area" | "count" | ...
let tags   = el.tags();        // &BTreeMap<String, String>
let name   = el.name();        // Option<&str>
let pos    = el.lat_lon();     // Option<(f64, f64)>   (nodes)
let center = el.center();      // Option<Coord>        (nodes, or `out center`)
let bounds = el.bounds();      // Option<Bounds>       (`out geom`)
let meta   = el.meta();        // Option<&Meta>        (`out meta`)
# }
```

And on the response: `response.nodes()`, `.ways()`, `.relations()`, `.areas()`, `.count()`, `.warning()` (non-fatal `runtime remark:` messages), and `response.osm3s` for data-currency timestamps.

## Error handling and retries

```rust,no_run
# use overpass_rs::{Error, OverpassClient};
# #[tokio::main]
# async fn main() {
# let client = OverpassClient::new();
match client.query("[out:json];node(1);out;").await {
    Ok(response) => println!("{} elements", response.elements.len()),
    Err(Error::Syntax { messages }) => eprintln!("fix your QL: {messages:?}"),
    Err(Error::Runtime { remark, partial }) => {
        // query timed out / ran out of memory server-side (HTTP 200!)
        eprintln!("{remark}; got {} partial elements", partial.elements.len());
    }
    Err(e) => eprintln!("transient failure after retries: {e}"),
}
# }
```

The client retries only what can succeed on retry: transport errors, HTTP 429, 5xx and busy pages — with exponential backoff, jitter, an honored `Retry-After`, and a global attempt budget (default 3) across all endpoints. Syntax errors and runtime errors fail fast without touching another mirror.

## Configuration

```rust,no_run
# use overpass_rs::OverpassClient;
# use std::time::Duration;
# fn main() -> overpass_rs::Result<()> {
let client = OverpassClient::builder()
    .endpoint("https://my-private-overpass.example.com/api/interpreter")
    .timeout(Duration::from_secs(300))   // keep above your [timeout:n] + ~15 s
    .max_attempts(5)
    .user_agent("my-app/1.0 (contact@example.com)")
    .build()?;
# Ok(()) }
```

You can also inject your own `reqwest::Client` (`.http_client(...)`) and tune the backoff (`.base_delay(...)`, `.max_delay(...)`). By default the client falls back through three public mirrors; note that mirrors differ in data staleness and rate rules — configure a single endpoint if data currency matters.

## Be a good neighbour

The public endpoints are donated community infrastructure. Stay well under ~10 000 queries and ~1 GB of downloads per day, set a `User-Agent` identifying *your application* with contact info, and self-host an Overpass instance for heavy production use. `client.status()` tells you your rate limit and free slots; `client.kill_my_queries()` frees abandoned slots after a client-side timeout.

## Examples

```bash
cargo run --example cafes_in_berlin
cargo run --example query_builder_center
```

## Resources

- [Overpass-QL syntax reference](https://wiki.openstreetmap.org/wiki/Overpass_API/Overpass_QL)
- [Overpass Turbo](https://overpass-turbo.eu/) — interactive query builder
- [OSM Tag finder](https://taginfo.openstreetmap.org/)

## Roadmap

- `geo-types` / GeoJSON interop behind a feature flag
- Optional blocking client
- Pluggable query cache
- Streaming response parsing (large dataset support)

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
