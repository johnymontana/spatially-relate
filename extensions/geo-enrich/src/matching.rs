//! Read-only, source-preserving footprint and road proposals.
use super::*;
use geo::BoundingRect;
use relate_geo::linear::LineIndex;

const COLUMNS: &[&str] = &[
    "geom",
    "sourceRelease",
    "sourceVersion",
    "sourceId",
    "ref",
    "layer",
    "level",
    "bridge",
    "tunnel",
];

fn identity(label: &str, row: &Value) -> Value {
    json!({"label":label,"key":row["key"],"sourceId":row["sourceId"],"version":row["sourceVersion"],"release":row["sourceRelease"]})
}

fn agreement(a: &Value, b: &Value, field: &str) -> Option<bool> {
    (!a[field].is_null() && !b[field].is_null()).then(|| {
        a[field]
            .to_string()
            .trim_matches('"')
            .eq_ignore_ascii_case(b[field].to_string().trim_matches('"'))
    })
}

fn footprint(a: &Geometry, b: &Geometry, space: Space) -> Option<(f64, Value)> {
    let x = space.measures(a).area_m2?;
    let y = space.measures(b).area_m2?;
    let common = predicate::overlap_in(a, b, 0., space)
        .area_m2?
        .min(x.min(y));
    if common <= 0. {
        return None;
    }
    let iou = common / (x + y - common);
    Some((
        iou,
        json!({"iou":iou,"fromCoverage":common/x,"toCoverage":common/y,"intersectionM2":common}),
    ))
}

// Measure both directions so a short spur cannot explain a whole highway.
// Sample at cell midpoints. Use a per-pair bound for long lines.
fn trace(a: &LineIndex, b: &LineIndex, tolerance: f64) -> (f64, f64, f64) {
    let count = (a.length_m() / (tolerance / 2.).max(0.25))
        .ceil()
        .clamp(8., 2048.) as usize;
    let mut hits = 0;
    let mut longest = 0;
    let mut run = 0;
    let mut direction = 0.;
    let step = a.length_m() / count as f64;
    for i in 0..count {
        let Ok(p) = a.at((i as f64 + 0.5) * step) else {
            continue;
        };
        if let (Some(here), Some(there)) = (a.nearest(p), b.nearest(p)) {
            if there.residual_m <= tolerance {
                hits += 1;
                run += 1;
                longest = longest.max(run);
                direction += (here.heading_deg - there.heading_deg)
                    .to_radians()
                    .cos()
                    .abs();
                continue;
            }
        }
        run = 0;
    }
    (
        hits as f64 / count as f64,
        longest as f64 / count as f64,
        direction / f64::from(hits.max(1)),
    )
}

fn road(a: &Geometry, b: &Geometry, opts: &Opts, same_ref: Option<bool>) -> Option<(f64, Value)> {
    let (Geometry::LineString(a), Geometry::LineString(b)) = (a, b) else {
        return None;
    };
    let a = LineIndex::new(a, opts.space).ok()?;
    let b = LineIndex::new(b, opts.space).ok()?;
    let Mode::DWithin(m) = opts.mode else {
        return None;
    };
    let (x, cx, dx) = trace(&a, &b, m);
    let (y, cy, dy) = trace(&b, &a, m);
    let direction = (dx + dy) / 2.;
    let continuity = cx.min(cy);
    let score = direction
        * (0.75 * x.min(y) + 0.25 * continuity)
        * if same_ref == Some(false) { 0.7 } else { 1. };
    let at = |d| b.nearest(a.at(d).ok()?).map(|p| p.distance_m);
    Some((
        score,
        json!({"fromCoverage":x,"toCoverage":y,"sharedM":(x*a.length_m()).min(y*b.length_m()),
        "direction":direction,"continuity":continuity,"referenceAgreement":same_ref,
        "fromRangeM":[0.,a.length_m()],"toRangeM":[at(0.),at(a.length_m())]}),
    ))
}

fn threshold(value: &str, default: f64) -> Result<f64, String> {
    if value.is_empty() {
        return Ok(default);
    }
    value
        .parse()
        .ok()
        .filter(|x| (0.0..=1.).contains(x))
        .ok_or("match thresholds must be in [0, 1]".into())
}

