//! Adapt caller-supplied JSON pixels to the same array reader and analysis
//! kernels as the browser. The command never opens a raster source itself.
use relate_geo_raster::{
    horizon::HorizonQuery,
    sample::{surface_from_height, Points, Profile, Samples},
    series::{PointSeries, Reduced, ZoneSeries},
    stats::Zones,
    visibility::SightLines,
    Array, Band, Limits, Raster,
};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grid {
    band: Band,
    #[serde(deserialize_with = "pixels")]
    data: Vec<f64>,
    valid: Option<Vec<u8>>,
}

fn pixels<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
    Ok(Vec::<Option<f64>>::deserialize(d)?
        .into_iter()
        .map(|v| v.unwrap_or(f64::NAN))
        .collect())
}

impl Grid {
    fn open(&self, limits: Limits) -> Result<Raster<Array<'_>>, String> {
        Raster::from_array(self.band.clone(), &self.data, self.valid.as_deref(), limits)
            .map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    ground: Grid,
    height: Grid,
}

// Array::read and its checkpoint never yield. Fail closed if that changes
// instead of spinning, blocking the host or running an async I/O reader.
fn ready<T>(work: impl Future<Output = relate_geo::Result<T>>) -> Result<T, String> {
    match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result.map_err(|e| e.to_string()),
        Poll::Pending => Err("the native array reader unexpectedly suspended".into()),
    }
}

fn sample(grid: &mut Raster<Array<'_>>, op: &str, input: &Value) -> Result<Samples, String> {
    match op {
        "points" => ready(grid.points(Points::deserialize(input).map_err(|e| e.to_string())?)),
        "profile" => ready(grid.profile(Profile::deserialize(input).map_err(|e| e.to_string())?)),
        _ => Err("expected points or profile".into()),
    }
}

fn surface(pair: Pair, input: &Value, limits: Limits) -> Result<Value, String> {
    let Pair { ground, height } = pair;
    ground
        .band
        .compatible(&height.band)
        .map_err(|e| e.to_string())?;
    let op = if input.get("points").is_some() {
        "points"
    } else {
        "profile"
    };
    let a = sample(&mut ground.open(limits)?, op, input)?;
    check_expansion(a.values.len().saturating_mul(4))?;
    let b = sample(&mut height.open(limits)?, op, input)?;
    let values =
        surface_from_height((&ground.band, &a), (&height.band, &b)).map_err(|e| e.to_string())?;
    if values.iter().flatten().any(|v| !v.is_finite()) {
        return Err("surface elevation exceeds the supported numeric range".into());
    }
    let valid: Vec<_> = values.iter().map(|v| u8::from(v.is_some())).collect();
    Ok(json!({
        "values": values, "valid": valid, "units": ground.band.units,
        "datum": ground.band.datum, "sources": [ground.band, height.band]
    }))
}

// A compact request can expand into a cross product of rows. Bound work
// before the kernel allocates repeated ID strings or percentile arrays.
// The host enforces the exact encoded size on the finished result.
fn check_expansion(size: usize) -> Result<(), String> {
    if size > crate::MAX_RESULT_BYTES {
        return Err("raster report too large, split the request into smaller pages".into());
    }
    Ok(())
}

// At least two bytes per place and threshold.
fn passed_bytes(reduced: &Option<Reduced>) -> usize {
    let columns = reduced.iter().flat_map(|r| &r.thresholds);
    columns.map(|t| t.passed.len().saturating_mul(2)).sum()
}

fn check_sight_lines(input: &SightLines, band: &Band) -> Result<(), String> {
    let rays: usize = input.targets.iter().map(|t| t.points.len()).sum();
    let stations = input
        .observers
        .len()
        .saturating_sub(input.offset)
        .min(input.max_rays / rays.max(1));
    let blocker = input
        .obstacles
        .iter()
        .map(|p| p.id.len())
        .fold(band.layer.len(), usize::max);
    let ids: usize = input.targets.iter().map(|t| t.id.len()).sum();
    let row_bytes = ids.saturating_add(input.targets.len().saturating_mul(32 + blocker));
    check_expansion(stations.saturating_mul(row_bytes))
}

