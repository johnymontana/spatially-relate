//! `osm-to-graph`: an OpenStreetMap PBF extract as the street network of
//! `docs/conventions.md`: `(:Junction)` nodes joined by one `SEGMENT`
//! relationship per direction of travel, each saying whether feet,
//! bicycles and cars may use it.
//!
//! - [`build`]: what tags mean, junctions, splitting, rows (no I/O).
//! - [`pbf`]: reading the file in passes.
//! - [`pipeline`]: the passes of one import, writing through a sink.
//! - this module: the envelope, the session behind the sink, the summary.
//!
//! Every count in the summary is the host's (`WriteReport`s folded into
//! the run record), and the cursor a windowed run hands on is a way
//! ordinal and nothing else.

#![deny(unused_must_use)]

pub mod build;
#[cfg(not(test))]
mod encoding;
#[cfg(test)]
use fixture::encoding;
pub mod pbf;
pub mod pipeline;
pub mod xml;

#[cfg(test)]
#[allow(dead_code)]
mod fixture;

use build::{Network, DEFAULT_PLACE_KEYS};
use pbf::Input;
use pipeline::{Phase, Plan, Sink, Written};
use relate_geo_child::statements::{self, network, osm};
use relate_geo_child::Session;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

/// The request envelope: the manifest's flags verbatim (kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    #[serde(rename = "FILE", default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Which ways to import: `all`, `drive`, `walk` or `bike`.
    #[serde(default = "default_network")]
    pub network: String,
    /// `minLon,minLat,maxLon,maxLat`: ways with a node inside, places inside.
    #[serde(default)]
    pub bbox: String,
    /// Make every node of a way a junction instead of keeping shape
    /// points inside segments.
    #[serde(default)]
    pub no_simplify: bool,
    /// Write tagged nodes as `(:Place)`.
    #[serde(default)]
    pub pois: bool,
    /// The tag keys that make a node a place (implies `--pois`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Raw way tags to carry on all directed pieces.
    #[serde(default)]
    pub way_tag: Vec<String>,
    /// Store turn restrictions (experimental).
    #[serde(default)]
    pub turn_restrictions: bool,
    /// Ways per run (0 = all).
    #[serde(default)]
    pub max_ways: i64,
    /// The first way of this run: an ordinal among the selected ways.
    #[serde(default)]
    pub offset: i64,
    /// Print the run summary as one JSON object (handled by the session).
    #[serde(default)]
    pub json: bool,
    #[serde(flatten)]
    pub upload: relate_geo_child::upload::Upload,
}

fn default_network() -> String {
    "all".into()
}

impl Envelope {
    /// Validate the flags and lower them into a [`Plan`] over the file.
    pub fn plan(&self) -> Result<Plan, String> {
        let file = self
            .file
            .as_ref()
            .ok_or("the FILE positional is required (an .osm.pbf or .osm extract)")?;
        let file = PathBuf::from(file);
        if !file.is_file() {
            return Err(format!("not a file: {}", file.display()));
        }
        self.plan_with(Input::Path(file))
    }

    /// The flags lowered into a [`Plan`] over the given input: a path, or
    /// an in-memory extract (the wasm bridge's upload).
    pub fn plan_with(&self, input: Input) -> Result<Plan, String> {
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(parse_bbox(&self.bbox)?)
        };
        if self.max_ways < 0 || self.offset < 0 {
            return Err("--max-ways and --offset must not be negative".into());
        }
        if self.tags.iter().any(|t| t.trim().is_empty()) {
            return Err("--tags takes a tag key, such as amenity".into());
        }
        if self
            .way_tag
            .iter()
            .any(|t| t.trim().is_empty() || t.chars().any(char::is_control))
        {
            return Err("--way-tag takes a nonempty OSM tag key, such as surface".into());
        }
        let place_keys = if !self.tags.is_empty() {
            Some(self.tags.iter().map(|t| t.trim().to_string()).collect())
        } else if self.pois {
            Some(DEFAULT_PLACE_KEYS.iter().map(|k| k.to_string()).collect())
        } else {
            None
        };
        Ok(Plan {
            input,
            network: Network::parse(&self.network)?,
            bbox,
            simplify: !self.no_simplify,
            place_keys,
            way_tags: self.way_tag.iter().map(|t| t.trim().to_owned()).collect(),
            turn_restrictions: self.turn_restrictions,
            offset: self.offset as u64,
            max_ways: (self.max_ways > 0).then_some(self.max_ways as u64),
        })
    }

    /// The window as the run record reports it.
    pub fn window_label(&self) -> String {
        let mut label = format!("network={} offset={}", self.network, self.offset);
        if self.max_ways > 0 {
            label.push_str(&format!(" max-ways={}", self.max_ways));
        }
        if !self.bbox.is_empty() {
            label.push_str(&format!(" bbox={}", self.bbox));
        }
        label
    }
}

