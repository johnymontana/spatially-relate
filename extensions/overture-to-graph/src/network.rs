//! Overture segments as pieces of the street network (no I/O): where a
//! segment is cut, who may travel each piece in each direction, how fast,
//! and on what surface.
//!
//! A segment lists its connectors as linear references (`at`, 0 to 1
//! along the line). Each stretch between two consecutive connectors is
//! one *piece*; `relate_geo::arcs` turns a piece into its `SEGMENT`
//! relationships.

use geo::{Coord, LineString};
use relate_geo::measure;
use relate_geo::profile::{class_access, Access};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Two linear references closer than this are the same place.
const LR_EPS: f64 = 1e-9;
/// Two coordinates closer than this (degrees, about a centimetre) are the
/// same vertex.
const COORD_EPS: f64 = 1.5e-7;

/// A GERS id is a lowercase UUID; as a `u128` it takes 16 bytes rather
/// than 36 and a heap allocation.
fn uuid(id: &str) -> Option<u128> {
    let b = id.as_bytes();
    if b.len() != 36 {
        return None;
    }
    let mut v: u128 = 0;
    for (i, c) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if *c != b'-' {
                return None;
            }
            continue;
        }
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => return None,
        };
        v = (v << 4) | u128::from(d);
    }
    Some(v)
}

/// A set of connector ids.
#[derive(Debug, Default)]
pub struct IdSet {
    uuids: HashSet<u128>,
    others: HashSet<String>,
}

