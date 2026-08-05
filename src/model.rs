//! Typed representations of Overpass JSON responses.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Empty tag map returned by [`Element::tags`] for elements that carry none.
static EMPTY_TAGS: BTreeMap<String, String> = BTreeMap::new();

/// The full Overpass JSON response envelope.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OverpassResponse {
    /// OSM API version (informational, e.g. `0.6`).
    #[serde(default)]
    pub version: f64,
    /// Generator string from the Overpass server.
    #[serde(default)]
    pub generator: String,
    /// Server metadata: data timestamps and copyright notice.
    pub osm3s: Option<Osm3s>,
    /// All matched OSM elements (nodes, ways, relations, areas, counts).
    #[serde(default)]
    pub elements: Vec<Element>,
    /// Server remark. `runtime error:` remarks are turned into
    /// [`Error::Runtime`](crate::Error::Runtime) by the client before you ever
    /// see this; `runtime remark:` (non-fatal) messages are kept here — see
    /// [`OverpassResponse::warning`].
    pub remark: Option<String>,
}

impl OverpassResponse {
    /// Non-fatal `runtime remark:` message from the server, if any.
    pub fn warning(&self) -> Option<&str> {
        self.remark
            .as_deref()
            .filter(|r| r.starts_with("runtime remark:"))
    }

    /// Iterate over all node elements.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.elements.iter().filter_map(|e| match e {
            Element::Node(n) => Some(n),
            _ => None,
        })
    }

    /// Iterate over all way elements.
    pub fn ways(&self) -> impl Iterator<Item = &Way> {
        self.elements.iter().filter_map(|e| match e {
            Element::Way(w) => Some(w),
            _ => None,
        })
    }

    /// Iterate over all relation elements.
    pub fn relations(&self) -> impl Iterator<Item = &Relation> {
        self.elements.iter().filter_map(|e| match e {
            Element::Relation(r) => Some(r),
            _ => None,
        })
    }

    /// Iterate over all area elements.
    pub fn areas(&self) -> impl Iterator<Item = &Area> {
        self.elements.iter().filter_map(|e| match e {
            Element::Area(a) => Some(a),
            _ => None,
        })
    }

    /// The first `count` element (produced by `out count`), if any.
    pub fn count(&self) -> Option<&Count> {
        self.elements.iter().find_map(|e| match e {
            Element::Count(c) => Some(c),
            _ => None,
        })
    }
}

/// The `osm3s` metadata block of a response.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Osm3s {
    /// Data currency of the main OSM database (RFC 3339, `Z` suffix).
    pub timestamp_osm_base: Option<String>,
    /// Data currency of the areas database. Only present when areas were
    /// queried — note that areas can lag the main database by months.
    pub timestamp_areas_base: Option<String>,
    /// ODbL copyright notice.
    #[serde(default)]
    pub copyright: String,
}

/// An OSM element returned by Overpass.
///
/// Unknown `"type"` values (e.g. element kinds added by future server
/// versions) deserialize into [`Element::Unknown`] instead of failing the
/// whole response.
#[derive(Debug, Clone, PartialEq)]
pub enum Element {
    /// A point (`"type": "node"`).
    Node(Node),
    /// An ordered list of nodes (`"type": "way"`).
    Way(Way),
    /// A group of nodes/ways/relations (`"type": "relation"`).
    Relation(Relation),
    /// A derived area (`"type": "area"`).
    Area(Area),
    /// A count summary from `out count` (`"type": "count"`).
    Count(Count),
    /// Any element kind this crate does not know about; the raw JSON object
    /// is preserved.
    Unknown(serde_json::Value),
}

// Manual impl instead of `#[serde(tag = "type")]`: an internally-tagged derive
// hard-fails the *entire* response on the first unknown variant, whereas real
// Overpass responses legitimately contain kinds we may not model yet.
impl<'de> Deserialize<'de> for Element {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let kind = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let via = serde::de::Error::custom;
        Ok(match kind.as_str() {
            "node" => Element::Node(serde_json::from_value(value).map_err(via)?),
            "way" => Element::Way(serde_json::from_value(value).map_err(via)?),
            "relation" => Element::Relation(serde_json::from_value(value).map_err(via)?),
            "area" => Element::Area(serde_json::from_value(value).map_err(via)?),
            "count" => Element::Count(serde_json::from_value(value).map_err(via)?),
            _ => Element::Unknown(value),
        })
    }
}

