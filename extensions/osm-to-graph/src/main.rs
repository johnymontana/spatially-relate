//! The `osm-to-graph` extension child: an OpenStreetMap PBF extract in,
//! the street network of `docs/conventions.md` out. All logic lives in
//! the lib.

use osm_to_graph::{import, Envelope};
use relate_geo_child::run;

/// The mount name: the committed manifest declares the same package.
const NAME: &str = "osm-to-graph";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        import,
    )
}
