//! Bounded, read-only WKT derivatives shared by geo-analyze and the WASM bridge.
mod display;

use crate::{
    overlay::{Feature, Kind, Overlay},
    simplify::LocalFrame,
    wkt_io::{parse, vertex_count},
    Error, Result, Space,
};
use geo::{
    algorithm::buffer::{BufferStyle, LineCap, LineJoin},
    orient::Direction,
    BooleanOps, Buffer, CoordsIter, Geometry, Intersects, MapCoords, MultiPolygon, Orient,
    Validation,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    id: String,
    frame: String,
    geom: String,
    group: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    features: Vec<Input>,
    #[serde(default)]
    masks: Vec<Input>,
    radius_m: Option<f64>,
    tolerance_m: Option<f64>,
    preserve_shared: Option<bool>,
}

struct Item {
    id: String,
    group: Option<String>,
    geom: Geometry,
}

fn polygonal(g: &Geometry) -> Result<MultiPolygon> {
    match g {
        Geometry::Polygon(p) => Ok(MultiPolygon(vec![p.clone()])),
        Geometry::MultiPolygon(p) => Ok(p.clone()),
        _ => Err(Error::msg("expected a polygon or multipolygon")),
    }
}

fn read(inputs: Vec<Input>, frame: &str, space: Space, grouped: bool) -> Result<Vec<Item>> {
    let mut ids = BTreeSet::new();
    let mut result = Vec::new();
    for input in inputs {
        if input.frame != frame || frame.trim().is_empty() || frame.len() > 128 {
            return Err(Error::msg("missing, oversized or mixed frame"));
        }
        if input.id.trim().is_empty() || input.id.len() > 128 || !ids.insert(input.id.clone()) {
            return Err(Error::msg(
                "expected distinct non-empty IDs up to 128 bytes",
            ));
        }
        if grouped != input.group.is_some()
            || input
                .group
                .as_ref()
                .is_some_and(|g| g.trim().is_empty() || g.len() > 128)
        {
            return Err(Error::msg(
                "only union accepts and requires a non-empty group per feature",
            ));
        }
        let text = input.geom.trim().to_ascii_uppercase();
        if !matches!(
            text.split('(').next().unwrap_or("").trim(),
            "POINT" | "MULTIPOINT" | "LINESTRING" | "MULTILINESTRING" | "POLYGON" | "MULTIPOLYGON"
        ) {
            return Err(Error::msg(
                "expected non-empty 2D point, line or polygon WKT",
            ));
        }
        let g = parse(&text)?;
        if vertex_count(&g) > 4096 {
            return Err(Error::msg("input exceeds 4096 vertices"));
        }
        if vertex_count(&g) == 0 || !g.is_valid() {
            return Err(Error::msg(format!(
                "invalid or empty geometry for {}",
                input.id
            )));
        }
        let geom = normalized(space, &g)?;
        result.push(Item {
            id: input.id,
            group: input.group,
            geom,
        });
    }
    result.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(result)
}

fn normalized(space: Space, g: &Geometry) -> Result<Geometry> {
    for c in g.coords_iter() {
        if !c.x.is_finite()
            || !c.y.is_finite()
            || c.x.abs().max(c.y.abs()) > 10_000_000.
            || (space == Space::Geographic && (space.round(c.x).abs() >= 180. || c.y.abs() > 70.))
        {
            return Err(Error::msg(
                "unsupported extent, use a projected local frame",
            ));
        }
    }
    let value = parse(&space.to_wkt(g))?;
    if vertex_count(&value) == 0 || !value.is_valid() {
        return Err(Error::msg("collapsed or invalid at storage precision"));
    }
    Ok(value)
}

fn dissolve<'a>(items: impl IntoIterator<Item = &'a Item>) -> Result<MultiPolygon> {
    let mut merged = MultiPolygon::empty();
    for item in items {
        let next = polygonal(&item.geom)?;
        merged = if merged.0.is_empty() {
            next
        } else {
            merged.union(&next)
        };
        if merged.0.is_empty() || merged.coords_count() > 16384 || !merged.is_valid() {
            return Err(Error::msg("invalid or oversized polygon union"));
        }
    }
    Ok(merged)
}