impl Element {
    /// The OSM type as a string (`"node"`, `"way"`, `"relation"`, `"area"`,
    /// `"count"`, or whatever an unknown element declared).
    pub fn kind(&self) -> &str {
        match self {
            Element::Node(_) => "node",
            Element::Way(_) => "way",
            Element::Relation(_) => "relation",
            Element::Area(_) => "area",
            Element::Count(_) => "count",
            Element::Unknown(v) => v.get("type").and_then(|t| t.as_str()).unwrap_or("unknown"),
        }
    }

    /// The OSM ID. `None` only for unknown elements without an integer `id`.
    ///
    /// IDs can be negative for derived elements (`make` / `convert`).
    pub fn id(&self) -> Option<i64> {
        match self {
            Element::Node(n) => Some(n.id),
            Element::Way(w) => Some(w.id),
            Element::Relation(r) => Some(r.id),
            Element::Area(a) => Some(a.id),
            Element::Count(c) => Some(c.id),
            Element::Unknown(v) => v.get("id").and_then(|i| i.as_i64()),
        }
    }

    /// The tags map (empty for elements without tags).
    pub fn tags(&self) -> &BTreeMap<String, String> {
        match self {
            Element::Node(n) => &n.tags,
            Element::Way(w) => &w.tags,
            Element::Relation(r) => &r.tags,
            Element::Area(a) => &a.tags,
            Element::Count(c) => &c.tags,
            Element::Unknown(_) => &EMPTY_TAGS,
        }
    }

    /// Look up a single tag by key.
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags().get(key).map(|s| s.as_str())
    }

    /// The `name` tag, if present.
    pub fn name(&self) -> Option<&str> {
        self.tag("name")
    }

    /// The lat/lon if this is a node with coordinates.
    pub fn lat_lon(&self) -> Option<(f64, f64)> {
        match self {
            Element::Node(n) => match (n.lat, n.lon) {
                (Some(lat), Some(lon)) => Some((lat, lon)),
                _ => None,
            },
            _ => None,
        }
    }

    /// A representative coordinate: a node's own position, or the `center`
    /// of a way/relation when the query used `out center`.
    ///
    /// Note: `out center` returns the centre of the bounding box, which is
    /// *not* guaranteed to lie inside the way's polygon.
    pub fn center(&self) -> Option<Coord> {
        match self {
            Element::Node(n) => n.lat.zip(n.lon).map(|(lat, lon)| Coord { lat, lon }),
            Element::Way(w) => w.center,
            Element::Relation(r) => r.center,
            _ => None,
        }
    }

    /// The bounding box of a way/relation when the query used `out geom`.
    pub fn bounds(&self) -> Option<Bounds> {
        match self {
            Element::Way(w) => w.bounds,
            Element::Relation(r) => r.bounds,
            _ => None,
        }
    }

    /// OSM metadata (`out meta`), when present.
    pub fn meta(&self) -> Option<&Meta> {
        let meta = match self {
            Element::Node(n) => &n.meta,
            Element::Way(w) => &w.meta,
            Element::Relation(r) => &r.meta,
            Element::Area(a) => &a.meta,
            _ => return None,
        };
        if *meta == Meta::default() {
            None
        } else {
            Some(meta)
        }
    }
}

/// OSM object metadata added by `out meta`.
///
/// All fields are optional: they are absent without `out meta`, and
/// `user`/`uid` can be missing even with it (redacted users).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Meta {
    /// Last-edit timestamp (RFC 3339).
    pub timestamp: Option<String>,
    /// Object version number.
    pub version: Option<u64>,
    /// Changeset of the last edit.
    pub changeset: Option<u64>,
    /// Display name of the last editor.
    pub user: Option<String>,
    /// User ID of the last editor.
    pub uid: Option<u64>,
}

/// A node element (a point).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Node {
    /// OSM node ID (negative for derived elements).
    pub id: i64,
    /// Latitude — absent under `out ids` / `out tags`.
    pub lat: Option<f64>,
    /// Longitude — absent under `out ids` / `out tags`.
    pub lon: Option<f64>,
    /// OSM tags.
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// `out meta` fields.
    #[serde(flatten)]
    pub meta: Meta,
}

