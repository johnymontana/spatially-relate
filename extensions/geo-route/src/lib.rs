//! `geo-route`: read a street network from the store, route in the
//! child's memory with `relate_geo::network`, and write the answers back
//! as graph structure (`docs/conventions.md`, "Network" and "Routing
//! results"). `--mode transit` answers earliest-arrival questions from a
//! stored timetable instead.
//!
//! Rules this package exists to keep (each was a silent wrong answer
//! once):
//!
//! - **The profile and the weight decide the network.** Only arcs the
//!   profile may use are loaded; `--weight time` is seconds from the
//!   shared speed table; a weight property no arc carries is an error,
//!   never an empty network.
//! - **Labels are flags.** Every statement takes `--node-label` and
//!   `--edge-type`; nothing assumes `Junction`.
//! - **Results say how they were computed and replace their
//!   predecessors.** Every result carries `cost`, `unit`, `profile` and
//!   `weight`; keys are built from what identifies the question, and a
//!   re-run deletes what it supersedes.
//! - **Costs run in the direction of the relationship written.**
//! - **Counts are the host's.**

#![deny(unused_must_use)]

pub mod access;
pub mod diagnostics;
pub mod isochrone;
pub mod load;
pub mod pairs;
pub mod places;
pub mod requests;
pub mod transit;
pub mod turns;

use geo::Coord;
use relate_geo::model::{Feature, StoredGeometry};
use relate_geo::network::{Components, Network, Snapper};
use relate_geo::profile::Profile;
use relate_geo::{Georeference, Space};
use relate_geo_child::run::now_ms;
use relate_geo_child::{check_fragment, ident, statements, Session};
use relate_geo_io::geojson_writer::{Framing, GeoJsonWriter};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The request envelope (flag names verbatim, kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub request: String,
    #[serde(default)]
    pub network_revision: String,
    #[serde(default)]
    pub turns: bool,
    #[serde(default)]
    pub turn_penalties: String,
    #[serde(default)]
    pub coverage: String,
    #[serde(default)]
    pub service_date: String,
    #[serde(default = "d_edge")]
    pub edge_type: String,
    #[serde(default = "d_node")]
    pub node_label: String,
    #[serde(default = "d_profile")]
    pub profile: String,
    #[serde(default = "d_weight")]
    pub weight: String,
    /// One constant speed in metres per second for `--weight time`, in
    /// place of the profile's speeds (a robot, a cart).
    #[serde(default)]
    pub speed_mps: String,
    #[serde(default = "d_snap_mode")]
    pub snap_mode: String,
    #[serde(default)]
    pub prorate_custom: bool,
    #[serde(default)]
    pub pairs: String,
    #[serde(default)]
    pub steps: bool,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub origins_from: String,
    #[serde(default)]
    pub origins_where: String,
    #[serde(default)]
    pub origins_limit: i64,
    /// Start at the origin feature with this node id (a previous run's
    /// `nextOffset`).
    #[serde(default)]
    pub origins_cursor: i64,
    #[serde(default)]
    pub bands: Vec<String>,
    #[serde(default)]
    pub reachable: bool,
    #[serde(default)]
    pub snap_label: String,
    #[serde(default)]
    pub facility_label: String,
    /// 0 = the mode's default (matrix 5, nearest-facility 1).
    #[serde(default)]
    pub k: i64,
    #[serde(default = "d_max_snap")]
    pub max_snap_m: i64,
    #[serde(default)]
    pub any_component: bool,
    #[serde(default)]
    pub from_stop: String,
    #[serde(default)]
    pub to_stop: String,
    #[serde(default)]
    pub depart: String,
    #[serde(default)]
    pub no_write: bool,
    #[serde(default)]
    pub out: String,
    #[serde(default)]
    pub json: bool,
}

fn d_edge() -> String {
    "SEGMENT".into()
}
fn d_node() -> String {
    "Junction".into()
}
fn d_profile() -> String {
    "walk".into()
}
fn d_weight() -> String {
    "distance".into()
}
fn d_snap_mode() -> String {
    "junction".into()
}
fn d_max_snap() -> i64 {
    250
}

/// What an arc costs.
#[derive(Debug, Clone, PartialEq)]
pub enum Weight {
    /// Metres: the arc's `lengthM`.
    Distance,
    /// Seconds: `lengthM` at the profile's speed for the arc's class and
    /// posted limit.
    Time,
    /// A relationship property, in whatever unit it is in.
    Custom(String),
}

/// How a run costs the network: the profile filters the arcs and sets
/// the speeds, the weight picks the unit. Every result carries both.
#[derive(Debug, Clone, PartialEq)]
pub struct Costing {
    /// A constant speed (m/s) that replaces the profile's for time costs.
    pub speed_mps: Option<f64>,
    pub profile: Profile,
    pub weight: Weight,
}

impl Costing {
    pub fn parse(profile: &str, weight: &str) -> Result<Self, String> {
        let profile = profile
            .parse::<Profile>()
            .map_err(|e| format!("--profile: {e}"))?;
        let weight = match weight {
            // `lengthM` was the 0.1 default and means the same thing.
            "" | "distance" | "lengthM" => Weight::Distance,
            "time" => Weight::Time,
            other => {
                ident(other).map_err(|_| {
                    format!(
                        "--weight must be distance, time or the name of a numeric relationship \
                         property, got '{other}'"
                    )
                })?;
                Weight::Custom(other.to_string())
            }
        };
        Ok(Self {
            speed_mps: None,
            profile,
            weight,
        })
    }

    /// The `weight` value results carry.
    pub fn weight_name(&self) -> &str {
        match &self.weight {
            Weight::Distance => "distance",
            Weight::Time => "time",
            Weight::Custom(p) => p,
        }
    }

