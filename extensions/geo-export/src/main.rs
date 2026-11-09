//! The `geo-export` extension child (plan §6.7): a labelled set,
//! relationship set or route back to a file.

use geo_export::{export, Envelope};
use relate_geo_child::run;

const NAME: &str = "geo-export";

fn main() {
    run::<Envelope, _>(NAME, env!("CARGO_PKG_VERSION"), export)
}
