//! `overture-to-graph`: Overture Maps themes from GeoParquet into the
//! shapes of `docs/conventions.md`.
//!
//! - [`flatten`]: nested Overture columns as flat properties (no I/O).
//! - [`network`]: segments cut at their connectors, access per direction,
//!   speed limits (no I/O).
//! - [`window`]: one `--bbox`/`--offset`/`--max-rows` window over one
//!   stream of features (no session).
//! - [`theme`]: the runners, one per theme, each reading through
//!   `relate_geo_io::open` and writing through the session. The passes
//!   of the several-pass themes read through [`theme::Input`], so a
//!   caller that must fetch before it reads (the browser bridge) runs
//!   the same passes over its own reader.
//! - this module: the envelope, where a theme's files are, the summary.
//!
//! Every count in the summary is the host's (`WriteReport`s folded into
//! the run record). Paths are handed to `relate_geo_io::open` as given,
//! so whatever it can read (a file, a directory, a glob, an `https://`
//! object or an `s3://` prefix) this package can import; [`typed_path`]
//! only fills in the `theme=…/type=…` levels of a release.

#![deny(unused_must_use)]

pub mod flatten;
pub mod network;
#[cfg(not(target_arch = "wasm32"))]
mod planning;
pub mod theme;
pub mod window;

#[cfg(test)]
#[allow(dead_code)]
mod fixture;

use geo::{BoundingRect, Rect, Validation};
use relate_geo_child::Session;
use relate_geo_io::{is_remote, Window};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The request envelope: the manifest's flags verbatim (kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    /// A parquet file, a directory of part files, a glob, or a theme
    /// directory with `type=…` subdirectories.
    #[serde(
        rename = "PATH_OR_URL",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub path_or_url: Option<String>,
    /// `places`, `addresses`, `buildings`, `base`, `divisions` or `transportation`.
    #[serde(default)]
    pub theme: String,
    /// Base layers or building/part selection, in canonical order after validation.
    #[serde(rename = "type", default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub field: Vec<String>,
    #[serde(default)]
    pub provenance: bool,
    #[serde(default)]
    pub intervals: bool,
    #[serde(default)]
    pub audit_limit: i64,
    #[serde(default)]
    pub parts: String,
    #[serde(default)]
    pub polygon: String,
    /// `minLon,minLat,maxLon,maxLat`.
    #[serde(default)]
    pub bbox: String,
    /// Features per run (0 = all); segments for `transportation`.
    #[serde(default)]
    pub max_rows: i64,
    /// The first feature of this run, counted after the bbox test.
    #[serde(default)]
    pub offset: i64,
    /// Also keep the nested source columns whole, as `raw_<column>`.
    #[serde(default)]
    pub raw_props: bool,
    /// Transportation: the segment subtypes to import, comma-separated.
    #[serde(default = "default_subtypes")]
    pub subtypes: String,
    /// Transportation: where the segments are, when not under PATH.
    #[serde(default)]
    pub segments: String,
    /// Transportation: where the connectors are, when not under PATH.
    #[serde(default)]
    pub connectors: String,
    /// Transportation: also write `(:Segment)` feature nodes.
    #[serde(default)]
    pub segment_nodes: bool,
    /// Polygons: simplification tolerance in metres (0 = none).
    #[serde(default)]
    pub simplify_m: i64,
    /// Polygons: a per-feature vertex cap (0 = none).
    #[serde(default)]
    pub max_vertices: i64,
    /// Read straight from the public Overture bucket instead of a local
    /// path: a release id such as `2026-11-18.0`, or `latest`.
    #[serde(default)]
    pub release: String,
    /// Native metadata preflight and optional execution ceilings.
    #[serde(flatten)]
    pub upload: relate_geo_child::upload::Upload,
    /// Print the run summary as one JSON object (handled by the session).
    #[serde(default)]
    pub json: bool,
}

/// The newest release id in the public bucket, resolved over HTTP.
#[cfg(not(target_arch = "wasm32"))]
fn latest_release() -> Result<String, String> {
    relate_geo_io::remote::overture_latest_release()
        .map_err(|e| format!("cannot list the Overture releases: {e}"))
}

