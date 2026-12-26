//! Read-only bounded walking over an explicitly surveyed pedestrian graph.
//! Node identity includes the level through a unique key. No geometric snap.
mod service;
use crate::{Files, Opts, Outcome};
use relate_geo_child::{request, statements, Session};
use serde::Deserialize;
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    from: String,
    to: String,
    profile: String,
    #[serde(default)]
    unknown: Unknown,
    #[serde(default)]
    unknown_penalty_s: Option<i64>,
    #[serde(default)]
    max_walk_s: Option<i64>,
    #[serde(default)]
    transit: Option<service::Transit>,
    #[serde(skip)]
    json: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Unknown {
    #[default]
    Exclude,
    Penalize,
}

impl Request {
    fn budget(&self) -> i64 {
        self.max_walk_s.unwrap_or(1800)
    }
    fn penalty(&self) -> i64 {
        self.unknown_penalty_s.unwrap_or(120)
    }
    pub fn parse(raw: &str, json: bool) -> Result<Self, String> {
        let mut r: Self = serde_json::from_str(&request::read(raw)?)
            .map_err(|e| format!("invalid access request: {e}"))?;
        if r.from.trim().is_empty()
            || r.to.trim().is_empty()
            || r.from == r.to
            || !matches!(r.profile.as_str(), "wheelchair" | "walk")
        {
            return Err(
                "access requires distinct from and to keys and a walk or wheelchair profile".into(),
            );
        }
        if !(1..=14400).contains(&r.budget())
            || !(1..=3600).contains(&r.penalty())
            || (r.unknown == Unknown::Exclude && r.unknown_penalty_s.is_some())
        {
            return Err(
                "use maxWalkS 1..14400 and unknownPenaltyS 1..3600 only with unknown=penalize"
                    .into(),
            );
        }
        r.json = json;
        Ok(r)
    }
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Point {
    key: String,
    kind: String,
    level: i32,
    frame: String,
}
struct Link {
    a: String,
    b: String,
    seconds: i64,
    metres: f64,
    unknown: bool,
    detail: Value,
}

struct Graph {
    nodes: BTreeMap<String, Point>,
    links: Vec<Link>,
    reviews: Vec<Value>,
    counts: BTreeMap<&'static str, usize>,
}

fn read(session: &mut impl Session, stmt: &str, cap: usize) -> Result<Vec<Value>, String> {
    let mut items = vec![];
    let mut after = -1;
    loop {
        let (mut page, next) = session.read_page(stmt, after, 512).map_err(String::from)?;
        if items.len() + page.len() > cap {
            return Err(format!(
                "access scope exceeds {cap} records, prepare a smaller region"
            ));
        }
        items.append(&mut page);
        let Some(cursor) = next else { return Ok(items) };
        if cursor <= after {
            return Err("nonadvancing access cursor".into());
        }
        after = cursor;
    }
}

fn key(row: &Value, field: &str) -> Result<String, String> {
    row[field]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 192)
        .map(str::to_string)
        .ok_or_else(|| format!("access needs a nonempty {field} of at most 192 bytes"))
}

// Negative evidence wins, even in a record with other evidence missing.
fn assess(row: &Value, r: &Request) -> (&'static str, &'static str) {
    let flag = |k: &str| row[k].as_bool();
    if flag("barrier") == Some(true) {
        return ("blocked", "barrier");
    }
    if flag(&r.profile) == Some(false) {
        return ("blocked", "mode-excluded");
    }
    let chair = r.profile == "wheelchair";
    let limit = [
        ("gradePct", 8.0, "steep"),
        ("curbCm", 2.0, "high-curb"),
        ("widthM", 0.90, "narrow"),
    ];
    if chair {
        if flag("stairs") == Some(true) {
            return ("blocked", "stairs");
        }
        for (field, bound, why) in limit {
            if let Some(x) = row[field].as_f64() {
                if field == "widthM" && x < bound || field != "widthM" && x.abs() > bound {
                    return ("blocked", why);
                }
            }
        }
    }
    if flag("barrier").is_none() {
        return ("unknown", "missing-barrier");
    }
    if flag(&r.profile).is_none() {
        return ("unknown", "missing-mode");
    }
    if chair {
        if flag("stairs").is_none() {
            return ("unknown", "missing-stairs");
        }
        for (field, reason) in [
            ("gradePct", "missing-grade"),
            ("curbCm", "missing-curb"),
            ("widthM", "missing-width"),
        ] {
            if row[field].as_f64().is_none() {
                return ("unknown", reason);
            }
        }
    }
    ("verified", "within-policy")
}

