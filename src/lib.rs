//! # overpass-rs
//!
//! Async Rust client for the [OpenStreetMap Overpass
//! API](https://wiki.openstreetmap.org/wiki/Overpass_API). Run
//! [Overpass QL](https://wiki.openstreetmap.org/wiki/Overpass_API/Overpass_QL)
//! queries and get back typed Node / Way / Relation results — no API key
//! required.
//!
//! ## Why
//!
//! Overpass is the way to query OpenStreetMap by tag, geometry, area, name,
//! etc. There are mature Python clients (`overpy`) and JavaScript ones,
//! but Rust has been a gap. This crate fills it.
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
//!     println!("  {:?}: {:?}", el.kind(), el.tag("name"));
//! }
//! # Ok(()) }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::HashMap;
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use tracing::info;

const DEFAULT_ENDPOINTS: &[&str] = &[
    "https://overpass-api.de/api/interpreter",
    "https://overpass.kumi.systems/api/interpreter",
    "https://overpass.openstreetmap.fr/api/interpreter",
];

/// All errors this crate produces.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// HTTP transport error.
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),

    /// JSON parsing failure.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),

    /// Server replied with non-2xx status.
    #[error("Overpass HTTP {status}: {body}")]
    Server {
        /// HTTP status code.
        status: u16,
        /// Truncated response body.
        body: String,
    },

    /// All configured endpoints failed.
    #[error("all Overpass endpoints failed; last error: {0}")]
    AllEndpointsFailed(String),
}

/// Result type used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Client for talking to an Overpass API instance.
#[derive(Debug, Clone)]
pub struct OverpassClient {
    http: Client,
    endpoints: Vec<String>,
    timeout: Duration,
}

impl Default for OverpassClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OverpassClient {
    /// Construct a client with the public Overpass endpoints (with fallback).
    pub fn new() -> Self {
        Self {
            http: Client::builder()
                .timeout(Duration::from_secs(180))
                .user_agent(concat!(
                    "overpass-rs/",
                    env!("CARGO_PKG_VERSION"),
                    " (https://github.com/Liohtml/overpass-rs)"
                ))
                .build()
                .expect("reqwest client"),
            endpoints: DEFAULT_ENDPOINTS.iter().map(|s| s.to_string()).collect(),
            timeout: Duration::from_secs(180),
        }
    }

    /// Override the endpoint list (overrides public-mirrors fallback).
    pub fn endpoints<I, S>(mut self, endpoints: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.endpoints = endpoints.into_iter().map(Into::into).collect();
        self
    }

    /// Override the per-request timeout (default: 180 s).
    pub fn timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    /// Run a raw Overpass-QL query and return the parsed JSON response.
    /// Falls back through configured endpoints on failure.
    pub async fn query(&self, query: &str) -> Result<OverpassResponse> {
        let mut last_err: Option<String> = None;
        for (i, ep) in self.endpoints.iter().enumerate() {
            info!(endpoint = %ep, attempt = i, "Overpass query");
            match self.query_endpoint(ep, query).await {
                Ok(r) => return Ok(r),
                Err(e) => {
                    let msg = e.to_string();
                    tracing::warn!(endpoint = %ep, "endpoint failed: {}", msg);
                    last_err = Some(msg);
                }
            }
        }
        Err(Error::AllEndpointsFailed(
            last_err.unwrap_or_else(|| "no endpoints configured".into()),
        ))
    }

    async fn query_endpoint(&self, endpoint: &str, query: &str) -> Result<OverpassResponse> {
        let resp = self
            .http
            .post(endpoint)
            .body(query.to_string())
            .header("Content-Type", "text/plain")
            .timeout(self.timeout)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(Error::Server {
                status: status.as_u16(),
                body: body.chars().take(400).collect(),
            });
        }
        let parsed: OverpassResponse = serde_json::from_str(&body)?;
        Ok(parsed)
    }
}

/// The full Overpass JSON response.
#[derive(Debug, Deserialize)]
pub struct OverpassResponse {
    /// API version (informational).
    #[serde(default)]
    pub version: f64,
    /// Generator string from the Overpass server.
    #[serde(default)]
    pub generator: String,
    /// All matched OSM elements (nodes, ways, relations).
    #[serde(default)]
    pub elements: Vec<Element>,
}