pub(super) fn propose(
    session: &mut impl Session,
    opts: &Opts,
    e: &Envelope,
) -> Result<(String, Vec<String>), String> {
    let min = threshold(&e.min_score, 0.5)?;
    let margin = threshold(&e.match_margin, 0.05)?;
    let Mode::DWithin(radius) = opts.mode else {
        unreachable!()
    };
    let stmt = statements::paged_read(&opts.to, COLUMNS, opts.to_where.as_deref())
        .map_err(|e| e.to_string())?;
    let mut targets = vec![];
    let mut shapes = vec![];
    for row in session.read_paged(&stmt, 512)? {
        let row = row?;
        let node = decode_node(&row, &opts.to, Need::Geometries, opts.space)?;
        shapes.extend(node.shape);
        targets.push(row);
    }
    let index = SpatialIndex::bulk_load_shapes(&shapes, opts.space);
    let stmt = statements::paged_read(&opts.from, COLUMNS, opts.filter_from().as_deref())
        .map_err(|e| e.to_string())?;
    let mut after = opts.from_cursor - 1;
    let mut output = vec![];
    let limit = opts.from_limit.unwrap_or(256).min(256) as usize;
    let mut bytes = 0;
    'pages: loop {
        let (page, next) = session.read_page(&stmt, after, limit + 1)?;
        for row in page {
            let node = decode_node(&row, &opts.from, Need::Geometries, opts.space)?;
            if output.len() == limit || bytes > 512 * 1024 {
                session.continue_from("from-cursor", node.id);
                break 'pages;
            }
            let shape = node.shape.as_ref().ok_or("missing geometry")?;
            let geom = planar(shape)?;
            let rect = geom
                .bounding_rect()
                .ok_or("cannot match an empty geometry")?;
            let mut candidates = vec![];
            for j in index.candidates_near(&rect, radius, opts.space) {
                let other = &targets[j];
                if row["id"] == other["id"] {
                    continue;
                }
                let (left, right) = relate_geo::seam::align(geom, planar(&shapes[j])?, opts.space);
                let (geom, target) = (left.as_ref(), right.as_ref());
                let distance = full_distance(
                    geom,
                    target,
                    opts,
                    &node.key,
                    other["key"].as_str().unwrap_or_default(),
                )?;
                if distance > radius {
                    continue;
                }
                let compatible = ["level", "layer", "bridge", "tunnel"]
                    .iter()
                    .all(|k| agreement(&row, other, k) != Some(false));
                let Some((score, components)) = footprint(geom, target, opts.space)
                    .or_else(|| road(geom, target, opts, agreement(&row, other, "ref")))
                else {
                    continue;
                };
                candidates.push(json!({"target":identity(&opts.to,other),"components":components,
                    "distanceM":distance,"score":score,"compatible":compatible,"eligible":compatible && score>=min && score>0.}));
            }
            candidates.sort_by(|a, b| {
                b["eligible"]
                    .as_bool()
                    .cmp(&a["eligible"].as_bool())
                    .then_with(|| {
                        b["score"]
                            .as_f64()
                            .partial_cmp(&a["score"].as_f64())
                            .unwrap()
                    })
                    .then_with(|| {
                        a["target"]["key"]
                            .as_str()
                            .cmp(&b["target"]["key"].as_str())
                    })
            });
            let outcome = if candidates.first().is_none_or(|v| v["eligible"] != true) {
                "unmatched"
            } else if candidates.iter().skip(1).any(|v| {
                v["compatible"] == true
                    && candidates[0]["score"].as_f64().unwrap() - v["score"].as_f64().unwrap()
                        <= margin
            }) {
                "ambiguous"
            } else {
                "unique"
            };
            let item = json!({"source":identity(&opts.from,&row),"outcome":outcome,"candidates":candidates});
            let size = item.to_string().len();
            if size > 512 * 1024 {
                return Err(
                    "one proposal exceeds 512 KiB, narrow --to-where or --distance-m".into(),
                );
            }
            bytes += size;
            output.push(item);
        }
        let Some(n) = next else { break };
        after = n;
    }
    let msg = format!("scored {} source features", output.len());
    session.run().detail(
        "thresholds",
        json!({"minScore":min,"margin":margin,"distanceM":radius}),
    );
    session.run().detail("matches", output);
    Ok((msg, vec![]))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn union_is_not_coverage() {
        let poly = |w| wkt_io::parse(w).unwrap();
        let (iou, parts) = footprint(
            &poly("POLYGON((0 0,10 0,10 10,0 10,0 0))"),
            &poly("POLYGON((2 0,12 0,12 10,2 10,2 0))"),
            Space::Planar,
        )
        .unwrap();
        assert!((iou - 80. / 120.).abs() < 1e-8);
        assert!((parts["fromCoverage"].as_f64().unwrap() - 0.8).abs() < 1e-8)
    }
}
