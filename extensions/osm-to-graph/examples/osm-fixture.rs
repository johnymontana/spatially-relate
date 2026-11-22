//! Writes the synthetic OpenStreetMap fixtures:
//!
//! ```sh
//! cargo run -p osm-to-graph --example osm-fixture -- contract fixtures/osm/contract.osm.pbf
//! cargo run -p osm-to-graph --example osm-fixture -- grid 60 /tmp/grid-60.osm.pbf
//! ```
//!
//! The data is invented (see `src/fixture.rs`); nothing here comes from
//! OpenStreetMap.

#[allow(dead_code)]
#[path = "../src/fixture.rs"]
mod fixture;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (osm, out) = match args.as_slice() {
        ["contract", out] => (fixture::contract(), *out),
        ["grid", n, out] => {
            let n: usize = n.parse().expect("grid size: a whole number of at least 2");
            (fixture::grid(n), *out)
        }
        _ => {
            eprintln!("usage: osm-fixture contract <out.osm.pbf> | grid <n> <out.osm.pbf>");
            std::process::exit(2);
        }
    };
    osm.write(std::path::Path::new(out))
        .expect("write the fixture");
    println!(
        "{out}: {} nodes, {} ways, {} relations",
        osm.nodes.len(),
        osm.ways.len(),
        osm.relations.len()
    );
}
