//! The `geo-describe` extension child: a read-only description of the
//! store. All logic lives in the lib; `main` is the session bootstrap.

use geo_describe::{describe, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "geo-describe";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        describe,
    )
}
