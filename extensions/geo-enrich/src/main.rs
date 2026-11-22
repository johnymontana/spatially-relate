//! The `geo-enrich` extension child (plan §6.2): spatial relationships
//! between two labelled sets, computed in the child, written back as
//! graph relationships. All logic lives in the lib.

use geo_enrich::{enrich, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "geo-enrich";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        enrich,
    )
}
