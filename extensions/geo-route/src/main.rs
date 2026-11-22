//! The `geo-route` extension child: routing over a stored street network
//! (and earliest arrival over a stored timetable), computed out of
//! process, answers written back as graph structure. All logic lives in
//! the lib.

use geo_route::{route, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "geo-route";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        route,
    )
}
