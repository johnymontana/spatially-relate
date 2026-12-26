//! Stateless geometry queries for native callers and disposable workers.
#![deny(unused_must_use)]
use geo::{Area, BooleanOps, CoordsIter, Geometry, MultiPolygon, Validation};
use relate_geo::{
    measure::geometry_distance_in,
    wkt_io::{parse, to_wkt, vertex_count},
    Space,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
mod approach;

type Result<T> = std::result::Result<T, String>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feature {
    id: String,
    frame: String,
    geom: String,
    priority: Option<i32>,
}
struct Item {
    id: String,
    geom: Geometry,
    priority: i32,
}
impl Item {
    fn polygons(&self) -> Result<MultiPolygon> {
        match &self.geom {
            Geometry::Polygon(p) => Ok(MultiPolygon(vec![p.clone()])),
            Geometry::MultiPolygon(p) => Ok(p.clone()),
            _ => Err("expected polygonal footprint".into()),
        }
    }
}
fn read(features: Vec<Feature>, frame: &str, limit: usize) -> Result<Vec<Item>> {
    let mut vertices = 0;
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    for f in features {
        if f.frame != frame
            || f.id.trim().is_empty()
            || f.id.len() > 256
            || !ids.insert(f.id.clone())
        {
            return Err("duplicate or missing key or frame mismatch".into());
        }
        let geom = parse(&f.geom).map_err(|_| "invalid WKT")?;
        let n = vertex_count(&geom);
        vertices += n;
        if n == 0
            || vertices > limit
            || !matches!(
                geom,
                Geometry::Point(_)
                    | Geometry::LineString(_)
                    | Geometry::MultiLineString(_)
                    | Geometry::Polygon(_)
                    | Geometry::MultiPolygon(_)
            )
            || geom.coords_iter().any(|p| {
                p.x.abs() > 1e9
                    || p.y.abs() > 1e9
                    || !relate_geo::linear::valid_point(
                        p,
                        if frame == "WGS84" {
                            Space::Geographic
                        } else {
                            Space::Planar
                        },
                    )
            })
            || !geom.is_valid()
        {
            return Err(format!("invalid geometry or vertex limit for {}", f.id));
        }
        rows.push(Item {
            id: f.id,
            geom,
            priority: f.priority.unwrap_or_default(),
        });
    }
    rows.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));
    Ok(rows)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    frame: String,
    left: Vec<Feature>,
    right: Vec<Feature>,
    #[serde(default)]
    radius_m: f64,
    #[serde(default)]
    tolerance_m: f64,
    max_candidates: Option<usize>,
    max_vertices: Option<usize>,
    max_bytes: Option<usize>,
}

// Charge records while producing them. The final check includes container
// syntax and summary fields. Never return a prefix on budget exhaustion.
fn charge(remaining: &mut usize, row: &Value) -> Result<()> {
    *remaining = remaining
        .checked_sub(row.to_string().len())
        .ok_or("result byte limit")?;
    Ok(())
}

fn partition(
    parent: &Item,
    parts: &[Item],
    max_vertices: usize,
    mut budget: usize,
    mut bytes: usize,
) -> Result<Value> {
    // Each part needs at least the fixed JSON field names, even if orphaned.
    if parts.len() > bytes / 48 {
        return Err("result byte limit".into());
    }
    let footprint = parent.polygons()?;
    let area = footprint.unsigned_area();
    let mut faces = vec![(footprint, Vec::<usize>::new())];
    let mut evidence = vec![];
    for (i, part) in parts.iter().enumerate() {
        if parent.id == part.id {
            return Err("parent cannot be its own part".into());
        }
        let mask = part.polygons()?;
        let (mut clipped, mut overlap) = (0., 0.);
        let mut next = vec![];
        let mut vertices = 0;
        for (face, owners) in faces {
            budget = budget.checked_sub(1).ok_or("partition candidate limit")?;
            let inside = face.intersection(&mask);
            let slice = inside.unsigned_area();
            if slice == 0. {
                vertices += face.coords_count();
                next.push((face, owners));
            } else {
                clipped += slice;
                if !owners.is_empty() {
                    overlap += slice
                }
                let rest = face.difference(&mask);
                if rest.unsigned_area() > 0. {
                    vertices += rest.coords_count();
                    next.push((rest, owners.clone()));
                }
                let mut claims = owners;
                claims.push(i);
                vertices += inside.coords_count();
                next.push((inside, claims));
            }
            if vertices > max_vertices {
                return Err("partition vertex limit".into());
            }
        }
        let row = json!({"id":part.id,"clippedM2":clipped,"outsideM2":(mask.unsigned_area()-clipped).max(0.),
            "overlapM2":overlap,"orphan":clipped==0.});
        charge(&mut bytes, &row)?;
        evidence.push(row);
        faces = next;
    }
    let (mut covered, mut unclaimed, mut overlap) = (0., 0., 0.);
    let mut rows = vec![];
    for (face, owners) in faces {
        let size = face.unsigned_area();
        covered += size;
        if owners.is_empty() {
            unclaimed += size
        }
        if owners.len() > 1 {
            overlap += size
        }
        let owner = owners.first().map_or(parent, |&i| &parts[i]);
        let competing: Vec<_> = owners.iter().skip(1).map(|&i| &parts[i].id).collect();
        let ambiguous = owners
            .get(1)
            .is_some_and(|&i| parts[i].priority == owner.priority);
        // Every coordinate needs at least two digits and a separator.
        if face.coords_count() > bytes / 3 {
            return Err("result byte limit".into());
        }
        let row = json!({"owner":owner.id,"competing":competing,"ambiguous":ambiguous,
            "areaM2":size,"geom":to_wkt(&Geometry::MultiPolygon(face))});
        charge(&mut bytes, &row)?;
        rows.push(row);
    }
    if (covered - area).abs() > 1e-6 * area.max(1.) {
        return Err("partition area mismatch".into());
    }
    Ok(
        json!({"areaM2":area,"unclaimedM2":unclaimed,"overlapM2":overlap,"parts":evidence,"faces":rows}),
    )
}

