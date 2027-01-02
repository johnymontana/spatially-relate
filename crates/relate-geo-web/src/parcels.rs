//! Parcels of a published release. `parcel-to-graph` reads the release and
//! makes every check itself (ADR 0113): it runs over a [`Supply`], which
//! notes the requests it cannot answer. They are fetched here and the read
//! starts again, until nothing is missing. Nothing is written before then.

use crate::{js_err, opts_object, remote, run_import, session::WebSession, summary};
use parcel_to_graph::{Envelope, Reads};
use relate_geo_io::remote::supply::Supply;
use serde_json::{json, Value};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// More rounds than any read takes: pointer, manifest, index footer, index
/// rows, object footers (two when a guess is short) and columns.
const ROUNDS: usize = 16;

/// Repeat `read` until the supply can answer all of it.
async fn supplied<T>(
    supply: &Arc<Supply>,
    traffic: &remote::Traffic,
    mut read: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    for _ in 0..ROUNDS {
        let result = read();
        let wanted = supply.wanted();
        if wanted.is_empty() {
            return result;
        }
        remote::fill(supply, wanted, traffic).await?;
    }
    Err("the release asks for more and more of its files".into())
}

fn envelope(args: &Value) -> Result<Envelope, JsError> {
    Ok(serde_json::from_value(args.clone())?)
}

/// Import parcels from a published release, or list its areas with
/// `list-areas`. `optsJson` holds the flags of `parcel-to-graph`; `release`
/// is `latest`, a release id or an https address, and `area`, `bbox` or
/// `polygon` selects the parcels. The server must allow cross-origin range
/// requests.
#[wasm_bindgen(js_name = importParcels)]
pub async fn import_parcels(db: JsValue, opts_json: &str) -> Result<String, JsError> {
    let args = opts_object(opts_json)?;
    let request = envelope(&args)?;
    let traffic = remote::Traffic::for_db(&db);
    let supply = Arc::new(Supply::default());
    let mut reads = supplied(&supply, &traffic, || Reads::of(&request, &supply))
        .await
        .map_err(js_err)?;
    traffic
        .tell("release", json!(reads.release))
        .map_err(js_err)?;
    for file in &reads.cost.files {
        let mut file = file.clone();
        file["rows"] = file["rowUpperBound"].clone();
        traffic.tell("file", file).map_err(js_err)?;
    }
    if reads.cost.transfer > remote::MAX_READ_BYTES {
        let mib = |n: u64| n.div_ceil(1024 * 1024);
        return Err(js_err(format!(
            "this selection is too large for a browser import: it would fetch {} MiB of parcels, \
             and the most is {} MiB. Select a smaller area, or import it with the \
             parcel-to-graph CLI",
            mib(reads.cost.transfer),
            mib(remote::MAX_READ_BYTES),
        )));
    }
    traffic.checkpoint().map_err(js_err)?;
    supplied(&supply, &traffic, || reads.request())
        .await
        .map_err(js_err)?;
    drop(reads);

    if request.list_areas {
        // A listing writes nothing, so it can start again for the names of
        // the areas it counted.
        let session = supplied(&supply, &traffic, || {
            let mut session = WebSession::new(db.clone(), "parcel-to-graph", args.clone())?;
            let request = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            parcel_to_graph::import_supplied(&mut session, request, &supply)?;
            Ok(session)
        })
        .await
        .map_err(js_err)?;
        return summary(&session);
    }
    let mut session = WebSession::new(db, "parcel-to-graph", args.clone()).map_err(js_err)?;
    run_import(&mut session, |s| {
        parcel_to_graph::import_supplied(s, request, &supply)
    })
}