/// `minLon,minLat,maxLon,maxLat` in degrees, as units of 1e-7 degrees
/// (the unit the file stores coordinates in).
fn parse_bbox(s: &str) -> Result<[i64; 4], String> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        return Err(format!(
            "--bbox expects minLon,minLat,maxLon,maxLat, got '{s}'"
        ));
    }
    let mut b = [0i64; 4];
    for (slot, part) in b.iter_mut().zip(&parts) {
        let v = part
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && v.abs() <= 180.0)
            .ok_or_else(|| format!("--bbox number '{part}' is not a coordinate"))?;
        *slot = (v * 1e7).round() as i64;
    }
    if b[0] > b[2] || b[1] > b[3] {
        return Err(format!("--bbox min exceeds max in '{s}'"));
    }
    Ok(b)
}

/// The session as the pipeline's sink: each phase has its statement, and
/// every write's report goes into the run record.
struct SessionSink<'s, S: Session> {
    session: &'s mut S,
    places: String,
    junctions: String,
    segments: String,
    no_turns: String,
    only_turns: String,
}

impl<S: Session> Sink for SessionSink<'_, S> {
    fn write(&mut self, phase: Phase, rows: Vec<Value>) -> Result<Written, String> {
        let statement = match phase {
            Phase::Places => &self.places,
            Phase::Junctions => &self.junctions,
            Phase::Segments => &self.segments,
            Phase::NoTurns => &self.no_turns,
            Phase::OnlyTurns => &self.only_turns,
        };
        let report = self
            .session
            .write(phase.name(), statement, rows.into_iter())
            .map_err(String::from)?;
        Ok(Written {
            rows: report.rows_sent,
            complete: report.complete(),
        })
    }
}

/// One import over the session: the file, then [`import_plan`].
pub fn import<S: Session>(session: &mut S, envelope: Envelope) -> Result<(), String> {
    session.run().read_only = envelope.upload.plan;
    let plan = envelope.plan()?;
    if envelope.upload.requested()
        && envelope.upload.preflight(
            session,
            Some(vec![PathBuf::from(
                envelope.file.as_deref().ok_or("missing FILE")?,
            )]),
        )?
    {
        return Ok(());
    }
    import_plan(session, &plan, &envelope.network, &envelope.window_label())
}

