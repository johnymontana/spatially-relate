//! Divisions: one `(:Division)` node per division, keyed by the
//! division's GERS id, with the polygon of its area as geometry and
//! `PART_OF` relationships up the hierarchy.
//!
//! Overture publishes a division twice over. `type=division` has one row
//! per division: its names, its place in the hierarchy
//! (`parent_division_id`, `hierarchies`) and a label *point*.
//! `type=division_area` has the *polygons*, each pointing at its division
//! through `division_id` — sometimes several per division (land and
//! maritime). Either may be imported alone, or both in one run or two;
//! the node is the same.
//!
//! The passes of one run:
//!
//! 1. areas, scanned: the one area per division that becomes its geometry;
//! 2. areas, written (`areas`);
//! 3. divisions, written (`divisions`): properties, and the label point
//!    unless the node has a polygon;
//! 4. parents the data names and does not contain (`stubs`);
//! 5. divisions again, for `PART_OF` (`part-of`).
//!
//! Nothing but ids and the ancestors' names is held between passes.
//!
//! Every pass opens its [`Input`] afresh with the run's `--bbox` as the
//! clip; [`run`] gives [`run_inputs`] paths, and a caller with its own
//! reader (the browser bridge) gives it inputs it has already fetched
//! the clip's byte ranges of ([`area_columns`], [`division_columns`]).

use geo::Area;
use relate_geo::Feature;
use relate_geo_child::statements::{self, overture};
use relate_geo_child::Session;
use relate_geo_io::is_remote;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{feature_row, input_err, open, present_columns, Input, PathInput};
use crate::window::{Skip, Windowed};
use crate::{flatten, has_typed_dir, typed_path, Opts, Theme};

/// The area columns a run decodes: the flattened ones, or with
/// `--raw-props` all of them (`None`). The scan that chooses each
/// division's area reads two of them.
pub fn area_columns(opts: &Opts) -> Option<&'static [&'static str]> {
    (!opts.raw_props).then_some(flatten::AREA_COLUMNS)
}

/// The division columns a run decodes: the flattened ones, or with
/// `--raw-props` all of them (`None`). The `PART_OF` pass reads one of
/// them.
pub fn division_columns(opts: &Opts) -> Option<&'static [&'static str]> {
    (!opts.raw_props).then_some(flatten::DIVISION_COLUMNS)
}

/// The area chosen to be a division's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub area_id: String,
    pub is_land: bool,
    /// The area's planar size (square degrees): only ever compared with
    /// another area of the same division.
    pub size: f64,
}

/// Offer one area as its division's geometry. Land beats maritime (a
/// country's territorial waters are not what "in France" means); between
/// two of a kind the larger wins; the first wins a tie. Whether `chosen`
/// changed.
pub fn offer(chosen: &mut HashMap<String, Chosen>, division_id: &str, candidate: Chosen) -> bool {
    match chosen.get_mut(division_id) {
        None => {
            chosen.insert(division_id.to_string(), candidate);
            true
        }
        Some(current) => {
            let better = (candidate.is_land && !current.is_land)
                || (candidate.is_land == current.is_land && candidate.size > current.size);
            if better {
                *current = candidate;
            }
            better
        }
    }
}

/// What the hierarchy says of a division this run may not have read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ancestor {
    pub name: Option<String>,
    pub subtype: Option<String>,
    pub parent: Option<String>,
}

/// Note what one division row says about its ancestors: its own parent
/// (`parent_division_id`), and from the first of its `hierarchies` (each
/// a list from the country down to the division itself) every ancestor's
/// name, subtype and own parent. First word wins: a later row never
/// renames an ancestor.
pub fn note_ancestors(
    ancestors: &mut BTreeMap<String, Ancestor>,
    props: &Map<String, Value>,
    own_id: &str,
) {
    let text = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let chain = props
        .get("hierarchies")
        .and_then(Value::as_array)
        .and_then(|h| h.first())
        .and_then(Value::as_array);
    let mut above: Option<String> = None;
    for entry in chain.into_iter().flatten() {
        let Some(id) = text(entry.get("division_id")) else {
            continue;
        };
        if id != own_id {
            let known = ancestors.entry(id.clone()).or_default();
            if known.name.is_none() {
                known.name = text(entry.get("name"));
            }
            if known.subtype.is_none() {
                known.subtype = text(entry.get("subtype"));
            }
            if known.parent.is_none() {
                known.parent = above.clone();
            }
        }
        above = Some(id);
    }
    if let Some(parent) = text(props.get("parent_division_id")) {
        ancestors.entry(parent).or_default();
    }
}

