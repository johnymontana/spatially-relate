//! `--mode isochrone`: reachability bands around one origin or around
//! every feature of a label, written as `(:Isochrone)` polygons with
//! `ISOCHRONE_OF` to the origin and, with `--reachable`, `REACHABLE`
//! from each reached junction to the smallest band that contains it.

use geo::{Coord, Polygon};
use relate_geo::hull;
use relate_geo::model::Feature;
#[cfg(test)]
use relate_geo::model::StoredGeometry;
use relate_geo::network::{band_of, Network, Snapper};
use relate_geo::Space;
use relate_geo_child::{statements, Session};
use serde_json::{json, Value};

use crate::load::decode_place;
use crate::{fmt_num, write_out, Endpoint, Opts, Origins, Outcome, Street, Unsnapped, REPLACED};

/// One band of an isochrone.
#[derive(Debug, Clone)]
pub struct Band {
    pub limit: f64,
    pub polygon: Polygon<f64>,
    /// Junctions at or under the limit (bands nest, so this grows).
    pub nodes: usize,
}

/// The bands around one origin and where each reached junction falls.
#[derive(Debug, Clone)]
pub struct Computed {
    pub bands: Vec<Band>,
    /// `(node, cost, index into bands)`: each reached junction with the
    /// smallest band that contains it.
    pub reached: Vec<(usize, f64, usize)>,
}

/// Compute the bands (ascending limits) around `origin`.
pub fn compute(net: &Network, origin: usize, limits: &[f64]) -> Computed {
    let max = limits.last().copied().unwrap_or(0.0);
    let reached = net.reachable_within(origin, max);
    let points: Vec<(Coord<f64>, f64)> = reached
        .iter()
        .map(|(node, cost)| (net.coord(*node), *cost))
        .collect();
    let mut bands = Vec::new();
    // Position in `bands` of each limit that produced a polygon.
    let mut slot: Vec<Option<usize>> = Vec::new();
    for (limit, polygon) in hull::bands_in(&points, limits, 2.0, net.space()) {
        match polygon {
            Some(polygon) => {
                slot.push(Some(bands.len()));
                bands.push(Band {
                    limit,
                    polygon: solid(polygon, &points, limit, net.space()),
                    nodes: reached.iter().filter(|(_, c)| *c <= limit).count(),
                });
            }
            None => slot.push(None),
        }
    }
    let reached = reached
        .into_iter()
        .filter_map(|(node, cost)| {
            let band = band_of(cost, limits).and_then(|i| slot[i])?;
            Some((node, cost, band))
        })
        .collect();
    Computed { bands, reached }
}

/// Half the width, in degrees (about 20 m), of the corridor drawn round
/// junctions that lie on one line.
const CORRIDOR_DEG: f64 = 0.0002;

/// A band's polygon, guaranteed to have area. Three or more junctions on
/// one straight street have a hull that is a line (no area, and not a
/// valid polygon); such a band becomes a narrow corridor along that
/// street instead.
fn solid(
    polygon: Polygon<f64>,
    reached: &[(Coord<f64>, f64)],
    limit: f64,
    space: Space,
) -> Polygon<f64> {
    use geo::Area;
    if polygon.exterior().0.len() >= 4 && polygon.unsigned_area() > 1e-14 {
        return polygon;
    }
    let mut pts: Vec<Coord<f64>> = reached
        .iter()
        .filter(|(_, cost)| *cost <= limit)
        .map(|(c, _)| *c)
        .collect();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    // On a line, the lexicographic extremes are its two ends.
    let (Some(&p), Some(&q)) = (pts.first(), pts.last()) else {
        return polygon;
    };
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let len = (dx * dx + dy * dy).sqrt();
    // Unit vectors along the line and across it (any, for one point).
    let (ux, uy) = if len > 0.0 {
        (dx / len, dy / len)
    } else {
        (1.0, 0.0)
    };
    // Half a metre either side on a floor plan; about 20 m on the globe.
    let e = match space {
        Space::Geographic => CORRIDOR_DEG,
        Space::Planar => 0.5,
    };
    let corner = |base: Coord<f64>, along: f64, across: f64| Coord {
        x: base.x + along * ux * e - across * uy * e,
        y: base.y + along * uy * e + across * ux * e,
    };
    let ring = vec![
        corner(p, -1.0, -1.0),
        corner(q, 1.0, -1.0),
        corner(q, 1.0, 1.0),
        corner(p, -1.0, 1.0),
        corner(p, -1.0, -1.0),
    ];
    Polygon::new(ring.into(), vec![])
}

