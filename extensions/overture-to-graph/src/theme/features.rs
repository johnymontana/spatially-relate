//! Places, addresses, buildings, parts and Base layers: one node per GERS id,
//! carrying the geometry convention and the theme's flattened properties.

use relate_geo::Feature;
use relate_geo_child::{statements, Session};
use relate_geo_io::{ColumnType, FeatureSource, Schema};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

use super::{feature_row, open, present_columns};
use crate::window::Windowed;
use crate::{flatten, source_err, typed_path, Opts, Theme};
use std::path::Path;

/// One feature theme: where it is, what it becomes.
pub struct Kind {
    pub theme: Theme,
    /// The `type=<name>` directory of a release.
    pub type_name: &'static str,
    pub label: &'static str,
    /// The write phase, and the noun of the headline.
    pub phase: &'static str,
    /// What one feature is called in a skip reason.
    pub one: &'static str,
    flatten: fn(&Map<String, Value>) -> Map<String, Value>,
    /// The columns the flattening reads; `None` asks for every scalar
    /// column plus `nested`.
    columns: Option<&'static [&'static str]>,
    nested: &'static [&'static str],
    /// Whether `--simplify-m` and `--max-vertices` apply.
    polygons: bool,
    starters: &'static [&'static str],
}

/// `(:Place)` from `theme=places/type=place`.
pub const PLACES: Kind = Kind {
    theme: Theme::Places,
    type_name: "place",
    label: "Place",
    phase: "places",
    one: "place",
    flatten: flatten::place,
    columns: Some(flatten::PLACE_COLUMNS),
    nested: &[],
    polygons: false,
    starters: &[
        "MATCH (p:Place) RETURN p.category AS category, count(*) AS places \
         ORDER BY places DESC LIMIT 20",
        "MATCH (p:Place) WHERE p.name IS NOT NULL \
         RETURN p.name, p.category, p.address, p.locality LIMIT 25",
        "MATCH (p:Place) WHERE p.brand IS NOT NULL \
         RETURN p.brand AS brand, count(*) AS places ORDER BY places DESC LIMIT 20",
    ],
};

/// `(:Address)` from `theme=addresses/type=address`.
pub const ADDRESSES: Kind = Kind {
    theme: Theme::Addresses,
    type_name: "address",
    label: "Address",
    phase: "addresses",
    one: "address",
    flatten: flatten::address,
    columns: Some(flatten::ADDRESS_COLUMNS),
    nested: &[],
    polygons: false,
    starters: &[
        "MATCH (a:Address) WHERE a.street IS NOT NULL \
         RETURN a.street AS street, count(*) AS addresses ORDER BY addresses DESC LIMIT 20",
        "MATCH (a:Address) WHERE a.address IS NOT NULL \
         RETURN a.address, a.locality, a.postcode, a.loc.longitude AS lon, a.loc.latitude AS lat \
         LIMIT 25",
        "MATCH (a:Address) RETURN a.postcode AS postcode, count(*) AS addresses \
         ORDER BY addresses DESC LIMIT 20",
    ],
};

/// `(:Building)` from `theme=buildings/type=building`.
pub const BUILDINGS: Kind = Kind {
    theme: Theme::Buildings,
    type_name: "building",
    label: "Building",
    phase: "buildings",
    one: "building",
    flatten: flatten::building,
    columns: None,
    nested: &["names", "sources"],
    polygons: true,
    starters: &[
        "MATCH (b:Building) RETURN b.class AS class, count(*) AS buildings, \
         round(sum(b.areaM2)) AS footprintM2 ORDER BY buildings DESC LIMIT 20",
        "MATCH (b:Building) WHERE b.height IS NOT NULL \
         RETURN b.name, b.height, b.numFloors ORDER BY b.height DESC LIMIT 10",
        "MATCH (b:Building) WHERE b.name IS NOT NULL RETURN b.name, b.class, b.subtype LIMIT 25",
    ],
};

impl Kind {
    /// The reader's projection for this theme over `schema` (a browser
    /// remote read asks for the same columns before it streams).
    pub fn projection(&self, schema: &Schema) -> Vec<String> {
        match self.columns {
            Some(columns) => present_columns(schema, columns),
            None => {
                let mut columns: Vec<String> = schema
                    .columns
                    .iter()
                    .filter(|c| c.ty != Some(ColumnType::Nested))
                    .map(|c| c.name.clone())
                    .collect();
                columns.extend(present_columns(schema, self.nested));
                columns
            }
        }
    }