impl IdSet {
    /// Add an id; whether it was new.
    pub fn insert(&mut self, id: &str) -> bool {
        match uuid(id) {
            Some(u) => self.uuids.insert(u),
            None => self.others.insert(id.to_string()),
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        match uuid(id) {
            Some(u) => self.uuids.contains(&u),
            None => self.others.contains(id),
        }
    }

    pub fn len(&self) -> usize {
        self.uuids.len() + self.others.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where each connector is: 32 bytes a connector for GERS ids.
#[derive(Debug, Default)]
pub struct ConnectorTable {
    uuids: HashMap<u128, [f64; 2]>,
    others: HashMap<String, [f64; 2]>,
}

impl ConnectorTable {
    pub fn insert(&mut self, id: &str, at: Coord<f64>) {
        match uuid(id) {
            Some(u) => self.uuids.insert(u, [at.x, at.y]),
            None => self.others.insert(id.to_string(), [at.x, at.y]),
        };
    }

    pub fn get(&self, id: &str) -> Option<Coord<f64>> {
        let p = match uuid(id) {
            Some(u) => self.uuids.get(&u),
            None => self.others.get(id),
        }?;
        Some(Coord { x: p[0], y: p[1] })
    }

    pub fn len(&self) -> usize {
        self.uuids.len() + self.others.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One entry of a segment's `connectors` list.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorRef {
    pub id: String,
    pub at: f64,
}

/// A segment's `connectors` column, ordered along the line. Entries
/// without an id or with a reference outside 0..1 are dropped; an exact
/// repeat (same connector, same place) is kept once.
pub fn connector_refs(v: Option<&Value>) -> Vec<ConnectorRef> {
    let mut refs: Vec<ConnectorRef> = v
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("connector_id")?.as_str()?;
                    let at = item.get("at")?.as_f64()?;
                    (!id.is_empty() && (-LR_EPS..=1.0 + LR_EPS).contains(&at)).then(|| {
                        ConnectorRef {
                            id: id.to_string(),
                            at: at.clamp(0.0, 1.0),
                        }
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    refs.sort_by(|a, b| a.at.total_cmp(&b.at));
    refs.dedup_by(|b, a| a.id == b.id && (b.at - a.at).abs() < LR_EPS);
    refs
}

/// One stretch of a segment between two consecutive connectors.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceLine {
    /// The stretch's ordinal among the segment's consecutive connector
    /// pairs: stable whether or not its neighbours could be written.
    pub ordinal: usize,
    pub from: String,
    pub to: String,
    /// The linear references it runs between.
    pub a: f64,
    pub b: f64,
    pub line: LineString<f64>,
}

/// What [`split`] made of one segment.
#[derive(Debug, Default, PartialEq)]
pub struct Split {
    pub pieces: Vec<PieceLine>,
    /// Stretches not written because a connector at one end is not in
    /// the connector data.
    pub lost: usize,
    /// The connectors that were missing.
    pub missing: Vec<String>,
    /// Stretches of no length (two connectors at one place).
    pub degenerate: usize,
    /// Cut points placed on the vertex the connector sits on, and cut
    /// points interpolated from `at` because no vertex matched.
    pub on_vertex: usize,
    pub interpolated: usize,
}

/// A place on a line: `t` of the way from vertex `index` to the next.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
struct Pos {
    index: usize,
    t: f64,
}

/// Cut a segment's line at its connectors.
///
/// A connector is a point of the segment, and in Overture data it sits on
/// one of the line's vertices: the cut is made at the vertex with the
/// connector's coordinates (the one nearest `at` when the line passes
/// there twice). Only when no vertex matches is the cut interpolated at
/// `at` of the line's geodesic length. Either way the piece starts and
/// ends exactly on its connectors' coordinates.
///
/// A connector `locate` does not know (a clipped extract) cannot be an
/// arc's end: the stretches on both sides of it are counted in `lost`
/// and the rest of the segment is still written.
pub fn split(
    line: &LineString<f64>,
    refs: &[ConnectorRef],
    locate: impl Fn(&str) -> Option<Coord<f64>>,
) -> Split {
    split_using(line, refs, locate, false)
}

pub fn split_using(
    line: &LineString<f64>,
    refs: &[ConnectorRef],
    locate: impl Fn(&str) -> Option<Coord<f64>>,
    geodetic: bool,
) -> Split {
    let mut out = Split::default();
    let coords = &line.0;
    if coords.len() < 2 || refs.len() < 2 {
        return out;
    }
    // Each vertex's share of the line's length.
    let mut along = Vec::with_capacity(coords.len());
    let mut total = 0.0;
    along.push(0.0);
    for w in coords.windows(2) {
        total += if geodetic {
            measure::geodesic_distance_m(w[0], w[1])
        } else {
            measure::haversine_m(w[0], w[1])
        };
        along.push(total);
    }
    if total <= 0.0 {
        return out;
    }
    let fraction = |i: usize| along[i] / total;

    let mut cuts: Vec<Option<(Coord<f64>, Pos)>> = Vec::with_capacity(refs.len());
    for r in refs {
        let Some(at) = locate(&r.id) else {
            out.missing.push(r.id.clone());
            cuts.push(None);
            continue;
        };
        let vertex = coords
            .iter()
            .enumerate()
            .filter(|(_, c)| (c.x - at.x).abs() <= COORD_EPS && (c.y - at.y).abs() <= COORD_EPS)
            .map(|(i, _)| i)
            .min_by(|i, j| {
                (fraction(*i) - r.at)
                    .abs()
                    .total_cmp(&(fraction(*j) - r.at).abs())
            });
        let pos = match vertex {
            Some(index) => {
                out.on_vertex += 1;
                Pos { index, t: 0.0 }
            }
            None => {
                out.interpolated += 1;
                let target = r.at * total;
                // The last line segment that starts at or before `target`.
                let index = along
                    .partition_point(|d| *d <= target)
                    .saturating_sub(1)
                    .min(coords.len() - 2);
                let span = along[index + 1] - along[index];
                let t = if span > 0.0 {
                    ((target - along[index]) / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                if t >= 1.0 {
                    Pos {
                        index: index + 1,
                        t: 0.0,
                    }
                } else {
                    Pos { index, t }
                }
            }
        };
        cuts.push(Some((at, pos)));
    }

    for (ordinal, pair) in cuts.windows(2).enumerate() {
        let (Some((start, a)), Some((end, b))) = (pair[0], pair[1]) else {
            out.lost += 1;
            continue;
        };
        if b <= a || refs[ordinal + 1].at - refs[ordinal].at < LR_EPS {
            out.degenerate += 1;
            continue;
        }
        let mut piece = vec![start];
        for (j, c) in coords
            .iter()
            .enumerate()
            .take(b.index + 1)
            .skip(a.index + 1)
        {
            if j == b.index && b.t == 0.0 {
                break;
            }
            piece.push(*c);
        }
        piece.push(end);
        piece.dedup_by(|y, x| (x.x - y.x).abs() <= COORD_EPS && (x.y - y.y).abs() <= COORD_EPS);
        if piece.len() < 2 {
            out.degenerate += 1;
            continue;
        }
        out.pieces.push(PieceLine {
            ordinal,
            from: refs[ordinal].id.clone(),
            to: refs[ordinal + 1].id.clone(),
            a: refs[ordinal].at,
            b: refs[ordinal + 1].at,
            line: LineString(piece),
        });
    }
    out
}

/// How much of the piece `a..b` a rule's `between` covers, as a length in
/// linear-reference units. No `between` covers everything; a `between`
/// that is not two numbers is `None`.
fn overlap(between: Option<&Value>, a: f64, b: f64) -> Option<f64> {
    match between {
        None | Some(Value::Null) => Some(b - a),
        Some(Value::Array(r)) if r.len() == 2 => {
            let (s, e) = (r[0].as_f64()?, r[1].as_f64()?);
            Some((e.min(b) - s.max(a)).max(0.0))
        }
        Some(_) => None,
    }
}

/// A `when` member that says something (the reader omits null fields, so
/// an all-null struct arrives as `{}` and an empty list as `[]`).
fn present<'a>(when: Option<&'a Value>, field: &str) -> Option<&'a Value> {
    when.and_then(|w| w.get(field)).filter(|v| match v {
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::String(s) => !s.is_empty(),
        _ => true,
    })
}

/// Which of foot, bike and car a rule's `mode` list names. `None` when
/// the rule has no list (it speaks of every mode).
fn modes(when: Option<&Value>) -> Option<Access> {
    let list = present(when, "mode")?.as_array()?;
    let mut m = Access::NONE;
    for mode in list.iter().filter_map(Value::as_str) {
        match mode {
            "foot" => m.foot = true,
            "bicycle" => m.bike = true,
            // Every vehicle, pedalled or motorised.
            "vehicle" => {
                m.bike = true;
                m.car = true;
            }
            "motor_vehicle" | "car" => m.car = true,
            // hgv, truck, bus, motorcycle, hov, emergency: classes of
            // vehicle the three profiles do not model. A rule about
            // lorries neither closes a street to cars nor opens one.
            _ => {}
        }
    }
    Some(m)
}

/// Who may travel a piece, each way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Directions {
    pub forward: Access,
    pub backward: Access,
    /// A heading-scoped denial closes one direction to cars.
    pub oneway: bool,
}

/// How many `access_restrictions` rules were read which way.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RuleTally {
    /// Rules that changed, or confirmed, somebody's access.
    pub applied: u64,
    /// Rules that hold only at certain times, for certain vehicle sizes
    /// or purposes: not interpreted.
    pub conditional: u64,
    /// Rules that name only modes the profiles do not model.
    pub other_modes: u64,
    /// Rules scoped to a stretch that is not this piece.
    pub elsewhere: u64,
    /// Rules that could not be read.
    pub malformed: u64,
}

impl RuleTally {
    pub fn add(&mut self, o: &RuleTally) {
        self.applied += o.applied;
        self.conditional += o.conditional;
        self.other_modes += o.other_modes;
        self.elsewhere += o.elsewhere;
        self.malformed += o.malformed;
    }
}

fn set(access: &mut Access, which: Access, open: bool) {
    if which.foot {
        access.foot = open;
    }
    if which.bike {
        access.bike = open;
    }
    if which.car {
        access.car = open;
    }
}

/// Access to the piece `a..b` of a road of `class`, from the class
/// default and the segment's `access_restrictions`.
///
/// The rules are read in two rounds, the way OpenStreetMap's access tags
/// are (the README has the table):
///
/// 1. **Who.** Rules without a `heading`, in list order, on top of
///    `class_access(class)`. `denied` closes the modes it names (every
///    mode when it names none). `allowed` and `designated` open the modes
///    they name, and change nothing when they name none. An allowance
///    that holds only for the recognised few (`recognized`: private,
///    employees, …) or for farm and forestry traffic (`using`) closes the
///    way to everybody else, as `access=private` does.
/// 2. **Which way.** Rules with a `heading`, in list order. `denied`
///    closes that direction to the modes it names, or to cars and
///    bicycles when it names none (a one-way street; never to feet).
///    `allowed`/`designated` with modes gives those modes back whatever
///    round 1 left them in that direction (a contraflow lane).
///
/// A rule with `during` or `vehicle` conditions, a denial with `using` or
/// `recognized`, and an allowance `using` a destination, a delivery or a
/// customer's business are not interpreted. A closing rule applies to a
/// piece its `between` overlaps; an opening rule only to a piece its
/// `between` covers.
pub fn directions(
    class: &str,
    restrictions: Option<&Value>,
    a: f64,
    b: f64,
    tally: &mut RuleTally,
) -> Directions {
    traced_directions(class, restrictions, a, b, tally, |_| {})
}

pub(crate) fn traced_directions(
    class: &str,
    restrictions: Option<&Value>,
    a: f64,
    b: f64,
    tally: &mut RuleTally,
    mut applied: impl FnMut(usize),
) -> Directions {
    let mut who = class_access(class);
    let no_rules = Vec::new();
    let rules = restrictions.and_then(Value::as_array).unwrap_or(&no_rules);

    enum Effect {
        Open,
        Close,
    }
    // (rule, effect, modes) for every rule that applies to this piece.
    let mut general: Vec<(Effect, Option<Access>)> = Vec::new();
    let mut headed: Vec<(bool, Effect, Option<Access>)> = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let kind = rule.get("access_type").and_then(Value::as_str);
        let when = rule.get("when").filter(|w| !w.is_null());
        let Some(covered) = overlap(rule.get("between"), a, b) else {
            tally.malformed += 1;
            continue;
        };
        if present(when, "during").is_some() || present(when, "vehicle").is_some() {
            tally.conditional += 1;
            continue;
        }
        let recognized = present(when, "recognized").and_then(Value::as_array);
        let using = present(when, "using").and_then(Value::as_array);
        let has = |list: Option<&Vec<Value>>, f: &dyn Fn(&str) -> bool| {
            list.is_some_and(|l| l.iter().filter_map(Value::as_str).any(f))
        };
        let effect = match kind {
            Some("denied") => {
                if recognized.is_some() || using.is_some() {
                    tally.conditional += 1;
                    continue;
                }
                Effect::Close
            }
            Some("allowed" | "designated") => {
                // Open to the recognised few, or to farm and forestry
                // traffic, is closed to the public.
                if has(recognized, &|r| r != "as_permitted")
                    || has(using, &|u| u == "to_farm" || u == "for_forestry")
                {
                    Effect::Close
                } else if using.is_some() {
                    // at_destination, to_deliver, as_customer: the way
                    // stays as open as it was.
                    tally.conditional += 1;
                    continue;
                } else {
                    Effect::Open
                }
            }
            _ => {
                tally.malformed += 1;
                continue;
            }
        };
        let named = modes(when);
        if named.is_some_and(|m| !m.any()) {
            tally.other_modes += 1;
            continue;
        }
        let applies = match effect {
            Effect::Close => covered > LR_EPS,
            Effect::Open => covered >= (b - a) - LR_EPS,
        };
        if !applies {
            tally.elsewhere += 1;
            continue;
        }
        tally.applied += 1;
        match present(when, "heading").and_then(Value::as_str) {
            Some("forward") => headed.push((true, effect, named)),
            Some("backward") => headed.push((false, effect, named)),
            Some(_) => {
                tally.applied -= 1;
                tally.malformed += 1;
                continue;
            }
            None => general.push((effect, named)),
        }
        applied(index);
    }

    for (effect, named) in general {
        match (effect, named) {
            (Effect::Close, None) => who = Access::NONE,
            (Effect::Close, Some(m)) => set(&mut who, m, false),
            (Effect::Open, Some(m)) => set(&mut who, m, true),
            // "Allowed", of nobody in particular: no news.
            (Effect::Open, None) => {}
        }
    }
    let (mut forward, mut backward) = (who, who);
    let mut oneway = false;
    const VEHICLES: Access = Access {
        foot: false,
        bike: true,
        car: true,
    };
    for (is_forward, effect, named) in headed {
        let side = if is_forward {
            &mut forward
        } else {
            &mut backward
        };
        match effect {
            Effect::Close => {
                let m = named.unwrap_or(VEHICLES);
                set(side, m, false);
                oneway |= m.car;
            }
            Effect::Open => {
                if let Some(m) = named {
                    if m.foot {
                        side.foot = who.foot;
                    }
                    if m.bike {
                        side.bike = who.bike;
                    }
                    if m.car {
                        side.car = who.car;
                    }
                }
            }
        }
    }
    Directions {
        forward,
        backward,
        oneway,
    }
}

/// Whichever unconditional rule that `usable` accepts covers most of the
/// piece (the first such on a tie).
fn best_rule(
    rules: Option<&Value>,
    a: f64,
    b: f64,
    usable: impl Fn(&Value) -> bool,
) -> Option<&Value> {
    let mut best: Option<(f64, &Value)> = None;
    for rule in rules.and_then(Value::as_array)? {
        let conditional = rule
            .get("when")
            .and_then(Value::as_object)
            .is_some_and(|when| {
                when.keys()
                    .any(|field| present(Some(&rule["when"]), field).is_some())
            });
        if conditional || !usable(rule) {
            continue;
        }
        let Some(covered) = overlap(rule.get("between"), a, b) else {
            continue;
        };
        if covered > LR_EPS && best.is_none_or(|(c, _)| covered > c + LR_EPS) {
            best = Some((covered, rule));
        }
    }
    best.map(|(_, rule)| rule)
}

/// A `max_speed` in km/h (`mph` converted), when it is a plausible one in
/// a unit we know.
fn speed_kph(rule: &Value) -> Option<f64> {
    let speed = rule.get("max_speed")?;
    let value = speed.get("value")?.as_f64()?;
    let kph = match speed.get("unit").and_then(Value::as_str) {
        Some("mph") => value * 1.609_344,
        Some("km/h") | None => value,
        Some(_) => return None,
    };
    (kph > 0.0 && kph < 400.0).then_some(kph)
}

/// The posted limit on the piece `a..b` in km/h: the `max_speed` of the
/// unconditional `speed_limits` rule that covers most of it (the first
/// such on a tie). Rules scoped by `when` (a heading, a mode, a time of
/// day) are not used. `mph` is converted.
pub fn max_speed_kph(limits: Option<&Value>, a: f64, b: f64) -> Option<f64> {
    best_rule(limits, a, b, |rule| speed_kph(rule).is_some()).and_then(speed_kph)
}

/// The surface of the piece `a..b`: the `value` of the `road_surface`
/// rule that covers most of it.
pub fn road_surface(surface: Option<&Value>, a: f64, b: f64) -> Option<String> {
    best_rule(surface, a, b, |rule| {
        rule.get("value").and_then(Value::as_str).is_some()
    })?
    .get("value")?
    .as_str()
    .filter(|s| !s.is_empty())
    .map(str::to_string)
}

/// The `road_flags` (`is_bridge`, `is_tunnel`, `is_link`, …) of every
/// rule that touches the piece `a..b`, sorted.
pub fn road_flags(flags: Option<&Value>, a: f64, b: f64) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for rule in flags.and_then(Value::as_array).into_iter().flatten() {
        if overlap(rule.get("between"), a, b).is_none_or(|c| c <= LR_EPS) {
            continue;
        }
        for v in rule
            .get("values")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !out.iter().any(|x| x == v) {
                out.push(v.to_string());
            }
        }
    }
    out.sort();
    out
}