/// The key of one band: `iso/<origin>/<profile>/<weight>/<band>`.
pub fn band_key(origin_key: &str, opts: &Opts, limit: f64) -> String {
    format!(
        "iso/{origin_key}/{}/{}",
        opts.costing.key_part(),
        fmt_num(limit)
    )
}

/// An origin on the network.
struct Origin {
    /// `originKey`: the feature's key when origins come from a label,
    /// else the junction's.
    key: String,
    node: usize,
    /// Metres from the feature (or `lon,lat`) to the network, when it
    /// was snapped.
    snap_m: Option<f64>,
}

/// What one batch of origins writes.
#[derive(Default)]
struct Batch {
    /// Every origin considered, snapped or not: their earlier results
    /// are superseded either way.
    origins: Vec<String>,
    /// The keys this run produces for them.
    keep: Vec<String>,
    nodes: Vec<Value>,
    of: Vec<Value>,
    reachable: Vec<Value>,
}

fn add_origin(
    net: &Network,
    origin: &Origin,
    limits: &[f64],
    opts: &Opts,
    batch: &mut Batch,
    features: Option<&mut Vec<Feature>>,
) -> Result<(), String> {
    let computed = compute(net, origin.node, limits);
    let keys: Vec<String> = computed
        .bands
        .iter()
        .map(|b| band_key(&origin.key, opts, b.limit))
        .collect();
    let mut out = features;
    for (band, key) in computed.bands.iter().zip(&keys) {
        let geometry = geo::Geometry::Polygon(band.polygon.clone());
        let stored = opts.stored(&geometry)?;
        let mut props = opts.costing.props(band.limit);
        props.insert("originKey".into(), json!(origin.key));
        props.insert("junctionKey".into(), json!(net.key(origin.node)));
        props.insert("band".into(), json!(band.limit));
        props.insert("nodes".into(), json!(band.nodes as i64));
        if let Some(m) = origin.snap_m {
            props.insert("originSnapM".into(), json!(m));
        }
        if let Some(features) = out.as_deref_mut() {
            let mut p = props.clone();
            if let Some(a) = stored.area_m2 {
                p.insert("areaM2".into(), json!(a));
            }
            features.push(Feature {
                key: key.clone(),
                geometry: geometry.clone(),
                props: p,
            });
        }
        batch.nodes.push(opts.result_row(&stored, key, props));
        batch.of.push(json!({"iso": key, "origin": origin.key}));
        batch.keep.push(key.clone());
    }
    for (node, cost, band) in &computed.reached {
        batch.reachable.push(json!({
            "node": net.key(*node),
            "iso": keys[*band],
            "props": opts.costing.props(*cost),
        }));
    }
    Ok(())
}

