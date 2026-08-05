//! # overpass-rs
//!
//! Async Rust client for the [OpenStreetMap Overpass
//! API](https://wiki.openstreetmap.org/wiki/Overpass_API). Run
//! [Overpass QL](https://wiki.openstreetmap.org/wiki/Overpass_API/Overpass_QL)
//! queries and get back typed results — no API key required.
//!
//! ## What you get
//!
//! - A resilient element model: `Node` / `Way` / `Relation` / `Area` /
//!   `Count`, plus an [`Element::Unknown`] catch-all so one unexpected
//!   element kind never fails a whole response. Covers `out
//!   ids|skel|tags|body|geom|center|meta`, including way/relation `center`,
//!   `bounds`, member geometry and OSM metadata.
//! - Honest error handling: Overpass reports query timeouts as a `remark` on
//!   HTTP 200 and syntax errors as XHTML pages — both are turned into typed
//!   errors ([`Error::Runtime`] with the partial payload preserved,
//!   [`Error::Syntax`] with every parse-error line extracted).
//! - A polite retry policy: transient failures (transport errors, HTTP 429,
//!   5xx, "server too busy" pages) are retried across the configured
//!   endpoints with exponential backoff + jitter under a global attempt
//!   budget. Permanent errors (400 syntax, runtime errors, bad JSON) are
//!   **never** retried — they would fail identically everywhere.
//! - [`OverpassClient::status`] (parsed `/api/status`: rate limit, free
//!   slots, wait times) and [`OverpassClient::kill_my_queries`].
//! - A small, injection-safe [`QueryBuilder`] for the common
//!   bbox/area + tag-filter query shape; raw QL strings stay first-class.
//!
//! ## Quick start
//!
//! ```no_run
//! use overpass_rs::OverpassClient;
//!
//! # #[tokio::main]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let client = OverpassClient::new();
//!
//! let query = r#"
//!     [out:json][timeout:60];
//!     area["ISO3166-1"="DE"][admin_level=2]->.de;
//!     (
//!       node["amenity"="cafe"](area.de);
//!     );
//!     out tags;
//! "#;
//!
//! let response = client.query(query).await?;
//! println!("got {} elements", response.elements.len());
//! for el in response.elements.iter().take(5) {
//!     println!("  {}: {:?}", el.kind(), el.name());
//! }
//! # Ok(()) }
//! ```
//!
//! Or with the typed builder:
//!
//! ```no_run
//! use overpass_rs::{OutMode, OverpassClient, QueryBuilder, TagFilter};
//!
//! # #[tokio::main]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let query = QueryBuilder::new()
//!     .timeout(60)
//!     .area_name("Berlin")
//!     .node([TagFilter::eq("amenity", "cafe")])
//!     .out(OutMode::Center)
//!     .build();
//!
//! let response = OverpassClient::new().query(&query).await?;
//! for node in response.nodes() {
//!     println!("{:?} at {:?},{:?}", node.tags.get("name"), node.lat, node.lon);
//! }
//! # Ok(()) }
//! ```
//!
//! ## Be a good neighbour
//!
//! The default endpoints are donated community infrastructure. Keep well
//! under ~10 000 queries and ~1 GB of downloads per day, set a `User-Agent`
//! identifying *your application* (see
//! [`OverpassClientBuilder::user_agent`]), and self-host an Overpass
//! instance for heavy production use — this client points at one with a
//! single [`OverpassClientBuilder::endpoint`] call.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// Compile the README's code blocks as doctests so they cannot rot.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

mod client;
mod error;
mod model;
mod query;

pub use client::{ApiStatus, DEFAULT_ENDPOINTS, OverpassClient, OverpassClientBuilder};
pub use error::{Error, Result};
pub use model::{
    Area, Bounds, Coord, Count, Element, Meta, Node, Osm3s, OverpassResponse, Relation,
    RelationMember, Way,
};
pub use query::{ElementKind, OutMode, QueryBuilder, TagFilter, escape_ql, ql_country_tag_query};