/// A wasm build has no HTTP stack of its own: the browser bridge lists
/// the bucket itself and hands this package a release id.
#[cfg(target_arch = "wasm32")]
fn latest_release() -> Result<String, String> {
    Err("release 'latest' is resolved by the caller in this build".into())
}

/// Where a release lives in the public Overture bucket.
pub fn release_base(release: &str) -> String {
    format!(
        "s3://{}/release/{release}",
        relate_geo_io::remote::OVERTURE_BUCKET
    )
}

fn default_subtypes() -> String {
    "road".into()
}

/// An Overture theme this package imports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Base,
    Places,
    Addresses,
    Buildings,
    Divisions,
    Transportation,
}

impl Theme {
    pub const NAMES: &'static [&'static str] = &[
        "places",
        "addresses",
        "buildings",
        "divisions",
        "transportation",
        "base",
    ];

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "base" => Ok(Self::Base),
            "places" => Ok(Self::Places),
            "addresses" => Ok(Self::Addresses),
            "buildings" => Ok(Self::Buildings),
            "divisions" => Ok(Self::Divisions),
            "transportation" => Ok(Self::Transportation),
            "" => Err(format!(
                "--theme is required: one of {}",
                Self::NAMES.join(", ")
            )),
            other => Err(format!(
                "unknown --theme '{other}': this package imports {}",
                Self::NAMES.join(", ")
            )),
        }
    }

    /// The theme's name: the flag value, and the `theme=<name>`
    /// directory of a release.
    pub fn name(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Places => "places",
            Self::Addresses => "addresses",
            Self::Buildings => "buildings",
            Self::Divisions => "divisions",
            Self::Transportation => "transportation",
        }
    }

    /// The feature types (`type=<name>` directories) the theme reads.
    pub fn types(self) -> &'static [&'static str] {
        match self {
            Self::Base => &["infrastructure", "water", "land", "land_cover", "land_use"],
            Self::Places => &["place"],
            Self::Addresses => &["address"],
            Self::Buildings => &["building", "building_part"],
            Self::Divisions => &["division_area", "division"],
            Self::Transportation => &["segment", "connector"],
        }
    }
}

/// The segment subtypes of the transportation theme.
pub const SUBTYPES: &[&str] = &["road", "rail", "water"];

/// The validated invocation.
#[derive(Debug, Clone)]
pub struct Opts {
    pub theme: Theme,
    pub selection: Selection,
    pub intervals: bool,
    pub audit_limit: usize,
    /// The positional, exactly as given.
    pub path: Option<PathBuf>,
    pub segments: Option<PathBuf>,
    pub connectors: Option<PathBuf>,
    pub bbox: Option<Rect<f64>>,
    pub offset: u64,
    pub limit: Option<u64>,
    pub raw_props: bool,
    pub subtypes: Vec<String>,
    pub segment_nodes: bool,
    pub simplify_m: f64,
    pub max_vertices: usize,
}

/// Opt-in settings for one-pass feature themes.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub types: Vec<&'static str>,
    pub fields: Vec<String>,
    pub provenance: bool,
    pub release: Option<String>,
    pub parts: Option<PathBuf>,
    pub polygon: Option<geo::Geometry<f64>>,
}