/// The stubs to write and the `PART_OF` pairs the ancestors need, given
/// the divisions this run has written (`nodes`: from a division row or
/// an area) and those among them it read a division row for (`rows`).
///
/// A stub is an ancestor that is not among `nodes`. An ancestor without
/// a row of its own — a stub, or a division this run has only the area
/// of — will not get its `PART_OF` from a `parent_division_id`, so it
/// gets it here, from the hierarchy: the chain runs unbroken to the
/// country even when only a city's rows were imported.
pub fn stubs(
    ancestors: &BTreeMap<String, Ancestor>,
    nodes: &HashSet<String>,
    rows: &HashSet<String>,
) -> (Vec<Value>, Vec<Value>) {
    let (mut stub_rows, mut edges) = (Vec::new(), Vec::new());
    for (id, a) in ancestors {
        if !nodes.contains(id) {
            stub_rows.push(json!({"key": id, "name": a.name, "subtype": a.subtype}));
        }
        if let Some(parent) = a.parent.as_ref().filter(|_| !rows.contains(id)) {
            edges.push(json!({"a": id, "b": parent}));
        }
    }
    (stub_rows, edges)
}

/// Where the areas and the divisions are under the path given.
#[derive(Debug, PartialEq)]
pub struct Inputs {
    pub areas: Option<PathBuf>,
    pub divisions: Option<PathBuf>,
}

/// Find the two feature types. A theme directory names them
/// (`type=division_area/`, `type=division/`); anything else is one
/// source, told apart by its columns: areas have `division_id`,
/// divisions have `parent_division_id`.
pub fn inputs(base: &Path) -> Result<Inputs, String> {
    if let Some(inputs) = typed_inputs(base) {
        return Ok(inputs);
    }
    let (_, schema) = open(base, None, None)?;
    classify(base, &schema)
}

pub(crate) fn typed_inputs(base: &Path) -> Option<Inputs> {
    let typed = |t: &str| {
        has_typed_dir(base, Theme::Divisions, t).then(|| typed_path(base, Theme::Divisions, t))
    };
    let (areas, divisions) = (typed("division_area"), typed("division"));
    if areas.is_some() || divisions.is_some() {
        let text = base.to_string_lossy();
        if is_remote(base) && text.contains("type=") {
            // A remote type directory is one or the other, by its name.
            let is_area = text.contains("type=division_area");
            return Some(Inputs {
                areas: areas.filter(|_| is_area),
                divisions: divisions.filter(|_| !is_area),
            });
        }
        return Some(Inputs { areas, divisions });
    }
    None
}

/// Classify one extract by its columns, also used for in-memory uploads
/// and HTTP objects where there is no directory to probe.
pub fn classify(base: &Path, schema: &relate_geo_io::Schema) -> Result<Inputs, String> {
    match (
        schema.has_column("division_id") == Some(true),
        schema.has_column("parent_division_id") == Some(true),
    ) {
        (true, false) => Ok(Inputs {
            areas: Some(base.to_path_buf()),
            divisions: None,
        }),
        (false, true) => Ok(Inputs {
            areas: None,
            divisions: Some(base.to_path_buf()),
        }),
        (true, true) => Err(format!(
            "{} mixes type=division and type=division_area files; keep them in \
             type=division/ and type=division_area/ subdirectories",
            base.display()
        )),
        (false, false) => Err(format!(
            "{} is not divisions data: division areas have a division_id column and \
             divisions a parent_division_id column (columns: {})",
            base.display(),
            schema.column_names().join(", ")
        )),
    }
}

/// What one pass over a source left behind.
struct Pass {
    report: relate_geo_child::WriteReport,
    skips: Vec<Skip>,
    outside_bbox: u64,
    reader: Value,
}

/// One writing pass: which of its input's columns, into which phase
/// through which statement.
struct Spec<'a> {
    /// The columns to decode; `None` is all of them (`--raw-props`).
    wanted: Option<&'a [&'a str]>,
    phase: &'a str,
    statement: &'a str,
    /// Do not report records the reader cannot decode (an earlier pass
    /// over the same source already did).
    quiet: bool,
}