    /// One feature's row.
    fn row(
        &self,
        mut f: Feature,
        opts: &Opts,
        json_props: &mut BTreeSet<String>,
    ) -> Result<Value, String> {
        let mut props = self.mapped(&f, opts, json_props);
        if opts.raw_props {
            flatten::add_raw(&mut props, std::mem::take(&mut f.props), json_props);
        }
        let (tolerance, cap) = if self.polygons {
            (opts.simplify_m, opts.max_vertices)
        } else {
            (0.0, 0)
        };
        feature_row(self.one, &f.key, &f.geometry, props, tolerance, cap)
    }
}

const PART: Kind = Kind {
    type_name: "building_part",
    label: "BuildingPart",
    phase: "building-parts",
    one: "building part",
    starters: &[],
    ..BUILDINGS
};

const fn base(type_name: &'static str, label: &'static str) -> Kind {
    Kind {
        theme: Theme::Base,
        type_name,
        label,
        phase: type_name,
        one: type_name,
        starters: &[],
        ..BUILDINGS
    }
}

const CATALOG: &[Kind] = &[
    PLACES,
    ADDRESSES,
    BUILDINGS,
    PART,
    base("infrastructure", "Infrastructure"),
    base("water", "Water"),
    base("land", "Land"),
    base("land_cover", "LandCover"),
    base("land_use", "LandUse"),
];

/// The catalog order makes a multi-layer continuation independent of flag order.
pub fn kinds(opts: &Opts) -> impl Iterator<Item = &'static Kind> + '_ {
    CATALOG
        .iter()
        .filter(|k| k.theme == opts.theme && opts.selection.types.contains(&k.type_name))
}

/// Validate before contacting a release. A valid optional path can be absent
/// from a particular extract or release.
pub fn validate_field(theme: Theme, path: &str) -> Result<(), String> {
    // The browser declaration generator reads the same catalog.
    static FIELDS: std::sync::OnceLock<std::collections::BTreeMap<String, Vec<String>>> =
        std::sync::OnceLock::new();
    let available = FIELDS.get_or_init(|| {
        serde_json::from_str(include_str!("../../fields.json")).expect("valid Overture paths")
    });
    let known = available
        .get(theme.name())
        .is_some_and(|names| names.iter().any(|s| s == path));
    if !known {
        return Err(format!("unsupported --field '{path}' for --theme {}. Use a documented Overture path such as names.primary", theme.name()));
    }
    Ok(())
}

fn field_value<'a>(f: &'a Feature, path: &str) -> Option<&'a Value> {
    let mut segments = path.split('.');
    let mut value = f.props.get(segments.next()?)?;
    for segment in segments {
        if let Value::Array(v) = value {
            value = v.first()?;
        }
        value = value.get(segment)?;
    }
    if matches!(path, "phones" | "emails" | "websites") {
        value = value.as_array()?.first()?;
    }
    if value.is_null()
        || value.as_str().is_some_and(|s| s.trim().is_empty())
        || value.as_array().is_some_and(Vec::is_empty)
    {
        None
    } else {
        Some(value)
    }
}

fn property(path: &str) -> String {
    match path {
        "names.primary" => "name",
        "sources.dataset" => "source",
        "categories.primary" | "taxonomy.primary" => "category",
        "categories.alternate" | "taxonomy.alternates" => "categoriesAlternate",
        "taxonomy.hierarchy" => "categoryHierarchy",
        "basic_category" => "basic_category",
        "addresses.freeform" => "address",
        "brand.names.primary" => "brand",
        "brand.wikidata" => "brandWikidata",
        "phones" => "phone",
        "emails" => "email",
        "websites" => "website",
        _ => return flatten::camel(path.rsplit('.').next().unwrap_or_default()),
    }
    .to_string()
}

