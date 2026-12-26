//! The several-pass Overture themes in the browser: `transportation`
//! (connectors and segments as the street network) and `divisions`
//! (divisions, their areas, the `PART_OF` hierarchy).
//!
//! The passes are `overture-to-graph`'s own: junction detection, the cut
//! of a segment at its connectors, the arcs per direction, the choice of
//! a division's area and the hierarchy are the package's code, called
//! here exactly as its CLI entry point calls it. What differs is where a
//! pass's bytes come from. `fetch` is async and a pass is not, so each
//! input is fetched *before* the pass that reads it:
//!
//! 1. a `type=…` directory's footers are read and the part files the
//!    area touches are kept ([`Directory`]), their byte ranges charged
//!    to the run's read bound ([`MAX_READ_BYTES`]);
//! 2. those ranges are fetched;
//! 3. the package's pass runs over them through [`Remote`], its
//!    [`Input`].
//!
//! Transportation needs that twice: which connectors to fetch is known
//! only once the segments have been scanned.

use crate::remote::{Budget, Directory, PolygonClip, Traffic, MAX_READ_BYTES};
use crate::session::WebSession;
use crate::{js_err, run_import};
use geo::Rect;
use overture_to_graph::theme::{self, divisions, present_columns, transportation, Input};
use overture_to_graph::{Opts, Theme};
use relate_geo_child::Session;
use relate_geo_io::{FeatureSource, Schema};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// One `type=…` directory of a release as a theme's [`Input`]: every
/// `open` is a new source over the ranges already fetched for the
/// directory's clip, narrowed to the drawn polygon when there is one.
pub(crate) struct Remote {
    label: String,
    dir: Directory,
    polygon: Option<geo::Geometry<f64>>,
    /// The features the polygon dropped from the last source opened.
    outside: Option<Arc<AtomicU64>>,
}

impl Remote {
    pub(crate) fn new(label: String, dir: Directory, polygon: Option<geo::Geometry<f64>>) -> Self {
        Self {
            label,
            dir,
            polygon,
            outside: None,
        }
    }

    /// The features of the last pass that the polygon's exact test
    /// dropped (the bbox clip had let them through).
    fn outside_polygon(&self) -> u64 {
        self.outside
            .as_ref()
            .map_or(0, |n| n.load(Ordering::Relaxed))
    }
}

impl Input for Remote {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn open(
        &mut self,
        clip: Option<Rect<f64>>,
        columns: Option<Vec<String>>,
    ) -> Result<(Box<dyn FeatureSource>, Schema), String> {
        let schema = self.dir.schema().clone();
        theme::check_wgs84(&schema, &self.label)?;
        let parts: Box<dyn FeatureSource> = Box::new(self.dir.parts(clip, columns));
        let source = match &self.polygon {
            None => parts,
            Some(polygon) => {
                let clipped = PolygonClip::new(parts, polygon.clone());
                self.outside = Some(clipped.dropped_handle());
                Box::new(clipped)
            }
        };
        Ok((source, schema))
    }
}

/// Open one directory of the release for `clip`: list it, read its
/// footers, keep the parts the clip touches (charged to `budget`), and
/// fetch their ranges. `path` is the directory as the CLI names it (an
/// `s3://` prefix), and is the input's label.
async fn fetched(
    path: &Path,
    clip: Option<Rect<f64>>,
    project: impl Fn(&Schema) -> Option<Vec<String>>,
    budget: &mut Budget,
    what: &str,
    polygon: Option<geo::Geometry<f64>>,
    traffic: Arc<Traffic>,
) -> Result<Remote, String> {
    let label = path.display().to_string();
    let urls = crate::stac::urls(&label, clip, &traffic).await?;
    let dir = Directory::open(urls, clip, project, budget, what, traffic.clone()).await?;
    theme::check_wgs84(dir.schema(), &label)?;
    if !matches!(what, "segments" | "division areas") {
        traffic.checkpoint()?;
    }
    if what != "division areas" || !traffic.tell("planning", Value::Null)?.is_truthy() {
        dir.fetch().await?;
    }
    Ok(Remote::new(label, dir, polygon))
}

/// What every run of these themes records before its first pass: the
/// window, the release, the theme (the package's `import` does the same).
fn start(
    db: JsValue,
    args: Value,
    opts: &Opts,
    window: String,
    release: &str,
) -> Result<WebSession, JsError> {
    let mut session = WebSession::new(db, "overture-to-graph", args).map_err(js_err)?;
    session.run().window = window;
    if !release.is_empty() {
        session.run().detail("release", release);
    }
    session.run().detail("theme", opts.theme.name());
    Ok(session)
}