/// Stream the features of `input` that `select` keeps and the bbox
/// admits through `row` into one write phase.
fn pass<S: Session>(
    session: &mut S,
    opts: &Opts,
    input: &mut dyn Input,
    spec: &Spec<'_>,
    select: impl FnMut(&Feature) -> bool,
    row: impl FnMut(Feature) -> Result<Value, String>,
) -> Result<Pass, String> {
    let (mut source, schema) = input.open(opts.bbox, None)?;
    source.set_columns(spec.wanted.map(|w| present_columns(&schema, w)));
    let (report, mut skips, outside_bbox, fatal) = {
        let features = source.features().map_err(|e| input_err(input, e))?;
        let mut rows = Windowed::new(features, opts.bbox, 0, None, select, row);
        let report = session.write(spec.phase, spec.statement, &mut rows);
        (
            report,
            std::mem::take(&mut rows.skips),
            rows.outside_bbox,
            rows.fatal.take(),
        )
    };
    let report = report.map_err(String::from)?;
    if let Some(e) = fatal {
        return Err(input_err(input, e));
    }
    if spec.quiet {
        skips.retain(|s| s.counted);
    }
    if !report.complete() {
        skips.retain(|s| s.emitted_before < report.rows_sent);
    }
    Ok(Pass {
        report,
        skips,
        outside_bbox,
        reader: source.stats().to_json(),
    })
}

/// Import the divisions theme. Returns the headline and the starters.
pub fn run<S: Session>(session: &mut S, opts: &Opts) -> Result<(String, Vec<String>), String> {
    let base = opts
        .path
        .as_deref()
        .ok_or("the PATH_OR_URL positional is required")?;
    let found = inputs(base)?;
    let (mut areas, mut divisions) = (found.areas.map(PathInput), found.divisions.map(PathInput));
    run_inputs(
        session,
        opts,
        areas.as_mut().map(|a| a as &mut dyn Input),
        divisions.as_mut().map(|d| d as &mut dyn Input),
        &base.display().to_string(),
    )
}

