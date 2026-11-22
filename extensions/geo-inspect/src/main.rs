//! The `geo-inspect` extension child: a read-only description of a file
//! before it is imported. All logic lives in the lib; `main` is the
//! session bootstrap.

use geo_inspect::{inspect, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "geo-inspect";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        inspect,
    )
}