/// Import the transportation theme of a release for `opts.bbox`.
///
/// The segments' ranges are fetched for the box, with the columns an arc
/// is built from; the package's first pass over them names the
/// connectors the run needs and the box they lie in; the connectors'
/// ranges are fetched for that box; then the package reads its table and
/// writes the network.
pub(crate) async fn transportation(
    db: JsValue,
    args: Value,
    opts: &Opts,
    window: String,
    release: &str,
    polygon: Option<geo::Geometry<f64>>,
    traffic: Arc<Traffic>,
) -> Result<String, JsError> {
    let (segments_path, connectors_path) = transportation::locate(opts).map_err(js_err)?;
    let mut budget = Budget::bounded(Theme::Transportation.name(), MAX_READ_BYTES);
    let mut segments = fetched(
        &segments_path,
        opts.bbox,
        |schema| {
            Some(present_columns(
                schema,
                &transportation::segment_columns(opts),
            ))
        },
        &mut budget,
        "segments",
        polygon,
        traffic,
    )
    .await
    .map_err(js_err)?;

    let needed = transportation::scan(opts, &mut segments).map_err(js_err)?;
    let clip = needed.as_ref().and_then(transportation::Needed::clip);
    let connectors_label = connectors_path.display().to_string();
    let mut connectors = match clip {
        // No segment in the area: there is no connector to read either.
        None => Remote::new(
            connectors_label,
            Directory::empty(Arc::new(Traffic::default())),
            None,
        ),
        Some(clip) => fetched(
            &connectors_path,
            Some(clip),
            |schema| Some(present_columns(schema, transportation::CONNECTOR_COLUMNS)),
            &mut budget,
            "connectors",
            None,
            Arc::new(Traffic::for_db(&db)),
        )
        .await
        .map_err(js_err)?,
    };

    Traffic::for_db(&db).checkpoint().map_err(js_err)?;
    let mut session = start(db, args, opts, window, release)?;
    let planned = budget.planned();
    run_import(&mut session, |s| {
        let (headline, starters) =
            write_network(s, opts, &mut segments, &mut connectors, needed, planned)?;
        s.finish(&headline, &starters).map_err(|e| e.to_string())
    })
}

/// The transportation run once both inputs are fetched: the package's
/// `begin`, its connector table and its segment pass, in the order its
/// own `run` calls them, then what this surface adds to the record.
fn write_network<S: Session>(
    session: &mut S,
    opts: &Opts,
    segments: &mut Remote,
    connectors: &mut Remote,
    needed: Option<transportation::Needed>,
    planned: u64,
) -> Result<(String, Vec<String>), String> {
    let statements = transportation::begin(session, opts, &segments.label(), &connectors.label())?;
    let table = transportation::load_connectors(connectors, needed)?;
    let done = transportation::write(session, opts, &statements, segments, table)?;
    session.run().detail("plannedReadBytes", planned);
    if segments.polygon.is_some() {
        session
            .run()
            .detail("outsidePolygon", segments.outside_polygon());
    }
    Ok(done)
}