    /// The `unit` value results carry.
    pub fn unit(&self) -> &'static str {
        match self.weight {
            Weight::Distance => "m",
            Weight::Time => "s",
            Weight::Custom(_) => "custom",
        }
    }

    /// The cost of one arc, or `None` when the arc lacks what the weight
    /// needs (or it is not a positive number).
    pub fn arc_cost(
        &self,
        length_m: Option<f64>,
        class: &str,
        maxspeed_kph: Option<f64>,
        custom: Option<f64>,
    ) -> Option<f64> {
        let cost = match self.weight {
            Weight::Distance => length_m?,
            Weight::Time => match self.speed_mps {
                Some(speed) => length_m? / speed,
                None => self.profile.seconds(
                    length_m?,
                    relate_geo::profile::normalize_class(class),
                    maxspeed_kph,
                ),
            },
            Weight::Custom(_) => custom?,
        };
        (cost.is_finite() && cost > 0.0).then_some(cost)
    }

    /// The fewest metres one unit of cost can cover, for the A*
    /// heuristic: 1 for metres, the profile's top speed in m/s for
    /// seconds. `None` for a custom weight, which is searched with plain
    /// Dijkstra (nothing relates it to distance).
    pub fn metres_per_unit(&self) -> Option<f64> {
        match self.weight {
            Weight::Distance => Some(1.0),
            Weight::Time => Some(self.speed_mps.unwrap_or(self.profile.top_speed_kph() / 3.6)),
            Weight::Custom(_) => None,
        }
    }

    /// The properties every result carries: `cost`, `unit`, `profile`,
    /// `weight`, and the cost again under the name that matches its unit
    /// (`distanceM` or `costS`).
    pub fn props(&self, cost: f64) -> Map<String, Value> {
        let mut p = Map::new();
        p.insert("cost".into(), json!(cost));
        p.insert("unit".into(), json!(self.unit()));
        p.insert("profile".into(), json!(self.profile.as_str()));
        p.insert("weight".into(), json!(self.weight_name()));
        match self.weight {
            Weight::Distance => {
                p.insert("distanceM".into(), json!(cost));
            }
            Weight::Time => {
                p.insert("costS".into(), json!(cost));
            }
            Weight::Custom(_) => {}
        }
        p
    }

    /// `"<profile>/<weight>"`, the tail of every result key.
    pub fn key_part(&self) -> String {
        format!("{}/{}", self.profile.as_str(), self.weight_name())
    }
}

/// A place given on the command line or in a pairs file: a node key, or
/// `lon,lat` to snap.
#[derive(Debug, Clone, PartialEq)]
pub enum Endpoint {
    Key(String),
    At(Coord<f64>),
}

pub fn parse_endpoint(s: &str) -> Endpoint {
    if let Some((a, b)) = s.split_once(',') {
        if let (Ok(x), Ok(y)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
            return Endpoint::At(Coord { x, y });
        }
    }
    Endpoint::Key(s.to_string())
}

/// Where isochrones start.
#[derive(Debug, Clone, PartialEq)]
pub enum Origins {
    /// One `--origin`.
    One(Endpoint),
    /// Every feature of a label (`--origins-from`), optionally filtered
    /// and windowed.
    Label {
        label: String,
        filter: Option<String>,
        limit: Option<u64>,
        cursor: i64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Query(Box<requests::Query>),
    Access(Box<access::Request>),
    Pairs {
        csv: PathBuf,
        steps: bool,
    },
    Isochrone {
        origins: Origins,
        /// Ascending, distinct, in the weight's unit.
        bands: Vec<f64>,
        reachable: bool,
    },
    Snap {
        label: String,
    },
    Matrix {
        label: String,
        k: usize,
    },
    NearestFacility {
        places: String,
        facilities: String,
        k: usize,
    },
    Transit {
        from: String,
        to: String,
        depart_s: i64,
    },
}

impl Mode {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Query(q) => q.name(),
            Self::Access(_) => "access",
            Self::Pairs { .. } => "pairs",
            Self::Isochrone { .. } => "isochrone",
            Self::Snap { .. } => "snap",
            Self::Matrix { .. } => "matrix",
            Self::NearestFacility { .. } => "nearest-facility",
            Self::Transit { .. } => "transit",
        }
    }
}

#[derive(Debug)]
pub struct Opts {
    pub mode: Mode,
    pub revision: Option<String>,
    pub turns: bool,
    pub penalties: Vec<turns::Penalty>,
    pub coverage: String,
    pub service_date: Option<String>,
    pub edge_type: String,
    pub node_label: String,
    pub costing: Costing,
    pub max_snap_m: f64,
    pub edge_snap: bool,
    pub any_component: bool,
    /// Write results to the store (`--no-write` turns it off).
    pub write: bool,
    pub out: Option<PathBuf>,
    /// Where `--pairs` is read from and `--out` is written to.
    pub files: Files,
    /// The local frame the network turned out to be in (set once it is
    /// read; `None` is WGS 84). Results are written in the same space.
    pub frame: Option<String>,
}

impl Opts {
    /// The space the network, and so every result, is in.
    pub fn space(&self) -> Space {
        if self.frame.is_some() {
            Space::Planar
        } else {
            Space::Geographic
        }
    }

    /// A result's geometry at the stored precision of that space.
    pub fn stored(&self, geometry: &geo::Geometry<f64>) -> Result<StoredGeometry, String> {
        StoredGeometry::encode_in(geometry, self.space()).map_err(|e| e.to_string())
    }

    /// The row a result's merge statement takes: in a frame it names it.
    pub fn result_row(
        &self,
        stored: &StoredGeometry,
        key: &str,
        props: Map<String, Value>,
    ) -> Value {
        let mut row = stored.row(key, None, props, Map::new());
        if let Some(frame) = &self.frame {
            row["frame"] = json!(frame);
        }
        row
    }

    /// The statement that merges result features of `label`.
    pub fn result_statement(&self, label: &str) -> Result<String, String> {
        match self.frame {
            Some(_) => statements::merge_framed_feature(label),
            None => statements::merge_feature(label, false),
        }
        .map_err(|e| e.to_string())
    }
}