impl Envelope {
    /// Validate the flags. A flag the theme does not read is an error,
    /// not a no-op.
    pub fn opts(&self) -> Result<Opts, String> {
        let theme = Theme::parse(self.theme.trim())?;
        let given = |s: &str| (!s.trim().is_empty()).then(|| PathBuf::from(s.trim()));
        let path = self.path_or_url.as_deref().and_then(given);
        let (segments, connectors) = (given(&self.segments), given(&self.connectors));
        let name = theme.name();
        // `--release` stands in for the path: the theme is read from the
        // public bucket. (`latest` is resolved to an id before this runs.)
        let release = self.release.trim();
        let parts = given(&self.parts);
        if parts.is_some() && (theme != Theme::Buildings || !release.is_empty()) {
            return Err("--parts names a separate building_part extract for --theme buildings without --release".into());
        }
        if !self.types.is_empty() && !matches!(theme, Theme::Buildings | Theme::Base) {
            return Err("--type selects layers in --theme base or buildings".into());
        }
        if theme == Theme::Base && self.types.is_empty() {
            return Err(format!(
                "--theme base needs at least one --type from {}",
                theme.types().join(", ")
            ));
        }
        for t in &self.types {
            if !theme.types().contains(&t.as_str()) {
                return Err(format!(
                    "unsupported --type '{t}' for {name}. Choose {}",
                    theme.types().join(", ")
                ));
            }
        }
        let types = theme
            .types()
            .iter()
            .copied()
            .filter(|t| {
                if self.types.is_empty() {
                    *t != "building_part" || parts.is_some()
                } else {
                    self.types.iter().any(|chosen| chosen == t)
                }
            })
            .collect::<Vec<_>>();
        if parts.is_some() && types.len() != 2 {
            return Err("--parts needs a building input alongside building_part".into());
        }
        if matches!(theme, Theme::Transportation | Theme::Divisions)
            && (!self.field.is_empty() || self.provenance || !self.polygon.is_empty())
        {
            return Err(
"--field, --provenance and --polygon apply to places, addresses, buildings and base"
                    .into(),
            );
        }
        if !self.field.is_empty() && self.raw_props {
            return Err("choose --field or --raw-props, not both".into());
        }
        for path in &self.field {
            theme::features::validate_field(theme, path)?;
        }
        if !(0..=1000).contains(&self.audit_limit)
            || self.audit_limit != 0 && theme != Theme::Transportation
        {
            return Err(
                "--audit-limit requires transportation and a value between 0 and 1000".into(),
            );
        }
        if self.intervals && theme != Theme::Transportation {
            return Err("--intervals requires --theme transportation".into());
        }
        let polygon = if self.polygon.is_empty() {
            None
        } else {
            let value: geojson::Geometry = serde_json::from_str(&self.polygon)
                .map_err(|e| format!("invalid --polygon GeoJSON geometry: {e}"))?;
            if value
                .foreign_members
                .as_ref()
                .and_then(|m| m.get("frame"))
                .is_some_and(|f| f != "WGS84")
            {
                return Err("--polygon must use WGS84".into());
            }
            let g: geo::Geometry<f64> = value
                .try_into()
                .map_err(|e| format!("invalid --polygon: {e}"))?;
            if !matches!(
                g,
                geo::Geometry::Polygon(_) | geo::Geometry::MultiPolygon(_)
            ) {
                return Err("--polygon needs a GeoJSON Polygon or MultiPolygon".into());
            }
            let bounds = g.bounding_rect().ok_or("--polygon must not be empty")?;
            if bounds.min().x < -180.0
                || bounds.max().x > 180.0
                || bounds.min().y < -90.0
                || bounds.max().y > 90.0
                || !g.is_valid()
            {
                return Err(
                    "--polygon needs valid rings and WGS84 longitude,latitude coordinates".into(),
                );
            }
            Some(g)
        };
        let path = match (path, release.is_empty()) {
            (Some(_), false) => {
                return Err(
                    "pass either a path or --release, not both: --release reads the theme \
                     from the public Overture bucket"
                        .into(),
                )
            }
            (None, false) => {
                if segments.is_some() || connectors.is_some() {
                    return Err("--release cannot be combined with --segments/--connectors".into());
                }
                if self.bbox.trim().is_empty() && polygon.is_none() {
                    return Err(format!(
                        "--release needs --bbox: the {name} theme of a release is tens to \
                         hundreds of gigabytes, and only the part inside the box is fetched"
                    ));
                }
                Some(PathBuf::from(release_base(release)))
            }
            (path, true) => path,
        };

        let transport = theme == Theme::Transportation;
        if !transport {
            let refuse = |flag: &str| {
                Err(format!(
                    "--{flag} applies to --theme transportation, not --theme {name}"
                ))
            };
            if segments.is_some() {
                return refuse("segments");
            }
            if connectors.is_some() {
                return refuse("connectors");
            }
            if self.segment_nodes {
                return refuse("segment-nodes");
            }
            if self.subtypes.trim() != default_subtypes() {
                return refuse("subtypes");
            }
        }
        if transport && self.raw_props {
            return Err(
                "--raw-props applies to places, addresses, buildings, base and divisions; a SEGMENT arc keeps \
                 the properties the network contract names"
                    .into(),
            );
        }
        let polygons = matches!(theme, Theme::Buildings | Theme::Divisions | Theme::Base);
        for (flag, value) in [
            ("simplify-m", self.simplify_m),
            ("max-vertices", self.max_vertices),
        ] {
            if value != 0 && !polygons {
                return Err(format!(
                    "--{flag} applies to the polygon themes (buildings, divisions, base), not \
                     --theme {name}"
                ));
            }
        }
        if self.simplify_m < 0 || self.max_vertices < 0 {
            return Err("--simplify-m and --max-vertices must not be negative".into());
        }
        if self.max_rows < 0 || self.offset < 0 {
            return Err("--max-rows and --offset must not be negative".into());
        }
        if theme == Theme::Divisions && (self.max_rows != 0 || self.offset != 0) {
            return Err(
                "--max-rows and --offset do not apply to --theme divisions: areas are chosen \
                 and the hierarchy is resolved over the whole input. Use --bbox to import a \
                 region"
                    .into(),
            );
        }

        let needs_path = !(transport && segments.is_some() && connectors.is_some());
        if path.is_none() && needs_path {
            return Err(if transport {
                "the transportation theme needs its segments and its connectors: pass a \
                 directory that holds type=segment/ and type=connector/, or --segments <path> \
                 and --connectors <path>"
                    .into()
            } else {
                format!(
                    "the PATH_OR_URL positional is required: the {name} theme's parquet file, \
                     a directory of them, or a glob"
                )
            });
        }

        let mut subtypes: Vec<String> = Vec::new();
        for s in self.subtypes.split(',').map(str::trim) {
            if !SUBTYPES.contains(&s) {
                return Err(format!(
                    "--subtypes takes a comma-separated list of {}, got '{}'",
                    SUBTYPES.join(", "),
                    self.subtypes
                ));
            }
            if !subtypes.iter().any(|x| x == s) {
                subtypes.push(s.to_string());
            }
        }

        let bbox = if self.bbox.trim().is_empty() {
            polygon.as_ref().and_then(|p| p.bounding_rect())
        } else {
            Some(Window::parse_bbox(self.bbox.trim())?)
        };
        Ok(Opts {
            theme,
            intervals: self.intervals,
            audit_limit: self.audit_limit as usize,
            selection: Selection {
                types,
                fields: self.field.clone(),
                provenance: self.provenance,
                release: (!release.is_empty()).then(|| release.to_owned()),
                parts,
                polygon,
            },
            path,
            segments,
            connectors,
            bbox,
            offset: self.offset as u64,
            limit: (self.max_rows > 0).then_some(self.max_rows as u64),
            raw_props: self.raw_props,
            subtypes,
            segment_nodes: self.segment_nodes,
            simplify_m: self.simplify_m as f64,
            max_vertices: self.max_vertices as usize,
        })
    }

