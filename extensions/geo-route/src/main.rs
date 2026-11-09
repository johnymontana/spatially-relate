//! The `geo-route` extension child (plan §6.6): weighted routing out of
//! process, answers written back as graph structure.

use geo_route::{route, Envelope};
use relate_geo_child::run;

const NAME: &str = "geo-route";

fn main() {
    run::<Envelope, _>(NAME, env!("CARGO_PKG_VERSION"), route)
}