impl Graph {
    fn load(session: &mut impl Session, r: &Request) -> Result<Self, String> {
        let stmt = statements::paged_read("AccessPoint", &["kind", "level", "frame"], None)
            .map_err(|e| e.to_string())?;
        let mut nodes = BTreeMap::new();
        let mut frame = None;
        for row in read(session, &stmt, 10000)? {
            let p: Point =
                serde_json::from_value(row).map_err(|e| format!("invalid AccessPoint: {e}"))?;
            if p.key.trim().is_empty()
                || p.kind.trim().is_empty()
                || p.frame.trim().is_empty()
                || frame.get_or_insert_with(|| p.frame.clone()) != &p.frame
                || nodes.insert(p.key.clone(), p).is_some()
            {
                return Err(
                    "AccessPoint needs distinct keys, kinds, levels and one common frame".into(),
                );
            }
        }
        if !nodes.contains_key(&r.from) || !nodes.contains_key(&r.to) {
            return Err("unknown AccessPoint endpoint".into());
        }
        let mut graph = Self {
            nodes,
            links: vec![],
            reviews: vec![],
            counts: BTreeMap::new(),
        };
        let mut seen = BTreeSet::new();
        let mut rows = read(session, statements::route::access_links(), 20000)?;
        rows.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
        for row in rows {
            let id = key(&row, "key")?;
            let source = key(&row, "source")?;
            let kind = key(&row, "kind")?;
            let (a, b) = (key(&row, "a")?, key(&row, "b")?);
            let node = |k: &str| graph.nodes.get(k).ok_or("missing AccessPoint");
            let (u, v) = (node(&a)?, node(&b)?);
            if !seen.insert(id.clone())
                || a == b
                || (u.level != v.level && !matches!(kind.as_str(), "lift" | "stairs" | "ramp"))
            {
                return Err(
                    "ACCESS needs a unique directed key and explicit vertical links".into(),
                );
            }
            let seconds = row["seconds"]
                .as_i64()
                .filter(|s| (1..=86400).contains(s))
                .ok_or("expected positive ACCESS seconds up to one day")?;
            let metres = row["lengthM"]
                .as_f64()
                .filter(|m| (0.0..=100000.).contains(m))
                .ok_or("invalid ACCESS lengthM")?;
            for field in ["stairs", "barrier", "walk", "wheelchair"] {
                if !row[field].is_null() && !row[field].is_boolean() {
                    return Err(format!("expected boolean or missing ACCESS {field}"));
                }
            }
            for field in ["widthM", "curbCm", "gradePct"] {
                if !row[field].is_null()
                    && row[field]
                        .as_f64()
                        .is_none_or(|x| field != "gradePct" && x < 0.)
                {
                    return Err(format!("invalid ACCESS measurement {field}"));
                }
            }
            let (mut status, mut reason) = assess(&row, r);
            if r.profile == "wheelchair" && kind == "stairs" {
                status = "blocked";
                reason = "stairs";
            }
            let unknown = status == "unknown";
            let allowed = status == "verified" || (unknown && r.unknown == Unknown::Penalize);
            let extra = if allowed && unknown { r.penalty() } else { 0 };
            let detail = json!({"key":id,"source":source,"kind":kind,"from":a,"to":b,
              "fromLevel":u.level,"toLevel":v.level,"fromKind":u.kind,"toKind":v.kind,
              "gradePct":row["gradePct"],"curbCm":row["curbCm"],"widthM":row["widthM"],
              "barrier":row["barrier"],"stairs":row["stairs"],"modeAllowed":row[&r.profile],
              "lengthM":metres,"seconds":seconds,"penaltyS":extra,"status":status,"reason":reason,"eligible":allowed});
            *graph.counts.entry(status).or_default() += 1;
            if status != "verified" && graph.reviews.len() < 32 {
                graph.reviews.push(detail.clone())
            }
            if allowed {
                graph.links.push(Link {
                    a,
                    b,
                    seconds: seconds + extra,
                    metres,
                    unknown,
                    detail,
                });
            }
        }
        Ok(graph)
    }