    /// The `--bbox`/`--offset`/`--max-rows` part of the invocation, as
    /// the run record's `window`.
    pub fn window_label(&self) -> String {
        let mut label = format!("theme={} offset={}", self.theme.trim(), self.offset);
        if self.max_rows > 0 {
            label.push_str(&format!(" max-rows={}", self.max_rows));
        }
        if !self.bbox.trim().is_empty() {
            label.push_str(&format!(" bbox={}", self.bbox.trim()));
        }
        label
    }
}

/// Where the `type=<type_name>` data of `theme` is, given the path the
/// user passed. The result goes to `relate_geo_io::open` unchanged.
///
/// Overture's releases are laid out as
/// `<release>/theme=<theme>/type=<type>/part-*.parquet`. Any level of
/// that may be passed: a release root, a theme directory, a type
/// directory, or (the usual case for an extract) a single file or a
/// directory of part files. A local path is probed for the
/// subdirectories; a remote one cannot be listed here, so the missing
/// levels are appended by name.
pub fn typed_path(base: &Path, theme: Theme, type_name: &str) -> PathBuf {
    let typed = format!("type={type_name}");
    let themed = format!("theme={}", theme.name());
    if is_remote(base) {
        let given = base.to_string_lossy();
        let text = given.trim_end_matches('/');
        return PathBuf::from(
            if relate_geo_io::remote::is_parquet_name(relate_geo_io::remote::base_name(text)) {
                // One object.
                text.to_string()
            } else if text.contains("type=") {
                format!("{text}/")
            } else if text.contains("theme=") {
                format!("{text}/{typed}/")
            } else {
                format!("{text}/{themed}/{typed}/")
            },
        );
    }
    [base.join(&typed), base.join(&themed).join(&typed)]
        .into_iter()
        .find(|p| p.is_dir())
        .unwrap_or_else(|| base.to_path_buf())
}

