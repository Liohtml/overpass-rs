//! Helpers for building Overpass QL query strings.
//!
//! [`QueryBuilder`] covers the common "elements with these tags, in this
//! bbox/area" pattern; anything fancier should be written as raw QL and sent
//! through [`OverpassClient::query`](crate::OverpassClient::query) directly.

use std::fmt::Write as _;

/// Escape a string for interpolation inside a double-quoted Overpass QL
/// literal (`\` and `"` get backslash-escaped, newlines become `\n`).
///
/// ```
/// use overpass_rs::escape_ql;
/// assert_eq!(escape_ql(r#"Joe's "Bar""#), r#"Joe's \"Bar\""#);
/// assert_eq!(escape_ql(r"back\slash"), r"back\\slash");
/// ```
pub fn escape_ql(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

/// Build a common "all elements with tag matching value, inside a country"
/// query. Tag keys and values are escaped, so arbitrary strings are safe.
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
        let (k, v) = (escape_ql(k), escape_ql(v));
        let _ = writeln!(union, "  node[\"{k}\"=\"{v}\"](area.a);");
        let _ = writeln!(union, "  way[\"{k}\"=\"{v}\"](area.a);");
    }
    format!(
        "[out:json][timeout:120];\narea[\"ISO3166-1\"=\"{}\"][admin_level=2]->.a;\n(\n{});\nout tags;",
        escape_ql(iso2),
        union
    )
}

/// Which element kinds a [`QueryBuilder`] statement selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementKind {
    /// `node`
    Node,
    /// `way`
    Way,
    /// `relation`
    Relation,
    /// `nwr` — nodes, ways and relations at once.
    Nwr,
}

impl ElementKind {
    fn ql(self) -> &'static str {
        match self {
            ElementKind::Node => "node",
            ElementKind::Way => "way",
            ElementKind::Relation => "relation",
            ElementKind::Nwr => "nwr",
        }
    }
}

/// A single `["key"…]` tag filter. Keys and values are escaped when the
/// query is generated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagFilter {
    key: String,
    op: TagOp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TagOp {
    Eq(String),
    Ne(String),
    Regex(String),
    Exists,
}

impl TagFilter {
    /// `["key"="value"]` — tag equals value.
    pub fn eq(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            op: TagOp::Eq(value.into()),
        }
    }

    /// `["key"!="value"]` — tag differs from value (or is absent).
    pub fn ne(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            op: TagOp::Ne(value.into()),
        }
    }

    /// `["key"~"regex"]` — tag value matches a POSIX extended regex.
    pub fn regex(key: impl Into<String>, pattern: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            op: TagOp::Regex(pattern.into()),
        }
    }

    /// `["key"]` — tag exists, any value.
    pub fn exists(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            op: TagOp::Exists,
        }
    }

    fn ql(&self) -> String {
        let key = escape_ql(&self.key);
        match &self.op {
            TagOp::Eq(v) => format!("[\"{key}\"=\"{}\"]", escape_ql(v)),
            TagOp::Ne(v) => format!("[\"{key}\"!=\"{}\"]", escape_ql(v)),
            TagOp::Regex(p) => format!("[\"{key}\"~\"{}\"]", escape_ql(p)),
            TagOp::Exists => format!("[\"{key}\"]"),
        }
    }
}

/// The `out` verbosity mode of a generated query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutMode {
    /// `out ids` — IDs only.
    Ids,
    /// `out skel` — IDs plus geometry references.
    Skel,
    /// `out tags` — IDs plus tags (no coordinates on nodes).
    Tags,
    /// `out body` — the default: IDs, tags, coordinates, members.
    #[default]
    Body,
    /// `out geom` — body plus full per-element geometry and bounds.
    Geom,
    /// `out center` — body plus a bbox-centre point on ways/relations.
    Center,
    /// `out meta` — body plus timestamp/version/changeset/user/uid.
    Meta,
}