/// The import itself over a lowered [`Plan`] (a file, or an in-memory
/// extract from the wasm bridge).
pub fn import_plan<S: Session>(
    session: &mut S,
    plan: &Plan,
    network: &str,
    window: &str,
) -> Result<(), String> {
    session.run().source = plan.input.label();
    session.run().window = window.to_string();

    let geo = |e: relate_geo::Error| e.to_string();
    let mut ddl = vec![
        statements::range_index("Junction").map_err(geo)?,
        statements::point_index("Junction").map_err(geo)?,
    ];
    if plan.place_keys.is_some() {
        ddl.push(statements::range_index("Place").map_err(geo)?);
        ddl.push(statements::point_index("Place").map_err(geo)?);
    }
    session.ensure_schema(&ddl).map_err(String::from)?;

    let outcome = {
        let mut sink = SessionSink {
            places: osm::merge_place().map_err(geo)?,
            junctions: network::merge_junction(None).map_err(geo)?,
            segments: network::merge_segment("Junction").map_err(geo)?,
            no_turns: osm::merge_no_turn(),
            only_turns: osm::merge_only_turn(),
            session: &mut *session,
        };
        pipeline::run(plan, &mut sink)?
    };

    for reason in outcome.skips {
        session.run().skip(reason);
    }
    for warning in outcome.warnings {
        session.run().warn(warning);
    }
    if let Some(next) = outcome.next_offset {
        session.continue_from("offset", next as i64);
    }
    let run = session.run();
    run.detail("network", network.to_string());
    if !plan.way_tags.is_empty() {
        run.detail(
            "wayTagProperties",
            json!(plan
                .way_tags
                .iter()
                .map(|key| (key, build::way_property(key)))
                .collect::<std::collections::BTreeMap<_, _>>()),
        );
        run.detail("invalidWayMeasurements", outcome.invalid_measurements);
    }
    run.detail("waysSelected", outcome.ways_selected);
    run.detail("waysWritten", outcome.ways_written);
    run.detail("waysCut", outcome.ways_cut);
    run.detail("nodesIndexed", outcome.nodes_indexed);
    run.detail("junctionsInFile", outcome.junctions_in_file);
    run.detail("nodeTableBytes", outcome.table_bytes);
    if !outcome.restriction_skips.is_empty() {
        let skipped: serde_json::Map<String, Value> = outcome
            .restriction_skips
            .iter()
            .map(|(why, n)| (why.id().to_string(), json!(n)))
            .collect();
        run.detail("turnRestrictionsNotStored", skipped);
    }

    // The headline: the host's counts, phase by phase.
    let tally = session.run_ref();
    let (junctions, segments) = (tally.phase("junctions"), tally.phase("segments"));
    let mut text = format!(
        "merged {} junctions ({} created) and {} segments ({} created) from {} of {} ways",
        junctions.rows_sent,
        junctions.counts.nodes_created,
        segments.rows_sent,
        segments.counts.relationships_created,
        outcome.ways_written,
        outcome.ways_selected,
    );
    if plan.place_keys.is_some() {
        let places = tally.phase("places");
        text.push_str(&format!(
            ", {} places ({} created)",
            places.rows_sent, places.counts.nodes_created
        ));
    }
    if plan.turn_restrictions {
        let (no, only) = (tally.phase("no-turns"), tally.phase("only-turns"));
        text.push_str(&format!(
            ", {} turn restrictions ({} created)",
            no.rows_sent + only.rows_sent,
            no.counts.relationships_created + only.counts.relationships_created
        ));
    }
    text.push_str(&format!(", in {}", plan.input.label()));

    let starters = vec![
        "MATCH (j:Junction) RETURN count(j) AS junctions".to_string(),
        "MATCH ()-[s:SEGMENT]->() RETURN s.class AS class, count(*) AS arcs, \
         round(sum(s.lengthM)) AS metres ORDER BY metres DESC"
            .to_string(),
        "MATCH (a:Junction)-[s:SEGMENT {car: true}]->(b:Junction) \
         RETURN a.key, b.key, s.name, round(s.lengthM) AS metres LIMIT 25"
            .to_string(),
    ];
    session.finish(&text, &starters).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, Layout, MemberKind};

    const MANIFEST: &str = include_str!("../package/extension.json");

    #[test]
    fn the_manifest_and_the_envelope_name_the_same_flags() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(MANIFEST);
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
        // No boolean defaults to true: the host could not turn it off (F-37).
        for flag in manifest["flags"].as_array().unwrap() {
            if flag["kind"] == "boolean" {
                assert_eq!(flag["default"], false, "{flag}");
            }
        }
    }

    fn envelope(file: &std::path::Path, extra: Value) -> Envelope {
        let mut args = relate_geo_child::testing::default_envelope(MANIFEST);
        args["FILE"] = json!(file.display().to_string());
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        serde_json::from_value(args).unwrap()
    }

    #[test]
    fn flags_lower_into_a_plan() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.osm.pbf");
        std::fs::write(&file, b"").unwrap();

        let plan = envelope(&file, json!({})).plan().unwrap();
        assert_eq!(plan.network, Network::All);
        assert!(plan.simplify);
        assert!(plan.place_keys.is_none());
        assert!(!plan.turn_restrictions, "turn restrictions are opt-in");
        assert_eq!((plan.offset, plan.max_ways), (0, None));

        let plan = envelope(
            &file,
            json!({"network": "drive", "no-simplify": true, "pois": true,
                   "bbox": "-122.7,45.5,-122.6,45.6", "max-ways": 500, "offset": 1500}),
        )
        .plan()
        .unwrap();
        assert_eq!(plan.network, Network::Drive);
        assert!(!plan.simplify);
        assert_eq!(plan.place_keys.unwrap(), ["amenity", "shop", "tourism"]);
        assert_eq!(
            plan.bbox,
            Some([-1_227_000_000, 455_000_000, -1_226_000_000, 456_000_000])
        );
        assert_eq!((plan.offset, plan.max_ways), (1500, Some(500)));

        // --tags names the keys, and asks for places by itself.
        let plan = envelope(&file, json!({"tags": ["historic", "leisure"]}))
            .plan()
            .unwrap();
        assert_eq!(plan.place_keys.unwrap(), ["historic", "leisure"]);

        for bad in [
            json!({"network": "fly"}),
            json!({"bbox": "1,2,3"}),
            json!({"bbox": "3,2,1,4"}),
            json!({"bbox": "a,2,3,4"}),
            json!({"offset": -1}),
            json!({"max-ways": -5}),
            json!({"tags": [" "]}),
        ] {
            assert!(envelope(&file, bad.clone()).plan().is_err(), "{bad}");
        }
        let mut missing = envelope(&file, json!({}));
        missing.file = Some(dir.path().join("absent.pbf").display().to_string());
        assert!(missing.plan().unwrap_err().contains("not a file"));
        missing.file = None;
        assert!(missing.plan().unwrap_err().contains("FILE"));
    }

    #[test]
    fn the_continuation_carries_every_flag() {
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let args = json!({
            "FILE": "city.osm.pbf", "network": "drive", "bbox": "-122.7,45.5,-122.6,45.6",
            "no-simplify": true, "pois": true, "tags": ["amenity"], "turn-restrictions": true,
            "max-ways": 500, "offset": 0, "json": false
        });
        assert_eq!(
            relate_geo_child::continuation(&manifest, &args, "offset", 500),
            "relate run osm-to-graph city.osm.pbf --network drive \
             --bbox -122.7,45.5,-122.6,45.6 --no-simplify --pois --tags amenity \
             --turn-restrictions --max-ways 500 --offset 500 -d <store>"
        );
    }

    // ---- the fixture writer, read back by the reader the package uses ----

    /// Everything `osmpbf` reads from `bytes`, as a document.
    fn read_back(bytes: &[u8]) -> fixture::Osm {
        use osmpbf::{Element, ElementReader, RelMemberType};
        let tags = |t: &mut dyn Iterator<Item = (&str, &str)>| -> fixture::Tags {
            t.map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        let mut osm = fixture::Osm::default();
        ElementReader::new(std::io::Cursor::new(bytes))
            .for_each(|element| match element {
                Element::Node(n) => osm.nodes.push(fixture::Node {
                    id: n.id(),
                    lon: f64::from(n.decimicro_lon()) / 1e7,
                    lat: f64::from(n.decimicro_lat()) / 1e7,
                    tags: tags(&mut n.tags()),
                }),
                Element::DenseNode(n) => osm.nodes.push(fixture::Node {
                    id: n.id(),
                    lon: f64::from(n.decimicro_lon()) / 1e7,
                    lat: f64::from(n.decimicro_lat()) / 1e7,
                    tags: tags(&mut n.tags()),
                }),
                Element::Way(w) => osm.ways.push(fixture::Way {
                    id: w.id(),
                    refs: w.refs().collect(),
                    tags: tags(&mut w.tags()),
                }),
                Element::Relation(r) => osm.relations.push(fixture::Relation {
                    id: r.id(),
                    members: r
                        .members()
                        .map(|m| fixture::Member {
                            kind: match m.member_type {
                                RelMemberType::Node => MemberKind::Node,
                                RelMemberType::Way => MemberKind::Way,
                                RelMemberType::Relation => MemberKind::Relation,
                            },
                            id: m.member_id,
                            role: m.role().unwrap().to_string(),
                        })
                        .collect(),
                    tags: tags(&mut r.tags()),
                }),
            })
            .unwrap();
        osm
    }

    /// The same document with coordinates on the 1e-7 degree lattice the
    /// format stores.
    fn snapped(mut osm: fixture::Osm) -> fixture::Osm {
        for n in &mut osm.nodes {
            n.lon = (n.lon * 1e7).round() / 1e7;
            n.lat = (n.lat * 1e7).round() / 1e7;
        }
        osm
    }

    #[test]
    fn the_fixture_writer_round_trips_through_osmpbf() {
        let osm = fixture::contract();
        assert_eq!(osm.nodes.len(), 24);
        assert_eq!((osm.ways.len(), osm.relations.len()), (12, 4));
        for layout in [
            Layout::default(),
            Layout {
                dense: false,
                ..Layout::default()
            },
            Layout {
                block: 5,
                zlib: true,
                ..Layout::default()
            },
            Layout {
                dense: false,
                block: 1,
                zlib: true,
            },
        ] {
            let back = read_back(&osm.to_pbf_with(layout));
            assert_eq!(back, snapped(osm.clone()), "{layout:?}");
        }
    }

    #[test]
    fn the_writer_handles_awkward_values() {
        let mut osm = fixture::Osm::default();
        // Negative and large ids, both hemispheres, the antimeridian,
        // non-ASCII tags, ids that go down as well as up.
        osm.node(-7, -179.9999999, -89.9999999, &[]);
        osm.node(
            12_345_678_901,
            179.9999999,
            89.9999999,
            &[("name", "Zürich ☕")],
        );
        osm.node(5, 0.0, 0.0, &[("a", "b"), ("c", "")]);
        osm.way(9_000_000_000, &[12_345_678_901, -7, 5, -7], &[]);
        osm.way(3, &[], &[("highway", "path")]);
        osm.relation(
            1,
            &[
                (MemberKind::Relation, 77, ""),
                (MemberKind::Node, -7, "via"),
                (MemberKind::Way, 9_000_000_000, "from"),
            ],
            &[],
        );
        for (dense, zlib) in [(true, false), (false, false), (true, true), (false, true)] {
            let layout = Layout {
                dense,
                block: 2,
                zlib,
            };
            assert_eq!(read_back(&osm.to_pbf_with(layout)), osm, "{layout:?}");
        }
    }

    #[test]
    fn a_zlib_blob_larger_than_one_stored_block_reads_back() {
        // 20,000 nodes in one block: about 100 kB, two stored blocks.
        let osm = fixture::grid(100);
        let layout = Layout {
            block: 20_000,
            zlib: true,
            ..Layout::default()
        };
        let bytes = osm.to_pbf_with(layout);
        assert!(bytes.len() > 2 * 0xffff);
        assert_eq!(read_back(&bytes), snapped(osm));
    }

    #[test]
    fn the_committed_fixture_is_what_the_generator_writes() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/osm/contract.osm.pbf"
        );
        let committed = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(
            committed == fixture::contract().to_pbf(),
            "fixtures/osm/contract.osm.pbf is stale: regenerate it (fixtures/osm/README.md)"
        );
    }

    #[test]
    fn the_grid_has_the_shape_its_tests_rely_on() {
        let osm = fixture::grid(60);
        assert_eq!(osm.nodes.len(), 60 * 60 + 2 * 60 * 59);
        // Every edge is covered exactly once.
        let edges: usize = osm.ways.iter().map(|w| (w.refs.len() - 1) / 2).sum();
        assert_eq!(edges, 2 * 60 * 59);
        assert!(osm.ways.len() > 2_500, "{}", osm.ways.len());
        // Most ways pass through a crossing they do not end at.
        let through = osm.ways.iter().filter(|w| w.refs.len() > 3).count();
        assert!(through * 10 > osm.ways.len() * 9);
    }
}