/// Import the divisions theme of a release for `opts.bbox`: the areas'
/// and the divisions' ranges are fetched for the box, then the package
/// runs its five passes over them.
pub(crate) async fn divisions(
    db: JsValue,
    args: Value,
    opts: &Opts,
    window: String,
    release: &str,
    polygon: Option<geo::Geometry<f64>>,
    traffic: Arc<Traffic>,
) -> Result<String, JsError> {
    let base = opts
        .path
        .as_deref()
        .ok_or_else(|| JsError::new("the divisions theme needs a release"))?;
    let mut budget = Budget::bounded(Theme::Divisions.name(), MAX_READ_BYTES);
    let (mut areas, mut rows) = if relate_geo_io::remote::is_parquet_name(
        relate_geo_io::remote::base_name(&base.to_string_lossy()),
    ) {
        // An object is classified by its schema. Read the footer and
        // selected rows only once even when there is no type directory.
        let input = fetched(
            base,
            opts.bbox,
            |schema| {
                let wanted = if schema.has_column("division_id") == Some(true) {
                    divisions::area_columns(opts)
                } else {
                    divisions::division_columns(opts)
                };
                wanted.map(|w| present_columns(schema, w))
            },
            &mut budget,
            "divisions",
            polygon,
            traffic,
        )
        .await
        .map_err(js_err)?;
        let found = divisions::classify(base, input.dir.schema()).map_err(js_err)?;
        if found.areas.is_some() {
            (Some(input), None)
        } else {
            (None, Some(input))
        }
    } else {
        let found = divisions::inputs(base).map_err(js_err)?;
        let columns = |wanted: Option<&'static [&'static str]>| {
            move |schema: &Schema| wanted.map(|w| present_columns(schema, w))
        };
        let areas = match &found.areas {
            None => None,
            Some(path) => Some(
                fetched(
                    path,
                    opts.bbox,
                    columns(divisions::area_columns(opts)),
                    &mut budget,
                    "division areas",
                    polygon.clone(),
                    traffic,
                )
                .await
                .map_err(js_err)?,
            ),
        };
        let rows = match &found.divisions {
            None => None,
            Some(path) => Some(
                fetched(
                    path,
                    opts.bbox,
                    columns(divisions::division_columns(opts)),
                    &mut budget,
                    "divisions",
                    polygon.clone(),
                    Arc::new(Traffic::for_db(&db)),
                )
                .await
                .map_err(js_err)?,
            ),
        };

        (areas, rows)
    };
    Traffic::for_db(&db).checkpoint().map_err(js_err)?;
    let mut session = start(db, args, opts, window, release)?;
    let planned = budget.planned();
    let source = base.display().to_string();
    run_import(&mut session, |s| {
        let (headline, starters) =
            write_hierarchy(s, opts, areas.as_mut(), rows.as_mut(), &source, planned)?;
        s.finish(&headline, &starters).map_err(|e| e.to_string())
    })
}