/// Import the divisions theme from its two inputs, either of which may
/// be absent ([`inputs`] says which a path holds). `source` names the
/// whole in the run record and the headline. Returns the headline and
/// the starters.
pub fn run_inputs<S: Session>(
    session: &mut S,
    opts: &Opts,
    areas: Option<&mut dyn Input>,
    divisions: Option<&mut dyn Input>,
    source: &str,
) -> Result<(String, Vec<String>), String> {
    session.run().source = source.to_string();
    let has_divisions = divisions.is_some();

    let geo = |e: relate_geo::Error| e.to_string();
    session
        .ensure_schema(&[
            statements::range_index("Division").map_err(geo)?,
            statements::point_index("Division").map_err(geo)?,
        ])
        .map_err(String::from)?;

    // The divisions this run has written, by either route.
    let mut have: HashSet<String> = HashSet::new();
    let mut json_props = BTreeSet::new();
    let mut readers = Map::new();
    let mut parts: Vec<String> = Vec::new();
    let mut outside_bbox = 0u64;

    if let Some(input) = areas {
        // 1. Choose each division's area.
        let mut chosen: HashMap<String, Chosen> = HashMap::new();
        let mut areas_read = 0u64;
        {
            let (mut source, schema) = input.open(opts.bbox, None)?;
            source.set_columns(Some(present_columns(&schema, &["division_id", "is_land"])));
            for item in source.features().map_err(|e| input_err(input, e))? {
                let f = match item {
                    Ok(f) => f,
                    // Reported by the writing pass below.
                    Err(e) if relate_geo_io::is_record_error(&e) => continue,
                    Err(e) => return Err(input_err(input, e)),
                };
                if !crate::window::in_bbox(&f, opts.bbox.as_ref()) {
                    continue;
                }
                let Some(division_id) = division_of(&f) else {
                    continue;
                };
                areas_read += 1;
                let candidate = Chosen {
                    area_id: f.key.clone(),
                    is_land: f.props.get("is_land").and_then(Value::as_bool) != Some(false),
                    size: f.geometry.unsigned_area(),
                };
                offer(&mut chosen, division_id, candidate);
            }
        }
        // 2. Write the chosen areas onto their divisions.
        let mut written: Vec<String> = Vec::new();
        let done = pass(
            session,
            opts,
            input,
            &Spec {
                wanted: area_columns(opts),
                phase: "areas",
                statement: &statements::merge_feature("Division", false).map_err(geo)?,
                quiet: false,
            },
            // The chosen area of each division (and any area that names
            // no division, so that it is reported).
            |f: &Feature| {
                division_of(f).is_none_or(|d| {
                    chosen.get(d).map(|c| c.area_id.as_str()) == Some(f.key.as_str())
                })
            },
            |mut f: Feature| {
                let division_id = division_of(&f)
                    .map(str::to_string)
                    .ok_or_else(|| format!("division area '{}' names no division_id", f.key))?;
                let mut props = flatten::division_area(&f.key, &f.props);
                if opts.raw_props {
                    flatten::add_raw(&mut props, area_leftovers(&mut f), &mut json_props);
                }
                let row = feature_row(
                    "division",
                    &division_id,
                    &f.geometry,
                    props,
                    opts.simplify_m,
                    opts.max_vertices,
                )
                .map_err(|e| format!("{e} (its area '{}')", f.key))?;
                written.push(division_id);
                Ok(row)
            },
        );
        let done = done?;
        outside_bbox += done.outside_bbox;
        readers.insert("areas".into(), done.reader);
        for skip in done.skips {
            session.run().skip(skip.reason);
        }
        session.run().detail("areasRead", areas_read);
        session.run().detail(
            "areasNotChosen",
            areas_read.saturating_sub(chosen.len() as u64),
        );
        if done.report.complete() {
            have.extend(written);
        }
        parts.push(format!(
            "{} division areas ({} created)",
            done.report.rows_sent, done.report.counts.nodes_created
        ));
    }

    let mut ancestors: BTreeMap<String, Ancestor> = BTreeMap::new();
    if let Some(input) = divisions.filter(|_| !session.stopped()) {
        // 3. The divisions themselves.
        let mut written: Vec<String> = Vec::new();
        let done = pass(
            session,
            opts,
            input,
            &Spec {
                wanted: division_columns(opts),
                phase: "divisions",
                statement: overture::merge_division_point(),
                quiet: false,
            },
            |_: &Feature| true,
            |mut f: Feature| {
                let mut props = flatten::division(&f.props);
                note_ancestors(&mut ancestors, &f.props, &f.key);
                if opts.raw_props {
                    flatten::add_raw(&mut props, std::mem::take(&mut f.props), &mut json_props);
                }
                let row = feature_row("division", &f.key, &f.geometry, props, 0.0, 0)?;
                written.push(f.key);
                Ok(row)
            },
        )?;
        outside_bbox += done.outside_bbox;
        readers.insert("divisions".into(), done.reader);
        for skip in done.skips {
            session.run().skip(skip.reason);
        }
        parts.insert(
            0,
            format!(
                "{} divisions ({} created)",
                done.report.rows_sent, done.report.counts.nodes_created
            ),
        );
        if done.report.complete() {
            let rows: HashSet<String> = written.into_iter().collect();
            have.extend(rows.iter().cloned());

            // 4. Parents named and not read.
            let (stub_rows, stub_edges) = stubs(&ancestors, &have, &rows);
            let stub_report = session
                .write(
                    "stubs",
                    overture::merge_division_stub(),
                    stub_rows.into_iter(),
                )
                .map_err(String::from)?;
            parts.push(format!(
                "{} stub parents ({} created)",
                stub_report.rows_sent, stub_report.counts.nodes_created
            ));
            session.run().detail("stubParents", stub_report.rows_sent);

            // 5. The hierarchy: every division to its parent, then the
            //    ancestors that have no row of their own to theirs.
            if stub_report.complete() {
                let parent = |f: &Feature| {
                    f.props
                        .get("parent_division_id")
                        .and_then(Value::as_str)
                        .filter(|p| !p.is_empty())
                        .map(str::to_string)
                };
                let done = pass(
                    session,
                    opts,
                    input,
                    &Spec {
                        wanted: Some(&["parent_division_id"]),
                        phase: "part-of",
                        statement: overture::merge_part_of(),
                        quiet: true,
                    },
                    |f: &Feature| parent(f).is_some(),
                    |f: Feature| Ok(json!({"a": f.key, "b": parent(&f)})),
                )?;
                if done.report.complete() {
                    // Tallied under the same phase as the pass above.
                    let _same_phase = session
                        .write("part-of", overture::merge_part_of(), stub_edges.into_iter())
                        .map_err(String::from)?;
                }
                let part_of = session.run_ref().phase("part-of");
                parts.push(format!(
                    "{} PART_OF relationships ({} created)",
                    part_of.rows_sent, part_of.counts.relationships_created
                ));
            }
        }
    }

    session.run().detail("reader", Value::Object(readers));
    if opts.bbox.is_some() {
        session.run().detail("outsideBbox", outside_bbox);
    }
    if !json_props.is_empty() {
        session
            .run()
            .detail("jsonProps", json!(json_props.iter().collect::<Vec<_>>()));
    }
    if !has_divisions {
        session.run().warn(
            "no type=division data was given: the divisions have their areas and no PART_OF \
             hierarchy (import type=division too, in this run or another)",
        );
    }

    let headline = format!("merged {} from {source}", parts.join(", "));
    let starters = vec![
        "MATCH (d:Division) RETURN d.subtype AS subtype, d.geomType AS geometry, \
         count(*) AS divisions ORDER BY divisions DESC"
            .to_string(),
        "MATCH (d:Division)-[:PART_OF*]->(c:Division {subtype: 'country'}) \
         RETURN c.name AS country, d.subtype AS subtype, count(*) AS divisions \
         ORDER BY divisions DESC LIMIT 25"
            .to_string(),
        "MATCH (d:Division {stub: true}) RETURN d.key, d.name, d.subtype LIMIT 25".to_string(),
    ];
    Ok((headline, starters))
}

