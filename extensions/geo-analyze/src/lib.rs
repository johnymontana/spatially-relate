//! Stateless analyses and read-only store pages for the Relate command host.
#![deny(unused_must_use)]

mod geometry;
mod raster;
pub(crate) const MAX_RESULT_BYTES: usize = 768 * 1024;

use relate_geo_child::Session;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Envelope {
    pub operation: String,
    pub request: String,
    pub json: bool,
}

pub fn analyze(session: &mut impl Session, args: Envelope) -> Result<(), String> {
    session.run().read_only = true;
    let op = args.operation.as_str();
    let raw = relate_geo_child::request::read(&args.request)?;
    let input: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid JSON in --request: {e}"))?;
    let result = match op {
        "points"
        | "profile"
        | "zones"
        | "point-series"
        | "zone-series"
        | "visibility"
        | "horizon"
        | "surface-from-height" => raster::run(op, input)?,
        "corridor" | "substring" | "project" | "overlay" | "overlay-windows"
        | "interior-metres" | "assess-crossing" => geometry::run(op, input)?,
        "buffer" | "union" | "clip" | "difference" | "simplify" => {
            relate_geo::derivatives::run(op, input).map_err(|e| format!("{op}: {e}"))?
        }
        "feature-page" => {
            let page = relate_geo_child::columns::read(session, input)?;
            serde_json::to_value(page).map_err(|e| e.to_string())?
        }
        _ => {
            return Err(concat!(
                "choose --operation corridor, substring, project, overlay, overlay-windows, ",
                "interior-metres, assess-crossing, points, profile, zones, ",
                "point-series, zone-series, visibility, horizon, surface-from-height, ",
                "buffer, union, clip, difference, simplify or feature-page"
            )
            .into());
        }
    };
    let encoded = result.to_string();
    if encoded.len() > MAX_RESULT_BYTES {
        return Err(
            "analysis result exceeds 768 KiB, reduce the page size or split the request".into(),
        );
    }
    session.run().source = op.to_owned();
    session.run().detail("operation", json!(op));
    session.run().detail("result", result);
    let message = if args.json {
        format!("{op} complete")
    } else {
        encoded
    };
    session.finish(&message, &[]).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_and_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }
}