/// A way element (an ordered list of nodes).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Way {
    /// OSM way ID (negative for derived elements).
    pub id: i64,
    /// Member node IDs (absent under `out ids` / `out tags`).
    #[serde(default)]
    pub nodes: Vec<i64>,
    /// Bounding-box centre, present with `out center`. Not guaranteed to lie
    /// inside the way's polygon.
    pub center: Option<Coord>,
    /// Bounding box, present with `out geom`.
    pub bounds: Option<Bounds>,
    /// Per-node coordinates, present with `out geom`. Entries can be `null`
    /// when a bbox-clipped `out geom(<bbox>)` cuts the way.
    pub geometry: Option<Vec<Option<Coord>>>,
    /// OSM tags.
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// `out meta` fields.
    #[serde(flatten)]
    pub meta: Meta,
}

impl Way {
    /// The way's known coordinates in order, skipping `null` entries from
    /// bbox-clipped geometry.
    pub fn coords(&self) -> impl Iterator<Item = Coord> + '_ {
        self.geometry.iter().flatten().filter_map(|c| *c)
    }
}

/// A relation element (a group of nodes/ways/relations).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Relation {
    /// OSM relation ID (negative for derived elements).
    pub id: i64,
    /// The relation's members.
    #[serde(default)]
    pub members: Vec<RelationMember>,
    /// Bounding-box centre, present with `out center`.
    pub center: Option<Coord>,
    /// Bounding box, present with `out geom`.
    pub bounds: Option<Bounds>,
    /// OSM tags.
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// `out meta` fields.
    #[serde(flatten)]
    pub meta: Meta,
}

/// A member of a relation.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RelationMember {
    /// Member type (`"node"` / `"way"` / `"relation"`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Reference ID of the member.
    #[serde(rename = "ref")]
    pub reference: i64,
    /// Role of the member within the relation (may be empty).
    #[serde(default)]
    pub role: String,
    /// Latitude — present for node members under `out geom`.
    pub lat: Option<f64>,
    /// Longitude — present for node members under `out geom`.
    pub lon: Option<f64>,
    /// Way-member geometry, present under `out geom`. Entries can be `null`
    /// for bbox-clipped geometry.
    pub geometry: Option<Vec<Option<Coord>>>,
}

/// An area element (derived from a way or relation).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Area {
    /// Area ID (see [`Area::id_for_way`] / [`Area::id_for_relation`]).
    pub id: i64,
    /// OSM tags.
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// `out meta` fields.
    #[serde(flatten)]
    pub meta: Meta,
}

impl Area {
    /// Offset added to a way ID to obtain its area ID.
    pub const WAY_OFFSET: i64 = 2_400_000_000;
    /// Offset added to a relation ID to obtain its area ID.
    pub const RELATION_OFFSET: i64 = 3_600_000_000;

    /// The area ID corresponding to an OSM way ID.
    pub fn id_for_way(way_id: i64) -> i64 {
        way_id + Self::WAY_OFFSET
    }

    /// The area ID corresponding to an OSM relation ID.
    pub fn id_for_relation(relation_id: i64) -> i64 {
        relation_id + Self::RELATION_OFFSET
    }
}

/// The count summary produced by `out count`.
///
/// Overpass encodes the counts as *strings* inside `tags`
/// (e.g. `{"nodes": "13", "total": "13"}`); the raw strings are preserved and
/// the typed accessors parse them on demand.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Count {
    /// Always `0` in practice.
    pub id: i64,
    /// Raw string-valued counts as sent by the server.
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
}

impl Count {
    fn get(&self, key: &str) -> Option<u64> {
        self.tags.get(key).and_then(|v| v.parse().ok())
    }

    /// Total number of elements in the counted set.
    pub fn total(&self) -> Option<u64> {
        self.get("total")
    }

    /// Number of nodes in the counted set.
    pub fn nodes(&self) -> Option<u64> {
        self.get("nodes")
    }

    /// Number of ways in the counted set.
    pub fn ways(&self) -> Option<u64> {
        self.get("ways")
    }

    /// Number of relations in the counted set.
    pub fn relations(&self) -> Option<u64> {
        self.get("relations")
    }

