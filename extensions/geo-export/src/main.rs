//! The `geo-export` extension child: nodes of a label, or relationships
//! of a type, back to a GeoJSON or CSV file. All logic lives in the lib;
//! `main` is the session bootstrap.

use geo_export::{export, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "geo-export";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        export,
    )
}