impl OutMode {
    fn ql(self) -> &'static str {
        match self {
            OutMode::Ids => "ids",
            OutMode::Skel => "skel",
            OutMode::Tags => "tags",
            OutMode::Body => "body",
            OutMode::Geom => "geom",
            OutMode::Center => "center",
            OutMode::Meta => "meta",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum AreaSpec {
    Id(i64),
    Filters(Vec<TagFilter>),
}

/// Typed builder for the common Overpass query shape:
///
/// ```text
/// [out:json][timeout:60];
/// area(...)->.a;          // optional
/// (
///   node[...](area.a);    // one line per statement
///   ...
/// );
/// out center;
/// ```
///
/// All tag keys/values are escaped; add at least one statement
/// ([`node`](Self::node), [`way`](Self::way), …) before calling
/// [`build`](Self::build). For anything beyond this shape, write raw QL.
///
/// ```
/// use overpass_rs::{OutMode, QueryBuilder, TagFilter};
///
/// let q = QueryBuilder::new()
///     .timeout(60)
///     .area_id(3600062422) // Berlin
///     .node([TagFilter::eq("amenity", "cafe")])
///     .out(OutMode::Tags)
///     .build();
/// assert!(q.contains(r#"node["amenity"="cafe"](area.a);"#));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueryBuilder {
    timeout: Option<u32>,
    maxsize: Option<u64>,
    bbox: Option<(f64, f64, f64, f64)>,
    area: Option<AreaSpec>,
    statements: Vec<(ElementKind, Vec<TagFilter>)>,
    out: OutMode,
}

impl QueryBuilder {
    /// Start an empty builder (`[out:json]`, server-default timeout).
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the server-side `[timeout:n]` in seconds (server default: 180).
    pub fn timeout(mut self, seconds: u32) -> Self {
        self.timeout = Some(seconds);
        self
    }

    /// Set `[maxsize:n]` — the server-side memory limit in bytes.
    pub fn maxsize(mut self, bytes: u64) -> Self {
        self.maxsize = Some(bytes);
        self
    }

    /// Restrict all statements to a bounding box
    /// (south, west, north, east). Ignored when an area is set.
    pub fn bbox(mut self, south: f64, west: f64, north: f64, east: f64) -> Self {
        self.bbox = Some((south, west, north, east));
        self
    }

    /// Restrict all statements to the area with this Overpass area ID
    /// (see [`Area::id_for_relation`](crate::Area::id_for_relation)).
    pub fn area_id(mut self, id: i64) -> Self {
        self.area = Some(AreaSpec::Id(id));
        self
    }

    /// Restrict all statements to the area matched by these tag filters,
    /// e.g. `[TagFilter::eq("name", "Berlin")]`.
    pub fn area_filters(mut self, filters: impl IntoIterator<Item = TagFilter>) -> Self {
        self.area = Some(AreaSpec::Filters(filters.into_iter().collect()));
        self
    }

    /// Restrict all statements to the area named `name`.
    pub fn area_name(self, name: impl Into<String>) -> Self {
        self.area_filters([TagFilter::eq("name", name)])
    }

    /// Select nodes matching all given tag filters.
    pub fn node(self, filters: impl IntoIterator<Item = TagFilter>) -> Self {
        self.statement(ElementKind::Node, filters)
    }

    /// Select ways matching all given tag filters.
    pub fn way(self, filters: impl IntoIterator<Item = TagFilter>) -> Self {
        self.statement(ElementKind::Way, filters)
    }

    /// Select relations matching all given tag filters.
    pub fn relation(self, filters: impl IntoIterator<Item = TagFilter>) -> Self {
        self.statement(ElementKind::Relation, filters)
    }

    /// Select nodes, ways and relations matching all given tag filters.
    pub fn nwr(self, filters: impl IntoIterator<Item = TagFilter>) -> Self {
        self.statement(ElementKind::Nwr, filters)
    }

    /// Select elements of `kind` matching all given tag filters.
    pub fn statement(
        mut self,
        kind: ElementKind,
        filters: impl IntoIterator<Item = TagFilter>,
    ) -> Self {
        self.statements.push((kind, filters.into_iter().collect()));
        self
    }

    /// Set the `out` verbosity mode (default: [`OutMode::Body`]).
    pub fn out(mut self, mode: OutMode) -> Self {
        self.out = mode;
        self
    }