impl Kind {
    pub fn path(&self, opts: &Opts) -> Result<std::path::PathBuf, String> {
        let base = opts
            .path
            .as_deref()
            .ok_or("the PATH_OR_URL positional is required")?;
        if self.type_name == PART.type_name {
            if let Some(p) = &opts.selection.parts {
                if p == base {
                    return Err("--parts needs a separate building_part extract".into());
                }
                return Ok(p.clone());
            }
        }
        let path = typed_path(base, self.theme, self.type_name);
        let typed = format!("type={}", self.type_name);
        let explicit = path
            .iter()
            .find(|c| c.to_string_lossy().starts_with("type="));
        if explicit.is_some_and(|part| part != typed.as_str()) {
            return Err(format!("expected {typed} in {}", path.display()));
        }
        if path == base
            && opts.selection.parts.is_none()
            && (opts.selection.types.len() > 1
                || base.is_dir()
                    && self
                        .theme
                        .types()
                        .iter()
                        .any(|t| crate::has_typed_dir(base, self.theme, t)))
        {
            return Err(format!(
                "missing {typed} directory under {}",
                base.display()
            ));
        }
        Ok(path)
    }

    /// Project only the source columns needed by the selected paths.
    /// GeoParquet's reader always includes the geometry and primary id.
    pub fn projection_for(&self, schema: &Schema, opts: &Opts) -> Option<Vec<String>> {
        if opts.raw_props {
            return None;
        }
        let mut columns = if opts.selection.fields.is_empty() {
            self.projection(schema)
        } else {
            opts.selection
                .fields
                .iter()
                .filter(|path| {
                    let root = path.split('.').next().unwrap_or_default();
                    schema.has_column(root) != Some(false)
                })
                .cloned()
                .collect()
        };
        if self.type_name == PART.type_name {
            columns.extend(present_columns(schema, &["building_id"]));
        }
        if opts.selection.provenance {
            columns.extend(present_columns(schema, &["version", "sources"]));
        }
        columns.sort_unstable();
        columns.dedup();
        Some(columns)
    }