/// Where a run's two files live. The CLI reads `--pairs` and writes
/// `--out` on disk; a host without a file system (the browser bridge)
/// hands the pairs in as text and takes the output back as bytes, with
/// the flag values standing as names in messages and the run record.
#[derive(Debug, Clone, Default)]
pub enum Files {
    #[default]
    Disk,
    Memory(Rc<RefCell<MemoryFiles>>),
}

/// The in-memory stand-ins for `--pairs` and `--out`.
#[derive(Debug, Default)]
pub struct MemoryFiles {
    /// The `--pairs` CSV text.
    pub pairs: Option<String>,
    /// The `--out` GeoJSON FeatureCollection, once the run wrote it.
    pub out: Option<Vec<u8>>,
}

const MODES: &str =
    "pairs|isochrone|snap|matrix|nearest-facility|transit|waypoints|alternatives|match-track|access";
const QUERIES: &[&str] = &["waypoints", "alternatives", "match-track", "access"];

/// `HH:MM[:SS]` to seconds since midnight. Hours may pass 24: a service
/// day runs on after midnight.
pub fn parse_clock(s: &str) -> Result<i64, String> {
    let bad = || format!("--depart expects HH:MM or HH:MM:SS, got '{s}'");
    let parts: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return Err(bad());
    }
    let mut n = [0i64; 3];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        n[i] = p.parse::<i64>().map_err(|_| bad())?;
    }
    if n[1] > 59 || n[2] > 59 {
        return Err(bad());
    }
    Ok(n[0] * 3600 + n[1] * 60 + n[2])
}