/// Whether `base` holds a `type=<type_name>` directory for `theme` (or is
/// a remote directory, where the layout is taken on trust).
pub fn has_typed_dir(base: &Path, theme: Theme, type_name: &str) -> bool {
    if is_remote(base) {
        !relate_geo_io::remote::is_parquet_name(relate_geo_io::remote::base_name(
            &base.to_string_lossy(),
        ))
    } else {
        typed_path(base, theme, type_name) != base
    }
}

/// A source the reader could not open or read, named.
pub fn source_err(path: &Path, e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    if text.contains(&*path.to_string_lossy()) {
        text
    } else {
        format!("{}: {text}", path.display())
    }
}

/// One import over the session.
pub fn import(session: &mut impl Session, mut envelope: Envelope) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if envelope.upload.requested() {
        return planning::run(session, envelope);
    }
    if envelope.release.trim() == "latest" {
        // Validate selections and require an area before listing any releases.
        envelope.opts()?;
        envelope.release = latest_release()?;
    }
    if !envelope.release.trim().is_empty() {
        session.run().detail("release", envelope.release.trim());
    }
    let opts = envelope.opts()?;
    session.run().window = envelope.window_label();
    session.run().detail("theme", opts.theme.name());
    let (headline, starters) = match opts.theme {
        Theme::Places | Theme::Addresses | Theme::Buildings | Theme::Base => {
            theme::features::run(session, &opts)
        }
        Theme::Divisions => theme::divisions::run(session, &opts),
        Theme::Transportation => theme::transportation::run(session, &opts),
    }?;
    session.finish(&headline, &starters).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const MANIFEST: &str = include_str!("../package/extension.json");

    #[test]
    fn a_release_stands_in_for_the_path() {
        let env = |v: Value| serde_json::from_value::<Envelope>(v).unwrap().opts();
        let o = env(json!({"theme": "places", "release": "2026-11-18.0", "bbox": "-122.7,45.5,-122.6,45.6"}))
            .unwrap();
        assert_eq!(
            typed_path(o.path.as_deref().unwrap(), Theme::Places, "place").to_string_lossy(),
            "s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/"
        );
        // No box, no remote read.
        let e = env(json!({"theme": "places", "release": "2026-11-18.0"})).unwrap_err();
        assert!(e.contains("--release needs --bbox"), "{e}");
        // A path and a release together are ambiguous.
        let e = env(
            json!({"PATH_OR_URL": "x", "theme": "places", "release": "latest", "bbox": "0,0,1,1"}),
        )
        .unwrap_err();
        assert!(e.contains("not both"), "{e}");
    }

    #[test]
    fn the_manifest_and_the_envelope_name_the_same_flags() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(MANIFEST);
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
        let flags = manifest["flags"].as_array().unwrap();
        // No boolean defaults to true: the host could not turn it off (F-37).
        for flag in flags {
            if flag["kind"] == "boolean" {
                assert_eq!(flag["default"], false, "{flag}");
            }
        }
        // F-50: `--connect-places` was declared and never read; it is
        // gone. `--release` was the same and now reads the public bucket.
        assert!(flags.iter().all(|f| f["name"] != "connect-places"));
    }

    fn envelope(extra: Value) -> Envelope {
        let mut args = relate_geo_child::testing::default_envelope(MANIFEST);
        args["PATH_OR_URL"] = json!("data/overture");
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        serde_json::from_value(args).unwrap()
    }

    #[test]
    fn invalid_layer_and_field_flags_fail_before_opening_a_file() {
        for flags in [
            json!({"theme":"base"}),
            json!({"theme":"base","type":["building"]}),
            json!({"theme":"places","type":["water"]}),
            json!({"theme":"places","field":["names.prmary"]}),
            json!({"theme":"places","field":["confidence"],"raw-props":true}),
            json!({"theme":"buildings","intervals":true}),
            json!({"theme":"places","polygon":json!({"type":"Polygon","coordinates":[[[0,0],[0,1],[1,0],[1,1],[0,0]]]}).to_string()}),
            json!({"theme":"places","polygon":json!({"type":"Polygon","coordinates":[[[0,0],[0,1],[181,1],[0,0]]]}).to_string()}),
            json!({"theme":"places","polygon":json!({"type":"Polygon","coordinates":[[[0,0],[0,1],[1,1],[0,0]]],"frame":"local"}).to_string()}),
        ] {
            assert!(envelope(flags).opts().is_err());
        }
        let selected = envelope(json!({"theme":"base","type":["water","infrastructure","water"]}))
            .opts()
            .unwrap();
        assert_eq!(selected.selection.types, ["infrastructure", "water"]);
    }

    #[test]
    fn flags_lower_into_opts() {
        let o = envelope(json!({
            "theme": "places", "bbox": "-122.7,45.5,-122.6,45.6",
            "max-rows": 500, "offset": 1000, "raw-props": true,
        }))
        .opts()
        .unwrap();
        assert_eq!(o.theme, Theme::Places);
        assert_eq!((o.offset, o.limit, o.raw_props), (1000, Some(500), true));
        assert_eq!(o.bbox.unwrap().min().x, -122.7);
        assert_eq!(o.subtypes, ["road"]);
        assert_eq!((o.max_vertices, o.simplify_m), (0, 0.0));
        let o = envelope(json!({"theme": "divisions", "max-vertices": 20000, "simplify-m": 25}))
            .opts()
            .unwrap();
        assert_eq!((o.max_vertices, o.simplify_m), (20_000, 25.0));

        let o = envelope(json!({
            "theme": "transportation", "subtypes": "road, rail,road",
            "segments": "seg.parquet", "connectors": "conn/", "segment-nodes": true,
        }))
        .opts()
        .unwrap();
        assert_eq!(o.subtypes, ["road", "rail"]);
        assert_eq!(o.segments.unwrap(), PathBuf::from("seg.parquet"));
        assert!(o.segment_nodes && o.limit.is_none());
    }

    /// Item 9: an unknown theme names the valid ones.
    #[test]
    fn the_theme_is_required_and_validated() {
        let e = envelope(json!({})).opts().unwrap_err();
        assert!(e.contains("--theme is required"), "{e}");
        assert!(
            e.contains("places, addresses, buildings, divisions, transportation"),
            "{e}"
        );
        let e = envelope(json!({"theme": "foundation"})).opts().unwrap_err();
        assert!(e.contains("unknown --theme 'foundation'"), "{e}");
        assert!(
            e.contains("places, addresses, buildings, divisions, transportation"),
            "{e}"
        );
    }

    /// F-50: a flag the theme does not read is refused, never ignored.
    #[test]
    fn a_flag_the_theme_does_not_read_is_an_error() {
        let refused = |extra: Value| envelope(extra).opts().unwrap_err();
        for (flag, value) in [
            ("segments", json!("s.parquet")),
            ("connectors", json!("c.parquet")),
            ("segment-nodes", json!(true)),
            ("subtypes", json!("road,rail")),
        ] {
            let e = refused(json!({"theme": "places", flag: value}));
            assert!(
                e.contains(&format!("--{flag} applies to --theme transportation")),
                "{e}"
            );
        }
        let e = refused(json!({"theme": "transportation", "raw-props": true}));
        assert!(e.contains("--raw-props applies to places"), "{e}");
        let e = refused(json!({"theme": "places", "simplify-m": 5}));
        assert!(
            e.contains("--simplify-m applies to the polygon themes"),
            "{e}"
        );
        let e = refused(json!({"theme": "transportation", "max-vertices": 5}));
        assert!(
            e.contains("--max-vertices applies to the polygon themes"),
            "{e}"
        );
        let e = refused(json!({"theme": "divisions", "max-rows": 10}));
        assert!(e.contains("do not apply to --theme divisions"), "{e}");
        let e = refused(json!({"theme": "transportation", "subtypes": "road,tram"}));
        assert!(
            e.contains("--subtypes takes a comma-separated list of road, rail, water"),
            "{e}"
        );
        let e = refused(json!({"theme": "buildings", "offset": -1}));
        assert!(e.contains("must not be negative"), "{e}");
        let e = refused(json!({"theme": "places", "bbox": "1,2,3"}));
        assert!(e.contains("--bbox expects"), "{e}");
    }

    #[test]
    fn the_path_is_required_unless_both_network_files_are_named() {
        let mut args = relate_geo_child::testing::default_envelope(MANIFEST);
        args["theme"] = json!("places");
        let e: Envelope = serde_json::from_value(args.clone()).unwrap();
        assert!(e
            .opts()
            .unwrap_err()
            .contains("PATH_OR_URL positional is required"));
        args["theme"] = json!("transportation");
        let e: Envelope = serde_json::from_value(args.clone()).unwrap();
        let err = e.opts().unwrap_err();
        assert!(
            err.contains("--segments <path> and --connectors <path>"),
            "{err}"
        );
        args["segments"] = json!("s.parquet");
        args["connectors"] = json!("c.parquet");
        let e: Envelope = serde_json::from_value(args).unwrap();
        assert!(e.opts().unwrap().path.is_none());
    }

    /// The continuation of a windowed run carries every flag.
    #[test]
    fn the_continuation_carries_every_flag() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let args = json!({
            "PATH_OR_URL": "data/places", "theme": "places", "bbox": "-122.7,45.5,-122.6,45.6",
            "max-rows": 500, "offset": 0, "raw-props": true, "subtypes": "road",
            "segments": "", "connectors": "", "segment-nodes": false, "simplify-m": 0,
            "max-vertices": 0, "json": true,
        });
        let c = relate_geo_child::continuation(&manifest, &args, "offset", 500);
        for part in [
            "relate run overture-to-graph",
            "data/places",
            "--theme places",
            "--bbox -122.7,45.5,-122.6,45.6",
            "--max-rows 500",
            "--offset 500",
            "--raw-props",
        ] {
            assert!(c.contains(part), "{part} missing from: {c}");
        }
        assert!(!c.contains("--subtypes"), "a default is not repeated: {c}");
    }

    #[test]
    fn a_theme_is_found_at_any_level_of_a_release() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // A bare directory of part files is itself the data.
        assert_eq!(typed_path(root, Theme::Places, "place"), root);
        assert!(!has_typed_dir(root, Theme::Places, "place"));
        // A theme directory.
        std::fs::create_dir_all(root.join("type=segment")).unwrap();
        assert_eq!(
            typed_path(root, Theme::Transportation, "segment"),
            root.join("type=segment")
        );
        assert!(has_typed_dir(root, Theme::Transportation, "segment"));
        assert!(!has_typed_dir(root, Theme::Transportation, "connector"));
        // A release root.
        let building = root.join("theme=buildings").join("type=building");
        std::fs::create_dir_all(&building).unwrap();
        assert_eq!(typed_path(root, Theme::Buildings, "building"), building);
        // A file is itself.
        let file = root.join("places.parquet");
        std::fs::write(&file, b"").unwrap();
        assert_eq!(typed_path(&file, Theme::Places, "place"), file);
    }

    /// Item 8: a remote path is completed by name and handed to the
    /// reader, whose own refusal (or, later, whose data) comes back.
    #[test]
    fn a_remote_path_is_completed_by_name_and_left_to_the_reader() {
        let release = "s3://overturemaps-us-west-2/release/2026-11-18.0";
        // The prefix the reader's own helper names for a release.
        let want = format!("{release}/theme=places/type=place/");
        for given in [
            release.to_string(),
            format!("{release}/"),
            format!("{release}/theme=places"),
            format!("{release}/theme=places/type=place/"),
        ] {
            assert_eq!(
                typed_path(Path::new(&given), Theme::Places, "place"),
                PathBuf::from(&want),
                "{given}"
            );
        }
        assert!(has_typed_dir(
            Path::new(release),
            Theme::Divisions,
            "division"
        ));
        // A single remote object is itself.
        let object = "https://example.com/extracts/places.parquet";
        assert_eq!(
            typed_path(Path::new(object), Theme::Places, "place"),
            PathBuf::from(object)
        );
        assert!(!has_typed_dir(Path::new(object), Theme::Places, "place"));
        // Opts do not touch the path: no custom refusal here.
        let mut e = envelope(json!({"theme": "places"}));
        e.path_or_url = Some(release.to_string());
        assert_eq!(e.opts().unwrap().path.unwrap(), PathBuf::from(release));
    }

    /// Every feature of a file, as the reader hands it over.
    fn read(path: &Path) -> Vec<String> {
        let mut source = relate_geo_io::open(path, &relate_geo_io::ReadOptions::default()).unwrap();
        source
            .features()
            .unwrap()
            .map(|f| match f {
                Ok(f) => format!(
                    "{} {} {}",
                    f.key,
                    relate_geo::wkt_io::to_wkt(&f.geometry),
                    relate_geo::model::sorted_json(Value::Object(f.props))
                ),
                Err(e) => format!("unreadable: {e}"),
            })
            .collect()
    }

    /// `fixtures/overture/` is what `examples/overture-fixture.rs` writes:
    /// compared feature by feature through the reader, so a new `parquet`
    /// release that encodes the same rows differently does not fail it.
    #[test]
    fn the_committed_fixtures_are_what_the_generator_writes() {
        let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/overture");
        let fresh = tempfile::tempdir().unwrap();
        fixture::write_all(fresh.path());
        for table in fixture::all() {
            let want = read(&fresh.path().join(table.path));
            assert_eq!(want.len(), table.rows.len(), "{}", table.path);
            assert_eq!(
                read(&committed.join(table.path)),
                want,
                "{} is stale: run `cargo run -p overture-to-graph --example overture-fixture \
                 -- fixtures/overture`",
                table.path
            );
        }
    }

    /// The fixtures have the shape the themes read: nested columns intact,
    /// GERS-style ids as keys, one unreadable place.
    #[test]
    fn the_fixtures_have_overtures_shape() {
        let root = tempfile::tempdir().unwrap();
        fixture::write_all(root.path());
        let places = read(&root.path().join("places"));
        assert_eq!(places.len(), 11, "two part files read as one stream");
        assert!(
            places[0].starts_with("place-00 POINT(-122.68 45.5201) {"),
            "{}",
            places[0]
        );
        assert!(
            places[0].contains(r#""names":{"primary":"Lattice Coffee"}"#),
            "{}",
            places[0]
        );
        assert!(
            places[0].contains(r#""addresses":[{"country":"TL","freeform":"100 Lattice St""#),
            "{}",
            places[0]
        );
        assert_eq!(
            places
                .iter()
                .filter(|p| p.starts_with("unreadable"))
                .count(),
            1
        );
        let segments = read(&root.path().join("transportation/type=segment"));
        assert_eq!(segments.len(), 10);
        let oak = segments.iter().find(|s| s.starts_with("seg-oak ")).unwrap();
        assert!(
            oak.contains(r#"{"at":0.5,"connector_id":"c6"}"#)
                && oak.contains(r#""subtype":"road""#),
            "{oak}"
        );
        let first = segments
            .iter()
            .find(|s| s.starts_with("seg-first "))
            .unwrap();
        assert!(
            first.contains(r#"{"access_type":"denied","when":{"heading":"backward"}}"#),
            "{first}"
        );
        let divisions = read(&root.path().join("divisions/type=division"));
        assert!(
            divisions.iter().any(|d| d.starts_with("div-far ")
                && d.contains(r#""parent_division_id":"div-south""#)
                && d.contains(
                    r#"{"division_id":"div-south","name":"South Region","subtype":"region"}"#
                )),
            "{divisions:?}"
        );
        let areas = read(&root.path().join("divisions/type=division_area"));
        assert_eq!(
            areas
                .iter()
                .filter(|a| a.contains(r#""division_id":"div-country""#))
                .count(),
            2
        );
    }

    #[test]
    fn themes_name_their_release_directories() {
        for name in Theme::NAMES {
            let t = Theme::parse(name).unwrap();
            assert_eq!(t.name(), *name);
            assert!(!t.types().is_empty());
        }
        assert_eq!(Theme::Divisions.types(), ["division_area", "division"]);
    }
}