/// Ship one batch: delete what it supersedes, then the bands and their
/// relationships. `Ok(false)` when the store ran out of room.
fn flush(
    session: &mut impl Session,
    opts: &Opts,
    origin_label: &str,
    reachable: bool,
    batch: &mut Batch,
) -> Result<bool, String> {
    let b = std::mem::take(batch);
    if b.origins.is_empty() {
        return Ok(true);
    }
    let scope = json!({
        "origins": b.origins,
        "profile": opts.costing.profile.as_str(),
        "weight": opts.costing.weight_name(),
    });
    session
        .exec(
            REPLACED,
            statements::route::delete_reachable(),
            scope.clone(),
        )
        .map_err(String::from)?;
    let mut stale = scope;
    stale["keep"] = json!(b.keep);
    session
        .exec(
            REPLACED,
            statements::route::delete_stale_isochrones(),
            stale,
        )
        .map_err(String::from)?;
    let stmt = opts.result_statement(statements::route::ISOCHRONE)?;
    let report = session
        .write("isochrones", &stmt, b.nodes.into_iter())
        .map_err(String::from)?;
    if !report.complete() {
        return Ok(false);
    }
    let stmt = statements::route::merge_isochrone_of(origin_label).map_err(|e| e.to_string())?;
    let report = session
        .write("isochrone-of", &stmt, b.of.into_iter())
        .map_err(String::from)?;
    if !report.complete() {
        return Ok(false);
    }
    if reachable {
        let stmt =
            statements::route::merge_reachable(&opts.node_label).map_err(|e| e.to_string())?;
        let report = session
            .write("reachable", &stmt, b.reachable.into_iter())
            .map_err(String::from)?;
        if !report.complete() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn one_origin(
    net: &Network,
    snapper: &Snapper<'_>,
    end: &Endpoint,
    opts: &Opts,
) -> Result<Origin, String> {
    match end {
        Endpoint::Key(k) => net
            .node(k)
            .map(|node| Origin {
                key: k.clone(),
                node,
                snap_m: None,
            })
            .ok_or_else(|| {
                format!(
                    "--origin: no :{} node with key '{k}' in the network (pass a node key or lon,lat)",
                    opts.node_label
                )
            }),
        Endpoint::At(c) => snapper
            .snap(*c)
            .map(|s| Origin {
                key: net.key(s.node).to_string(),
                node: s.node,
                snap_m: Some(s.offset_m + s.along_m),
            })
            .ok_or_else(|| {
                format!(
                    "--origin {},{} is farther than {} m from the network{}{}",
                    c.x,
                    c.y,
                    fmt_num(opts.max_snap_m),
                    if opts.any_component {
                        ""
                    } else {
                        "'s largest connected component (pass --any-component to allow islands)"
                    },
                    Street::frame_hint(opts)
                )
            }),
    }
}

pub fn run(
    session: &mut impl Session,
    opts: &Opts,
    street: &Street,
    origins: &Origins,
    limits: &[f64],
    reachable: bool,
) -> Result<Outcome, String> {
    let net = &street.net;
    let snapper = street.snapper(opts);
    let mut features: Vec<Feature> = Vec::new();
    let collect = opts.out.is_some();
    let mut done = 0u64;

    match origins {
        Origins::One(end) => {
            let origin_label = &opts.node_label;
            if let Endpoint::At(c) = end {
                let note = street
                    .check_position(&snapper, *c)
                    .map_err(|why| format!("--origin {why}"))?;
                if let Some(note) = note {
                    session.run().warn(format!("--origin {note}"));
                }
            }
            let origin = one_origin(net, &snapper, end, opts)?;
            if let Some(d) = session.run().details_mut().get_mut("diagnostics") {
                if let Some(m) = origin.snap_m {
                    crate::diagnostics::add_approach(d, m)
                }
                if let Endpoint::At(c) = end {
                    d["outsideExtent"] =
                        json!(u64::from(crate::diagnostics::outside(street, c.x, c.y)));
                }
            }
            let mut batch = Batch::default();
            batch.origins.push(origin.key.clone());
            add_origin(
                net,
                &origin,
                limits,
                opts,
                &mut batch,
                collect.then_some(&mut features),
            )?;
            done += 1;
            if opts.write {
                // Whether the store has room shows in the run's status.
                let _room = flush(session, opts, origin_label, reachable, &mut batch)?;
            }
        }
        Origins::Label {
            label,
            filter,
            limit,
            cursor,
        } => {
            let origin_label = label;
            let stmt = statements::paged_read(label, &["loc"], filter.as_deref())
                .map_err(|e| e.to_string())?;
            let mut unsnapped = Unsnapped::default();
            let mut considered = 0u64;
            let mut after = cursor - 1;
            let mut resume: Option<i64> = None;
            'pages: loop {
                let (page, next) = session.read_page(&stmt, after, 256).map_err(String::from)?;
                if page.is_empty() {
                    break;
                }
                let page_start = page[0]
                    .get("id")
                    .and_then(Value::as_i64)
                    .unwrap_or(after + 1);
                let mut batch = Batch::default();
                let mut last_id = after;
                let mut limit_hit = false;
                for row in &page {
                    if limit.is_some_and(|l| considered >= l) {
                        limit_hit = true;
                        break;
                    }
                    considered += 1;
                    if let Some(id) = row.get("id").and_then(Value::as_i64) {
                        last_id = id;
                    }
                    let place = match decode_place(row, label) {
                        Ok(p) => p,
                        Err(why) => {
                            session.run().skip(why);
                            continue;
                        }
                    };
                    batch.origins.push(place.key.clone());
                    if let Some(d) = session.run().details_mut().get_mut("diagnostics") {
                        if crate::diagnostics::outside(street, place.at.x, place.at.y) {
                            d["outsideExtent"] =
                                json!(d["outsideExtent"].as_u64().unwrap_or(0) + 1);
                        }
                    }
                    let Some(snap) = snapper.snap(place.at) else {
                        unsnapped.add(&place.key);
                        continue;
                    };
                    if let Some(d) = session.run().details_mut().get_mut("diagnostics") {
                        crate::diagnostics::add_approach(d, snap.offset_m + snap.along_m);
                    }
                    let origin = Origin {
                        key: place.key,
                        node: snap.node,
                        snap_m: Some(snap.offset_m + snap.along_m),
                    };
                    add_origin(
                        net,
                        &origin,
                        limits,
                        opts,
                        &mut batch,
                        collect.then_some(&mut features),
                    )?;
                    done += 1;
                }
                if opts.write && !flush(session, opts, origin_label, reachable, &mut batch)? {
                    // The page did not fully land; redoing it is safe.
                    resume = Some(page_start);
                    break 'pages;
                }
                if limit_hit {
                    resume = Some(last_id + 1);
                    break;
                }
                match next {
                    Some(a) => after = a,
                    None => break,
                }
            }
            if let Some(next) = resume {
                session.continue_from("origins-cursor", next);
            }
            unsnapped.report(session, &format!(":{label} origins"), considered, opts);
            session.run().detail("originsConsidered", considered);
        }
    }
    let computed_bands = features.len();
    if let Some(out) = &opts.out {
        write_out(opts, out, features)?;
    }
    session.run().detail("origins", done);
    session.run().detail("bands", json!(limits));

    let unit = match opts.costing.unit() {
        "custom" => opts.costing.weight_name().to_string(),
        u => u.to_string(),
    };
    let how = format!(
        "{} by {}; bands {} {unit}",
        opts.costing.profile.as_str(),
        opts.costing.weight_name(),
        limits
            .iter()
            .map(|b| fmt_num(*b))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !opts.write {
        let out = opts.out.as_ref().expect("--no-write requires --out");
        return Ok((
            format!(
                "computed {computed_bands} isochrone bands for {done} origins ({how}) to {}; \
                 nothing written to the store",
                out.display()
            ),
            vec![],
        ));
    }
    let bands = session.run_ref().phase("isochrones");
    let mut message = format!(
        "merged {} isochrone bands ({} created) for {done} origins ({how})",
        bands.rows_sent, bands.counts.nodes_created
    );
    if reachable {
        let r = session.run_ref().phase("reachable");
        message.push_str(&format!(
            ", {} REACHABLE relationships ({} created)",
            r.rows_sent, r.counts.relationships_created
        ));
    }
    let replaced = session.run_ref().phase(REPLACED);
    if replaced.counts.nodes_deleted > 0 {
        message.push_str(&format!(
            ", {} earlier bands removed",
            replaced.counts.nodes_deleted
        ));
    }
    let n = &opts.node_label;
    Ok((
        message,
        vec![
            "MATCH (i:Isochrone)-[:ISOCHRONE_OF]->(o) RETURN o.key, i.band, i.unit, i.profile, i.nodes, round(i.areaM2) AS m2 ORDER BY o.key, i.band LIMIT 25".into(),
            format!("MATCH (j:`{n}`)-[r:REACHABLE]->(i:Isochrone) RETURN i.key, count(j) AS junctions, round(max(r.cost)) AS farthest ORDER BY i.key LIMIT 25"),
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::network::ArcInput;

    /// A straight street of five junctions 100 m apart, two-way.
    fn street() -> Network {
        let junctions: Vec<(String, Coord<f64>)> = (0..5)
            .map(|i| {
                (
                    format!("j{i}"),
                    Coord {
                        x: 10.0 + i as f64 * 0.00127,
                        y: 45.0,
                    },
                )
            })
            .collect();
        let mut arcs = Vec::new();
        for i in 0..4 {
            for (a, b) in [(i, i + 1), (i + 1, i)] {
                arcs.push(ArcInput {
                    from: format!("j{a}"),
                    to: format!("j{b}"),
                    key: None,
                    cost: 100.0,
                    length_m: 100.0,
                    geom: None,
                });
            }
        }
        Network::build(junctions, arcs)
    }

    #[test]
    fn each_junction_goes_to_the_smallest_band_that_contains_it() {
        let net = street();
        let c = compute(&net, net.node("j0").unwrap(), &[100.0, 300.0]);
        assert_eq!(c.bands.len(), 2);
        // Nested counts: j0, j1 within 100; j0..j3 within 300.
        assert_eq!((c.bands[0].nodes, c.bands[1].nodes), (2, 4));
        let assigned: Vec<(&str, f64, usize)> = c
            .reached
            .iter()
            .map(|(n, cost, band)| (net.key(*n), *cost, *band))
            .collect();
        assert_eq!(
            assigned,
            [
                ("j0", 0.0, 0),
                ("j1", 100.0, 0),
                ("j2", 200.0, 1),
                ("j3", 300.0, 1)
            ],
            "a junction on a band's limit belongs to that band; j4 is out of reach"
        );
        // Every band is a real polygon, even though these junctions lie
        // on one line (their hull alone has no area): a corridor that
        // covers the reached junctions.
        use geo::{Area, Intersects};
        for b in &c.bands {
            assert!(b.polygon.exterior().0.len() >= 4);
            assert!(b.polygon.unsigned_area() > 0.0);
            StoredGeometry::encode(&geo::Geometry::Polygon(b.polygon.clone())).unwrap();
        }
        for (node, _, band) in &c.reached {
            assert!(c.bands[*band]
                .polygon
                .intersects(&geo::Point(net.coord(*node))));
        }
        assert!(c.bands[0].polygon.unsigned_area() < c.bands[1].polygon.unsigned_area());
    }

    #[test]
    fn a_hull_with_area_is_kept_as_it_is() {
        let square = Polygon::new(
            vec![
                Coord { x: 0.0, y: 0.0 },
                Coord { x: 0.01, y: 0.0 },
                Coord { x: 0.01, y: 0.01 },
                Coord { x: 0.0, y: 0.01 },
                Coord { x: 0.0, y: 0.0 },
            ]
            .into(),
            vec![],
        );
        assert_eq!(solid(square.clone(), &[], 1.0, Space::Geographic), square);
    }

    #[test]
    fn band_keys_carry_origin_profile_weight_and_band() {
        let opts = crate::Envelope::opts(
            &serde_json::from_value(json!({
                "mode": "isochrone", "origin": "j0", "bands": ["300"],
                "profile": "drive", "weight": "time"
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            band_key("school-7", &opts, 300.0),
            "iso/school-7/drive/time/300"
        );
        assert_eq!(band_key("j0", &opts, 0.5), "iso/j0/drive/time/0.5");
    }
}