/// Opt-in interval evidence. Preserve every rule overlapping the piece and
/// the order in which the source supplied it. Conditions remain in source
/// orientation. A null local range explicitly marks an invalid source range.
pub fn intervals(props: &serde_json::Map<String, Value>, a: f64, b: f64, reverse: bool) -> Value {
    use serde_json::json;
    let mut fields = serde_json::Map::new();
    for (key, output) in [
        ("width_rules", "width"),
        ("level_rules", "level"),
        ("road_surface", "roadSurface"),
        ("road_flags", "roadFlags"),
        ("access_restrictions", "access"),
        ("speed_limits", "speed"),
    ] {
        let Some(raw) = props.get(key).filter(|r| !r.is_null()) else {
            continue;
        };
        let mut entries = Vec::new();
        let Some(rules) = raw.as_array() else {
            fields.insert(
                output.into(),
                json!([{"local":null,"rule":raw,"applies":null}]),
            );
            continue;
        };
        for rule in rules {
            let bounds = match rule.get("between") {
                None | Some(Value::Null) => Some((0.0, 1.0)),
                Some(Value::Array(pair)) if pair.len() == 2 => {
                    pair[0].as_f64().zip(pair[1].as_f64())
                }
                _ => None,
            };
            let local = match bounds {
                Some((lo, hi)) if lo >= 0.0 && hi <= 1.0 && lo < hi => {
                    let (lo, hi) = (lo.max(a), hi.min(b));
                    if lo >= hi {
                        continue;
                    }
                    let lo = (lo - a) / (b - a);
                    let hi = (hi - a) / (b - a);
                    Some(if reverse {
                        [1.0 - hi, 1.0 - lo]
                    } else {
                        [lo, hi]
                    })
                }
                _ => None,
            };
            let applies = match rule.pointer("/when/heading") {
                None | Some(Value::Null) => Some(true),
                Some(v) if v == "forward" => Some(!reverse),
                Some(v) if v == "backward" => Some(reverse),
                _ => None,
            };
            entries.push(json!({"local":local,"applies":applies,"rule":rule}));
        }
        fields.insert(output.into(), Value::Array(entries));
    }
    json!({"version":1,"source":[a,b],"direction":if reverse {"backward"} else {"forward"},
           "units":{"local":"fraction","source":"fraction","width":"m","level":"ordinal","speed":"source"},
           "fields":fields})
}