    fn mapped(
        &self,
        f: &Feature,
        opts: &Opts,
        json_props: &mut BTreeSet<String>,
    ) -> Map<String, Value> {
        let mut props = if opts.selection.fields.is_empty() {
            (self.flatten)(&f.props)
        } else {
            let mut out = Map::new();
            for path in &opts.selection.fields {
                if let Some(value) = field_value(f, path) {
                    if relate_geo::model::storable(value) {
                        out.entry(property(path)).or_insert_with(|| value.clone());
                    }
                }
            }
            out
        };
        if self.type_name == PART.type_name {
            props.insert(
                "buildingId".into(),
                f.props
                    .get("building_id")
                    .filter(|id| id.as_str().is_some_and(|s| !s.trim().is_empty()))
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        if opts.selection.provenance {
            props.insert("sourceId".into(), json!(f.key));
            props.insert(
                "sourceVersion".into(),
                f.props.get("version").cloned().unwrap_or_default(),
            );
            props.insert("sourceRelease".into(), json!(opts.selection.release));
            let sources = f
                .props
                .get("sources")
                .filter(|v| v.is_array())
                .map(|v| Value::String(relate_geo::model::sorted_json(v.clone())));
            if sources.is_some() {
                json_props.insert("sourcesJson".into());
            }
            props.insert("sourcesJson".into(), sources.unwrap_or_default());
        }
        props
    }
}

pub struct Layer {
    pub kind: &'static Kind,
    pub source: Box<dyn FeatureSource>,
    pub schema: Schema,
    pub label: String,
}

pub fn run<S: Session>(session: &mut S, opts: &Opts) -> Result<(String, Vec<String>), String> {
    let mut layers = Vec::new();
    for kind in kinds(opts) {
        let path = kind.path(opts)?;
        let (source, schema) = open(&path, opts.bbox, None)?;
        layers.push(Layer {
            kind,
            source,
            schema,
            label: path.display().to_string(),
        });
    }
    run_sources(session, opts, layers)
}

/// One cursor over the canonical concatenation. A limit at a layer boundary
/// probes the next selected layer, so an empty tail never promises another run.
pub fn run_sources<S: Session>(
    session: &mut S,
    opts: &Opts,
    layers: Vec<Layer>,
) -> Result<(String, Vec<String>), String> {
    let mut summary = Vec::new();
    let mut starters = Vec::new();
    let mut by_type = Map::new();
    let mut readers = Map::new();
    let mut missing = Map::new();
    let mut json_props = BTreeSet::new();
    let mut counted = 0_u64;
    let mut outside_bbox = 0;
    let mut outside_polygon = 0;
    let single = layers.len() == 1;
    session.run().source = layers
        .iter()
        .map(|l| l.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if let Some(n) = layers
        .iter()
        .map(|l| l.schema.feature_count)
        .sum::<Option<u64>>()
    {
        session.run().detail("sourceFeatures", n);
    }
    for Layer {
        kind,
        mut source,
        schema,
        label,
    } in layers
    {
        source.set_columns(kind.projection_for(&schema, opts));
        let geo = |e: relate_geo::Error| e.to_string();
        session
            .ensure_schema(&[
                statements::range_index(kind.label).map_err(geo)?,
                statements::point_index(kind.label).map_err(geo)?,
            ])
            .map_err(String::from)?;
        let statement = statements::merge_feature(kind.label, false).map_err(geo)?;
        let features = source
            .features()
            .map_err(|e| source_err(Path::new(&label), e))?;
        let offset = opts.offset.saturating_sub(counted);
        let limit = opts
            .limit
            .map(|n| n.saturating_sub(counted.saturating_sub(opts.offset)));
        let mut unavailable = std::collections::BTreeMap::<String, u64>::new();
        let mut rows = Windowed::new(
            features,
            opts.bbox,
            offset,
            limit,
            |f: &Feature| {
                let keep = opts
                    .selection
                    .polygon
                    .as_ref()
                    .is_none_or(|p| geo::Intersects::intersects(p, &f.geometry));
                outside_polygon += u64::from(!keep);
                keep
            },
            |f: Feature| {
                for path in &opts.selection.fields {
                    if field_value(&f, path).is_none() {
                        *unavailable.entry(path.clone()).or_default() += 1;
                    }
                }
                kind.row(f, opts, &mut json_props)
            },
        );
        let report = session
            .write(kind.phase, &statement, &mut rows)
            .map_err(String::from)?;
        if let Some(e) = rows.fatal.take() {
            return Err(source_err(Path::new(&label), e));
        }
        let complete = report.complete();
        let resume = counted + rows.resume_after(report.rows_sent);
        counted += rows.counted;
        outside_bbox += rows.outside_bbox;
        let more = rows.more;
        for skip in std::mem::take(&mut rows.skips)
            .into_iter()
            .filter(|s| complete || s.emitted_before < report.rows_sent)
        {
            session.run().skip(skip.reason);
        }
        drop(rows);
        if !opts.selection.fields.is_empty() {
            missing.insert(kind.type_name.into(), json!(unavailable));
        }
        by_type.insert(kind.type_name.into(), json!(report.rows_sent));
        let stats = source.stats().to_json();
        if single {
            session.run().detail("reader", stats);
        } else {
            readers.insert(kind.type_name.into(), stats);
        }
        summary.push(format!(
            "merged {} {} into :{} ({} created) from {}",
            report.rows_sent, kind.phase, kind.label, report.counts.nodes_created, label
        ));
        if opts.selection.fields.is_empty() {
            starters.extend(kind.starters.iter().map(|s| s.to_string()));
        }
        if !complete || more {
            session.continue_from("offset", if complete { counted } else { resume } as i64);
            break;
        }
    }
    if !readers.is_empty() {
        session.run().detail("readersByType", readers);
    }
    if !missing.is_empty() {
        session.run().detail("unavailableFields", missing);
    }
    if !json_props.is_empty() {
        session.run().detail("jsonProps", json!(json_props));
    }
    if opts.bbox.is_some() {
        session.run().detail("outsideBbox", outside_bbox);
    }
    if opts.selection.polygon.is_some() {
        session.run().detail("outsidePolygon", outside_polygon);
    }
    session.run().detail("rowsByType", by_type);
    if opts.theme == Theme::Buildings && !session.stopped() {
        refresh_parts(session, opts.offset)?;
    }
    Ok((summary.join(", "), starters))
}

/// Read bounded pages independently of source windows. Either side may be
/// loaded first. Only edges created by this importer are eligible for repair.
fn refresh_parts(session: &mut impl Session, start: u64) -> Result<(), String> {
    use statements::overture;
    let mut after = -1;
    let mut missing = 0;
    let mut example = None;
    loop {
        let (parts, next) = session.read_page(overture::building_parts(), after, 1024)?;
        if parts.is_empty() {
            break;
        }
        let mut links = Vec::new();
        let mut stale = Vec::new();
        for part in parts {
            if !part["old"].is_null() && part["old"] != part["parent"] {
                stale.push(part.clone());
            }
            if part["parent"].is_null() {
                missing += 1;
                example.get_or_insert_with(|| part["key"].clone());
            } else if part["old"] != part["parent"] {
                links.push(part);
            }
        }
        for (phase, stmt, rows) in [
            ("obsolete-part-links", overture::unlink_part(), stale),
            ("building-part-links", overture::link_part(), links),
        ] {
            if !rows.is_empty() && !session.write(phase, stmt, rows.into_iter())?.complete() {
                session.continue_from("offset", start as i64);
                return Ok(());
            }
        }
        let Some(cursor) = next else {
            break;
        };
        after = cursor;
    }
    if let Some(key) = example {
        session.run().warn(format!(
            "{missing} stored building parts lack a matching parent, including {key}"
        ));
    }
    session.run().detail("orphanParts", missing);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;
    use relate_geo_io::Column;

    fn opts(raw_props: bool) -> Opts {
        Opts {
            theme: Theme::Places,
            path: None,
            segments: None,
            connectors: None,
            bbox: None,
            offset: 0,
            limit: None,
            raw_props,
            subtypes: vec!["road".into()],
            selection: Default::default(),
            intervals: false,
            audit_limit: 0,
            segment_nodes: false,
            simplify_m: 0.0,
            max_vertices: 0,
        }
    }

    fn feature(key: &str, wkt: &str, props: Value) -> Feature {
        let mut f = Feature::new(key, parse(wkt).unwrap());
        f.props = props.as_object().unwrap().clone();
        f
    }

    /// F-11: the place row carries the flattened attributes and the
    /// convention; nothing nested reaches the store unasked.
    #[test]
    fn a_place_row_is_flat() {
        let f = feature(
            "p1",
            "POINT(-122.68 45.52)",
            json!({
                "names": {"primary": "Stumptown"},
                "taxonomy": {"primary": "cafe"},
                "addresses": [{"freeform": "128 SW 3rd Ave", "locality": "Portland"}],
                "confidence": 0.9,
            }),
        );
        let mut json_props = BTreeSet::new();
        let row = PLACES.row(f, &opts(false), &mut json_props).unwrap();
        assert_eq!(
            row["props"],
            json!({"name": "Stumptown", "category": "cafe", "address": "128 SW 3rd Ave",
                   "locality": "Portland", "confidence": 0.9})
        );
        assert_eq!((&row["lon"], &row["lat"]), (&json!(-122.68), &json!(45.52)));
        assert_eq!(row["geomType"], "Point");
        assert!(json_props.is_empty());
    }

    /// An address point: the parts, the levels in source order and one
    /// line to match a typed address against.
    #[test]
    fn an_address_row_keeps_its_parts_and_a_lookup_line() {
        let f = feature(
            "addr-03",
            "POINT(-122.6791 45.5202)",
            json!({
                "country": "TL", "postcode": "97200", "street": "Main St", "number": "120",
                "unit": "Apt 2", "postal_city": null,
                "address_levels": [{"value": "TL-NR"}, {"value": "Rivertown"}],
                "sources": [{"dataset": "OpenAddresses"}], "version": 1,
            }),
        );
        let mut o = opts(false);
        o.theme = Theme::Addresses;
        let row = ADDRESSES.row(f, &o, &mut BTreeSet::new()).unwrap();
        assert_eq!(
            row["props"],
            json!({"number": "120", "street": "Main St", "unit": "Apt 2", "postcode": "97200",
                   "country": "TL", "region": "TL-NR", "locality": "Rivertown",
                   "levels": ["TL-NR", "Rivertown"], "address": "120 Main St Apt 2",
                   "source": "OpenAddresses"})
        );
        assert_eq!(row["geomType"], "Point");

        // One level names the locality only; none leaves both absent.
        let one = flatten::address(
            json!({"address_levels": [{"value": "Rivertown"}]})
                .as_object()
                .unwrap(),
        );
        assert_eq!(one["locality"], "Rivertown");
        assert!(one.get("region").is_none() && one.get("address").is_none());
        assert!(flatten::address(&Map::new()).is_empty());
        assert!(crate::theme::features::validate_field(Theme::Addresses, "postal_city").is_ok());
        assert!(crate::theme::features::validate_field(Theme::Addresses, "names.primary").is_err());
    }

    #[test]
    fn selected_leaf_projection_does_not_leak_siblings_or_contacts() {
        let mut o = opts(false);
        o.selection.fields = vec![
            "names.primary".into(),
            "taxonomy.primary".into(),
            "operating_status".into(),
        ];
        o.selection.provenance = true;
        o.selection.release = Some("2026-12-16.0".into());
        let schema = Schema {
            columns: [
                "names",
                "taxonomy",
                "version",
                "sources",
                "phones",
                "emails",
                "addresses",
            ]
            .into_iter()
            .map(|name| Column {
                name: name.into(),
                ty: None,
            })
            .collect(),
            ..Schema::default()
        };
        assert_eq!(
            PLACES.projection_for(&schema, &o).unwrap(),
            ["names.primary", "sources", "taxonomy.primary", "version"]
        );
        let feature = feature(
            "key",
            "POINT(0 0)",
            json!({"names":{"primary":"Place"},"taxonomy":{"primary":"cafe","hierarchy":["private"]},
            "phones":["private"], "addresses":[{"freeform":"private"}],
            "version":13,"sources":[{"dataset":"Z"},{"dataset":"A"}]}),
        );
        let row = PLACES.row(feature, &o, &mut BTreeSet::new()).unwrap();
        assert_eq!(row["props"]["sourceRelease"], "2026-12-16.0");
        assert_eq!(row["props"]["sourceVersion"], 13);
        assert_eq!(
            row["props"]["sourcesJson"],
            r#"[{"dataset":"Z"},{"dataset":"A"}]"#
        );
        assert_eq!(row["props"]["category"], "cafe");
        assert!(row["props"].get("operatingStatus").is_none());
        assert!(!row.to_string().contains("private"));
    }

    #[test]
    fn raw_props_ride_along_as_json() {
        let f = feature(
            "p1",
            "POINT(-122.68 45.52)",
            json!({"names": {"primary": "Stumptown", "common": {"es": "Café"}}}),
        );
        let mut json_props = BTreeSet::new();
        let row = PLACES.row(f, &opts(true), &mut json_props).unwrap();
        assert_eq!(row["props"]["name"], "Stumptown");
        assert!(row["props"]["raw_names"].as_str().unwrap().contains("Café"));
        assert!(json_props.contains("raw_names"));
    }

    #[test]
    fn a_building_row_measures_its_footprint() {
        let f = feature(
            "b1",
            "POLYGON((-122.68 45.52,-122.679 45.52,-122.679 45.521,-122.68 45.521,-122.68 45.52))",
            json!({"names": {"primary": "Hall"}, "height": 12.5, "num_floors": 3}),
        );
        let row = BUILDINGS
            .row(f, &opts(false), &mut BTreeSet::new())
            .unwrap();
        assert_eq!(
            row["props"],
            json!({"name": "Hall", "height": 12.5, "numFloors": 3})
        );
        assert!(row["areaM2"].as_f64().unwrap() > 8000.0);
        assert!(row["perimeterM"].as_f64().unwrap() > 370.0);
    }

    /// The projection asks the reader for what the flattening reads and
    /// nothing else, and never for a column the file does not have.
    #[test]
    fn the_projection_is_what_the_flattening_reads() {
        let column = |name: &str, ty| Column {
            name: name.into(),
            ty: Some(ty),
        };
        let schema = Schema {
            columns: vec![
                column("names", ColumnType::Nested),
                column("taxonomy", ColumnType::Nested),
                column("socials", ColumnType::Nested),
                column("confidence", ColumnType::Float),
                column("height", ColumnType::Float),
                column("sources", ColumnType::Nested),
                column("version", ColumnType::Int),
            ],
            ..Default::default()
        };
        assert_eq!(
            PLACES.projection(&schema),
            ["names", "taxonomy", "confidence", "sources"]
        );
        assert_eq!(
            BUILDINGS.projection(&schema),
            ["confidence", "height", "version", "names", "sources"]
        );
    }
}