    /// Generate the Overpass QL query string.
    pub fn build(&self) -> String {
        let mut q = String::from("[out:json]");
        if let Some(t) = self.timeout {
            let _ = write!(q, "[timeout:{t}]");
        }
        if let Some(m) = self.maxsize {
            let _ = write!(q, "[maxsize:{m}]");
        }
        q.push_str(";\n");

        let spatial = match &self.area {
            Some(AreaSpec::Id(id)) => {
                let _ = writeln!(q, "area({id})->.a;");
                "(area.a)".to_string()
            }
            Some(AreaSpec::Filters(filters)) => {
                q.push_str("area");
                for f in filters {
                    q.push_str(&f.ql());
                }
                q.push_str("->.a;\n");
                "(area.a)".to_string()
            }
            None => match self.bbox {
                Some((s, w, n, e)) => format!("({s},{w},{n},{e})"),
                None => String::new(),
            },
        };

        q.push_str("(\n");
        for (kind, filters) in &self.statements {
            q.push_str("  ");
            q.push_str(kind.ql());
            for f in filters {
                q.push_str(&f.ql());
            }
            q.push_str(&spatial);
            q.push_str(";\n");
        }
        q.push_str(");\n");
        let _ = write!(q, "out {};", self.out.ql());
        q
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_quotes_and_backslashes() {
        assert_eq!(escape_ql("plain"), "plain");
        assert_eq!(escape_ql(r#"a"b"#), r#"a\"b"#);
        assert_eq!(escape_ql(r"a\b"), r"a\\b");
        assert_eq!(escape_ql("a\nb"), r"a\nb");
    }

    #[test]
    fn country_helper_is_injection_safe() {
        let q = ql_country_tag_query("DE", &[("shop", r#"ba"];node(1);//"#)]);
        assert!(q.contains(r#"["shop"="ba\"];node(1);//"]"#));
        assert!(!q.contains(r#""ba"];"#));
    }

    #[test]
    fn country_helper_builds_query() {
        let q = ql_country_tag_query("DE", &[("shop", "bakery")]);
        assert!(q.contains("ISO3166-1"));
        assert!(q.contains("\"shop\"=\"bakery\""));
        assert!(q.contains("[out:json]"));
    }

    #[test]
    fn builder_area_query() {
        let q = QueryBuilder::new()
            .timeout(60)
            .area_id(3600062422)
            .node([TagFilter::eq("amenity", "cafe")])
            .out(OutMode::Center)
            .build();
        assert_eq!(
            q,
            "[out:json][timeout:60];\n\
             area(3600062422)->.a;\n\
             (\n  node[\"amenity\"=\"cafe\"](area.a);\n);\n\
             out center;"
        );
    }

    #[test]
    fn builder_bbox_query_with_multiple_statements() {
        let q = QueryBuilder::new()
            .timeout(25)
            .bbox(48.1, 11.5, 48.2, 11.6)
            .node([TagFilter::eq("amenity", "cafe"), TagFilter::exists("name")])
            .way([TagFilter::regex("highway", "^(primary|secondary)$")])
            .out(OutMode::Geom)
            .build();
        assert_eq!(
            q,
            "[out:json][timeout:25];\n\
             (\n  node[\"amenity\"=\"cafe\"][\"name\"](48.1,11.5,48.2,11.6);\n\
             \x20\x20way[\"highway\"~\"^(primary|secondary)$\"](48.1,11.5,48.2,11.6);\n);\n\
             out geom;"
        );
    }

    #[test]
    fn builder_area_name_and_nwr() {
        let q = QueryBuilder::new()
            .area_name("Berlin")
            .nwr([TagFilter::eq("amenity", "drinking_water")])
            .build();
        assert_eq!(
            q,
            "[out:json];\n\
             area[\"name\"=\"Berlin\"]->.a;\n\
             (\n  nwr[\"amenity\"=\"drinking_water\"](area.a);\n);\n\
             out body;"
        );
    }

    #[test]
    fn builder_escapes_filter_values() {
        let q = QueryBuilder::new()
            .node([TagFilter::eq("name", r#"Joe's "Bar""#)])
            .build();
        assert!(q.contains(r#"node["name"="Joe's \"Bar\""];"#));
    }

    #[test]
    fn builder_maxsize_and_ne() {
        let q = QueryBuilder::new()
            .maxsize(536870912)
            .way([TagFilter::ne("access", "private")])
            .out(OutMode::Ids)
            .build();
        assert!(q.starts_with("[out:json][maxsize:536870912];"));
        assert!(q.contains(r#"way["access"!="private"];"#));
        assert!(q.ends_with("out ids;"));
    }
}