fn buffer(space: Space, g: &Geometry, radius: f64) -> Result<MultiPolygon> {
    if radius < 0. && polygonal(g).is_err() {
        return Err(Error::msg("negative buffers require polygons"));
    }
    let style = BufferStyle::new(radius)
        .line_join(LineJoin::Round(0.05))
        .line_cap(LineCap::Round(0.05));
    if space == Space::Geographic {
        let local = LocalFrame::of(g).ok_or_else(|| Error::msg("empty buffer input"))?;
        Ok(g.map_coords(|c| local.forward(c))
            .buffer_with_style(style)
            .map_coords(|c| local.inverse(c)))
    } else {
        Ok(g.buffer_with_style(style))
    }
}

fn part(space: Space, id: &str, index: usize, geom: &Geometry) -> Result<Value> {
    let g = normalized(space, geom)?;
    let m = space.measures(&g);
    let wkt = space.to_wkt(&g);
    Ok(
        json!({"id":json!([id,index]).to_string(),"geom":wkt,"bytes":wkt.len(),
        "vertices":vertex_count(&g),"lengthM":m.length_m,"areaM2":m.area_m2,"perimeterM":m.perimeter_m}),
    )
}

fn polygons(space: Space, id: &str, polys: MultiPolygon) -> Result<Vec<Value>> {
    if polys.0.is_empty() {
        return Ok(Vec::new());
    }
    if polys.coords_count() > 16384 || polys.0.len() > 1024 {
        return Err(Error::msg("polygon result exceeds vertex or part limit"));
    }
    let whole = normalized(space, &polys.orient(Direction::Default).into())?;
    let mut parts = polygonal(&whole)?
        .0
        .into_iter()
        .map(Geometry::Polygon)
        .collect::<Vec<_>>();
    parts.sort_by_cached_key(|g| space.to_wkt(g));
    parts
        .iter()
        .enumerate()
        .map(|(i, g)| part(space, id, i, g))
        .collect()
}

fn clip(space: Space, frame: &str, item: &Item, mask: &MultiPolygon) -> Result<Vec<Value>> {
    let id = &item.id;
    let mut kept = Vec::new();
    match &item.geom {
        Geometry::Point(_) | Geometry::MultiPoint(_) => {
            for c in item.geom.coords_iter() {
                let pt = geo::Point(c);
                if mask.intersects(&pt) {
                    kept.push(part(space, id, kept.len(), &pt.into())?);
                }
            }
        }
        Geometry::LineString(_) | Geometry::MultiLineString(_) => {
            if vertex_count(&item.geom) * mask.coords_count() > 250_000 {
                return Err(Error::msg(
                    "line clip exceeds 250000 vertex pairs, split the route",
                ));
            }
            let input = Overlay {
                routes: vec![Feature {
                    id: id.clone(),
                    frame: frame.into(),
                    geom: space.to_wkt(&item.geom),
                }],
                targets: vec![Feature {
                    id: "region".into(),
                    frame: frame.into(),
                    geom: space.to_wkt(&mask.clone().into()),
                }],
                tolerance_m: 0.,
                clip: true,
            };
            for hit in input.run()? {
                if matches!(hit.kind, Kind::Inside | Kind::Boundary) && hit.end_m > hit.start_m {
                    let geom = parse(
                        hit.geom
                            .as_deref()
                            .ok_or_else(|| Error::msg("missing clipped WKT"))?,
                    )?;
                    let mut row = part(space, id, kept.len(), &geom)?;
                    row["sourcePart"] = json!(hit.part);
                    row["startM"] = json!(hit.start_m);
                    row["endM"] = json!(hit.end_m);
                    row["contact"] = json!(hit.kind);
                    kept.push(row);
                }
            }
        }
        other => return polygons(space, id, polygonal(other)?.intersection(mask)),
    }
    Ok(kept)
}

fn check_extent(space: Space, items: &[Item], masks: &[Item]) -> Result<()> {
    let mut coords = items.iter().chain(masks).flat_map(|i| i.geom.coords_iter());
    let first = coords.next().ok_or_else(|| Error::msg("empty input"))?;
    let mut count = 1;
    for c in coords {
        count += 1;
        if count > 4096 {
            return Err(Error::msg("input exceeds 4096 vertices"));
        }
        if space == Space::Geographic
            && ((c.x - first.x).abs() > 1. || space.distance_m(first, c) > 5000.)
        {
            return Err(Error::msg(
                "WGS84 operations require inputs within 5 km of the first vertex",
            ));
        }
    }
    Ok(())
}

