//! Native Overture preflight. Budgeted executions build a fresh plan and
//! consume its opened inputs, never a caller-supplied list of byte ranges.
mod source;

use crate::{
    theme::{divisions, features, present_columns, transportation, Input},
    Envelope, Opts, Theme,
};
use relate_geo_child::Session;
use relate_geo_io::{
    geoparquet::DataPlan,
    remote::{budget::Budget, MULTIPASS_PROJECTED_BYTES},
};
use serde_json::{json, Value};
use source::Dataset;

fn err(e: std::io::Error) -> String {
    e.to_string()
}

fn check(name: &str, used: u64, limit: u64) -> Result<(), String> {
    if limit != 0 && used > limit {
        return Err(format!("{name} {limit} exceeded by planned use {used}"));
    }
    Ok(())
}

struct Plan {
    budget: Budget,
    max_transfer: u64,
    max_decoded: u64,
    multipass: bool,
    files: Vec<Value>,
    file_bytes: usize,
    uploaded: u64,
    projected: u64,
    transfer: u64,
    uncompressed: u64,
    rows: Option<u64>,
}

impl Plan {
    fn new(args: &Envelope, opts: &Opts) -> Result<Self, String> {
        if args.upload.max_transfer_bytes < 0
            || args.upload.max_decoded_bytes < 0
            || args.upload.max_features < 0
        {
            return Err(
                "expected nonnegative --max-transfer-bytes, --max-decoded-bytes and --max-features"
                    .into(),
            );
        }
        let max_transfer = args.upload.max_transfer_bytes as u64;
        Ok(Self {
            budget: Budget::new(args.upload.transfer_limit()),
            max_transfer,
            max_decoded: args.upload.max_decoded_bytes as u64,
            multipass: matches!(opts.theme, Theme::Divisions | Theme::Transportation),
            files: Vec::new(),
            file_bytes: 0,
            uploaded: 0,
            projected: 0,
            transfer: 0,
            uncompressed: 0,
            rows: Some(0),
        })
    }

    fn local(&mut self, bytes: u64) -> Result<(), String> {
        self.uploaded = self.uploaded.saturating_add(bytes);
        check("--max-transfer-bytes", self.uploaded, self.max_transfer)?;
        check("--max-decoded-bytes", self.uploaded, self.max_decoded)
    }

    fn whole(&mut self, bytes: u64) -> Result<(), String> {
        self.rows = None;
        self.uncompressed = self.uncompressed.saturating_add(bytes);
        check("--max-decoded-bytes", self.uncompressed, self.max_decoded)
    }

    fn charge(&mut self, data: &DataPlan, transfer: u64) -> Result<(), String> {
        self.projected = self.projected.saturating_add(data.bytes());
        self.transfer = self.transfer.saturating_add(transfer);
        self.uncompressed = self.uncompressed.saturating_add(data.uncompressed_bytes);
        self.rows = self.rows.map(|v| v.saturating_add(data.rows));
        if self.multipass {
            check(
                "combined multi-pass projected byte limit",
                self.projected,
                MULTIPASS_PROJECTED_BYTES,
            )?;
        }
        check("--max-decoded-bytes", self.uncompressed, self.max_decoded)?;
        // Data from the transportation scan is included in transfer, so
        // count only metadata separately. Cache hits can reduce actual use.
        let bytes = self.budget.metadata_bytes().saturating_add(self.transfer);
        check("--max-transfer-bytes", bytes, self.max_transfer)
    }

    fn add_file(&mut self, file: Value) -> Result<(), String> {
        self.file_bytes += file.to_string().len() + 1;
        if self.file_bytes > 768 * 1024 {
            return Err("file report exceeds 768 KiB, narrow the source".into());
        }
        self.files.push(file);
        Ok(())
    }

    fn report(&self, opts: &Opts) -> Value {
        let mut report = self.budget.report();
        report["files"] = json!(self.files);
        report["release"] = json!(opts.selection.release);
        report["uploadBytes"] = json!(self.uploaded);
        report["projectedBytes"] = json!(self.projected);
        report["transferBytes"] = json!(self.transfer);
        report["uncompressedBytes"] = json!(self.uncompressed);
        report["rowUpperBound"] = json!(self.rows);
        let mut unknown = vec!["peakHeapBytes", "graphRows", "encodedRowBytes"];
        if self.rows.is_none() {
            unknown.push("rowUpperBound");
        }
        report["unknown"] = json!(unknown);
        report
    }
}

type Outcome = Result<Option<(String, Vec<String>)>, String>;

fn features(session: &mut impl Session, opts: &Opts, plan: &mut Plan, inspect: bool) -> Outcome {
    let mut inputs = Vec::new();
    for kind in features::kinds(opts) {
        let mut data = Dataset::inspect(plan, &kind.path(opts)?, opts.bbox)?;
        data.project(plan, kind.projection_for(&data.schema, opts))?;
        inputs.push((kind, data));
    }
    if inspect {
        return Ok(None);
    }
    let mut layers = Vec::new();
    for (kind, mut data) in inputs {
        data.fetch()?;
        let (source, schema) = data.open(opts.bbox, None)?;
        layers.push(features::Layer {
            kind,
            source,
            schema,
            label: data.label(),
        });
    }
    features::run_sources(session, opts, layers).map(Some)
}

