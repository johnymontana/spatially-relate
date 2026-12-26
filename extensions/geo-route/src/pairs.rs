//! `--mode pairs`: one shortest path per row of a CSV, written as
//! `(:RoutePath)` nodes (and `ROUTE_STEP` relationships with `--steps`).

use relate_geo::model::Feature;
use relate_geo::network::positions::{Leg, Pin, Position};
use relate_geo::network::{Network, Path as NetPath, Snapper};
use relate_geo_child::{statements, Session};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::Path;

use crate::{
    exec_keyed, fmt_num, parse_endpoint, write_out, Endpoint, Files, Opts, Outcome, Street,
};

/// Paths computed between flushes to the store.
const BATCH: usize = 500;

/// Read a `--pairs` CSV: `fromKey,toKey` or
/// `fromLon,fromLat,toLon,toLat` columns (header names case-insensitive).
pub fn read_pairs(path: &Path) -> Result<Vec<(Endpoint, Endpoint)>, String> {
    let rdr =
        csv::Reader::from_path(path).map_err(|e| format!("--pairs {}: {e}", path.display()))?;
    parse_pairs(rdr, path)
}

/// The same read over CSV text a host supplied in memory; `path` is the
/// `--pairs` value, used as the name in messages.
pub fn read_pairs_text(text: &str, path: &Path) -> Result<Vec<(Endpoint, Endpoint)>, String> {
    parse_pairs(csv::Reader::from_reader(text.as_bytes()), path)
}

fn parse_pairs<R: std::io::Read>(
    mut rdr: csv::Reader<R>,
    path: &Path,
) -> Result<Vec<(Endpoint, Endpoint)>, String> {
    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| format!("--pairs {}: {e}", path.display()))?
        .iter()
        .map(|s| s.trim().to_string())
        .collect();
    let col = |n: &str| headers.iter().position(|h| h.eq_ignore_ascii_case(n));
    let coords = (col("fromLon"), col("fromLat"), col("toLon"), col("toLat"));
    let keys = (col("fromKey"), col("toKey"));
    let mut out = Vec::new();
    for (i, rec) in rdr.records().enumerate() {
        let rec = rec.map_err(|e| format!("--pairs {} row {}: {e}", path.display(), i + 1))?;
        let get = |c: usize| rec.get(c).unwrap_or("").trim().to_string();
        match (coords, keys) {
            ((Some(a), Some(b), Some(c), Some(d)), _) => out.push((
                parse_endpoint(&format!("{},{}", get(a), get(b))),
                parse_endpoint(&format!("{},{}", get(c), get(d))),
            )),
            (_, (Some(a), Some(b))) => out.push((Endpoint::Key(get(a)), Endpoint::Key(get(b)))),
            _ => {
                return Err(format!(
                    "--pairs {} needs fromKey,toKey or fromLon,fromLat,toLon,toLat columns, \
                     got {headers:?}",
                    path.display()
                ))
            }
        }
    }
    Ok(out)
}

/// Junction keys remain unchanged. Interior keys identify one source
/// direction and fraction, independently of the actual traversal.
pub fn position_key(net: &Network, pin: &Pin) -> String {
    match pin.position {
        Position::Junction(n) => net.key(n).to_owned(),
        Position::Interior(id, f) => format!(
            "edge/{}/{}",
            net.arc(id).key.as_deref().unwrap_or(""),
            fmt_num(f)
        ),
    }
}

fn resolve(
    net: &Network,
    snapper: &Snapper<'_>,
    end: &Endpoint,
    opts: &Opts,
) -> Result<Pin, String> {
    match end {
        Endpoint::Key(k) => net
            .node(k)
            .map(|node| net.junction_pin(node))
            .ok_or_else(|| format!("no :{} node with key '{k}'", opts.node_label)),
        Endpoint::At(c) => snapper.pin(*c, opts.edge_snap).ok_or_else(|| {
            format!(
                "{},{} is farther than {} m from the network{}",
                c.x,
                c.y,
                fmt_num(opts.max_snap_m),
                Street::frame_hint(opts)
            )
        }),
    }
}

/// The key of the path between two junctions under this run's costing.
pub fn path_key(origin: &str, dest: &str, opts: &Opts) -> String {
    format!("route/{origin}/{dest}/{}", opts.costing.key_part())
}

/// A path's geometry: its arcs' lines stitched, or the junction's point
/// when the path does not move.
pub fn path_geometry(net: &Network, path: &NetPath) -> geo::Geometry<f64> {
    let line = net.path_line(path);
    if line.len() >= 2 {
        geo::Geometry::LineString(geo::LineString(line))
    } else {
        geo::Geometry::Point(geo::Point(net.coord(path.nodes[0])))
    }
}