pub fn run(op: &str, input: Value) -> Result<Value> {
    if input.to_string().len() > 512 * 1024 {
        return Err(Error::msg("geometry request exceeds 512 KiB"));
    }
    let req: Request = serde_json::from_value(input).map_err(|e| Error::msg(e.to_string()))?;
    let frame = req
        .features
        .first()
        .ok_or_else(|| Error::msg("no input features"))?
        .frame
        .clone();
    if req.features.len() + req.masks.len() > 128 {
        return Err(Error::msg("at most 128 features and masks combined"));
    }
    let space = if frame == "WGS84" {
        Space::Geographic
    } else {
        Space::Planar
    };
    let masked = matches!(op, "clip" | "difference");
    if masked == req.masks.is_empty()
        || (op == "buffer") != req.radius_m.is_some()
        || (op == "simplify") != req.tolerance_m.is_some()
        || (op != "simplify" && req.preserve_shared.is_some())
    {
        return Err(Error::msg(
            "missing or incompatible masks, radiusM, toleranceM or preserveShared",
        ));
    }
    if req.radius_m.is_some_and(|m| m == 0. || m.abs() > 1000.)
        || req.tolerance_m.is_some_and(|m| !(0.0..=1000.).contains(&m))
    {
        return Err(Error::msg(
            "expected nonzero radiusM or nonnegative toleranceM up to 1000 m in magnitude",
        ));
    }
    let items = read(req.features, &frame, space, op == "union")?;
    let masks = read(req.masks, &frame, space, false)?;
    check_extent(space, &items, &masks)?;
    let mask = if masked {
        let merged = dissolve(&masks)?;
        polygonal(&normalized(space, &merged.into())?)?
    } else {
        MultiPolygon::empty()
    };
    let mut groups = BTreeMap::new();
    for item in &items {
        groups
            .entry(item.group.as_ref().unwrap_or(&item.id))
            .or_insert_with(Vec::new)
            .push(item);
    }
    let mut results = Vec::new();
    let mut n = 0;
    let mut vertices = 0;
    for (id, members) in groups {
        let item = members[0];
        let mut stats = Value::Null;
        let (parts, reason) = match op {
            "buffer" => (
                polygons(
                    space,
                    id,
                    buffer(
                        space,
                        &item.geom,
                        req.radius_m.ok_or_else(|| Error::msg("missing radiusM"))?,
                    )?,
                )?,
                "collapsed",
            ),
            "union" => (
                polygons(space, id, dissolve(members.iter().copied())?)?,
                "empty",
            ),
            "difference" => (
                polygons(space, id, polygonal(&item.geom)?.difference(&mask))?,
                "removed",
            ),
            "clip" => (
                clip(space, &frame, item, &mask)?,
                "outside-or-lower-dimensional",
            ),
            "simplify" => {
                let (g, summary) = display::simplify(
                    space,
                    item,
                    &items,
                    req.tolerance_m
                        .ok_or_else(|| Error::msg("missing toleranceM"))?,
                    req.preserve_shared.unwrap_or(false),
                )?;
                stats = summary;
                (vec![part(space, id, 0, &g)?], "empty")
            }
            _ => return Err(Error::msg("unknown geometry operation")),
        };
        n += parts.len();
        vertices += parts
            .iter()
            .map(|p| p["vertices"].as_u64().unwrap_or_default())
            .sum::<u64>();
        if n > 1024 || vertices > 16384 {
            return Err(Error::msg("result exceeds 1024 parts or 16384 vertices"));
        }
        results.push(
            json!({"id":id,"contributors":members.iter().map(|i|&i.id).collect::<Vec<_>>(),
            "parts":parts,"emptyReason":parts.is_empty().then_some(reason),"display":stats}),
        );
    }
    let output = json!({"operation":op,"frame":frame,"parameters":{"radiusM":req.radius_m,
        "toleranceM":req.tolerance_m,"preserveShared":req.preserve_shared.unwrap_or(false)},
        "maskIds":masks.iter().map(|m|&m.id).collect::<Vec<_>>(),"results":results});
    if output.to_string().len() > 768 * 1024 {
        return Err(Error::msg("analysis result exceeds 768 KiB"));
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