pub fn run(operation: &str, mut request: Value) -> Result<Value, String> {
    let fields = request
        .as_object_mut()
        .ok_or("expected a raster request object")?;
    let input = fields.remove("input").ok_or("supply the query in input")?;
    let limits: Limits = fields
        .remove("limits")
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let max = Limits::default();
    if limits.max_cells > max.max_cells || limits.max_bytes > max.max_bytes {
        return Err(format!(
            "native raster limits cannot exceed maxCells {} and maxBytes {}",
            max.max_cells, max.max_bytes
        ));
    }
    if operation == "surface-from-height" {
        let pair = serde_json::from_value(request).map_err(|e| e.to_string())?;
        return surface(pair, &input, limits);
    }
    let pixels: Grid = serde_json::from_value(request).map_err(|e| e.to_string())?;
    let mut grid = pixels.open(limits)?;
    let mut result = match operation {
        "points" | "profile" => {
            let samples = sample(&mut grid, operation, &input)?;
            // Each point occupies at least two bytes in each of five columns.
            check_expansion(samples.values.len().saturating_mul(10))?;
            serde_json::to_value(samples).map_err(|e| e.to_string())?
        }
        "zones" => {
            let q: Zones = serde_json::from_value(input).map_err(|e| e.to_string())?;
            check_expansion(q.zones.len().saturating_mul(32 + 4 * q.percentiles.len()))?;
            json!({"zones": ready(grid.zones(q))?})
        }
        "point-series" => {
            let q: PointSeries = serde_json::from_value(input).map_err(|e| e.to_string())?;
            let series = ready(grid.point_series(q))?;
            // At least two bytes for each value and quality code, and for
            // each point's position.
            let size = (series.values.len() + series.x.len()).saturating_mul(4);
            check_expansion(size.saturating_add(passed_bytes(&series.reduced)))?;
            serde_json::to_value(series).map_err(|e| e.to_string())?
        }
        "zone-series" => {
            let q: ZoneSeries = serde_json::from_value(input).map_err(|e| e.to_string())?;
            let series = ready(grid.zone_series(q))?;
            // At least two bytes in each of six columns.
            let size = series.valid.len().saturating_mul(12);
            check_expansion(size.saturating_add(passed_bytes(&series.reduced)))?;
            serde_json::to_value(series).map_err(|e| e.to_string())?
        }
        "horizon" => {
            let q: HorizonQuery = serde_json::from_value(input).map_err(|e| e.to_string())?;
            let rows = q
                .observers
                .len()
                .saturating_sub(q.offset)
                .saturating_mul(q.targets.len())
                .min(q.max_rays);
            check_expansion(rows.saturating_mul(128))?;
            serde_json::to_value(ready(grid.horizon(q))?).map_err(|e| e.to_string())?
        }
        "visibility" => {
            let q: SightLines = serde_json::from_value(input).map_err(|e| e.to_string())?;
            check_sight_lines(&q, grid.band())?;
            let offset = q.offset;
            let mut report =
                serde_json::to_value(ready(grid.visibility(q))?).map_err(|e| e.to_string())?;
            report["offset"] = json!(offset);
            report
        }
        _ => return Err("unknown raster operation".into()),
    };
    result["band"] = json!(grid.band());
    result["resolution"] = json!(grid.band().resolution());
    if !grid.selection().is_empty() {
        result["selection"] = json!(grid.selection());
    }
    result["usage"] = json!(grid.usage());
    result["limits"] = json!(limits);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(input: &str) -> Value {
        let f: Value =
            serde_json::from_str(include_str!("../../../fixtures/terrain/raster.json")).unwrap();
        json!({"band":f["band"], "data":f["data"], "input":f[input]})
    }

    #[test]
    fn nearest_distinguishes_zero_missing_and_outside() {
        let mut q = fixture("profile");
        q["data"][1] = Value::Null;
        q["band"]["noData"] = json!(2);
        q["input"] = json!({"frame":"yard","points":[[0,0],[1,0],[2,0],[5,0]]});
        let result = run("points", q.clone()).unwrap();
        assert_eq!(result["values"], json!([0.0, null, null, null]));
        assert_eq!(result["quality"], json!([0, 2, 2, 1]));
        assert_eq!(result["coverage"], 0.25);
        q["valid"] = json!([1, 0]);
        assert!(run("points", q).unwrap_err().contains("dimensions"));
    }

    #[test]
    fn surface_uses_one_profile_and_intersects_both_masks() {
        let mut q = fixture("profile");
        let input = q.as_object_mut().unwrap().remove("input").unwrap();
        let mut pair = json!({"ground":q, "height":q, "input":input});
        pair["height"]["band"]["kind"] = json!("height");
        pair["ground"]["data"][5] = Value::Null;
        pair["height"]["data"][15] = Value::Null;
        let result = run("surface-from-height", pair.clone()).unwrap();
        assert_eq!(result["values"][0], Value::Null);
        assert_eq!(result["values"][1], 8.0);
        assert_eq!(result["values"][2], Value::Null);
        assert_eq!(result["valid"].as_array().unwrap().len(), 15);
        pair["height"]["band"]["datum"] = json!("unknown");
        assert!(run("surface-from-height", pair)
            .unwrap_err()
            .contains("datum"));
    }

    #[test]
    fn profile_preserves_ambiguous_tangents_and_checks_limits() {
        let mut q = fixture("profile");
        q["input"]["line"] = json!([[0, 2], [4, 2], [0, 2]]);
        let result = run("profile", q.clone()).unwrap();
        assert_eq!(result["quality"][12], 3);
        assert!(result["values"][12].is_null());
        assert!(result["x"][12].is_null());
        assert_eq!(result["quality"][13], 0);
        for limits in [json!({"maxBytes":1}), json!({"maxCells":5})] {
            q["limits"] = limits;
            assert!(run("profile", q.clone()).unwrap_err().contains("budget"));
        }
        for limits in [
            json!({"maxCells":1_000_001}),
            json!({"maxBytes":67_108_865}),
        ] {
            q["limits"] = limits;
            assert!(run("profile", q.clone())
                .unwrap_err()
                .contains("cannot exceed"));
        }
        q["limits"] = json!({"cells":1});
        assert!(run("profile", q).unwrap_err().contains("unknown field"));
    }

    #[test]
    fn categorical_zones_and_refusal_of_result_expansion() {
        let mut q = fixture("zones");
        q["band"]["kind"] = json!("class");
        q["input"]["percentiles"] = json!([]);
        let result = run("zones", q.clone()).unwrap();
        assert_eq!(
            result["zones"][0]["values"]["histogram"],
            json!({"0":1,"1":1,"2":2,"4":2,"5":1,"6":1})
        );
        q["band"]["kind"] = json!("ground");
        q["input"]["percentiles"] = json!(vec![10; 1000]);
        q["input"]["zones"] = json!(vec![q["input"]["zones"][0].clone(); 200]);
        assert!(run("zones", q).unwrap_err().contains("split"));
    }

    #[test]
    fn zones_weight_cells_by_area_on_request() {
        // Two rows of 30° cells: the row on the equator covers more ground.
        let mut q = json!({
            "band": {
                "source": "model", "layer": "field", "kind": "continuous", "frame": "WGS84",
                "datum": "unknown", "units": "K", "affine": [10, 0, 0, 0, -30, 60],
                "pixel": "corner", "width": 2, "height": 2
            },
            "data": [10, 10, 20, null],
            "input": {"frame": "WGS84", "zones": [{"id": "all", "geometries": [
                "POLYGON((0 0,20 0,20 60,0 60,0 0))"
            ]}]}
        });
        let plain = run("zones", q.clone()).unwrap()["zones"][0].take();
        assert_eq!(plain["coverage"], 0.75);
        assert_eq!(plain["values"]["mean"], 40. / 3.);
        for key in ["weights", "includedAreaM2"] {
            assert!(plain.get(key).is_none());
        }
        assert!(plain["values"].get("integralM2").is_none());
        q["input"]["weights"] = json!("area");
        let zone = run("zones", q.clone()).unwrap()["zones"][0].take();
        let number = |v: &Value| v.as_f64().unwrap();
        assert_eq!(zone["weights"], "area");
        assert_eq!((&zone["valid"], &zone["included"]), (&json!(3), &json!(4)));
        assert_eq!(zone["validAreaM2"], plain["validAreaM2"]);
        let coverage = number(&zone["validAreaM2"]) / number(&zone["includedAreaM2"]);
        assert_eq!(number(&zone["coverage"]), coverage);
        // The missing cell is one of the two larger ones.
        assert!(coverage < 0.75);
        let values = &zone["values"];
        assert_eq!(
            number(&values["mean"]),
            number(&values["integralM2"]) / number(&zone["validAreaM2"])
        );
        assert!(number(&values["mean"]) > 40. / 3. && number(&values["std"]) > 0.);
        q["input"]["weights"] = json!("fraction");
        assert!(run("zones", q).unwrap_err().contains("unknown variant"));
    }

    #[test]
    fn a_wide_zone_reads_each_tile_once() {
        // Ten tiles across and two down, with a cache of one and bytes for
        // a single pass over the grid.
        let mut q = json!({
            "band": {
                "source": "model", "layer": "field", "kind": "continuous", "frame": "yard",
                "datum": "unknown", "units": "K", "affine": [1, 0, 0, 0, 1, 0],
                "pixel": "center", "width": 80, "height": 16
            },
            "data": (0..1280).map(|i| f64::from(i) * 0.1).collect::<Vec<_>>(),
            "input": {"frame": "yard", "weights": "area", "zones": [{"id": "all", "geometries": [
                "POLYGON((-0.5 -0.5,79.5 -0.5,79.5 15.5,-0.5 15.5,-0.5 -0.5))"
            ]}]},
            "limits": {"tileSize": 8, "cacheTiles": 1, "maxBytes": 10_240, "maxCells": 1280}
        });
        let narrow = run("zones", q.clone()).unwrap();
        assert_eq!(narrow["usage"]["reads"], 20);
        assert_eq!(narrow["usage"]["cells"], 1280);
        q["limits"] = json!({});
        let whole = run("zones", q).unwrap();
        assert_eq!(whole["usage"]["reads"], 1);
        assert_eq!(narrow["zones"], whole["zones"]);
    }

    #[test]
    fn series_use_the_same_kernel_and_write_missing_values_as_null() {
        // Two cells at three times, with one value missing.
        let mut q = json!({
            "band": {
                "source": "model", "layer": "pr", "kind": "continuous", "frame": "yard",
                "datum": "unknown", "units": "mm", "affine": [1, 0, 0, 0, 1, 0],
                "pixel": "center", "width": 2, "height": 1,
                "axes": [{"name": "time", "values": [2000, 2001, 2003], "units": "year"}]
            },
            "data": [1, 5, 3, null, 7, 9],
            "input": {"frame": "yard", "points": [[0, 0], [1, 0]], "along": {"axis": "time"},
                "reduce": {"statistics": ["sum", "trend"],
                    "thresholds": [{"atLeast": 3}, {"greaterThan": 5}]}}
        });
        let result = run("point-series", q.clone()).unwrap();
        assert_eq!(result["values"], json!([1.0, 3.0, 7.0, 5.0, null, 9.0]));
        assert_eq!(result["quality"], json!([0, 0, 0, 0, 2, 0]));
        assert_eq!(result["coverage"], json!([1.0, 0.5, 1.0]));
        assert_eq!(result["reduced"]["sum"], json!([11.0, null]));
        // Two millimetres a year over uneven years.
        let trend = &result["reduced"]["trend"];
        assert!((trend[0].as_f64().unwrap() - 2.).abs() < 1e-12);
        assert!(trend[1].is_null());
        assert_eq!(result["reduced"]["count"], json!([3, 2]));
        // Counted out of `count`, and null below `minCount` like the rest.
        assert_eq!(
            result["reduced"]["thresholds"],
            json!([
                {"atLeast": 3.0, "passed": [2.0, null]},
                {"greaterThan": 5.0, "passed": [1.0, null]},
            ])
        );
        assert_eq!(result["usage"]["cells"], 6);
        assert!(result.get("selection").is_none());

        q["input"] = json!({"frame": "yard", "along": {"axis": "time", "range": [2001, 2010]},
            "zones": [{"id": "both", "geometries": ["POLYGON((-1 -1,2 -1,2 1,-1 1,-1 -1))"]}]});
        let result = run("zone-series", q.clone()).unwrap();
        assert_eq!(result["coordinates"], json!([2001.0, 2003.0]));
        assert_eq!(result["mean"], json!([3.0, 8.0]));
        assert_eq!(result["valid"], json!([1, 2]));
        assert!(result["reduced"].is_null());
        // The slice means are 3 and 8.
        q["input"]["reduce"] = json!({"thresholds": [{"atLeast": 8}, {"lessThan": 3}]});
        let reduced = run("zone-series", q.clone()).unwrap()["reduced"].take();
        assert_eq!(reduced["count"], json!([2]));
        assert_eq!(
            reduced["thresholds"],
            json!([{"atLeast": 8.0, "passed": [1.0]}, {"lessThan": 3.0, "passed": [0.0]}])
        );
        q["input"]["reduce"]["thresholds"][0] = json!({"above": 8});
        assert!(run("zone-series", q.clone())
            .unwrap_err()
            .contains("unknown variant"));
        q["input"].as_object_mut().unwrap().remove("reduce");
        q["limits"] = json!({"maxCells": 7});
        assert!(run("zone-series", q.clone())
            .unwrap_err()
            .contains("budget"));
        q.as_object_mut().unwrap().remove("limits");

        q["input"] = json!({"frame": "yard", "points": [[0, 0]]});
        assert!(run("points", q.clone()).unwrap_err().contains("axis time"));
        q["input"]["select"] = json!({"time": {"value": 2002.5, "match": "nearest"}});
        let result = run("points", q).unwrap();
        assert_eq!(result["values"], json!([7.0]));
        assert_eq!(
            result["selection"],
            json!([{"axis": "time", "index": 2, "value": 2003.0}])
        );
    }

    #[test]
    fn threshold_columns_count_towards_the_result_size() {
        // Each of 16 thresholds adds a value per point to a result that is
        // otherwise small enough.
        let mut q = json!({
            "band": {
                "source": "model", "layer": "pr", "kind": "continuous", "frame": "yard",
                "datum": "unknown", "units": "mm", "affine": [1, 0, 0, 0, 1, 0],
                "pixel": "center", "width": 1, "height": 1,
                "axes": [{"name": "time", "values": [0], "units": "year"}]
            },
            "data": [1],
            "input": {"frame": "yard", "points": vec![[0, 0]; 30_000], "series": false,
                "along": {"axis": "time"}, "reduce": {"thresholds": [{"atLeast": 1}]}}
        });
        assert!(run("point-series", q.clone()).is_ok());
        q["input"]["reduce"]["thresholds"] = json!(vec![json!({"atLeast": 1}); 16]);
        assert!(run("point-series", q).unwrap_err().contains("split"));
    }

    #[test]
    fn terrain_gaps_and_ray_pagination() {
        let mut q = fixture("sight");
        q["data"] =
            json!([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, null, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        q["input"]["obstacles"] = json!([]);
        q["input"]["maxRays"] = json!(2);
        let result = run("visibility", q.clone()).unwrap();
        assert_eq!(result["rows"][0]["state"], "unknown");
        assert_eq!(result["rows"][0]["reason"], "terrainGap");
        assert_eq!(result["complete"], false);
        assert_eq!(result["incompleteM"], json!([2.0, 9.0]));
        q["input"]["offset"] = result["nextStation"].clone();
        let rest = run("visibility", q).unwrap();
        assert_eq!(rest["offset"], 2);
        assert_eq!(rest["rows"][0]["stationM"], 2.0);
        assert_eq!(rest["complete"], true);
    }

    /// The guide whose numbers and wording the tests below check.
    const GUIDE: &str = include_str!("../../../docs/native-terrain.md");

    /// A belt around the globe, with vertices close enough together for a
    /// WGS 84 ring.
    fn belt(south: f64, north: f64) -> String {
        format!(
            "POLYGON((-180 {south},-90 {south},0 {south},90 {south},180 {south},\
             180 {north},90 {north},0 {north},-90 {north},-180 {north},-180 {south}))"
        )
    }

    /// A global grid of `step` degrees with `slices` slices. An odd number
    /// of rows puts the first and last on the poles.
    fn globe(step: f64, width: u32, height: u32, slices: usize) -> Value {
        let edge = if height % 2 == 1 { 0. } else { step / 2. };
        let cells = width as usize * height as usize;
        // Gaps, and a mean that differs between the hemispheres.
        let data = (0..cells * slices).map(|i| match i % 11 {
            3 => Value::Null,
            n => json!(280. + n as f64 + (i % cells / width as usize) as f64 * 0.1),
        });
        json!({
            "band": {
                "source": "model", "layer": "tas", "kind": "continuous", "frame": "WGS84",
                "datum": "unknown", "units": "K", "pixel": "center",
                "affine": [step, 0, -180. + edge, 0, -step, 90. - edge],
                "width": width, "height": height,
                "axes": [{"name": "time", "units": "month",
                    "values": (0..slices).collect::<Vec<_>>()}]
            },
            "data": data.collect::<Vec<_>>(),
        })
    }

    fn over(south: f64, north: f64) -> Value {
        json!({"frame": "WGS84", "weights": "area",
            "zones": [{"id": "zone", "geometries": [belt(south, north)]}]})
    }

    fn series(grid: &Value, mut input: Value) -> Result<Value, String> {
        let mut request = grid.clone();
        input["along"] = json!({"axis": "time"});
        request["input"] = input;
        run("zone-series", request)
    }

    fn number(v: &Value) -> f64 {
        v.as_f64().unwrap()
    }

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-9 * b.abs().max(1.), "{a} is not {b}");
    }

    fn thousands(n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(digit);
        }
        out
    }

    #[test]
    fn a_global_series_on_a_one_degree_grid_stops_at_fourteen_slices() {
        let whole = series(&globe(1., 360, 180, 14), over(-90., 90.)).unwrap();
        assert_eq!(whole["coordinates"].as_array().unwrap().len(), 14);
        assert_eq!(whole["zones"][0]["included"], 64_800);
        // The candidates once, then every included cell per slice.
        assert_eq!(whole["usage"]["cells"], 64_800 * 15);
        let refused = series(&globe(1., 360, 180, 15), over(-90., 90.)).unwrap_err();
        assert!(refused.contains("raster cell budget exceeded, a series counts every slice"));
    }

    #[test]
    fn the_guide_gives_the_cost_of_global_zones() {
        // Step, columns, rows and the slices of one series that fit.
        for (step, width, height, slices) in [
            (0.25, 1440, 721, 0),
            (0.25, 1440, 720, 0),
            (1., 360, 181, 14),
            (1., 360, 180, 14),
            (2.5, 144, 73, 94),
            (2.5, 144, 72, 95),
        ] {
            let grid = globe(step, width, height, 1);
            let values: Vec<f64> = grid["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap_or(f64::NAN))
                .collect();
            let band: Band = serde_json::from_value(grid["band"].clone()).unwrap();
            // The crate takes any limit, so it can count what the command
            // refuses.
            let limits = Limits {
                max_cells: 2_000_000,
                ..Limits::default()
            };
            let mut raster = Raster::from_array(band, &values, None, limits).unwrap();
            let zones = ready(raster.zones(serde_json::from_value(over(-90., 90.)).unwrap()));
            let (included, candidates) = (zones.unwrap()[0].included, raster.usage().cells);
            assert_eq!(included, width * height);
            let max = Limits::default().max_cells;
            assert_eq!(max.saturating_sub(candidates) / included, slices);
            let mut one = grid.clone();
            one["input"] = over(-90., 90.);
            let one = run("zones", one);
            if slices == 0 {
                assert!(one.unwrap_err().contains("raster cell budget exceeded"));
            } else {
                assert_eq!(one.unwrap()["usage"]["cells"], candidates);
                let fits = series(
                    &globe(step, width, height, slices as usize),
                    over(-90., 90.),
                );
                assert_eq!(
                    fits.unwrap()["usage"]["cells"],
                    candidates + slices * included
                );
                let more = globe(step, width, height, slices as usize + 1);
                assert!(series(&more, over(-90., 90.))
                    .unwrap_err()
                    .contains("counts every slice"));
            }
            let fit = match slices {
                0 => "none".to_owned(),
                n => n.to_string(),
            };
            let row = format!(
                "| {step}° | {width} × {height} | {} | {} | {fit} |",
                thousands(candidates.into()),
                thousands(included.into())
            );
            assert!(GUIDE.contains(&row), "the guide lacks {row}");
        }
    }

    #[test]
    fn the_guide_quotes_the_native_ceilings() {
        let max = Limits::default();
        assert_eq!((max.max_cells, max.max_bytes), (1_000_000, 67_108_864));
        let mut q = fixture("profile");
        q["limits"] = json!({"maxCells": 1_000_001});
        let refused = run("profile", q).unwrap_err();
        for text in [
            refused,
            thousands(max.max_cells.into()),
            thousands(max.max_bytes),
            "raster cell budget exceeded, a series counts every slice".into(),
            format!("{} KiB", crate::MAX_RESULT_BYTES / 1024),
            format!("{} MiB", relate_geo_child::request::MAX_BYTES >> 20),
        ] {
            assert!(GUIDE.contains(&text), "the guide lacks {text}");
        }
    }

    #[test]
    fn parts_of_a_zone_join_to_the_mean_of_the_whole() {
        // A quarter degree zone the command only takes in parts, cut between
        // the equator and the row north of it.
        let grid = globe(0.25, 1440, 721, 1);
        let zone = |south, north| {
            let mut request = grid.clone();
            request["input"] = over(south, north);
            run("zones", request).map(|mut r| r["zones"][0].take())
        };
        assert!(zone(-90., 90.).unwrap_err().contains("budget"));
        let parts = [zone(0.125, 90.).unwrap(), zone(-90., 0.125).unwrap()];
        let integral: f64 = parts
            .iter()
            .map(|z| number(&z["values"]["integralM2"]))
            .sum();
        let area: f64 = parts.iter().map(|z| number(&z["validAreaM2"])).sum();
        let values: Vec<f64> = grid["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap_or(f64::NAN))
            .collect();
        let limits = Limits {
            max_cells: 1_038_961,
            ..Limits::default()
        };
        let band = serde_json::from_value(grid["band"].clone()).unwrap();
        let mut raster = Raster::from_array(band, &values, None, limits).unwrap();
        let zones = ready(raster.zones(serde_json::from_value(over(-90., 90.)).unwrap()));
        let whole = serde_json::to_value(&zones.unwrap()[0]).unwrap();
        assert_close(integral / area, number(&whole["values"]["mean"]));
        assert_close(area, number(&whole["validAreaM2"]));
        // The parts have different means, so averaging them is wrong.
        let means = parts.each_ref().map(|z| number(&z["values"]["mean"]));
        assert!((means[0] + means[1] - 2. * integral / area).abs() > 1e-3);

        // The same in every slice of a series, where one part has a slice
        // without data.
        let mut grid = globe(2.5, 144, 72, 3);
        for value in &mut grid["data"].as_array_mut().unwrap()[10_368..10_368 + 5_184] {
            *value = Value::Null;
        }
        let whole = series(&grid, over(-90., 90.)).unwrap();
        let parts = [(0., 90.), (-90., 0.)].map(|(s, n)| series(&grid, over(s, n)).unwrap());
        assert!(parts[0]["mean"][1].is_null());
        for s in 0..3 {
            let (mut sum, mut area) = (0., 0.);
            for part in &parts {
                let valid = number(&part["validAreaM2"][s]);
                sum += part["mean"][s].as_f64().unwrap_or(0.) * valid;
                area += valid;
            }
            assert_close(sum / area, number(&whole["mean"][s]));
        }
        // A cut through a row of centres loses that row.
        let halves = [(1.25, 90.), (-90., 1.25)].map(|(s, n)| series(&grid, over(s, n)).unwrap());
        let included = halves
            .iter()
            .map(|h| h["zones"][0]["included"].as_u64().unwrap());
        assert_eq!(included.sum::<u64>(), 10_368 - 144);
    }

    /// A zone from pole to pole between two meridians.
    fn sector(west: f64, east: f64) -> String {
        let middle = (west + east) / 2.;
        format!(
            "POLYGON(({west} -90,{middle} -90,{east} -90,\
             {east} 90,{middle} 90,{west} 90,{west} -90))"
        )
    }

    #[test]
    fn parts_cut_along_meridians_keep_both_sides_of_the_antimeridian() {
        // Centres on ±180° and the poles, in both longitude conventions.
        for (origin, seam) in [(-180., 0), (0., 72)] {
            let mut grid = globe(2.5, 144, 73, 1);
            grid["band"]["affine"][2] = json!(origin);
            // A warm column on the meridian, so that losing it shows.
            for row in 0..73 {
                grid["data"][row * 144 + seam] = json!(400);
            }
            let zone = |geometries: &[String]| {
                let mut request = grid.clone();
                request["input"] = json!({"frame": "WGS84", "weights": "area",
                    "zones": [{"id": "zone", "geometries": geometries}]});
                run("zones", request).unwrap()["zones"][0].take()
            };
            let join = |parts: [Value; 2]| {
                let sum = |f: fn(&Value) -> &Value| parts.iter().map(|z| number(f(z))).sum::<f64>();
                let mean = sum(|z| &z["values"]["integralM2"]) / sum(|z| &z["validAreaM2"]);
                (sum(|z| &z["included"]), mean)
            };
            let whole = zone(&[belt(-90., 90.)]);
            assert_eq!(whole["included"], 144 * 73);
            let mean = number(&whole["values"]["mean"]);

            let pacific = [sector(-180., -88.75), sector(91.25, 180.)];
            let (included, joined) = join([zone(&pacific), zone(&[sector(-88.75, 91.25)])]);
            assert_eq!(included, 144. * 73.);
            assert_close(joined, mean);

            // Halves that meet at ±180° lose its column, although the other
            // cut runs between centres.
            let halves = [sector(-180., 1.25), sector(1.25, 180.)];
            let (included, joined) = join(halves.map(|half| zone(&[half])));
            assert_eq!(included, 143. * 73.);
            assert!((joined - mean).abs() > 0.1);
        }
    }

    #[test]
    fn overlapping_boxes_of_a_zone_are_counted_once_each() {
        // Two triangles on either side of a diagonal share one box of
        // 20 × 20 centres.
        let mut request = globe(1., 360, 180, 1);
        let mut cells = |geometries: &[&str]| {
            request["input"] = json!({"frame": "WGS84",
                "zones": [{"id": "zone", "geometries": geometries}]});
            let result = run("zones", request.clone()).unwrap();
            assert!(number(&result["zones"][0]["included"]) <= 400.);
            result["usage"]["cells"].clone()
        };
        let lower = "POLYGON((0 0,20 0,20 20,0 0))";
        let upper = "POLYGON((0 0,20 20,0 20,0 0))";
        assert_eq!(cells(&[lower]), 400);
        assert_eq!(cells(&[lower, upper]), 800);
    }

    #[test]
    fn runs_of_slices_append_zone_by_zone() {
        let request = |slices: std::ops::Range<usize>| {
            let mut grid = globe(2.5, 144, 72, 3);
            let values = grid["data"].as_array_mut().unwrap();
            for (i, value) in values.iter_mut().enumerate() {
                // Every slice has its own mean.
                if let Some(v) = value.as_f64() {
                    *value = json!(v + 100. * (i / 10_368) as f64);
                }
            }
            *values = values[slices.start * 10_368..slices.end * 10_368].to_vec();
            grid["band"]["axes"][0]["values"] = json!(slices.collect::<Vec<_>>());
            let mut input = over(0., 90.);
            let south = json!({"id": "south", "geometries": [belt(-90., 0.)]});
            input["zones"].as_array_mut().unwrap().push(south);
            series(&grid, input).unwrap()
        };
        let whole = request(0..3);
        let parts = [request(0..2), request(2..3)];
        for column in ["mean", "validAreaM2", "valid", "min", "max"] {
            let joined: Vec<Value> = (0..2)
                .flat_map(|zone| {
                    parts.iter().flat_map(move |part| {
                        let slices = part["coordinates"].as_array().unwrap().len();
                        part[column].as_array().unwrap()[zone * slices..][..slices].to_vec()
                    })
                })
                .collect();
            assert_eq!(whole[column], Value::Array(joined), "{column}");
        }
        // Appending the whole columns puts the slices in another order.
        let appended = parts.iter().flat_map(|p| p["mean"].as_array().unwrap());
        assert_ne!(whole["mean"], Value::Array(appended.cloned().collect()));
    }
}