/// One computed path, ready to write.
struct Computed {
    key: String,
    row: Value,
    steps: Vec<Value>,
    feature: Feature,
}

#[derive(Default)]
struct Batch {
    /// Keys whose earlier steps must go before the new ones land.
    rewritten: Vec<String>,
    /// Keys of pairs that have no path any more: the earlier path goes.
    gone: Vec<String>,
    rows: Vec<Value>,
    steps: Vec<Value>,
}

/// Ship one batch; `Ok(false)` when the store ran out of room.
fn flush(
    session: &mut impl Session,
    opts: &Opts,
    batch: &mut Batch,
    write_steps: bool,
) -> Result<bool, String> {
    let b = std::mem::take(batch);
    exec_keyed(
        session,
        statements::route::delete_route_steps(),
        &b.rewritten,
        &Map::new(),
    )?;
    exec_keyed(
        session,
        statements::route::delete_route_paths(),
        &b.gone,
        &Map::new(),
    )?;
    let stmt = opts.result_statement(statements::route::ROUTE_PATH)?;
    let report = session
        .write("paths", &stmt, b.rows.into_iter())
        .map_err(String::from)?;
    if !report.complete() {
        return Ok(false);
    }
    if write_steps && !b.steps.is_empty() {
        let stmt = (if opts.turns {
            statements::route::merge_maneuver(&opts.node_label)
        } else {
            statements::route::merge_route_step(&opts.node_label)
        })
        .map_err(|e| e.to_string())?;
        let report = session
            .write("steps", &stmt, b.steps.into_iter())
            .map_err(String::from)?;
        if !report.complete() {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn run(
    session: &mut impl Session,
    opts: &Opts,
    street: &Street,
    csv: &Path,
    steps: bool,
) -> Result<Outcome, String> {
    let pairs = match &opts.files {
        Files::Disk => read_pairs(csv)?,
        Files::Memory(files) => match &files.borrow().pairs {
            Some(text) => read_pairs_text(text, csv)?,
            None => return Err(format!("--pairs {}: no pairs were supplied", csv.display())),
        },
    };
    let net = &street.net;
    let snapper = street.snapper(opts);
    let heuristic = opts.costing.metres_per_unit().map(|m| net.heuristic(m));
    session.run().detail(
        "search",
        if opts.turns {
            "turn-dijkstra"
        } else if heuristic.is_some() {
            "astar"
        } else {
            "dijkstra"
        },
    );

    let mut seen: HashSet<String> = HashSet::new();
    let mut batch = Batch::default();
    let mut features = Vec::new();
    let mut computed = 0u64;
    let mut unreachable = 0u64;
    let mut prohibited = 0u64;
    // Positions outside a framed network's extent: one warning for all.
    let mut outside: Vec<String> = Vec::new();
    let (mut outside_extent, mut missing, mut unsnapped) = (0u64, 0u64, 0u64);
    for (i, (from, to)) in pairs.iter().enumerate() {
        let n = i + 1;
        // A longitude and latitude on a network in a frame is refused
        // where the frame can tell (`Street::check_position`).
        let mut refused = None;
        for end in [from, to] {
            if let Endpoint::At(c) = end {
                outside_extent += u64::from(crate::diagnostics::outside(street, c.x, c.y));
                match street.check_position(&snapper, *c) {
                    Ok(Some(note)) => outside.push(note),
                    Ok(None) => {}
                    Err(why) => refused = Some(why),
                }
            }
        }
        if let Some(why) = refused {
            session.run().skip(format!("pair {n}: {why}"));
            continue;
        }
        let (a, b) = match (
            resolve(net, &snapper, from, opts),
            resolve(net, &snapper, to, opts),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(why), _) | (_, Err(why)) => {
                if [from, to]
                    .iter()
                    .any(|p| matches!(p,Endpoint::Key(key) if net.node(key).is_none()))
                {
                    missing += 1
                } else {
                    unsnapped += 1
                }
                session.run().skip(format!("pair {n}: {why}"));
                continue;
            }
        };
        if let Some(d) = session.run().details_mut().get_mut("diagnostics") {
            for m in [a.approach_m, b.approach_m].into_iter().flatten() {
                crate::diagnostics::add_approach(d, m);
            }
        }
        let missing_key = |pin: &Pin| match pin.position {
            Position::Interior(id, _) => net.arc(id).key.as_deref().is_none_or(str::is_empty),
            Position::Junction(_) => false,
        };
        if missing_key(&a) || missing_key(&b) {
            session.run().skip(format!(
                "pair {n}: edge snapping needs a stable segment key"
            ));
            continue;
        }
        let (origin, dest) = (position_key(net, &a), position_key(net, &b));
        let key = if opts.edge_snap {
            let identity = |p: Pin| match p.position {
                Position::Junction(j) => json!([net.key(j)]),
                Position::Interior(id, f) => json!([net.arc(id).key.as_deref(), f]),
            };
            format!(
                "route-edge/{}/{}",
                json!([identity(a), identity(b)]),
                opts.costing.key_part()
            )
        } else {
            path_key(&origin, &dest, opts)
        };
        let key = if opts.turns {
            format!("route-turns/{}", json!([opts.revision, key]))
        } else {
            key
        };
        if !seen.insert(key.clone()) {
            let kind = if opts.edge_snap {
                "positions"
            } else {
                "junctions"
            };
            session.run().skip(format!(
                "pair {n}: the same {kind} as an earlier pair ({origin} to {dest})"
            ));
            continue;
        }
        let route = relate_geo::network::positions::route(net, &[a, b], heuristic.as_ref(), &[]);
        let Ok(mut legs) = route else {
            if opts.turns && net.leg(a.position, b.position, None, &[]).is_some() {
                prohibited += 1
            }
            unreachable += 1;
            batch.gone.push(key);
            session.run().skip(format!(
                "pair {n}: no {} path from {origin} to {dest}",
                opts.costing.profile.as_str()
            ));
            continue;
        };
        let path = legs.pop().unwrap();
        let c = match compute(net, &path, &key, &a, &b, opts) {
            Ok(c) => c,
            Err(why) => {
                session.run().skip(format!("pair {n}: {why}"));
                continue;
            }
        };
        computed += 1;
        if opts.out.is_some() {
            features.push(c.feature);
        }
        if opts.write {
            batch.rewritten.push(c.key);
            batch.rows.push(c.row);
            batch.steps.extend(c.steps);
            if batch.rows.len() >= BATCH && !flush(session, opts, &mut batch, steps)? {
                break;
            }
        }
    }
    if opts.write && !session.stopped() {
        // Whether the store has room left shows in the run's status.
        let _room = flush(session, opts, &mut batch, steps)?;
    }
    if let Some(out) = &opts.out {
        write_out(opts, out, features)?;
    }
    if let Some(first) = outside.first() {
        session.run().warn(match outside.len() {
            1 => first.clone(),
            n => format!("{n} positions are outside the network's extent; the first: {first}"),
        });
    }
    if let Some(d) = session.run().details_mut().get_mut("diagnostics") {
        d["outsideExtent"] = json!(outside_extent);
        d["prohibited"] = json!(prohibited);
        d["unsnapped"] = json!(unsnapped);
        d["unknownJunctions"] = json!(missing);
        if missing > 0 {
            d["outcome"] = json!("unknown-junction");
        }
    }
    session.run().detail("pairs", pairs.len() as u64);
    session.run().detail("paths", computed);
    session.run().detail("unreachable", unreachable);

    let how = format!(
        "{} by {}",
        opts.costing.profile.as_str(),
        opts.costing.weight_name()
    );
    if !opts.write {
        let out = opts.out.as_ref().expect("--no-write requires --out");
        return Ok((
            format!(
                "computed {computed} route paths of {} pairs ({how}) to {}; nothing written to \
                 the store",
                pairs.len(),
                out.display()
            ),
            vec![],
        ));
    }
    let paths = session.run_ref().phase("paths");
    let step_phase = session.run_ref().phase("steps");
    let mut message = format!(
        "merged {} route paths ({} created) of {} pairs ({how})",
        paths.rows_sent,
        paths.counts.nodes_created,
        pairs.len()
    );
    if steps {
        message.push_str(&format!(
            ", {} ROUTE_STEP relationships ({} created)",
            step_phase.rows_sent, step_phase.counts.relationships_created
        ));
    }
    if unreachable > 0 {
        message.push_str(&format!(", {unreachable} unreachable"));
    }
    let n = &opts.node_label;
    Ok((
        message,
        vec![
            "MATCH (p:RoutePath) RETURN p.key, p.profile, p.weight, round(p.cost) AS cost, p.unit, round(p.lengthM) AS m ORDER BY p.key LIMIT 25".into(),
            format!("MATCH (p:RoutePath)-[s:ROUTE_STEP]->(j:`{n}`) RETURN p.key, s.seq, j.key ORDER BY p.key, s.seq LIMIT 25"),
        ],
    ))
}

fn compute(
    net: &Network,
    path: &Leg,
    key: &str,
    a: &Pin,
    b: &Pin,
    opts: &Opts,
) -> Result<Computed, String> {
    let geometry = if !opts.edge_snap {
        path_geometry(
            net,
            &NetPath {
                nodes: path.nodes.clone(),
                arcs: path.spans.iter().map(|s| s.arc).collect(),
                cost: path.cost,
            },
        )
    } else {
        let line = net.leg_line(path, a, b).map_err(|e| e.to_string())?;
        if line.0.len() > 1 {
            geo::Geometry::LineString(line)
        } else {
            geo::Geometry::Point(geo::Point(a.at))
        }
    };
    let stored = opts.stored(&geometry)?;
    let (origin, dest) = (position_key(net, a), position_key(net, b));
    let mut props = opts.costing.props(path.cost);
    props.insert("originKey".into(), json!(origin));
    props.insert("destKey".into(), json!(dest));
    props.insert("nodes".into(), json!(path.nodes.len() as i64));
    if let Some(m) = a.approach_m {
        props.insert("originSnapM".into(), json!(m));
    }
    if let Some(m) = b.approach_m {
        props.insert("destSnapM".into(), json!(m));
    }
    if opts.edge_snap {
        props.insert("snapMode".into(), json!("edge"));
        props.insert("networkLengthM".into(), json!(path.length_m));
        for (name, pin) in [("origin", a), ("dest", b)] {
            if let Position::Interior(id, f) = pin.position {
                props.insert(
                    format!("{name}SegmentKey"),
                    json!(net.arc(id).key.as_deref()),
                );
                props.insert(format!("{name}Fraction"), json!(f));
            }
        }
    }
    let instructions = crate::turns::maneuvers(net, path, &mut None, opts.costing.unit());
    if opts.turns {
        let travel = path.spans.iter().map(|s| s.cost(net)).sum::<f64>();
        let penalty = instructions
            .iter()
            .map(|m| m["turnCost"].as_f64().unwrap())
            .sum::<f64>();
        props.insert("travelCost".into(), json!(travel));
        props.insert("turnCost".into(), json!(penalty));
        props.insert("turns".into(), json!(true));
        props.insert("networkRevision".into(), json!(opts.revision));
        if opts.costing.unit() == "m" {
            props.insert("distanceM".into(), json!(travel));
        }
    }
    let shift = usize::from(matches!(a.position, Position::Interior(..)));
    let steps = path
        .nodes
        .iter()
        .enumerate()
        .map(|(seq, node)| {
            let mut row = json!({"path": key, "seq": seq as i64, "node": net.key(*node)});
            if opts.turns {
                if let Some(m) = instructions.get(seq + shift) {
                    for k in [
                        "incoming",
                        "outgoing",
                        "roadName",
                        "kind",
                        "travelCost",
                        "turnCost",
                        "unit",
                    ] {
                        row[k] = m[k].clone();
                    }
                } else {
                    row["kind"] = json!("arrive");
                    row["incoming"] = instructions
                        .last()
                        .map(|m| m["outgoing"].clone())
                        .unwrap_or_default();
                }
            }
            row
        })
        .collect();
    let mut out_props = props.clone();
    if opts.turns {
        let mut maneuvers = instructions;
        if let Some(first) = maneuvers.first_mut() {
            first["at"] = json!([a.at.x, a.at.y]);
        }
        out_props.insert("maneuvers".into(), json!(maneuvers));
    }
    if let Some(m) = stored.length_m {
        out_props.insert("lengthM".into(), json!(m));
    }
    Ok(Computed {
        key: key.to_string(),
        row: opts.result_row(&stored, key, props),
        steps,
        feature: Feature {
            key: key.to_string(),
            geometry,
            props: out_props,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn pairs_read_keys_or_coordinates() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.csv");
        std::fs::File::create(&p)
            .unwrap()
            .write_all(b"fromKey,toKey\nj00, j22\nj01,j02\n")
            .unwrap();
        let pairs = read_pairs(&p).unwrap();
        assert_eq!(
            pairs,
            vec![
                (Endpoint::Key("j00".into()), Endpoint::Key("j22".into())),
                (Endpoint::Key("j01".into()), Endpoint::Key("j02".into()))
            ]
        );
        let p = dir.path().join("c.csv");
        std::fs::File::create(&p)
            .unwrap()
            .write_all(b"FROMLON,fromLat,toLon,toLat\n-122.678,45.518,-122.676,45.52\n")
            .unwrap();
        let pairs = read_pairs(&p).unwrap();
        assert!(matches!(pairs[0], (Endpoint::At(_), Endpoint::At(_))));
        let p = dir.path().join("bad.csv");
        std::fs::File::create(&p)
            .unwrap()
            .write_all(b"a,b\n1,2\n")
            .unwrap();
        assert!(read_pairs(&p).unwrap_err().contains("fromKey,toKey"));
        assert!(read_pairs(&dir.path().join("missing.csv")).is_err());
    }
}
