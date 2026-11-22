//! The `overture-to-graph` extension child: Overture Maps themes from
//! GeoParquet into the shapes of `docs/conventions.md`.

use overture_to_graph::{import, Envelope};
use relate_geo_child::run;

const NAME: &str = "overture-to-graph";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        import,
    )
}
