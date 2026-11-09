//! The `overture-to-graph` extension child (plan §6.4): Overture Maps
//! themes from local GeoParquet.

use overture_to_graph::{import, Envelope};
use relate_geo_child::run;

const NAME: &str = "overture-to-graph";

fn main() {
    run::<Envelope, _>(NAME, env!("CARGO_PKG_VERSION"), import)
}