/// Seconds since midnight as `HH:MM:SS`.
pub fn clock(s: i64) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// A number as it appears in keys and messages: no trailing `.0`.
pub fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let set = |s: &String| !s.is_empty();
        // Each mode's own flags; a flag given to a mode that does not
        // read it is an error rather than a silent no-op.
        let pin_modes = &["pairs", "waypoints", "alternatives", "match-track"];
        let given: &[(&str, bool, &[&str])] = &[
            ("request", set(&self.request), QUERIES),
            ("snap-mode", self.snap_mode != d_snap_mode(), pin_modes),
            ("prorate-custom", self.prorate_custom, pin_modes),
            ("pairs", set(&self.pairs), &["pairs"]),
            ("steps", self.steps, &["pairs"]),
            ("origin", set(&self.origin), &["isochrone"]),
            ("origins-from", set(&self.origins_from), &["isochrone"]),
            ("origins-where", set(&self.origins_where), &["isochrone"]),
            ("origins-limit", self.origins_limit != 0, &["isochrone"]),
            ("origins-cursor", self.origins_cursor != 0, &["isochrone"]),
            ("bands", !self.bands.is_empty(), &["isochrone"]),
            ("reachable", self.reachable, &["isochrone"]),
            (
                "snap-label",
                set(&self.snap_label),
                &["snap", "matrix", "nearest-facility"],
            ),
            (
                "facility-label",
                set(&self.facility_label),
                &["nearest-facility"],
            ),
            ("k", self.k != 0, &["matrix", "nearest-facility"]),
            ("from-stop", set(&self.from_stop), &["transit"]),
            ("to-stop", set(&self.to_stop), &["transit"]),
            ("depart", set(&self.depart), &["transit"]),
            (
                "out",
                set(&self.out) || self.no_write,
                &["pairs", "isochrone", "transit"],
            ),
        ];
        let mode_name = self.mode.as_str();
        if !MODES.split('|').any(|m| m == mode_name) {
            return Err(format!("--mode must be {MODES}, got '{mode_name}'"));
        }
        for &(flag, is_set, modes) in given {
            if is_set && !modes.contains(&mode_name) {
                let flag = if flag == "out" {
                    "out/--no-write"
                } else {
                    flag
                };
                return Err(format!(
                    "--{flag} does not apply to --mode {mode_name} (it belongs to: {})",
                    modes.join(", ")
                ));
            }
        }
        if self.k < 0 {
            return Err("--k must be positive".into());
        }
        let k_or = |default: usize| {
            if self.k == 0 {
                default
            } else {
                self.k as usize
            }
        };
        let query = QUERIES.contains(&mode_name);
        let mode = match mode_name {
            "access" => Mode::Access(Box::new(access::Request::parse(&self.request, self.json)?)),
            _ if query => Mode::Query(Box::new(requests::Query::parse(
                mode_name,
                &self.request,
                self.json,
            )?)),
            "pairs" => {
                if self.pairs.is_empty() {
                    return Err("--mode pairs needs --pairs <csv>".into());
                }
                Mode::Pairs {
                    csv: PathBuf::from(&self.pairs),
                    steps: self.steps,
                }
            }
            "isochrone" => Mode::Isochrone {
                origins: self.origins()?,
                bands: self.band_list()?,
                reachable: self.reachable,
            },
            "snap" => {
                if self.snap_label.is_empty() {
                    return Err("--mode snap needs --snap-label <label>".into());
                }
                Mode::Snap {
                    label: self.snap_label.clone(),
                }
            }
            "matrix" => {
                if self.snap_label.is_empty() {
                    return Err(
                        "--mode matrix needs --snap-label <label> (the places to connect)".into(),
                    );
                }
                Mode::Matrix {
                    label: self.snap_label.clone(),
                    k: k_or(5),
                }
            }
            "nearest-facility" => {
                if self.snap_label.is_empty() || self.facility_label.is_empty() {
                    return Err("--mode nearest-facility needs --snap-label <places> and \
                         --facility-label <facilities>"
                        .into());
                }
                Mode::NearestFacility {
                    places: self.snap_label.clone(),
                    facilities: self.facility_label.clone(),
                    k: k_or(1),
                }
            }
            _ => {
                if self.from_stop.is_empty() || self.to_stop.is_empty() || self.depart.is_empty() {
                    return Err(
                        "--mode transit needs --from-stop <key>, --to-stop <key> and \
                         --depart HH:MM[:SS]"
                            .into(),
                    );
                }
                if self.from_stop == self.to_stop {
                    return Err("--from-stop and --to-stop are the same stop".into());
                }
                Mode::Transit {
                    from: self.from_stop.clone(),
                    to: self.to_stop.clone(),
                    depart_s: parse_clock(&self.depart)?,
                }
            }
        };
        if matches!(mode, Mode::Transit { .. } | Mode::Access(_)) {
            // Transit reads the timetable, not the street network.
            let street = [
                ("edge-type", self.edge_type != d_edge()),
                ("node-label", self.node_label != d_node()),
                ("profile", self.profile != d_profile()),
                ("weight", self.weight != d_weight()),
                ("max-snap-m", self.max_snap_m != d_max_snap()),
                ("any-component", self.any_component),
            ];
            if let Some((flag, _)) = street.iter().find(|(_, changed)| *changed) {
                if matches!(mode, Mode::Access(_)) {
                    return Err(format!(
                        "--{flag} does not apply to --mode access (use the request policy)"
                    ));
                }
                return Err(format!(
                    "--{flag} does not apply to --mode transit (it reads StopTime nodes and \
                     TRANSFER relationships, not a street network)"
                ));
            }
        }
        ident(&self.node_label).map_err(|e| format!("--node-label: {e}"))?;
        ident(&self.edge_type).map_err(|e| format!("--edge-type: {e}"))?;
        for (flag, label) in [
            ("snap-label", &self.snap_label),
            ("facility-label", &self.facility_label),
            ("origins-from", &self.origins_from),
        ] {
            if !label.is_empty() {
                ident(label).map_err(|e| format!("--{flag}: {e}"))?;
            }
        }
        if self.max_snap_m <= 0 {
            return Err("--max-snap-m must be positive (metres)".into());
        }
        if self.no_write && self.out.is_empty() {
            return Err(
                "--no-write needs --out <file>: with neither, the run would produce nothing".into(),
            );
        }
        let edge_snap = match self.snap_mode.as_str() {
            "junction" => false,
            "edge" => true,
            _ => return Err("--snap-mode must be junction or edge".into()),
        };
        if self.turns && !matches!(self.mode.as_str(), "pairs" | "waypoints" | "alternatives") {
            return Err("--turns supports pairs, waypoints and alternatives only".into());
        }
        if self.turns && self.mode == "pairs" && !self.no_write && self.network_revision.is_empty()
        {
            return Err("stored --turns paths require --network-revision for the network and penalty edition".into());
        }
        diagnostics::validate(
            &self.network_revision,
            &self.coverage,
            &self.service_date,
            matches!(mode, Mode::Transit { .. }),
        )?;
        Ok(Opts {
            turns: self.turns,
            penalties: turns::parse(self.turns, &self.turn_penalties)?,
            revision: set(&self.network_revision).then(|| self.network_revision.clone()),
            coverage: if set(&self.coverage) {
                self.coverage.clone()
            } else {
                "unknown".into()
            },
            service_date: set(&self.service_date).then(|| self.service_date.clone()),
            mode,
            edge_snap,
            edge_type: self.edge_type.clone(),
            node_label: self.node_label.clone(),
            costing: {
                let mut costing = Costing::parse(&self.profile, &self.weight)?;
                if self.prorate_custom
                    && (!edge_snap || !matches!(costing.weight, Weight::Custom(_)))
                {
                    return Err(
                        "--prorate-custom needs --snap-mode edge and a custom weight".into(),
                    );
                }
                if edge_snap && matches!(costing.weight, Weight::Custom(_)) && !self.prorate_custom
                {
                    return Err("--snap-mode edge requires --prorate-custom for custom weights, only use it for uniform costs".into());
                }
                if !self.speed_mps.trim().is_empty() {
                    if costing.weight != Weight::Time {
                        return Err("--speed-mps sets a travel time: it needs --weight time".into());
                    }
                    let speed = self
                        .speed_mps
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .ok_or_else(|| {
                            format!(
                                "--speed-mps '{}' is not a positive number of metres per second",
                                self.speed_mps
                            )
                        })?;
                    costing.speed_mps = Some(speed);
                }
                costing
            },
            max_snap_m: self.max_snap_m as f64,
            any_component: self.any_component,
            write: !query && !self.no_write,
            out: (!self.out.is_empty()).then(|| PathBuf::from(&self.out)),
            files: Files::Disk,
            frame: None,
        })
    }

    fn origins(&self) -> Result<Origins, String> {
        match (self.origin.is_empty(), self.origins_from.is_empty()) {
            (true, true) => Err(
                "--mode isochrone needs --origin <node key | lon,lat> or --origins-from <label>"
                    .into(),
            ),
            (false, false) => Err("give --origin or --origins-from, not both".into()),
            (false, true) => {
                for (flag, given) in [
                    ("origins-where", !self.origins_where.is_empty()),
                    ("origins-limit", self.origins_limit != 0),
                    ("origins-cursor", self.origins_cursor != 0),
                ] {
                    if given {
                        return Err(format!("--{flag} needs --origins-from <label>"));
                    }
                }
                Ok(Origins::One(parse_endpoint(&self.origin)))
            }
            (true, false) => {
                if !self.origins_where.is_empty() {
                    check_fragment("origins-where", &self.origins_where)?;
                }
                if self.origins_limit < 0 || self.origins_cursor < 0 {
                    return Err("--origins-limit and --origins-cursor must be non-negative".into());
                }
                Ok(Origins::Label {
                    label: self.origins_from.clone(),
                    filter: (!self.origins_where.is_empty()).then(|| self.origins_where.clone()),
                    limit: (self.origins_limit > 0).then_some(self.origins_limit as u64),
                    cursor: self.origins_cursor,
                })
            }
        }
    }

    fn band_list(&self) -> Result<Vec<f64>, String> {
        if self.bands.is_empty() {
            return Err(
                "--mode isochrone needs at least one --bands <limit> (metres for --weight \
                 distance, seconds for --weight time)"
                    .into(),
            );
        }
        let mut bands = Vec::new();
        for b in &self.bands {
            let v = b
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| format!("--bands '{b}' is not a positive number"))?;
            bands.push(v);
        }
        bands.sort_by(|a, b| a.total_cmp(b));
        bands.dedup();
        Ok(bands)
    }
}