    /// Reverse labels accumulate egress in forward travel order.
    fn search(&self, origin: &str, reverse: bool, budget: i64) -> Tree {
        let mut adj: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, e) in self.links.iter().enumerate() {
            adj.entry(if reverse { &e.b } else { &e.a })
                .or_default()
                .push(i);
        }
        let mut tree = Tree {
            reverse,
            labels: BTreeMap::from([(origin.to_owned(), (0, None))]),
        };
        let mut queue = BinaryHeap::from([Reverse((0, origin.to_owned()))]);
        while let Some(Reverse((t, at))) = queue.pop() {
            if t != tree.labels[&at].0 {
                continue;
            }
            for &id in adj.get(at.as_str()).into_iter().flatten() {
                let e = &self.links[id];
                let dest = if reverse { &e.a } else { &e.b };
                let next = t + e.seconds;
                if next <= budget && tree.labels.get(dest).is_none_or(|(cost, _)| *cost > next) {
                    tree.labels.insert(dest.clone(), (next, Some(id)));
                    queue.push(Reverse((next, dest.clone())));
                }
            }
        }
        tree
    }
}

struct Tree {
    reverse: bool,
    labels: BTreeMap<String, (i64, Option<usize>)>,
}
impl Tree {
    fn path(&self, graph: &Graph, key: &str) -> Option<Value> {
        let (seconds, mut previous) = *self.labels.get(key)?;
        let mut links = vec![];
        let mut metres = 0.;
        let mut unknown = false;
        while let Some(i) = previous {
            let e = &graph.links[i];
            unknown |= e.unknown;
            metres += e.metres;
            links.push(&e.detail);
            previous = self.labels[if self.reverse { &e.b } else { &e.a }].1;
        }
        if !self.reverse {
            links.reverse()
        }
        Some(
            json!({"status":if unknown{"unknown"}else{"verified"},"seconds":seconds,"lengthM":metres,"links":links}),
        )
    }
}

pub(crate) fn run(session: &mut impl Session, opts: &Opts, r: &Request) -> Result<Outcome, String> {
    let graph = Graph::load(session, r)?;
    let search = graph.search(&r.from, false, r.budget());
    let mut result = if let Some(t) = &r.transit {
        t.plan(session, &graph, r, &search)?
    } else {
        search
            .path(&graph, &r.to)
            .unwrap_or_else(|| json!({"reason":"no-eligible-path"}))
    };
    result["ok"] = json!(result["reason"].is_null());
    result["accessRevision"] = json!(opts.revision);
    result["frame"] = json!(graph.nodes[&r.from].frame);
    result["profile"] = json!(r.profile);
    result["from"] = json!(r.from);
    result["to"] = json!(r.to);
    result["maxWalkS"] = json!(r.budget());
    result["review"] = json!(graph.reviews);
    result["linkCounts"] = json!(graph.counts);
    result["reviewTruncated"] = json!(
        graph.counts.get("unknown").copied().unwrap_or(0)
            + graph.counts.get("blocked").copied().unwrap_or(0)
            > graph.reviews.len()
    );
    let encoded = result.to_string();
    if encoded.len() > 768 * 1024 {
        return Err("access result exceeds 768 KiB, narrow the region".into());
    }
    let mut d = crate::diagnostics::initial(opts);
    d["outcome"] = json!("ready");
    d["accessIncluded"] = json!(true);
    d["approachM"] = result["lengthM"].clone();
    if r.transit.is_some() {
        d["service"] = result["service"].clone();
        d["approachM"] = result["access"]["lengthM"].clone();
        d["egressM"] = result["egress"]["lengthM"].clone();
        if d["service"]["coverage"] != "complete" {
            session.run().warn("Timetable coverage is incomplete. A faster or missing service may be outside the supplied calls.".to_string());
        }
    }
    d["profile"] = json!(r.profile);
    d["unit"] = json!("s");
    d["reachedAccessPoints"] = json!(search.labels.len());
    session.run().detail("diagnostics", d);
    session.run().detail("result", result);
    Ok((
        if r.json || matches!(opts.files, Files::Memory(_)) {
            "access complete".into()
        } else {
            encoded
        },
        vec![],
    ))
}