    /// Number of areas in the counted set (present only when areas are in it).
    pub fn areas(&self) -> Option<u64> {
        self.get("areas")
    }
}

/// A single lat/lon coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Coord {
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
}

/// A bounding box as returned by `out geom`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Bounds {
    /// Southern latitude limit.
    pub minlat: f64,
    /// Western longitude limit.
    pub minlon: f64,
    /// Northern latitude limit.
    pub maxlat: f64,
    /// Eastern longitude limit.
    pub maxlon: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> OverpassResponse {
        serde_json::from_str(body).expect("fixture parses")
    }

    #[test]
    fn parses_basic_body_response() {
        let r = parse(
            r#"{
                "version": 0.6,
                "generator": "Overpass API 0.7.62.11 87bfad18",
                "osm3s": {
                    "timestamp_osm_base": "2026-08-05T20:32:36Z",
                    "copyright": "The data included in this document is from www.openstreetmap.org. The data is made available under ODbL."
                },
                "elements": [
                    {"type": "node", "id": 1, "lat": 42.7957187, "lon": 13.5690032, "tags": {"name": "Foo"}},
                    {"type": "way", "id": 2, "nodes": [1, 2, 3], "tags": {"highway": "residential"}}
                ]
            }"#,
        );
        assert_eq!(r.elements.len(), 2);
        assert_eq!(r.elements[0].id(), Some(1));
        assert_eq!(r.elements[0].tag("name"), Some("Foo"));
        assert_eq!(r.elements[0].lat_lon(), Some((42.7957187, 13.5690032)));
        assert_eq!(r.elements[1].kind(), "way");
        let osm3s = r.osm3s.unwrap();
        assert_eq!(
            osm3s.timestamp_osm_base.as_deref(),
            Some("2026-08-05T20:32:36Z")
        );
        assert_eq!(osm3s.timestamp_areas_base, None);
        assert!(osm3s.copyright.contains("ODbL"));
    }

    #[test]
    fn parses_out_meta_fields() {
        let r = parse(
            r#"{"elements": [{
                "type": "node", "id": 1, "lat": 42.7957187, "lon": 13.5690032,
                "timestamp": "2026-05-06T15:01:45Z",
                "version": 47,
                "changeset": 182299518,
                "user": "Taya_S",
                "uid": 15944521,
                "tags": {}
            }]}"#,
        );
        let meta = r.elements[0].meta().expect("meta present");
        assert_eq!(meta.timestamp.as_deref(), Some("2026-05-06T15:01:45Z"));
        assert_eq!(meta.version, Some(47));
        assert_eq!(meta.changeset, Some(182299518));
        assert_eq!(meta.user.as_deref(), Some("Taya_S"));
        assert_eq!(meta.uid, Some(15944521));
        // skel node: no meta
        let r = parse(r#"{"elements": [{"type": "node", "id": 1, "lat": 1.0, "lon": 2.0}]}"#);
        assert!(r.elements[0].meta().is_none());
    }

    #[test]
    fn parses_way_center_bounds_and_geometry() {
        let r = parse(
            r#"{"elements": [{
                "type": "way", "id": 5013364,
                "center": { "lat": 48.8582603, "lon": 2.2945008 },
                "bounds": { "minlat": 48.8574753, "minlon": 2.2933119, "maxlat": 48.8590453, "maxlon": 2.2956897 },
                "nodes": [33388356, 639613234],
                "geometry": [ { "lat": 48.8574753, "lon": 2.2933119 }, null, { "lat": 48.8590453, "lon": 2.2956897 } ],
                "tags": { "name": "Tour Eiffel" }
            }]}"#,
        );
        let el = &r.elements[0];
        let center = el.center().unwrap();
        assert_eq!((center.lat, center.lon), (48.8582603, 2.2945008));
        let bounds = el.bounds().unwrap();
        assert_eq!(bounds.minlat, 48.8574753);
        assert_eq!(bounds.maxlon, 2.2956897);
        let Element::Way(way) = el else {
            panic!("expected way")
        };
        assert_eq!(way.geometry.as_ref().unwrap().len(), 3);
        assert!(way.geometry.as_ref().unwrap()[1].is_none());
        assert_eq!(way.coords().count(), 2);
        assert_eq!(el.name(), Some("Tour Eiffel"));
    }

    #[test]
    fn parses_relation_member_geometry() {
        let r = parse(
            r#"{"elements": [{
                "type": "relation", "id": 4740377,
                "bounds": { "minlat": 48.8626276, "minlon": 2.2920494, "maxlat": 48.8628444, "maxlon": 2.2924115 },
                "members": [
                    { "type": "way",  "ref": 335229002, "role": "from",
                      "geometry": [ { "lat": 48.8627669, "lon": 2.2920494 } ] },
                    { "type": "node", "ref": 925936540, "role": "via",
                      "lat": 48.8626276, "lon": 2.2924115 },
                    { "type": "way",  "ref": 79277728,  "role": "to", "geometry": [] }
                ],
                "tags": { "restriction": "no_u_turn", "type": "restriction" }
            }]}"#,
        );
        let rel = r.relations().next().unwrap();
        assert_eq!(rel.members.len(), 3);
        assert_eq!(rel.members[0].kind, "way");
        assert_eq!(rel.members[0].reference, 335229002);
        assert_eq!(rel.members[0].role, "from");
        assert_eq!(rel.members[0].geometry.as_ref().unwrap().len(), 1);
        assert_eq!(rel.members[1].lat, Some(48.8626276));
        assert_eq!(rel.members[1].lon, Some(2.2924115));
        assert!(rel.bounds.is_some());
        // tags may legitimately contain a "type" key; it must not confuse parsing
        assert_eq!(
            rel.tags.get("type").map(String::as_str),
            Some("restriction")
        );
    }

    #[test]
    fn parses_count_with_string_values() {
        let r = parse(
            r#"{"elements": [{
                "type": "count", "id": 0,
                "tags": { "nodes": "13", "ways": "0", "relations": "0", "total": "13" }
            }]}"#,
        );
        let count = r.count().unwrap();
        assert_eq!(count.total(), Some(13));
        assert_eq!(count.nodes(), Some(13));
        assert_eq!(count.ways(), Some(0));
        assert_eq!(count.relations(), Some(0));
        assert_eq!(count.areas(), None);
    }

    #[test]
    fn parses_area_and_timestamp_areas_base() {
        let r = parse(
            r#"{
                "osm3s": {
                    "timestamp_osm_base": "2026-08-05T20:32:36Z",
                    "timestamp_areas_base": "2026-05-12T07:36:16Z",
                    "copyright": "ODbL"
                },
                "elements": [
                    {"type": "area", "id": 3600062422, "tags": {"name": "Berlin", "admin_level": "4"}}
                ]
            }"#,
        );
        assert_eq!(
            r.osm3s.as_ref().unwrap().timestamp_areas_base.as_deref(),
            Some("2026-05-12T07:36:16Z")
        );
        let area = r.areas().next().unwrap();
        assert_eq!(area.id, 3600062422);
        assert_eq!(area.tags.get("name").map(String::as_str), Some("Berlin"));
        assert_eq!(Area::id_for_relation(62422), 3600062422);
        assert_eq!(Area::id_for_way(42), 2400000042);
    }

    #[test]
    fn unknown_element_kind_does_not_fail_the_response() {
        let r = parse(
            r#"{"elements": [
                {"type": "node", "id": 1, "lat": 1.0, "lon": 2.0},
                {"type": "future_thing", "id": 7, "whatever": true},
                {"type": "count", "id": 0, "tags": {"total": "1"}}
            ]}"#,
        );
        assert_eq!(r.elements.len(), 3);
        assert_eq!(r.elements[1].kind(), "future_thing");
        assert_eq!(r.elements[1].id(), Some(7));
        assert!(r.elements[1].tags().is_empty());
    }

    #[test]
    fn negative_derived_ids_parse() {
        let r = parse(r#"{"elements": [{"type": "node", "id": -3, "lat": 1.0, "lon": 2.0}]}"#);
        assert_eq!(r.elements[0].id(), Some(-3));
    }

    #[test]
    fn runtime_remark_is_a_warning() {
        let r = parse(r#"{"elements": [], "remark": "runtime remark: area creation is pending"}"#);
        assert_eq!(
            r.warning(),
            Some("runtime remark: area creation is pending")
        );
        let r = parse(r#"{"elements": []}"#);
        assert_eq!(r.warning(), None);
    }
}