/// The loaded network with what every street mode needs around it.
pub struct Street {
    pub net: Network,
    pub comps: Components,
    /// The local frame the junctions are in, if they are in one.
    pub frame: Option<String>,
    /// Where that frame sits on the globe, when its `(:Frame)` says.
    pub georeference: Option<Georeference>,
    /// The junctions' extent, `[minX, minY, maxX, maxY]` in the
    /// network's own coordinates.
    pub extent: Option<[f64; 4]>,
}

impl Street {
    /// Check a position given as coordinates against the network's
    /// space. On a network in a local frame the numbers are read as the
    /// frame's metres, and a longitude and latitude given by mistake
    /// would snap to whatever corner of the network is nearest to those
    /// numbers. Two things can be said about that:
    ///
    /// - a **georeferenced** frame can test the other reading: when the
    ///   position, read as WGS 84 and converted into the frame, lands on
    ///   the network and the metre reading does not (or lands farther
    ///   off), the position is refused, with the frame coordinates to
    ///   pass instead;
    /// - a frame with no georeference cannot tell the two apart by their
    ///   numbers, so a position outside the network's extent comes back
    ///   as a note for the run's warnings.
    ///
    /// `Ok(None)`: nothing to say (always, for a WGS 84 network).
    pub fn check_position(
        &self,
        snapper: &Snapper<'_>,
        at: Coord<f64>,
    ) -> Result<Option<String>, String> {
        let Some(frame) = &self.frame else {
            return Ok(None);
        };
        if let Some(g) = &self.georeference {
            if at.x.abs() > 180.0 || at.y.abs() > 90.0 {
                return Ok(None);
            }
            let as_metres = snapper.snap(at).map(|s| s.offset_m);
            let converted = g.from_wgs84(at);
            let Some(as_wgs84) = snapper.snap(converted).map(|s| s.offset_m) else {
                return Ok(None);
            };
            if as_metres.is_none_or(|m| as_wgs84 < m) {
                return Err(format!(
                    "{},{} is a longitude and latitude: converted into the local frame \
                     '{frame}' it is {} m from the network, and read as the frame's metres it \
                     is {}. Positions on a network in a frame are given in the frame's metres: \
                     pass {},{}",
                    at.x,
                    at.y,
                    fmt_num(as_wgs84),
                    match as_metres {
                        Some(m) => format!("{} m from it", fmt_num(m)),
                        None => "not on it at all".to_string(),
                    },
                    Space::Planar.round(converted.x),
                    Space::Planar.round(converted.y),
                ));
            }
            return Ok(None);
        }
        let Some([w, s, e, n]) = self.extent else {
            return Ok(None);
        };
        if at.x >= w && at.x <= e && at.y >= s && at.y <= n {
            return Ok(None);
        }
        Ok(Some(format!(
            "{},{} lies outside the network's extent (x {} to {}, y {} to {}). Positions on \
             this network are read as metres in the local frame '{frame}', not as longitude \
             and latitude; the frame has no origin and bearing on record, so the two cannot \
             be told apart",
            at.x,
            at.y,
            fmt_num(w),
            fmt_num(e),
            fmt_num(s),
            fmt_num(n)
        )))
    }

    /// Words for a position that did not snap, on a network in a frame.
    pub fn frame_hint(opts: &Opts) -> String {
        match &opts.frame {
            Some(frame) => format!(
                " (positions on this network are metres in the local frame '{frame}', not \
                 longitude and latitude)"
            ),
            None => String::new(),
        }
    }

    /// The snapper the run's flags ask for: the largest component only,
    /// unless `--any-component`.
    pub fn snapper(&self, opts: &Opts) -> Snapper<'_> {
        let allowed = |n: usize| opts.any_component || self.comps.in_largest(n);
        if opts.edge_snap {
            Snapper::for_positions(&self.net, Some(&allowed), opts.max_snap_m)
        } else {
            Snapper::new(&self.net, Some(&allowed), opts.max_snap_m)
        }
    }
}

/// Features that could not be snapped, for one warning at the end.
#[derive(Debug, Default)]
pub struct Unsnapped {
    pub count: u64,
    pub first: Vec<String>,
}

impl Unsnapped {
    pub fn add(&mut self, key: &str) {
        self.count += 1;
        if self.first.len() < 5 {
            self.first.push(key.to_string());
        }
    }

    /// Report the tally: one warning and a `details` entry.
    pub fn report(&self, session: &mut impl Session, what: &str, total: u64, opts: &Opts) {
        session.run().detail("unsnapped", self.count);
        if self.count == 0 {
            return;
        }
        let scope = if opts.any_component {
            "the network"
        } else {
            "the network's largest connected component"
        };
        session.run().warn(format!(
            "{} of {total} {what} are farther than {} m from {scope} and were not snapped \
             (first: {}); raise --max-snap-m{} to include them",
            self.count,
            fmt_num(opts.max_snap_m),
            self.first.join(", "),
            if opts.any_component {
                ""
            } else {
                " or pass --any-component"
            }
        ));
    }
}

/// The `props` of a GeoJSON feature for `--out`: the result's properties
/// plus its key.
pub fn out_feature(key: &str, geometry: geo::Geometry<f64>, props: &Map<String, Value>) -> Feature {
    Feature {
        key: key.to_string(),
        geometry,
        props: props.clone(),
    }
}

/// Write the run's features to `--out` as a GeoJSON FeatureCollection:
/// the file on disk, or the run's in-memory output (see [`Files`]).
pub fn write_out(opts: &Opts, path: &Path, features: Vec<Feature>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("--out {}: {e}", path.display());
    match &opts.files {
        Files::Disk => {
            let file = std::fs::File::create(path).map_err(err)?;
            encode_out(std::io::BufWriter::new(file), &features).map_err(err)
        }
        Files::Memory(files) => {
            let mut buf = Vec::new();
            encode_out(&mut buf, &features).map_err(err)?;
            files.borrow_mut().out = Some(buf);
            Ok(())
        }
    }
}

