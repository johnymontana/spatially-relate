//! The `parcel-to-graph` extension child: normalised parcel files into
//! the `Parcel` shape of `docs/conventions.md`.

use parcel_to_graph::{import, Envelope};
use relate_geo_child::run;

const NAME: &str = "parcel-to-graph";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        import,
    )
}
