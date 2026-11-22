//! The `gtfs-to-graph` extension child: one request envelope on stdin,
//! then the MCP session that writes one service day of a GTFS feed as a
//! transit graph into the store the host owns. All logic lives in the
//! lib; `main` is the session bootstrap.

use gtfs_to_graph::{import, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "gtfs-to-graph";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        import,
    )
}