/// The divisions run once its inputs are fetched: the package's passes,
/// then what this surface adds to the record.
fn write_hierarchy<S: Session>(
    session: &mut S,
    opts: &Opts,
    mut areas: Option<&mut Remote>,
    mut rows: Option<&mut Remote>,
    source: &str,
    planned: u64,
) -> Result<(String, Vec<String>), String> {
    let done = divisions::run_inputs(
        session,
        opts,
        areas.as_deref_mut().map(|a| a as &mut dyn Input),
        rows.as_deref_mut().map(|d| d as &mut dyn Input),
        source,
    )?;
    session.run().detail("plannedReadBytes", planned);
    let clipped = [&areas, &rows]
        .into_iter()
        .flatten()
        .any(|input| input.polygon.is_some());
    if clipped {
        let outside =
            areas.map_or(0, |a| a.outside_polygon()) + rows.map_or(0, |d| d.outside_polygon());
        session.run().detail("outsidePolygon", outside);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo_child::run::{Counts, Run, Status};
    use relate_geo_child::{SessionError, WriteReport, WriteStatus};
    use serde_json::json;
    use std::path::PathBuf;

    /// A session that keeps what it was asked to write, phase by phase.
    struct Recorder {
        run: Run,
        ddl: Vec<String>,
        /// `(phase, statement, rows)` per write, in order.
        writes: Vec<(String, String, Vec<Value>)>,
    }

    impl Recorder {
        fn new() -> Self {
            Self {
                run: Run::new_at("overture-to-graph", "0", "test", json!({}), 0, 0),
                ddl: Vec::new(),
                writes: Vec::new(),
            }
        }

        /// The rows of one phase, over all its writes.
        fn rows(&self, phase: &str) -> Vec<&Value> {
            self.writes
                .iter()
                .filter(|(p, _, _)| p == phase)
                .flat_map(|(_, _, rows)| rows)
                .collect()
        }

        /// The run's details, without what only one surface records.
        fn details(&self) -> Value {
            let mut details = self.run.summary(Status::Complete, None, "").details;
            details.remove("reader");
            details.remove("readersByType");
            details.remove("plannedReadBytes");
            Value::Object(details)
        }
    }

    impl Session for Recorder {
        fn run(&mut self) -> &mut Run {
            &mut self.run
        }

        fn run_ref(&self) -> &Run {
            &self.run
        }

        fn ensure_schema(&mut self, ddl: &[String]) -> Result<(), SessionError> {
            self.ddl.extend(ddl.iter().cloned());
            Ok(())
        }

        fn write(
            &mut self,
            phase: &str,
            statement: &str,
            rows: impl Iterator<Item = Value>,
        ) -> Result<WriteReport, SessionError> {
            let rows: Vec<Value> = rows.collect();
            let counts = Counts::default();
            self.run.record(phase, rows.len() as u64, &counts);
            let report = WriteReport {
                rows_sent: rows.len() as u64,
                counts,
                status: WriteStatus::Done,
            };
            self.writes.push((phase.into(), statement.into(), rows));
            Ok(report)
        }

        fn read(&mut self, _: &str, _: Value) -> Result<Value, SessionError> {
            Ok(json!({"rows": []}))
        }

        fn read_page(
            &mut self,
            _: &str,
            _: i64,
            _: usize,
        ) -> Result<(Vec<Value>, Option<i64>), SessionError> {
            Ok((Vec::new(), None))
        }

        fn exec(&mut self, _: &str, _: &str, _: Value) -> Result<Counts, SessionError> {
            Ok(Counts::default())
        }

        fn continue_from(&mut self, _: &str, next: i64) {
            self.run.next_offset = Some(next);
        }

        fn finish(&mut self, _: &str, _: &[String]) -> Result<(), SessionError> {
            Ok(())
        }
    }

    fn fixtures(theme: &str) -> PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/overture")
            .join(theme)
    }

    /// The part files of a directory, as a listing would give them.
    fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "parquet"))
            .collect();
        names.sort();
        names
            .into_iter()
            .map(|p| {
                (
                    p.file_name().unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&p).unwrap(),
                )
            })
            .collect()
    }

    /// A directory as the browser holds it after its fetch phase: the
    /// footers, and the ranges planned for `clip` and `wanted` — nothing
    /// else of the files.
    fn fetched_from_disk(
        dir: &Path,
        clip: Option<Rect<f64>>,
        wanted: Option<&'static [&'static str]>,
        budget: &mut Budget,
        polygon: Option<geo::Geometry<f64>>,
    ) -> Remote {
        let directory = Directory::from_files(
            &files(dir),
            clip,
            |schema| wanted.map(|w| present_columns(schema, w)),
            budget,
            "rows",
        )
        .unwrap();
        Remote::new(dir.display().to_string(), directory, polygon)
    }

    fn opts(theme: Theme, bbox: &str) -> Opts {
        Opts {
            theme,
            path: Some(fixtures(theme.name())),
            segments: None,
            connectors: None,
            bbox: Some(relate_geo_io::Window::parse_bbox(bbox).unwrap()),
            offset: 0,
            limit: None,
            raw_props: false,
            subtypes: vec!["road".into()],
            selection: Default::default(),
            intervals: false,
            audit_limit: 0,
            segment_nodes: false,
            simplify_m: 0.0,
            max_vertices: 0,
        }
    }

    /// The street network over fetched ranges, as the bridge runs it.
    fn network(
        opts: &Opts,
        polygon: Option<geo::Geometry<f64>>,
    ) -> (Recorder, String, Remote, Remote) {
        let (segments_path, connectors_path) = transportation::locate(opts).unwrap();
        let mut budget = Budget::bounded("transportation", MAX_READ_BYTES);
        let mut segments = fetched_from_disk(
            &segments_path,
            opts.bbox,
            Some(&transportation::segment_columns(opts)),
            &mut budget,
            polygon,
        );
        let needed = transportation::scan(opts, &mut segments).unwrap();
        let mut connectors = match needed.as_ref().and_then(transportation::Needed::clip) {
            None => Remote::new(
                connectors_path.display().to_string(),
                Directory::empty(Arc::new(Traffic::default())),
                None,
            ),
            Some(clip) => fetched_from_disk(
                &connectors_path,
                Some(clip),
                Some(transportation::CONNECTOR_COLUMNS),
                &mut budget,
                None,
            ),
        };
        let mut session = Recorder::new();
        let (headline, _) = write_network(
            &mut session,
            opts,
            &mut segments,
            &mut connectors,
            needed,
            budget.planned(),
        )
        .unwrap();
        (session, headline, segments, connectors)
    }

    /// The block's south side, as the package's own end-to-end test
    /// draws it: three streets, and four connectors of which two lie
    /// outside the box.
    const SOUTH_SIDE: &str = "-122.6805,45.5185,-122.6775,45.5195";
    /// The fixture town.
    const TOWN: &str = "-122.69,45.51,-122.67,45.53";

    /// Match every parameter row and statement sent by the CLI using
    /// the *same* named uploads a browser can supply. Include pass-specific
    /// projections, multi-part data, raw properties and a resumed window.
    #[test]
    fn local_uploads_match_native_writes_across_all_overture_themes() {
        for (theme, relative, flags) in [
            (
                "base",
                "regional/base",
                json!({"type":["water","infrastructure"],"offset":1,"max-rows":1}),
            ),
            (
                "base",
                "regional/base",
                json!({"type":["infrastructure","land_cover","land","land_use","water"]}),
            ),
            (
                "buildings",
                "regional/buildings",
                json!({"type":["building_part","building"],"provenance":true}),
            ),
            (
                "places",
                "regional/places",
                json!({"field":["names.primary","taxonomy.primary","operating_status"],"provenance":true}),
            ),
            (
                "transportation",
                "regional/transportation",
                json!({"intervals":true}),
            ),
            (
                "places",
                "places",
                json!({"raw-props": true, "offset": 3, "max-rows": 4}),
            ),
            (
                "buildings",
                "buildings.parquet",
                json!({"raw-props": true, "simplify-m": 2}),
            ),
            (
                "divisions",
                "divisions",
                json!({"raw-props": true, "bbox": TOWN}),
            ),
            (
                "transportation",
                "transportation",
                json!({"segment-nodes": true, "subtypes": "road,rail"}),
            ),
            (
                "transportation",
                "transportation",
                json!({"bbox": SOUTH_SIDE, "max-rows": 2}),
            ),
        ] {
            let base = fixtures(relative);
            let mut args = flags;
            args["theme"] = json!(theme);
            args["PATH_OR_URL"] = json!(base);
            let envelope: overture_to_graph::Envelope = serde_json::from_value(args).unwrap();
            let opts = envelope.opts().unwrap();
            let files = relate_geo_io::resolve_paths(&base)
                .unwrap()
                .into_iter()
                .map(|path| {
                    let bytes = std::fs::read(&path).unwrap();
                    (path, bytes)
                })
                .collect();
            let (mut cli, mut web) = (Recorder::new(), Recorder::new());
            overture_to_graph::import(&mut cli, envelope).unwrap();
            crate::uploads::run_upload(&mut web, files, &opts).unwrap();
            assert_eq!(web.ddl, cli.ddl, "{theme}");
            assert_eq!(web.writes, cli.writes, "{theme}");
            assert_eq!(web.details(), cli.details(), "{theme}");
            assert_eq!(web.run.next_offset, cli.run.next_offset, "{theme}");
            assert_eq!(web.run.source, cli.run.source, "{theme}");
        }
    }

    /// The browser's transportation import is the package's: over the
    /// fetched ranges alone — the segments' for the box, the connectors'
    /// for the box the segments lie in — it writes the rows the CLI
    /// writes from the files, statement for statement.
    #[test]
    fn the_browser_network_is_the_one_the_cli_writes() {
        let opts = opts(Theme::Transportation, SOUTH_SIDE);
        let mut cli = Recorder::new();
        let (cli_headline, _) = transportation::run(&mut cli, &opts).unwrap();
        let (web, web_headline, _, connectors) = network(&opts, None);

        assert_eq!(web.writes, cli.writes);
        assert_eq!(web.ddl, cli.ddl);
        assert_eq!(web_headline, cli_headline);
        assert_eq!(web.details(), cli.details());
        assert_eq!(web.run.source, cli.run.source);

        // And it is a network: junctions (two of them outside the box,
        // where an arc ends), and an arc for each direction of travel.
        let junctions: Vec<&str> = web
            .rows("junctions")
            .iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(junctions.len(), 4, "{junctions:?}");
        let arcs = web.rows("segments");
        assert_eq!(arcs.len(), 6);
        for arc in &arcs {
            let key = arc["key"].as_str().unwrap();
            assert!(key.ends_with("/f") || key.ends_with("/r"), "{key}");
            assert!(arc["props"]["lengthM"].as_f64().unwrap() > 0.0, "{arc}");
            assert!(junctions.contains(&arc["from"].as_str().unwrap()), "{arc}");
            assert!(junctions.contains(&arc["to"].as_str().unwrap()), "{arc}");
        }
        assert_eq!(connectors.dir.kept_and_pruned(), (1, 0));
    }

    /// A window of segments is the package's window: the same rows, and
    /// the same place to resume.
    #[test]
    fn a_window_of_segments_resumes_where_the_cli_does() {
        let mut opts = opts(Theme::Transportation, TOWN);
        opts.limit = Some(4);
        opts.offset = 2;
        opts.segment_nodes = true;
        let mut cli = Recorder::new();
        transportation::run(&mut cli, &opts).unwrap();
        let (web, _, _, _) = network(&opts, None);
        assert!(!web.rows("segments").is_empty());
        assert_eq!(web.rows("segment-nodes").len(), 4);
        assert_eq!(web.writes, cli.writes);
        assert_eq!(web.run.next_offset, cli.run.next_offset);
        assert_eq!(web.run.next_offset, Some(6));
    }

    /// A drawn polygon narrows the box: segments outside it are dropped
    /// and counted — and an area no segment crosses reads no connector
    /// file at all, and writes nothing.
    #[test]
    fn a_polygon_clips_the_segments_and_an_empty_area_reads_no_connectors() {
        let opts = opts(Theme::Transportation, SOUTH_SIDE);
        let all = relate_geo::wkt_io::parse(
            "POLYGON((-122.69 45.51,-122.67 45.51,-122.67 45.53,-122.69 45.53,-122.69 45.51))",
        )
        .unwrap();
        let (inside, _, _, _) = network(&opts, Some(all));
        assert_eq!(inside.rows("segments").len(), 6);
        assert_eq!(inside.details()["outsidePolygon"], 0);

        // A corner of the box the streets do not reach.
        let corner = relate_geo::wkt_io::parse(
            "POLYGON((-122.68049 45.51851,-122.68048 45.51851,-122.68048 45.51852,\
             -122.68049 45.51852,-122.68049 45.51851))",
        )
        .unwrap();
        let (none, headline, _, connectors) = network(&opts, Some(corner));
        assert!(none.writes.iter().all(|(_, _, rows)| rows.is_empty()));
        assert_eq!(none.details()["outsidePolygon"], 3);
        assert_eq!(none.details()["segmentsWritten"], 0);
        assert_eq!(connectors.dir.kept_and_pruned(), (0, 0));
        assert!(headline.starts_with("merged 0 junctions"), "{headline}");
    }

    /// The browser's divisions import is the package's five passes: over
    /// the fetched ranges of the two directories it writes the areas,
    /// the divisions, the stubs and the `PART_OF` rows the CLI writes.
    #[test]
    fn the_browser_hierarchy_is_the_one_the_cli_writes() {
        let opts = opts(Theme::Divisions, TOWN);
        let mut cli = Recorder::new();
        let (cli_headline, _) = divisions::run(&mut cli, &opts).unwrap();

        let base = opts.path.clone().unwrap();
        let found = divisions::inputs(&base).unwrap();
        let mut budget = Budget::bounded("divisions", MAX_READ_BYTES);
        let mut areas = fetched_from_disk(
            &found.areas.unwrap(),
            opts.bbox,
            divisions::area_columns(&opts),
            &mut budget,
            None,
        );
        let mut rows = fetched_from_disk(
            &found.divisions.unwrap(),
            opts.bbox,
            divisions::division_columns(&opts),
            &mut budget,
            None,
        );
        let mut web = Recorder::new();
        let (web_headline, _) = write_hierarchy(
            &mut web,
            &opts,
            Some(&mut areas),
            Some(&mut rows),
            &base.display().to_string(),
            budget.planned(),
        )
        .unwrap();

        assert_eq!(web.writes, cli.writes);
        assert_eq!(web_headline, cli_headline);
        assert_eq!(web.details(), cli.details());
        assert_eq!(web.rows("areas").len(), 4);
        assert_eq!(web.rows("divisions").len(), 2);
        assert!(!web.rows("part-of").is_empty());
        assert!(budget.planned() > 0);
    }

    /// A pass that asks for more than was fetched is a miss the reader
    /// names — never a silent short read.
    #[test]
    fn a_pass_beyond_the_fetched_ranges_fails_by_name() {
        let opts = opts(Theme::Divisions, TOWN);
        let found = divisions::inputs(&opts.path.clone().unwrap()).unwrap();
        let mut budget = Budget::unbounded();
        // Fetched for the scan's two columns only; the writing pass
        // reads more.
        let mut areas = fetched_from_disk(
            &found.areas.unwrap(),
            opts.bbox,
            Some(&["division_id", "is_land"]),
            &mut budget,
            None,
        );
        let mut session = Recorder::new();
        let e = write_hierarchy(&mut session, &opts, Some(&mut areas), None, "divisions", 0)
            .unwrap_err();
        assert!(e.contains("not fetched"), "{e}");
    }
}
