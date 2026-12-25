use geo_analyze::{analyze, Envelope};

fn main() {
    relate_geo_child::run::<Envelope, _>(
        "geo-analyze",
        env!("CARGO_PKG_VERSION"),
        include_str!("../package/extension.json"),
        analyze,
    )
}