/// An OSM element returned by Overpass.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Element {
    /// A point (lat / lon).
    Node {
        /// OSM node ID.
        id: i64,
        /// Latitude (when geometry is requested).
        #[serde(default)]
        lat: Option<f64>,
        /// Longitude (when geometry is requested).
        #[serde(default)]
        lon: Option<f64>,
        /// All OSM tags.
        #[serde(default)]
        tags: HashMap<String, String>,
    },
    /// A line / area composed of nodes.
    Way {
        /// OSM way ID.
        id: i64,
        /// Member node IDs (when `out body`/`out geom` is used).
        #[serde(default)]
        nodes: Vec<i64>,
        /// Member node geometry (when `out geom` is used).
        #[serde(default)]
        geometry: Option<Vec<NodeGeom>>,
        /// All OSM tags.
        #[serde(default)]
        tags: HashMap<String, String>,
    },
    /// A relation (group of nodes/ways/relations).
    Relation {
        /// OSM relation ID.
        id: i64,
        /// All members.
        #[serde(default)]
        members: Vec<RelationMember>,
        /// All OSM tags.
        #[serde(default)]
        tags: HashMap<String, String>,
    },
}

/// Geometry of a way's nodes (when requested via `out geom`).
#[derive(Debug, Deserialize)]
pub struct NodeGeom {
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
}

/// A member of a relation.
#[derive(Debug, Deserialize)]
pub struct RelationMember {
    /// Member type (`"node"` / `"way"` / `"relation"`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Reference ID of the member.
    #[serde(rename = "ref")]
    pub reference: i64,
    /// Optional role tag of the member.
    #[serde(default)]
    pub role: String,
}

impl Element {
    /// Get the OSM type as a string slice.
    pub fn kind(&self) -> &'static str {
        match self {
            Element::Node { .. } => "node",
            Element::Way { .. } => "way",
            Element::Relation { .. } => "relation",
        }
    }

    /// Get the OSM ID.
    pub fn id(&self) -> i64 {
        match self {
            Element::Node { id, .. } | Element::Way { id, .. } | Element::Relation { id, .. } => {
                *id
            }
        }
    }

    /// Get the tags map.
    pub fn tags(&self) -> &HashMap<String, String> {
        match self {
            Element::Node { tags, .. }
            | Element::Way { tags, .. }
            | Element::Relation { tags, .. } => tags,
        }
    }

    /// Look up a single tag by key.
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags().get(key).map(|s| s.as_str())
    }

    /// Get the lat/lon if this is a Node with geometry.
    pub fn lat_lon(&self) -> Option<(f64, f64)> {
        match self {
            Element::Node {
                lat: Some(lat),
                lon: Some(lon),
                ..
            } => Some((*lat, *lon)),
            _ => None,
        }
    }
}

// ───────── Query builder helpers ─────────

/// Build a common "all elements with tag matching value, inside a country" query.
///
/// ```rust
/// use overpass_rs::ql_country_tag_query;
/// let q = ql_country_tag_query("DE", &[("amenity", "cafe")]);
/// assert!(q.contains("ISO3166-1"));
/// assert!(q.contains("\"amenity\"=\"cafe\""));
/// ```
pub fn ql_country_tag_query(iso2: &str, tag_pairs: &[(&str, &str)]) -> String {
    let mut union = String::new();
    for (k, v) in tag_pairs {
        union.push_str(&format!("  node[\"{}\"=\"{}\"](area.a);\n", k, v));
        union.push_str(&format!("  way[\"{}\"=\"{}\"](area.a);\n", k, v));
    }
    format!(
        r#"[out:json][timeout:120];
area["ISO3166-1"="{}"][admin_level=2]->.a;
(
{}
);
out tags;"#,
        iso2, union
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_response() {
        let body = r#"{
            "version": 0.6,
            "generator": "Overpass",
            "elements": [
                {"type": "node", "id": 1, "lat": 52.5, "lon": 13.4, "tags": {"name": "Foo"}},
                {"type": "way", "id": 2, "nodes": [1, 2, 3], "tags": {"highway": "residential"}}
            ]
        }"#;
        let r: OverpassResponse = serde_json::from_str(body).unwrap();
        assert_eq!(r.elements.len(), 2);
        assert_eq!(r.elements[0].id(), 1);
        assert_eq!(r.elements[0].tag("name"), Some("Foo"));
        assert_eq!(r.elements[0].lat_lon(), Some((52.5, 13.4)));
        assert_eq!(r.elements[1].kind(), "way");
    }

    #[test]
    fn ql_helper_builds_query() {
        let q = ql_country_tag_query("DE", &[("shop", "bakery")]);
        assert!(q.contains("ISO3166-1"));
        assert!(q.contains("\"shop\"=\"bakery\""));
        assert!(q.contains("[out:json]"));
    }

    #[test]
    fn client_builders() {
        let c = OverpassClient::new()
            .endpoints(["https://example.com/api"])
            .timeout(Duration::from_secs(60));
        assert_eq!(c.endpoints, vec!["https://example.com/api"]);
        assert_eq!(c.timeout, Duration::from_secs(60));
    }
}