/// Run the same bounded request from Rust or JavaScript. Inputs are JSON
/// with keyed WKT features in a single declared frame.
pub fn query(operation: &str, request: &str) -> Result<String> {
    if request.len() > 8 * 1024 * 1024 {
        return Err("request byte limit".into());
    }
    let q: Request = serde_json::from_str(request).map_err(|_| "invalid local query")?;
    let vertices = q.max_vertices.unwrap_or(100000);
    let budget = q.max_candidates.unwrap_or(100000);
    let bytes = q.max_bytes.unwrap_or(8 * 1024 * 1024);
    if q.frame.trim().is_empty()
        || q.radius_m < 0.
        || q.tolerance_m < 0.
        || vertices > 1000000
        || budget > 2000000
        || bytes > 32 * 1024 * 1024
    {
        return Err("invalid frame, radius or budget".into());
    }
    if operation == "partition" && q.right.iter().any(|f| f.priority.is_none()) {
        return Err("partition requires an explicit integer priority on each part".into());
    }
    let left = read(q.left, &q.frame, vertices)?;
    let right = read(q.right, &q.frame, vertices)?;
    if left.len().saturating_mul(right.len()) > budget {
        return Err("candidate limit".into());
    }
    let space = if q.frame == "WGS84" {
        Space::Geographic
    } else {
        Space::Planar
    };
    let value = match operation {
        "join" => {
            let mut pairs = vec![];
            let mut used = 2;
            for a in &left {
                for b in &right {
                    let d = geometry_distance_in(&a.geom, &b.geom, space)
                        .ok_or("outside local distance domain")?;
                    if d <= q.radius_m {
                        let row = json!({"from":a.id,"to":b.id,"distanceM":d});
                        used += row.to_string().len() + 1;
                        if used > bytes + 1 {
                            return Err("result byte limit".into());
                        }
                        pairs.push(row);
                    }
                }
            }
            Value::Array(pairs)
        }
        "partition" if left.len() == 1 && space == Space::Planar => {
            partition(&left[0], &right, vertices, budget, bytes)?
        }
        "proximity" if left.len() == 1 && space == Space::Planar => {
            approach::run(&left[0], &right, q.radius_m, q.tolerance_m, budget, bytes)?
        }
        _ => return Err("unsupported operation or expected one local metric parent".into()),
    };
    let result = value.to_string();
    if result.len() > bytes {
        return Err("result byte limit".into());
    }
    Ok(result)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name=localQuery)]
pub fn local_query(
    operation: &str,
    request: &str,
) -> std::result::Result<String, wasm_bindgen::JsError> {
    query(operation, request).map_err(|e| wasm_bindgen::JsError::new(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feature(id: &str, geom: &str) -> Value {
        json!({"id":id,"geom":geom,"frame":"yard","priority":1})
    }
    fn run(op: &str, left: Value, right: Vec<Value>, radius: f64) -> Value {
        let request =
            json!({"frame":"yard","left":[left],"right":right,"radiusM":radius,"toleranceM":1e-7});
        serde_json::from_str(&query(op, &request.to_string()).unwrap()).unwrap()
    }
    #[test]
    fn wings_match_independent_geos_areas() {
        let parent = feature(
            "lodge",
            "POLYGON((0 0,20 0,20 20,0 20,0 0),(8 8,8 12,12 12,12 8,8 8))",
        );
        let parts = vec![
            feature("a", "POLYGON((-2 0,10 0,10 20,-2 20,-2 0))"),
            feature("b", "POLYGON((6 0,14 0,14 20,6 20,6 0))"),
        ];
        let r = run("partition", parent, parts, 0.);
        assert_eq!(r["areaM2"], 384.);
        assert_eq!(r["overlapM2"], 72.);
        assert_eq!(r["unclaimedM2"], 120.);
        assert_eq!(r["parts"][0]["outsideM2"], 48.);
        assert!(r["faces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["ambiguous"] == true && f["owner"] == "a"));
    }
    #[test]
    fn hole_and_two_passes_have_ordered_thresholds() {
        let lodge = feature(
            "lodge",
            "POLYGON((0 0,20 0,20 20,0 20,0 0),(8 8,8 12,12 12,12 8,8 8))",
        );
        let r = run(
            "proximity",
            feature("road", "LINESTRING(0 10,20 10)"),
            vec![lodge.clone()],
            0.,
        );
        assert_eq!(r[0]["endM"], 8.);
        assert_eq!(r[1]["startM"], 12.);
        let r = run(
            "proximity",
            feature("road", "LINESTRING(-5 -2,25 -2,-5 -2)"),
            vec![lodge],
            2.,
        );
        for (i, (a, b)) in [(5., 25.), (35., 55.)].iter().enumerate() {
            assert!((r[i]["startM"].as_f64().unwrap() - a).abs() < 1e-6);
            assert!((r[i]["endM"].as_f64().unwrap() - b).abs() < 1e-6);
            assert_eq!(r[i]["distanceM"], 2.);
        }
    }
}