#[cfg(test)]
mod tests {
    #[test]
    fn interval_evidence_has_source_and_travel_orientations() {
        let rules = serde_json::json!({
            "road_flags":[{"between":[0.06,0.07],"values":["is_bridge"]}],
            "road_surface":[{"between":[0.4,0.6],"value":"paved"}],
            "level_rules":[{"between":[0.6,0.2],"value":-1}],
            "speed_limits":[{"when":{"heading":"forward","during":"snow"},"max_speed":{"value":30,"unit":"mph"}}]
        });
        let get = |a, b, reverse| {
            super::intervals(rules.as_object().unwrap(), a, b, reverse)["fields"].clone()
        };
        let forward = get(0.0, 0.5, false);
        let back = get(0.0, 0.5, true);
        let other = get(0.5, 1.0, false);
        let length = |pair: &serde_json::Value| {
            (pair[1].as_f64().unwrap() - pair[0].as_f64().unwrap()) * 500.0
        };
        for v in [&forward, &back] {
            assert!((length(&v["roadFlags"][0]["local"]) - 10.0).abs() < 1e-9);
            assert!(v["level"][0]["local"].is_null());
            assert!(v.get("width").is_none());
            assert_eq!(v["speed"][0]["rule"]["when"]["during"], "snow");
        }
        for i in 0..2 {
            let undo = 1.0 - back["roadFlags"][0]["local"][1 - i].as_f64().unwrap();
            assert!((undo - forward["roadFlags"][0]["local"][i].as_f64().unwrap()).abs() < 1e-9);
        }
        assert_eq!(back["speed"][0]["applies"], false);
        assert_eq!(forward["speed"][0]["applies"], true);
        assert_eq!(other["roadSurface"][0]["local"][0], 0.0);
        assert_eq!(forward["roadSurface"][0]["local"][1], 1.0);
        assert!(
            (length(&forward["roadSurface"][0]["local"])
                + length(&other["roadSurface"][0]["local"])
                - 200.0)
                .abs()
                < 1e-9
        );
    }