fn encode_out<W: std::io::Write>(sink: W, features: &[Feature]) -> std::io::Result<()> {
    let mut w = GeoJsonWriter::new(sink, Framing::Collection)?;
    for f in features {
        // The key is the feature id and, as before, also a property.
        let mut props = f.props.clone();
        props
            .entry("key".to_string())
            .or_insert_with(|| Value::String(f.key.clone()));
        w.write(Some(&f.key), &f.geometry, &props)?;
    }
    w.finish().map(|_| ())
}

/// Run one writing statement over `keys` in chunks (the deletes that
/// make a re-run replace), with `extra` parameters beside `$keys`.
pub fn exec_keyed(
    session: &mut impl Session,
    statement: &str,
    keys: &[String],
    extra: &Map<String, Value>,
) -> Result<(), String> {
    for chunk in keys.chunks(500) {
        let mut params = extra.clone();
        params.insert("keys".into(), json!(chunk));
        session
            .exec(REPLACED, statement, Value::Object(params))
            .map_err(String::from)?;
    }
    Ok(())
}

/// The phase the superseding deletes are tallied under.
pub const REPLACED: &str = "replaced";

/// What a mode hands back: the headline and the starter queries.
pub type Outcome = (String, Vec<String>);

/// One routing run.
pub fn route(session: &mut impl Session, envelope: Envelope) -> Result<(), String> {
    // Said before the flags are checked: a `--no-write` run that is
    // refused, or that fails, must leave the store as it found it.
    // Never persist a trace, even if mode or flag validation fails.
    session.run().read_only =
        QUERIES.contains(&envelope.mode.as_str()) || !envelope.request.is_empty();
    session.run().dry_run = envelope.no_write;
    run_opts(session, envelope.opts()?)
}

