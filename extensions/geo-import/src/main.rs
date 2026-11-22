//! The `geo-import` extension child (plan §6.1): one request envelope on
//! stdin, then the MCP session that writes labelled geometry nodes into
//! the store the host owns. All logic lives in the lib; `main` is the
//! session bootstrap.

use geo_import::{import, Envelope};
use relate_geo_child::run;

/// The mount name — the committed manifest declares the same package.
const NAME: &str = "geo-import";

fn main() {
    run::<Envelope, _>(
        NAME,
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        import,
    )
}