fn divisions(session: &mut impl Session, opts: &Opts, plan: &mut Plan, inspect: bool) -> Outcome {
    let base = opts.path.as_deref().ok_or("expected a divisions path")?;
    let (mut areas, mut points) = match divisions::typed_inputs(base) {
        Some(paths) => {
            let mut open = |path| Dataset::inspect(plan, path, opts.bbox);
            (
                paths.areas.as_deref().map(&mut open).transpose()?,
                paths.divisions.as_deref().map(open).transpose()?,
            )
        }
        None => {
            let data = Dataset::inspect(plan, base, opts.bbox)?;
            if divisions::classify(base, &data.schema)?.areas.is_some() {
                (Some(data), None)
            } else {
                (None, Some(data))
            }
        }
    };
    for (data, columns) in [
        (areas.as_mut(), divisions::area_columns(opts)),
        (points.as_mut(), divisions::division_columns(opts)),
    ] {
        if let Some(data) = data {
            data.project(plan, columns.map(|c| present_columns(&data.schema, c)))?;
        }
    }
    if inspect {
        return Ok(None);
    }
    for data in areas.iter().chain(points.iter()) {
        data.fetch()?;
    }
    divisions::run_inputs(
        session,
        opts,
        areas.as_mut().map(|a| a as &mut dyn Input),
        points.as_mut().map(|p| p as &mut dyn Input),
        &base.to_string_lossy(),
    )
    .map(Some)
}

fn network(session: &mut impl Session, opts: &Opts, plan: &mut Plan, inspect: bool) -> Outcome {
    let (path, connectors) = transportation::locate(opts)?;
    let mut segments = Dataset::inspect(plan, &path, opts.bbox)?;
    segments.project(
        plan,
        Some(present_columns(
            &segments.schema,
            &transportation::segment_columns(opts),
        )),
    )?;
    // The selected segments may reach beyond the caller's clip. Only a
    // scan of their geometry and connector references gives the second box.
    if opts.bbox.is_some() || opts.limit.is_some() || opts.offset > 0 {
        segments.fetch()?;
    }
    let needed = transportation::scan(opts, &mut segments)?;
    let mut junctions = if needed
        .as_ref()
        .is_some_and(transportation::Needed::is_empty)
    {
        None
    } else {
        let clip = needed.as_ref().and_then(transportation::Needed::clip);
        let mut data = Dataset::inspect(plan, &connectors, clip)?;
        data.project(
            plan,
            Some(present_columns(
                &data.schema,
                transportation::CONNECTOR_COLUMNS,
            )),
        )?;
        Some(data)
    };
    if inspect {
        return Ok(None);
    }
    segments.fetch()?;
    let loaded = match junctions.as_mut() {
        Some(data) => {
            data.fetch()?;
            transportation::load_connectors(data, needed)?
        }
        None => transportation::Connectors::default(),
    };
    let label = connectors.to_string_lossy();
    let statements = transportation::begin(
        session,
        opts,
        &segments.label(),
        label.split('?').next().unwrap_or_default(),
    )?;
    transportation::write(session, opts, &statements, &mut segments, loaded).map(Some)
}

pub fn run(session: &mut impl Session, mut args: Envelope) -> Result<(), String> {
    session.run().read_only = args.upload.plan;
    let mut opts = args.opts()?;
    let mut plan = Plan::new(&args, &opts)?;
    let mut execute = || {
        if args.release.trim() == "latest" {
            args.release = plan.budget.latest().map_err(err)?;
            opts = args.opts()?;
        }
        if let Some(path) = opts.path.as_ref().or(opts.segments.as_ref()) {
            session.run().source = path
                .to_string_lossy()
                .split('?')
                .next()
                .unwrap_or_default()
                .to_string();
        }
        session.run().window = args.window_label();
        session.run().detail("theme", opts.theme.name());
        if let Some(release) = &opts.selection.release {
            session.run().detail("release", release.clone());
        }
        match opts.theme {
            Theme::Transportation => network(session, &opts, &mut plan, args.upload.plan),
            Theme::Divisions => divisions(session, &opts, &mut plan, args.upload.plan),
            _ => features(session, &opts, &mut plan, args.upload.plan),
        }
    };
    let result = execute().map_err(|e| {
        format!(
        "{e} (network bytes fetched {}, rows committed {}). Try a smaller area or fewer layers.",
        plan.budget.network_bytes(), session.run_ref().rows_sent())
    })?;
    let report = plan.report(&opts);
    let (headline, starters) = match result {
        Some(done) => {
            session.run().detail("execution", report);
            done
        }
        None => {
            let headline = if args.json {
                format!("{} files planned", plan.files.len())
            } else {
                report.to_string()
            };
            session.run().detail("plan", report);
            (headline, vec![])
        }
    };
    session.finish(&headline, &starters).map_err(String::from)
}
