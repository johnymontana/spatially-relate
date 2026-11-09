//! The `osm-to-graph` extension child (plan §6.3): OSM PBF → a routable
//! simplified street graph. All logic lives in the lib.

use osm_to_graph::{import, Envelope};
use relate_geo_child::run;

const NAME: &str = "osm-to-graph";

fn main() {
    run::<Envelope, _>(NAME, env!("CARGO_PKG_VERSION"), import)
}