    use super::*;
    use serde_json::json;

    const FOOT: Access = Access {
        foot: true,
        bike: false,
        car: false,
    };
    const NO_CAR: Access = Access {
        foot: true,
        bike: true,
        car: false,
    };

    /// Eleven vertices west to east along a parallel, 0.001 degrees apart.
    fn line() -> LineString<f64> {
        LineString(
            (0..=10)
                .map(|i| Coord {
                    x: -122.68 + i as f64 * 0.001,
                    y: 45.52,
                })
                .collect(),
        )
    }

    fn vertex(i: usize) -> Coord<f64> {
        line().0[i]
    }

    fn refs(list: &[(&str, f64)]) -> Vec<ConnectorRef> {
        connector_refs(Some(&Value::Array(
            list.iter()
                .map(|(id, at)| json!({"connector_id": id, "at": at}))
                .collect(),
        )))
    }

    /// Connectors named `v<i>` sit on vertex `i`.
    fn on_vertices(id: &str) -> Option<Coord<f64>> {
        id.strip_prefix('v')
            .and_then(|i| i.parse().ok())
            .map(vertex)
    }

    fn xs(p: &PieceLine) -> Vec<i64> {
        p.line
            .0
            .iter()
            .map(|c| ((c.x + 122.68) * 1000.0).round() as i64)
            .collect()
    }