/// What `--raw-props` may add from an area row: everything but the
/// columns that would land on a property of the division itself (the
/// area's `class` is `land`; the division's is `city`).
fn area_leftovers(f: &mut Feature) -> Map<String, Value> {
    let mut rest = std::mem::take(&mut f.props);
    rest.remove("division_id");
    rest.remove("class");
    rest
}

/// The division an area row belongs to.
fn division_of(f: &Feature) -> Option<&str> {
    f.props
        .get("division_id")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(id: &str, is_land: bool, size: f64) -> Chosen {
        Chosen {
            area_id: id.into(),
            is_land,
            size,
        }
    }

    /// F-12: one geometry per division — land before maritime, then the
    /// larger, whatever order the file has them in.
    #[test]
    fn land_wins_then_size_then_the_first() {
        let mut chosen = HashMap::new();
        assert!(offer(&mut chosen, "us", area("maritime", false, 9e12)));
        assert!(offer(&mut chosen, "us", area("land", true, 8e12)));
        assert!(!offer(&mut chosen, "us", area("waters-2", false, 9.5e12)));
        assert_eq!(chosen["us"].area_id, "land");
        assert!(offer(&mut chosen, "us", area("land-bigger", true, 8.5e12)));
        assert!(!offer(&mut chosen, "us", area("land-same", true, 8.5e12)));
        assert_eq!(chosen["us"].area_id, "land-bigger");
        // Two maritime areas: the larger.
        assert!(offer(&mut chosen, "sea", area("small", false, 1.0)));
        assert!(offer(&mut chosen, "sea", area("large", false, 2.0)));
        assert_eq!(chosen["sea"].area_id, "large");
        assert_eq!(chosen.len(), 2);
    }

    fn row(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn portland() -> Map<String, Value> {
        row(json!({
            "parent_division_id": "county",
            "hierarchies": [[
                {"division_id": "us", "subtype": "country", "name": "United States"},
                {"division_id": "or", "subtype": "region", "name": "Oregon"},
                {"division_id": "county", "subtype": "county", "name": "Multnomah County"},
                {"division_id": "pdx", "subtype": "locality", "name": "Portland"},
            ]],
        }))
    }

    #[test]
    fn the_hierarchy_names_every_ancestor_and_its_parent() {
        let mut ancestors = BTreeMap::new();
        note_ancestors(&mut ancestors, &portland(), "pdx");
        assert_eq!(
            ancestors.keys().collect::<Vec<_>>(),
            ["county", "or", "us"],
            "the division itself is not its own ancestor"
        );
        assert_eq!(
            ancestors["county"].name.as_deref(),
            Some("Multnomah County")
        );
        assert_eq!(ancestors["county"].subtype.as_deref(), Some("county"));
        assert_eq!(ancestors["county"].parent.as_deref(), Some("or"));
        assert_eq!(ancestors["or"].parent.as_deref(), Some("us"));
        assert_eq!(ancestors["us"].parent, None);
        // A later row does not rename an ancestor.
        let other = row(json!({
            "parent_division_id": "or",
            "hierarchies": [[
                {"division_id": "us", "subtype": "country", "name": "USA"},
                {"division_id": "or", "subtype": "region", "name": "Oregon"},
                {"division_id": "salem", "subtype": "locality", "name": "Salem"},
            ]],
        }));
        note_ancestors(&mut ancestors, &other, "salem");
        assert_eq!(ancestors["us"].name.as_deref(), Some("United States"));
        assert_eq!(ancestors.len(), 3);
    }

    /// Without `hierarchies` the parent is still known by its id.
    #[test]
    fn a_parent_without_a_hierarchy_is_a_bare_stub() {
        let mut ancestors = BTreeMap::new();
        note_ancestors(
            &mut ancestors,
            &row(json!({"parent_division_id": "county"})),
            "pdx",
        );
        assert_eq!(ancestors["county"], Ancestor::default());
        note_ancestors(&mut ancestors, &row(json!({"hierarchies": null})), "us");
        assert_eq!(ancestors.len(), 1);
    }

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    /// F-12: a parent outside the data becomes a stub that still hangs
    /// from its own parent, so the chain reaches the country.
    #[test]
    fn stubs_are_the_ancestors_not_read_and_keep_the_chain() {
        let mut ancestors = BTreeMap::new();
        note_ancestors(&mut ancestors, &portland(), "pdx");
        // Only Portland's row was read.
        let (nodes, edges) = stubs(&ancestors, &set(&["pdx"]), &set(&["pdx"]));
        assert_eq!(
            nodes,
            [
                json!({"key": "county", "name": "Multnomah County", "subtype": "county"}),
                json!({"key": "or", "name": "Oregon", "subtype": "region"}),
                json!({"key": "us", "name": "United States", "subtype": "country"}),
            ]
        );
        assert_eq!(
            edges,
            [
                json!({"a": "county", "b": "or"}),
                json!({"a": "or", "b": "us"})
            ]
        );
        // Every division's row read: nothing to stub, and each row
        // writes its own PART_OF.
        let all = set(&["pdx", "us", "or", "county"]);
        assert_eq!(stubs(&ancestors, &all, &all), (vec![], vec![]));
    }

    /// A division this run has the area of and no row for (a bbox that
    /// holds a city's label point and not its region's) is no stub, and
    /// still needs its place in the hierarchy.
    #[test]
    fn a_division_known_only_by_its_area_keeps_its_parent() {
        let mut ancestors = BTreeMap::new();
        note_ancestors(&mut ancestors, &portland(), "pdx");
        let (nodes, edges) = stubs(&ancestors, &set(&["pdx", "or", "us"]), &set(&["pdx"]));
        assert_eq!(
            nodes,
            [json!({"key": "county", "name": "Multnomah County", "subtype": "county"})]
        );
        assert_eq!(
            edges,
            [
                json!({"a": "county", "b": "or"}),
                json!({"a": "or", "b": "us"})
            ]
        );
    }

    /// `--raw-props` on an area must not write the area's `class` over
    /// the division's.
    #[test]
    fn raw_props_of_an_area_leave_the_divisions_class_alone() {
        let mut f = Feature::new(
            "area-1",
            relate_geo::wkt_io::parse("POLYGON((0 0,1 0,1 1,0 0))").unwrap(),
        );
        f.props = row(json!({
            "division_id": "pdx", "class": "land", "is_land": true, "version": 3,
            "names": {"primary": "Portland"},
        }));
        let mut props = flatten::division_area(&f.key, &f.props);
        let mut json_props = BTreeSet::new();
        flatten::add_raw(&mut props, area_leftovers(&mut f), &mut json_props);
        assert_eq!(props["areaClass"], "land");
        assert!(!props.contains_key("class") && !props.contains_key("divisionId"));
        assert_eq!(props["version"], 3);
        assert!(props["raw_names"].is_string());
    }

    #[test]
    fn a_theme_directory_names_its_types() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("type=division_area")).unwrap();
        let found = inputs(dir.path()).unwrap();
        assert_eq!(found.areas, Some(dir.path().join("type=division_area")));
        assert_eq!(found.divisions, None);
        std::fs::create_dir_all(dir.path().join("type=division")).unwrap();
        let found = inputs(dir.path()).unwrap();
        assert_eq!(found.divisions, Some(dir.path().join("type=division")));
        // A remote theme directory is taken to hold both; a remote type
        // directory is what its name says.
        let theme = "s3://bucket/release/2026-11-18.0/theme=divisions";
        let found = inputs(Path::new(theme)).unwrap();
        assert_eq!(
            found.areas,
            Some(PathBuf::from(format!("{theme}/type=division_area/")))
        );
        assert_eq!(
            found.divisions,
            Some(PathBuf::from(format!("{theme}/type=division/")))
        );
        let found = inputs(Path::new(&format!("{theme}/type=division"))).unwrap();
        assert_eq!(
            (found.areas.is_some(), found.divisions.is_some()),
            (false, true)
        );
    }
}
