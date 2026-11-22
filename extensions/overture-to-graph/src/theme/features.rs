//! Places and buildings: one node per feature, keyed by its GERS id,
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
        let mut props = (self.flatten)(&f.props);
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

/// Import one feature theme. Returns the headline and the starters.
pub fn run<S: Session>(
    session: &mut S,
    opts: &Opts,
    kind: &Kind,
) -> Result<(String, Vec<String>), String> {
    let base = opts
        .path
        .as_deref()
        .ok_or("the PATH_OR_URL positional is required")?;
    let path = typed_path(base, kind.theme, kind.type_name);
    let (source, schema) = open(&path, opts.bbox, None)?;
    run_source(
        session,
        opts,
        kind,
        source,
        schema,
        &path.display().to_string(),
    )
}

/// Import one feature theme over an **already-open** source — the seam a
/// caller with its own reader drives (the browser bridge opens a release
/// over `fetch`; the theme's rows, statements and window are the same).
/// `schema` is the source's; `label` names it in the run record and the
/// headline. Returns the headline and the starters.
pub fn run_source<S: Session>(
    session: &mut S,
    opts: &Opts,
    kind: &Kind,
    mut source: Box<dyn FeatureSource>,
    schema: Schema,
    label: &str,
) -> Result<(String, Vec<String>), String> {
    session.run().source = label.to_string();
    // Everything with --raw-props; otherwise only what is flattened.
    source.set_columns((!opts.raw_props).then(|| kind.projection(&schema)));
    if let Some(n) = schema.feature_count {
        session.run().detail("sourceFeatures", n);
    }

    let geo = |e: relate_geo::Error| e.to_string();
    session
        .ensure_schema(&[
            statements::range_index(kind.label).map_err(geo)?,
            statements::point_index(kind.label).map_err(geo)?,
        ])
        .map_err(String::from)?;
    let statement = statements::merge_feature(kind.label, false).map_err(geo)?;

    let mut json_props = BTreeSet::new();
    let (report, counted, outside_bbox, skips, fatal, more, resume) = {
        let features = source
            .features()
            .map_err(|e| source_err(Path::new(label), e))?;
        let mut rows = Windowed::new(
            features,
            opts.bbox,
            opts.offset,
            opts.limit,
            |_: &Feature| true,
            |f: Feature| kind.row(f, opts, &mut json_props),
        );
        let report = session.write(kind.phase, &statement, &mut rows);
        let resume = report
            .as_ref()
            .map(|r| rows.resume_after(r.rows_sent))
            .unwrap_or(opts.offset);
        (
            report,
            rows.counted,
            rows.outside_bbox,
            std::mem::take(&mut rows.skips),
            rows.fatal.take(),
            rows.more,
            resume,
        )
    };
    session.run().detail("reader", source.stats().to_json());
    let report = report.map_err(String::from)?;
    if let Some(e) = fatal {
        return Err(source_err(Path::new(label), e));
    }

    // A run the store cut short reports only what lies before its last
    // written row; the rest is the continuation's to report.
    let complete = report.complete();
    for skip in skips
        .into_iter()
        .filter(|s| complete || s.emitted_before < report.rows_sent)
    {
        session.run().skip(skip.reason);
    }
    if !complete {
        session.continue_from("offset", resume as i64);
    } else if more {
        session.continue_from("offset", counted as i64);
    }
    if opts.bbox.is_some() {
        session.run().detail("outsideBbox", outside_bbox);
    }
    if !json_props.is_empty() {
        session
            .run()
            .detail("jsonProps", json!(json_props.iter().collect::<Vec<_>>()));
    }

    let headline = format!(
        "merged {} {} into :{} ({} created) from {}",
        report.rows_sent, kind.phase, kind.label, report.counts.nodes_created, label
    );
    Ok((
        headline,
        kind.starters.iter().map(|s| s.to_string()).collect(),
    ))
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
