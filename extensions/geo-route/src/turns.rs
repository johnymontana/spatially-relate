//! Compile graph rules once against the selected directed network.
use crate::{load::read_all, Opts, Profile};
use relate_geo::network::{positions::Leg, turns::Policy, Network};
use relate_geo_child::{statements, Session};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Penalty {
    from: String,
    via: String,
    to: String,
    profile: String,
    unit: String,
    cost: f64,
}

pub fn parse(enabled: bool, raw: &str) -> Result<Vec<Penalty>, String> {
    if raw.is_empty() {
        return Ok(vec![]);
    }
    if !enabled {
        return Err("--turn-penalties needs --turns".into());
    }
    if raw.len() > 65536 {
        return Err("turn penalties exceed 64 KiB".into());
    }
    let data: Vec<Penalty> =
        serde_json::from_str(raw).map_err(|e| format!("--turn-penalties: {e}"))?;
    if data.iter().any(|p| !p.cost.is_finite() || p.cost < 0.) {
        return Err("turn costs must be nonnegative".into());
    }
    Ok(data)
}

fn exempt(profile: Profile, except: &str) -> bool {
    profile == Profile::Walk
        || except.split(';').any(|e| match e.trim() {
            "vehicle" => true,
            "bicycle" => profile == Profile::Bike,
            "motorcar" | "motor_vehicle" => profile == Profile::Drive,
            _ => false,
        })
}

pub fn compile(
    session: &mut impl Session,
    opts: &Opts,
    net: &mut Network,
    mut policy: Policy,
    sources: &HashMap<String, String>,
) -> Result<(), String> {
    let mut keys = HashMap::new();
    let mut between: HashMap<(&str, &str), Vec<&str>> = HashMap::new();
    for id in 0..net.arc_count() {
        let a = net.arc(id);
        let key = a
            .key
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or("--turns requires a key on every loaded arc")?;
        if keys.insert(key, id).is_some() {
            return Err(format!("duplicate arc key {key} in --turns"));
        }
        between
            .entry((net.key(a.from), net.key(a.to)))
            .or_default()
            .push(key);
    }
    for pen in &opts.penalties {
        if pen.profile != opts.costing.profile.as_str() || pen.unit != opts.costing.unit() {
            return Err("turn penalty profile and unit must match the requested costing".into());
        }
        let arc = |key: &str| {
            keys.get(key)
                .map(|&id| net.arc(id))
                .ok_or_else(|| format!("unknown penalty arc {key}"))
        };
        if net.key(arc(&pen.from)?.to) != pen.via || net.key(arc(&pen.to)?.from) != pen.via {
            return Err("penalty arcs do not meet at via in travel order".into());
        }
        let row = policy.rules.entry(pen.from.clone()).or_default();
        if row.penalties.insert(pen.to.clone(), pen.cost).is_some() {
            return Err("duplicate turn penalty".into());
        }
    }
    let stmt = statements::route::turns(&opts.node_label).map_err(|e| e.to_string())?;
    read_all(session, &stmt, 4096, |row| {
        let get = |s: &str| row[s].as_str().unwrap_or_default();
        if exempt(opts.costing.profile, get("exceptModes")) {
            policy.exempt += 1;
            return;
        }
        let only = get("rule") == "ONLY_TURN";
        let resolve = |a: &str, b: &str, way: &str| {
            let mut matching = between
                .get(&(a, b))?
                .iter()
                .copied()
                .filter(|k| *k == way || sources.get(*k).is_some_and(|src| src == way));
            let first = matching.next()?;
            matching.next().is_none().then_some(first)
        };
        let Some(incoming) = resolve(get("a"), get("via"), get("fromWay")) else {
            policy.unresolved += 1;
            return;
        };
        let rule = policy.rules.entry(incoming.to_string()).or_default();
        let Some(outgoing) = resolve(get("via"), get("b"), get("toWay")) else {
            policy.unresolved += 1;
            rule.unresolved_only |= only;
            return;
        };
        if only {
            rule.only.insert(outgoing.to_string());
        } else {
            rule.forbidden.insert(outgoing.to_string());
        }
        policy.applied += 1;
    })?;
    net.set_turn_policy(policy);
    Ok(())
}

fn direction(net: &Network, previous: usize, outgoing: usize, policy: &Policy) -> &'static str {
    let a = net.arc(previous);
    let b = net.arc(outgoing);
    if a.from == b.to {
        return "u-turn";
    }
    let circle = |key: Option<&str>| key.is_some_and(|k| policy.circles.contains(k));
    match (circle(a.key.as_deref()), circle(b.key.as_deref())) {
        (true, false) => return "leave-roundabout",
        (false, true) => return "enter-roundabout",
        (true, true) => return "follow-roundabout",
        _ => {}
    }
    let line1 = net.arc_line(previous);
    let line2 = net.arc_line(outgoing);
    let u = line1[line1.len() - 1];
    let v = line2[0];
    let Some(p) = line1.iter().rev().find(|p| **p != u) else {
        return "unknown";
    };
    let Some(q) = line2.iter().find(|q| **q != v) else {
        return "unknown";
    };
    let radians = |dx: f64, dy: f64| {
        let x = if net.space() == relate_geo::Space::Geographic {
            ((dx + 180.).rem_euclid(360.) - 180.) * u.y.to_radians().cos()
        } else {
            dx
        };
        dy.atan2(x)
    };
    let delta = (radians(q.x - v.x, q.y - v.y) - radians(u.x - p.x, u.y - p.y)).to_degrees();
    let change = (delta + 180.).rem_euclid(360.) - 180.;
    if change.abs() < 25. {
        "continue"
    } else if change > 0. {
        "left"
    } else {
        "right"
    }
}

/// One instruction per outgoing span. Carry the arrival through empty legs.
pub fn maneuvers(net: &Network, leg: &Leg, previous: &mut Option<usize>, unit: &str) -> Vec<Value> {
    let Some(policy) = net.turn_policy() else {
        return vec![];
    };
    let mut moves = Vec::new();
    for span in &leg.spans {
        let a = net.arc(span.arc);
        let outgoing = a.key.as_deref().expect("validated turn keys");
        let incoming = previous.and_then(|id| net.arc(id).key.as_deref());
        let continuation = span.start > 0. && *previous == Some(span.arc);
        let (kind, cost) = match *previous {
            None => ("depart", 0.),
            Some(_) if continuation => ("continue", 0.),
            Some(id) => (
                direction(net, id, span.arc, policy),
                policy
                    .transition(incoming.unwrap(), outgoing)
                    .expect("legal transition"),
            ),
        };
        let at = net.coord(a.from);
        moves.push(json!({"incoming":incoming,"outgoing":outgoing,"kind":kind,
          "via":(span.start==0.).then(||net.key(a.from)),
          "at":(span.start==0.).then_some([at.x,at.y]),"startFraction":span.start,
          "roadName":policy.names.get(outgoing),"travelCost":span.cost(net),"turnCost":cost,"unit":unit}));
        *previous = Some(span.arc);
    }
    moves
}