    #[test]
    fn gers_ids_are_stored_as_numbers() {
        let id = "d2fdd999-97b6-4595-a865-c6f4aacec311";
        assert_eq!(uuid(id), Some(0xd2fdd99997b64595a865c6f4aacec311));
        // Anything that would not round-trip is kept as text.
        assert_eq!(uuid("D2FDD999-97b6-4595-a865-c6f4aacec311"), None);
        assert_eq!(uuid("d2fdd99997b64595a865c6f4aacec311"), None);
        assert_eq!(uuid("conn-1"), None);
        let mut t = ConnectorTable::default();
        t.insert(id, Coord { x: 1.0, y: 2.0 });
        t.insert("conn-1", Coord { x: 3.0, y: 4.0 });
        assert_eq!(t.len(), 2);
        assert_eq!(t.get(id), Some(Coord { x: 1.0, y: 2.0 }));
        assert_eq!(t.get("conn-1"), Some(Coord { x: 3.0, y: 4.0 }));
        assert_eq!(t.get("conn-2"), None);
        let mut s = IdSet::default();
        assert!(s.insert(id) && s.insert("conn-1"));
        assert!(!s.insert(id));
        assert!(s.contains("conn-1") && !s.contains("conn-2"));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn the_connector_list_is_ordered_and_cleaned() {
        let r = connector_refs(Some(&json!([
            {"connector_id": "c", "at": 1.0},
            {"connector_id": "a", "at": 0.0},
            {"connector_id": "b", "at": 0.5},
            {"connector_id": "b", "at": 0.5},
            {"connector_id": "far", "at": 1.5},
            {"connector_id": "", "at": 0.2},
            {"at": 0.3},
        ])));
        let ids: Vec<&str> = r.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(connector_refs(None).is_empty());
        assert!(connector_refs(Some(&Value::Null)).is_empty());
    }

    #[test]
    fn a_segment_with_only_its_ends_is_one_piece() {
        let s = split(&line(), &refs(&[("v0", 0.0), ("v10", 1.0)]), on_vertices);
        assert_eq!(s.pieces.len(), 1);
        let p = &s.pieces[0];
        assert_eq!(
            (p.ordinal, p.from.as_str(), p.to.as_str()),
            (0, "v0", "v10")
        );
        assert_eq!(p.line, line());
        assert_eq!((s.lost, s.degenerate, s.on_vertex), (0, 0, 2));
    }

    #[test]
    fn an_interior_connector_splits_the_segment_at_its_vertex() {
        let s = split(
            &line(),
            &refs(&[("v0", 0.0), ("v4", 0.4), ("v10", 1.0)]),
            on_vertices,
        );
        assert_eq!(s.pieces.len(), 2);
        assert_eq!(xs(&s.pieces[0]), [0, 1, 2, 3, 4]);
        assert_eq!(xs(&s.pieces[1]), [4, 5, 6, 7, 8, 9, 10]);
        assert_eq!((s.pieces[0].ordinal, s.pieces[1].ordinal), (0, 1));
        assert_eq!((s.pieces[1].a, s.pieces[1].b), (0.4, 1.0));
        assert_eq!(s.pieces[0].to, "v4");
        assert_eq!(s.pieces[1].from, "v4");
    }

    /// The vertex wins over a slightly wrong `at`: the pieces meet on the
    /// connector, not a few metres off it.
    #[test]
    fn the_vertex_wins_over_an_imprecise_reference() {
        let s = split(
            &line(),
            &refs(&[("v0", 0.0), ("v4", 0.43), ("v10", 1.0)]),
            on_vertices,
        );
        assert_eq!(xs(&s.pieces[0]), [0, 1, 2, 3, 4]);
        assert_eq!(s.interpolated, 0);
    }

    /// A connector that is on no vertex is placed by its reference, and
    /// the pieces still end on the connector's own coordinates.
    #[test]
    fn a_connector_between_vertices_is_interpolated() {
        let mid = Coord {
            x: -122.6765,
            y: 45.52,
        };
        let locate = |id: &str| match id {
            "mid" => Some(mid),
            other => on_vertices(other),
        };
        let s = split(
            &line(),
            &refs(&[("v0", 0.0), ("mid", 0.35), ("v10", 1.0)]),
            locate,
        );
        assert_eq!((s.on_vertex, s.interpolated), (2, 1));
        assert_eq!(s.pieces.len(), 2);
        assert_eq!(s.pieces[0].line.0.len(), 5, "v0..v3 and the connector");
        assert_eq!(*s.pieces[0].line.0.last().unwrap(), mid);
        assert_eq!(s.pieces[1].line.0[0], mid);
        assert_eq!(s.pieces[1].line.0[1], vertex(4));
        assert_eq!(s.pieces[1].line.0.len(), 8);
    }

    /// A segment that starts and ends on one connector (a loop) and
    /// passes it in the middle too: each visit cuts at its own vertex.
    #[test]
    fn a_repeated_connector_cuts_at_each_visit() {
        let ring = LineString(vec![
            Coord { x: 0.0, y: 0.0 },
            Coord { x: 0.001, y: 0.0 },
            Coord { x: 0.001, y: 0.001 },
            Coord { x: 0.0, y: 0.001 },
            Coord { x: 0.0, y: 0.0 },
        ]);
        let locate = |id: &str| match id {
            "hub" => Some(Coord { x: 0.0, y: 0.0 }),
            "far" => Some(Coord { x: 0.001, y: 0.001 }),
            _ => None,
        };
        let s = split(
            &ring,
            &refs(&[("hub", 0.0), ("far", 0.5), ("hub", 1.0)]),
            locate,
        );
        assert_eq!(s.pieces.len(), 2);
        assert_eq!(s.pieces[0].line.0.len(), 3);
        assert_eq!(s.pieces[1].line.0.len(), 3);
        assert_eq!(
            (s.pieces[0].from.as_str(), s.pieces[1].to.as_str()),
            ("hub", "hub")
        );
        // And a closed loop on a single connector is one piece.
        let s = split(&ring, &refs(&[("hub", 0.0), ("hub", 1.0)]), locate);
        assert_eq!(s.pieces.len(), 1);
        assert_eq!(s.pieces[0].line.0.len(), 5);
    }

    /// F-09/F-35: a connector missing from a clipped extract costs the
    /// stretches on either side of it and nothing else, and the pieces
    /// that remain keep their ordinals.
    #[test]
    fn a_missing_connector_cuts_the_segment_there() {
        let locate = |id: &str| (id != "gone").then(|| on_vertices(id)).flatten();
        let s = split(
            &line(),
            &refs(&[
                ("v0", 0.0),
                ("v2", 0.2),
                ("gone", 0.5),
                ("v8", 0.8),
                ("v10", 1.0),
            ]),
            locate,
        );
        assert_eq!(s.lost, 2);
        assert_eq!(s.missing, ["gone"]);
        let kept: Vec<(usize, Vec<i64>)> = s.pieces.iter().map(|p| (p.ordinal, xs(p))).collect();
        assert_eq!(kept, [(0, vec![0, 1, 2]), (3, vec![8, 9, 10])]);
        // Missing at an end: only the last stretch goes.
        let s = split(
            &line(),
            &refs(&[("v0", 0.0), ("v5", 0.5), ("gone", 1.0)]),
            locate,
        );
        assert_eq!((s.pieces.len(), s.lost), (1, 1));
    }

    #[test]
    fn two_connectors_at_one_place_make_no_piece() {
        let locate = |id: &str| match id {
            "twin" => Some(vertex(4)),
            other => on_vertices(other),
        };
        let s = split(
            &line(),
            &refs(&[("v0", 0.0), ("v4", 0.4), ("twin", 0.4), ("v10", 1.0)]),
            locate,
        );
        assert_eq!(s.degenerate, 1);
        let ordinals: Vec<usize> = s.pieces.iter().map(|p| p.ordinal).collect();
        assert_eq!(ordinals, [0, 2]);
        // Nothing to cut: a line of no length, or fewer than two connectors.
        let flat = LineString(vec![vertex(0), vertex(0)]);
        assert!(
            split(&flat, &refs(&[("v0", 0.0), ("v0", 1.0)]), on_vertices)
                .pieces
                .is_empty()
        );
        assert!(split(&line(), &refs(&[("v0", 0.0)]), on_vertices)
            .pieces
            .is_empty());
    }

    fn rules(class: &str, restrictions: Value) -> Directions {
        directions(
            class,
            Some(&restrictions),
            0.0,
            1.0,
            &mut RuleTally::default(),
        )
    }

    #[test]
    fn no_rules_give_the_class_default_both_ways() {
        let d = directions("residential", None, 0.0, 1.0, &mut RuleTally::default());
        assert_eq!(
            (d.forward, d.backward, d.oneway),
            (Access::ALL, Access::ALL, false)
        );
        let d = rules("footway", json!([]));
        assert_eq!((d.forward, d.backward), (FOOT, FOOT));
        let d = rules("motorway", Value::Null);
        assert!(d.forward.car && !d.forward.foot);
    }

    /// The one-way street: cars and bicycles forward only, feet both ways.
    #[test]
    fn denied_backward_is_a_one_way_street() {
        let d = rules(
            "secondary",
            json!([{"access_type": "denied", "when": {"heading": "backward"}}]),
        );
        assert_eq!(d.forward, Access::ALL);
        assert_eq!(d.backward, FOOT);
        assert!(d.oneway);
        let d = rules(
            "secondary",
            json!([{"access_type": "denied", "when": {"heading": "forward"}}]),
        );
        assert_eq!((d.forward, d.backward), (FOOT, Access::ALL));
        assert!(d.oneway);
    }

    /// A bike lane on a one-way street does not make it two-way for
    /// bicycles: the most common pair of rules in downtown Portland.
    #[test]
    fn a_designation_does_not_undo_a_one_way() {
        let d = rules(
            "secondary",
            json!([
                {"access_type": "denied", "when": {"heading": "backward"}},
                {"access_type": "designated", "when": {"mode": ["bicycle"]}},
            ]),
        );
        assert_eq!((d.forward, d.backward), (Access::ALL, FOOT));
    }

    #[test]
    fn denied_with_modes_closes_those_modes() {
        let d = rules(
            "residential",
            json!([{"access_type": "denied", "when": {"mode": ["bicycle"]}}]),
        );
        let no_bike = Access {
            foot: true,
            bike: false,
            car: true,
        };
        assert_eq!((d.forward, d.backward, d.oneway), (no_bike, no_bike, false));
        let d = rules(
            "residential",
            json!([{"access_type": "denied", "when": {"mode": ["motor_vehicle"]}}]),
        );
        assert_eq!(d.forward, NO_CAR);
        // `vehicle` is every vehicle, pedalled or not.
        let d = rules(
            "residential",
            json!([{"access_type": "denied", "when": {"mode": ["vehicle"]}}]),
        );
        assert_eq!(d.forward, FOOT);
        let d = rules(
            "primary",
            json!([{"access_type": "denied", "when": {"mode": ["foot", "bicycle"]}}]),
        );
        assert_eq!(
            d.backward,
            Access {
                foot: false,
                bike: false,
                car: true
            }
        );
    }

    /// A rule about lorries or buses is not a rule about cars.
    #[test]
    fn modes_the_profiles_do_not_model_change_nothing() {
        let mut tally = RuleTally::default();
        let r = json!([
            {"access_type": "denied", "when": {"mode": ["hgv"]}},
            {"access_type": "designated", "when": {"mode": ["bus"]}},
        ]);
        let d = directions("residential", Some(&r), 0.0, 1.0, &mut tally);
        assert_eq!((d.forward, d.backward), (Access::ALL, Access::ALL));
        assert_eq!((tally.other_modes, tally.applied), (2, 0));
        // And a bus lane does not put cars on a pedestrian street.
        let d = rules(
            "pedestrian",
            json!([{"access_type": "allowed", "when": {"mode": ["bus"]}}]),
        );
        assert_eq!(d.forward, FOOT);
    }

    #[test]
    fn a_blanket_denial_closes_the_way_and_later_rules_reopen_it() {
        let d = rules("service", json!([{"access_type": "denied"}]));
        assert_eq!((d.forward, d.backward), (Access::NONE, Access::NONE));
        let d = rules(
            "unclassified",
            json!([
                {"access_type": "denied"},
                {"access_type": "allowed", "when": {"mode": ["foot"]}},
            ]),
        );
        assert_eq!((d.forward, d.backward), (FOOT, FOOT));
    }

    #[test]
    fn allowed_and_designated_open_the_modes_they_name() {
        let d = rules(
            "footway",
            json!([{"access_type": "designated", "when": {"mode": ["bicycle"]}}]),
        );
        assert_eq!(d.forward, NO_CAR);
        // "Allowed" of nobody in particular does not put cars on a footway.
        let d = rules("footway", json!([{"access_type": "allowed"}]));
        assert_eq!(d.forward, FOOT);
    }

    /// `access=private`: allowed only to the recognised few.
    #[test]
    fn allowed_for_the_recognised_few_is_closed_to_the_public() {
        let d = rules(
            "service",
            json!([{"access_type": "allowed", "when": {"recognized": ["as_private"]}}]),
        );
        assert_eq!(d.forward, Access::NONE);
        let d = rules(
            "pedestrian",
            json!([
                {"access_type": "designated", "when": {"mode": ["bicycle"]}},
                {"access_type": "allowed",
                 "when": {"recognized": ["as_private"], "mode": ["motor_vehicle"]}},
            ]),
        );
        assert_eq!(d.forward, NO_CAR);
        // Permissive access is access.
        let d = rules(
            "service",
            json!([{"access_type": "allowed", "when": {"recognized": ["as_permitted"]}}]),
        );
        assert_eq!(d.forward, Access::ALL);
        let d = rules(
            "track",
            json!([{"access_type": "allowed", "when": {"using": ["to_farm"]}}]),
        );
        assert_eq!(d.forward, Access::NONE);
    }

    #[test]
    fn conditional_rules_are_not_interpreted() {
        let mut tally = RuleTally::default();
        let r = json!([
            {"access_type": "allowed", "when": {"using": ["at_destination"]}},
            {"access_type": "allowed", "when": {"using": ["as_customer"], "mode": ["motor_vehicle"]}},
            {"access_type": "denied", "when": {"using": ["to_deliver"]}},
            {"access_type": "denied", "when": {"during": "Mo-Fr 07:00-09:00"}},
            {"access_type": "denied",
             "when": {"vehicle": [{"dimension": "height", "comparison": "greater_than",
                                   "value": 4.0, "unit": "m"}]}},
            {"access_type": "sometimes"},
            {"access_type": "denied", "between": [0.2]},
        ]);
        let d = directions("service", Some(&r), 0.0, 1.0, &mut tally);
        assert_eq!(
            (d.forward, d.backward, d.oneway),
            (Access::ALL, Access::ALL, false)
        );
        assert_eq!(
            tally,
            RuleTally {
                applied: 0,
                conditional: 5,
                other_modes: 0,
                elsewhere: 0,
                malformed: 2
            }
        );
    }

    /// A contraflow cycle lane: bicycles get back what they had.
    #[test]
    fn an_allowance_by_heading_reopens_a_direction() {
        let d = rules(
            "residential",
            json!([
                {"access_type": "denied", "when": {"heading": "backward"}},
                {"access_type": "allowed", "when": {"heading": "backward", "mode": ["bicycle"]}},
            ]),
        );
        assert_eq!(d.backward, NO_CAR);
        assert!(d.oneway);
        // A one-way for bicycles only is not a one-way street.
        let d = rules(
            "path",
            json!([
                {"access_type": "denied", "when": {"heading": "backward", "mode": ["bicycle"]}},
                {"access_type": "designated", "when": {"mode": ["foot", "bicycle"]}},
            ]),
        );
        assert_eq!((d.forward, d.backward, d.oneway), (NO_CAR, FOOT, false));
        // It cannot grant what the way does not have.
        let d = rules(
            "residential",
            json!([
                {"access_type": "denied", "when": {"mode": ["bicycle"]}},
                {"access_type": "denied", "when": {"heading": "backward"}},
                {"access_type": "allowed", "when": {"heading": "backward", "mode": ["bicycle"]}},
            ]),
        );
        assert!(!d.backward.bike && !d.forward.bike);
    }

    #[test]
    fn a_rule_scoped_by_between_applies_to_the_pieces_it_reaches() {
        let r = json!([
            {"access_type": "denied", "when": {"heading": "backward"}, "between": [0.0, 0.5]},
            {"access_type": "designated", "when": {"mode": ["bicycle"]}, "between": [0.4, 1.0]},
        ]);
        let mut tally = RuleTally::default();
        // The first half is one-way; the designation does not cover it.
        let d = directions("footway", Some(&r), 0.0, 0.5, &mut tally);
        assert_eq!((d.forward, d.backward, d.oneway), (FOOT, FOOT, true));
        assert_eq!((tally.applied, tally.elsewhere), (1, 1));
        // The second half is covered by the designation only.
        let d = directions("footway", Some(&r), 0.5, 1.0, &mut RuleTally::default());
        assert_eq!((d.forward, d.backward, d.oneway), (NO_CAR, NO_CAR, false));
        // A closing rule that reaches part of a piece closes the piece.
        let d = directions(
            "residential",
            Some(&json!([{"access_type": "denied", "between": [0.9, 1.0]}])),
            0.5,
            1.0,
            &mut RuleTally::default(),
        );
        assert_eq!(d.forward, Access::NONE);
    }

    #[test]
    fn speed_limits_convert_and_respect_scope() {
        let mph = max_speed_kph(
            Some(&json!([{"max_speed": {"value": 30, "unit": "mph"}}])),
            0.0,
            1.0,
        )
        .unwrap();
        assert!((mph - 48.280_32).abs() < 1e-9, "{mph}");
        assert_eq!(
            max_speed_kph(
                Some(&json!([{"max_speed": {"value": 50, "unit": "km/h"}}])),
                0.0,
                1.0
            ),
            Some(50.0)
        );
        // The rule that covers the piece, not the first in the list.
        let limits = json!([
            {"max_speed": {"value": 25, "unit": "mph"}, "between": [0.0, 0.5]},
            {"max_speed": {"value": 40, "unit": "mph"}, "between": [0.5, 1.0]},
        ]);
        let second = max_speed_kph(Some(&limits), 0.5, 1.0).unwrap();
        assert!((second - 64.373_76).abs() < 1e-9, "{second}");
        let first = max_speed_kph(Some(&limits), 0.0, 0.5).unwrap();
        assert!((first - 40.2336).abs() < 1e-9, "{first}");
        // Conditional limits, minimums and unknown units are not posted
        // limits for everyone.
        let scoped = json!([
            {"max_speed": {"value": 20, "unit": "mph"}, "when": {"mode": ["hgv"]}},
            {"min_speed": {"value": 40, "unit": "mph"}},
            {"max_speed": {"value": 10, "unit": "furlongs"}},
            {"max_speed": {"value": 35, "unit": "mph"}, "when": {}},
        ]);
        assert!((max_speed_kph(Some(&scoped), 0.0, 1.0).unwrap() - 56.327_04).abs() < 1e-9);
        let only_scoped = json!([
            {"max_speed": {"value": 20, "unit": "mph"}, "when": {"heading": "forward"}},
        ]);
        assert_eq!(max_speed_kph(Some(&only_scoped), 0.0, 1.0), None);
        assert_eq!(max_speed_kph(None, 0.0, 1.0), None);
        assert_eq!(max_speed_kph(Some(&json!([])), 0.0, 1.0), None);
    }

    #[test]
    fn surface_and_flags_follow_the_piece() {
        let surface = json!([
            {"value": "paved", "between": [0.0, 0.7]},
            {"value": "gravel", "between": [0.7, 1.0]},
        ]);
        assert_eq!(
            road_surface(Some(&surface), 0.0, 0.5).as_deref(),
            Some("paved")
        );
        assert_eq!(
            road_surface(Some(&surface), 0.8, 1.0).as_deref(),
            Some("gravel")
        );
        assert_eq!(
            road_surface(Some(&surface), 0.5, 1.0).as_deref(),
            Some("gravel")
        );
        assert_eq!(
            road_surface(Some(&json!([{"value": "paved"}])), 0.2, 0.3).as_deref(),
            Some("paved")
        );
        assert_eq!(road_surface(None, 0.0, 1.0), None);
        let flags = json!([
            {"values": ["is_bridge"], "between": [0.2, 0.4]},
            {"values": ["is_link", "is_bridge"]},
        ]);
        assert_eq!(road_flags(Some(&flags), 0.0, 0.5), ["is_bridge", "is_link"]);
        assert_eq!(road_flags(Some(&flags), 0.5, 1.0), ["is_bridge", "is_link"]);
        assert_eq!(
            road_flags(
                Some(&json!([{"values": ["is_tunnel"], "between": [0.0, 0.1]}])),
                0.5,
                1.0
            ),
            Vec::<String>::new()
        );
    }
}
