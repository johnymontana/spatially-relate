//! Ordered-line, overlay and crossing requests. All geometry and evidence
//! decisions live in the same Rust code as the browser operations.
use relate_geo::{
    crossing::Crossing,
    overlay::{coverage, Encounter, Overlay},
};
use relate_geo_io::linear;
use serde::Deserialize;
use serde_json::{from_value, to_value, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Windows {
    input: Overlay,
    #[serde(default = "default_segments")]
    segments: u32,
}

fn default_segments() -> u32 {
    1024
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Interior {
    rows: Vec<Encounter>,
}

pub fn run(operation: &str, request: Value) -> Result<Value, String> {
    execute(operation, request).map_err(|error| format!("{operation}: {error}"))
}

fn execute(operation: &str, mut request: Value) -> Result<Value, Box<dyn std::error::Error>> {
    Ok(match operation {
        "corridor" | "substring" | "project" => {
            let options = request.as_object_mut().ok_or("expected a JSON object")?;
            let line = options.remove("line").ok_or("missing line")?;
            if options.insert("op".into(), operation.into()).is_some() {
                return Err("set the operation only via --operation".into());
            }
            linear::execute(from_value(line)?, from_value(request)?)?
        }
        "overlay" => to_value(from_value::<Overlay>(request)?.run()?)?,
        "overlay-windows" => {
            let Windows { input, segments } = from_value(request)?;
            let mut cursor = input.cursor()?;
            let mut windows = Vec::new();
            // Keep one cursor across windows. A split through a target must
            // not close its span, duplicate a visit or lose an entry event.
            loop {
                let window = cursor.advance(segments as usize)?;
                let complete = window.complete;
                windows.push(to_value(window)?);
                if complete {
                    break;
                }
            }
            Value::Array(windows)
        }
        "interior-metres" => {
            let Interior { rows } = from_value(request)?;
            to_value(coverage(&rows)?)?
        }
        "assess-crossing" => to_value(from_value::<Crossing>(request)?.assess()?)?,
        _ => return Err("unknown geometry operation".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_ordered_lines_fail_without_panicking_or_switching_operation() {
        let input = json!({
            "line":{"frame":"Lab","geometry":{"type":"LineString","coordinates":[[0,0],[1]]}},
            "radiusM":2
        });
        assert!(run("corridor", input).is_err());
        let mut input = json!({
            "line":{"frame":"Lab","geometry":{"type":"LineString","coordinates":[[0,0],[1,0]]}},
            "radiusM":2, "op":"corridor"
        });
        assert!(run("project", input.clone())
            .unwrap_err()
            .contains("--operation"));
        input.as_object_mut().unwrap().remove("op");
        input["radiusM"] = json!(-1);
        assert!(run("corridor", input).is_err());
    }

    #[test]
    fn windows_reject_invalid_limits_or_mixed_frames() {
        let mut input: Value =
            serde_json::from_str(include_str!("../../../fixtures/terrain/overlay.json")).unwrap();
        let pages = run("overlay-windows", json!({"input":input})).unwrap();
        assert_eq!(pages[0]["rows"], run("overlay", input.clone()).unwrap());
        for limit in [0, u64::from(u32::MAX) + 1] {
            assert!(run("overlay-windows", json!({"input":input,"segments":limit})).is_err());
        }
        let mut rows = pages[0]["rows"].clone();
        rows[1]["part"] = json!(1);
        assert!(run("interior-metres", json!({"rows":rows})).is_err());
        input["routes"][0]["frame"] = json!("WGS84");
        assert!(run("overlay", input).unwrap_err().contains("mixed"));
    }
}