/// One routing run over already-validated options (a host that swaps
/// [`Opts::files`] calls this in place of [`route`]).
pub fn run_opts(session: &mut impl Session, mut opts: Opts) -> Result<(), String> {
    // `--no-write` computes and writes `--out` only: nothing reaches the
    // store, not even a run record, which is what a dry run is.
    let query = matches!(opts.mode, Mode::Query(_) | Mode::Access(_));
    session.run().read_only = query;
    session.run().dry_run = !opts.write && !query;
    session.run().detail("mode", opts.mode.name());
    session
        .run()
        .detail("diagnostics", diagnostics::initial(&opts));
    if let Some(out) = &opts.out {
        session.run().detail("out", out.display().to_string());
    }
    if opts.write {
        let mut ddl = Vec::new();
        let labels: &[&str] = match opts.mode {
            Mode::Pairs { .. } | Mode::Transit { .. } => &[statements::route::ROUTE_PATH],
            Mode::Isochrone { .. } => &[statements::route::ISOCHRONE],
            _ => &[],
        };
        for label in labels {
            ddl.push(statements::range_index(label).map_err(|e| e.to_string())?);
        }
        session.ensure_schema(&ddl).map_err(String::from)?;
    }
    let (message, starters) = if let Mode::Access(request) = &opts.mode {
        session.run().source = "AccessPoint, ACCESS".into();
        access::run(session, &opts, request)?
    } else if let Mode::Transit { from, to, depart_s } = &opts.mode {
        session.run().source = "StopTime, TRANSFER".into();
        session.run().window = format!("mode=transit depart={}", clock(*depart_s));
        transit::run(session, &opts, from, to, *depart_s)?
    } else {
        session.run().source = format!(":{} via :{}", opts.edge_type, opts.node_label);
        session.run().window = format!(
            "mode={} profile={} weight={}",
            opts.mode.name(),
            opts.costing.profile.as_str(),
            opts.costing.weight_name()
        );
        session
            .run()
            .detail("profile", opts.costing.profile.as_str());
        session.run().detail("weight", opts.costing.weight_name());
        session.run().detail("unit", opts.costing.unit());
        let started = now_ms();
        let mut street = load::read_network(session, &opts)?;
        session
            .run()
            .detail("loadMs", now_ms().saturating_sub(started));
        // The network's space is the run's: results are stored in it, and
        // the features a mode reads must be in it too.
        opts.frame = street.frame.clone();
        session.run().detail(
            "diagnostics",
            diagnostics::street(&opts, &street, opts.mode.name()),
        );
        if let Some(frame) = &opts.frame {
            session.run().detail("frame", frame.clone());
        }
        let labels: Vec<&str> = match &opts.mode {
            Mode::Snap { label } | Mode::Matrix { label, .. } => vec![label],
            Mode::NearestFacility {
                places, facilities, ..
            } => vec![places, facilities],
            Mode::Isochrone {
                origins: Origins::Label { label, .. },
                ..
            } => vec![label],
            _ => Vec::new(),
        };
        for label in labels {
            load::same_space(session, label, &opts)?;
        }
        match &opts.mode {
            Mode::Query(q) => q.run(session, &opts, &mut street),
            Mode::Pairs { csv, steps } => pairs::run(session, &opts, &street, csv, *steps),
            Mode::Isochrone {
                origins,
                bands,
                reachable,
            } => isochrone::run(session, &opts, &street, origins, bands, *reachable),
            Mode::Snap { label } => places::snap(session, &opts, &street, label),
            Mode::Matrix { label, k } => places::matrix(session, &opts, &street, label, *k),
            Mode::NearestFacility {
                places,
                facilities,
                k,
            } => places::nearest_facility(session, &opts, &street, places, facilities, *k),
            Mode::Transit { .. } | Mode::Access(_) => unreachable!("handled above"),
        }?
    };
    diagnostics::finish(session, &opts);
    session.finish(&message, &starters).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(v: Value) -> Envelope {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_manifest_and_the_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }

    /// F-37: no boolean in the manifest defaults to true (the host's
    /// booleans are bare flags and cannot be turned off).
    #[test]
    fn no_boolean_defaults_to_true() {
        let m: Value = serde_json::from_str(include_str!("../package/extension.json")).unwrap();
        for f in m["flags"].as_array().unwrap() {
            if f["kind"] == "boolean" {
                assert_eq!(f["default"], false, "{f}");
            }
        }
        // And --out is reachable: --no-write with --out is a valid run.
        let o =
            env(json!({"mode": "pairs", "pairs": "p.csv", "no-write": true, "out": "r.geojson"}))
                .opts()
                .unwrap();
        assert!(!o.write);
        assert_eq!(o.out.as_deref(), Some(Path::new("r.geojson")));
        let e = env(json!({"mode": "pairs", "pairs": "p.csv", "no-write": true}))
            .opts()
            .unwrap_err();
        assert!(e.contains("--out"), "{e}");
    }

    #[test]
    fn exact_snap_is_for_pins_and_custom_weights_require_explicit_proration() {
        let mut request = json!({"mode":"pairs","pairs":"jobs.csv","weight":"toll"});
        assert!(!env(request.clone()).opts().unwrap().edge_snap);
        request["snap-mode"] = json!("edge");
        assert!(env(request.clone())
            .opts()
            .unwrap_err()
            .contains("--prorate-custom"));
        request["prorate-custom"] = json!(true);
        assert!(env(request.clone()).opts().unwrap().edge_snap);
        request["weight"] = json!("time");
        assert!(env(request).opts().is_err());
        assert!(
            env(json!({"mode":"snap","snap-label":"Shop","snap-mode":"edge"}))
                .opts()
                .is_err()
        );
    }

    #[test]
    fn query_modes_are_read_only_and_reject_file_outputs() {
        for (mode, request) in [
            (
                "waypoints",
                include_str!("../../../examples/routing/waypoints.json"),
            ),
            (
                "alternatives",
                include_str!("../../../examples/routing/alternatives.json"),
            ),
            (
                "match-track",
                include_str!("../../../examples/routing/match-track.json"),
            ),
        ] {
            let mut input = json!({"mode":mode, "request":request});
            let opts = env(input.clone()).opts().unwrap();
            assert_eq!(opts.mode.name(), mode);
            assert!(!opts.write);
            assert!(opts.out.is_none());
            input["out"] = json!("out.geojson");
            assert!(env(input).opts().unwrap_err().contains("--out"));
            assert!(env(json!({"mode":mode}))
                .opts()
                .unwrap_err()
                .contains("--request"));
        }
        let query = |request: Value| {
            env(json!({"mode":"match-track","request":request.to_string()})).opts()
        };
        assert!(query(json!({"track":"@recording.gpx"})).is_err());
        assert!(query(json!({"track":{"type":"FeatureCollection","frame":"Lab","features":[
            {"type":"Feature","frame":"WGS84","geometry":{"type":"LineString","coordinates":[[10,20]]}}
        ]}})).unwrap_err().contains("mixed frames"));
    }

    #[test]
    fn endpoints_parse_both_forms() {
        assert_eq!(parse_endpoint("j-12"), Endpoint::Key("j-12".into()));
        let Endpoint::At(c) = parse_endpoint("-122.67,45.52") else {
            panic!()
        };
        assert!((c.x + 122.67).abs() < 1e-9 && (c.y - 45.52).abs() < 1e-9);
        // A key that merely contains a comma stays a key.
        assert_eq!(parse_endpoint("a,b"), Endpoint::Key("a,b".into()));
    }

    #[test]
    fn mode_validation() {
        assert!(env(json!({})).opts().unwrap_err().contains("--mode"));
        assert!(env(json!({"mode": "pairs"}))
            .opts()
            .unwrap_err()
            .contains("--pairs"));
        assert!(env(json!({"mode": "isochrone", "origin": "a"}))
            .opts()
            .unwrap_err()
            .contains("--bands"));
        let o = env(json!({"mode": "isochrone", "origin": "-122.67,45.52",
                           "bands": ["600", "300", "600"]}))
        .opts()
        .unwrap();
        let Mode::Isochrone { bands, origins, .. } = o.mode else {
            panic!()
        };
        assert_eq!(bands, vec![300.0, 600.0], "sorted, distinct");
        assert!(matches!(origins, Origins::One(Endpoint::At(_))));
        for bad in ["0", "-5", "abc", "inf"] {
            assert!(
                env(json!({"mode": "isochrone", "origin": "a", "bands": [bad]}))
                    .opts()
                    .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_flag_for_another_mode_is_refused() {
        let e = env(json!({"mode": "snap", "snap-label": "Place", "steps": true}))
            .opts()
            .unwrap_err();
        assert!(e.contains("--steps does not apply to --mode snap"), "{e}");
        let e = env(json!({"mode": "pairs", "pairs": "p.csv", "bands": ["300"]}))
            .opts()
            .unwrap_err();
        assert!(e.contains("--bands"), "{e}");
        let e = env(json!({"mode": "snap", "snap-label": "Place", "out": "x.geojson"}))
            .opts()
            .unwrap_err();
        assert!(e.contains("--out/--no-write does not apply"), "{e}");
        let e = env(json!({"mode": "transit", "from-stop": "a", "to-stop": "b",
                           "depart": "08:00", "profile": "drive"}))
        .opts()
        .unwrap_err();
        assert!(
            e.contains("--profile does not apply to --mode transit"),
            "{e}"
        );
    }

    #[test]
    fn origins_come_from_a_key_or_a_label() {
        let base = json!({"mode": "isochrone", "bands": ["300"]});
        let with = |extra: Value| {
            let mut v = base.clone();
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            env(v).opts()
        };
        assert!(with(json!({})).unwrap_err().contains("--origin"));
        assert!(with(json!({"origin": "a", "origins-from": "Place"}))
            .unwrap_err()
            .contains("not both"));
        assert!(with(json!({"origin": "a", "origins-limit": 5}))
            .unwrap_err()
            .contains("--origins-from"));
        let o = with(
            json!({"origins-from": "Place", "origins-where": "n.kind = 'school'",
                            "origins-limit": 10, "origins-cursor": 7}),
        )
        .unwrap();
        let Mode::Isochrone { origins, .. } = o.mode else {
            panic!()
        };
        assert_eq!(
            origins,
            Origins::Label {
                label: "Place".into(),
                filter: Some("n.kind = 'school'".into()),
                limit: Some(10),
                cursor: 7
            }
        );
        // The fragment guard and the identifier guard both apply.
        assert!(with(
            json!({"origins-from": "Place", "origins-where": "true) DETACH DELETE n //"})
        )
        .is_err());
        assert!(with(json!({"origins-from": "Place` DETACH DELETE n //"})).is_err());
    }

    #[test]
    fn labels_are_identifiers() {
        let e = env(json!({"mode": "snap", "snap-label": "Place", "node-label": "J-1"}))
            .opts()
            .unwrap_err();
        assert!(e.contains("--node-label"), "{e}");
        assert!(env(json!({"mode": "snap", "snap-label": "Pl ace"}))
            .opts()
            .is_err());
        assert!(
            env(json!({"mode": "snap", "snap-label": "Place", "edge-type": "A;B"}))
                .opts()
                .is_err()
        );
    }

    #[test]
    fn k_defaults_by_mode() {
        let o = env(json!({"mode": "matrix", "snap-label": "Place"}))
            .opts()
            .unwrap();
        assert!(matches!(o.mode, Mode::Matrix { k: 5, .. }));
        let o = env(json!({"mode": "nearest-facility", "snap-label": "Place",
                           "facility-label": "Clinic"}))
        .opts()
        .unwrap();
        assert!(matches!(o.mode, Mode::NearestFacility { k: 1, .. }));
        let o = env(json!({"mode": "nearest-facility", "snap-label": "Place",
                           "facility-label": "Clinic", "k": 3}))
        .opts()
        .unwrap();
        assert!(matches!(o.mode, Mode::NearestFacility { k: 3, .. }));
    }

    #[test]
    fn weights_and_units() {
        let c = Costing::parse("walk", "distance").unwrap();
        assert_eq!((c.unit(), c.weight_name()), ("m", "distance"));
        assert_eq!(Costing::parse("walk", "lengthM").unwrap(), c);
        assert_eq!(
            c.arc_cost(Some(120.0), "residential", None, None),
            Some(120.0)
        );
        assert_eq!(c.arc_cost(None, "residential", None, Some(9.0)), None);
        let p = c.props(120.0);
        assert_eq!(p["cost"], 120.0);
        assert_eq!(p["distanceM"], 120.0);
        assert_eq!(p["unit"], "m");
        assert_eq!(p["profile"], "walk");
        assert_eq!(p["weight"], "distance");
        assert!(!p.contains_key("costS"));
        assert_eq!(c.key_part(), "walk/distance");

        // F-10: time is seconds from the shared speed table, never a
        // literal `time` property.
        let walk = Costing::parse("walk", "time").unwrap();
        assert_eq!(walk.unit(), "s");
        // 100 m at 5 km/h is 72 s; steps are 2.5 km/h.
        assert!(
            (walk
                .arc_cost(Some(100.0), "residential", None, None)
                .unwrap()
                - 72.0)
                .abs()
                < 1e-9
        );
        assert!((walk.arc_cost(Some(100.0), "steps", None, None).unwrap() - 144.0).abs() < 1e-9);
        let drive = Costing::parse("drive", "time").unwrap();
        // The posted limit wins over the class default; no limit falls
        // back to the class (residential 30, primary 65).
        assert!(
            (drive
                .arc_cost(Some(100.0), "residential", Some(50.0), None)
                .unwrap()
                - 7.2)
                .abs()
                < 1e-9
        );
        assert!(
            (drive
                .arc_cost(Some(100.0), "residential", None, None)
                .unwrap()
                - 12.0)
                .abs()
                < 1e-9
        );
        assert!(
            (drive
                .arc_cost(Some(100.0), "primary_link", None, None)
                .unwrap()
                - 100.0 / (65.0 / 3.6))
                .abs()
                < 1e-9
        );
        let p = drive.props(7.2);
        assert_eq!(p["costS"], 7.2);
        assert_eq!(p["unit"], "s");
        assert!(!p.contains_key("distanceM"));
        assert_eq!(drive.metres_per_unit(), Some(130.0 / 3.6));

        let toll = Costing::parse("drive", "toll").unwrap();
        assert_eq!((toll.unit(), toll.weight_name()), ("custom", "toll"));
        assert_eq!(toll.arc_cost(Some(100.0), "", None, Some(3.5)), Some(3.5));
        assert_eq!(toll.arc_cost(Some(100.0), "", None, None), None);
        assert_eq!(toll.arc_cost(Some(100.0), "", None, Some(0.0)), None);
        assert_eq!(toll.metres_per_unit(), None, "custom weights use Dijkstra");
        let p = toll.props(3.5);
        assert!(!p.contains_key("distanceM") && !p.contains_key("costS"));

        assert!(Costing::parse("hover", "distance").is_err());
        assert!(Costing::parse("walk", "len; DROP").is_err());
    }

    #[test]
    fn clocks() {
        assert_eq!(parse_clock("08:05").unwrap(), 8 * 3600 + 300);
        assert_eq!(parse_clock("8:05:30").unwrap(), 8 * 3600 + 330);
        assert_eq!(parse_clock("25:10:00").unwrap(), 25 * 3600 + 600);
        for bad in ["8", "08:60", "08:00:61", "a:b", "08:00:00:00", "-1:00", ""] {
            assert!(parse_clock(bad).is_err(), "{bad}");
        }
        assert_eq!(clock(8 * 3600 + 330), "08:05:30");
        assert_eq!(clock(25 * 3600), "25:00:00");
    }

    #[test]
    fn numbers_in_keys() {
        assert_eq!(fmt_num(300.0), "300");
        assert_eq!(fmt_num(0.5), "0.5");
        assert_eq!(fmt_num(1200.25), "1200.25");
    }
}
