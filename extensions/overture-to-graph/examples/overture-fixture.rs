//! Writes the synthetic Overture-shaped GeoParquet fixtures:
//!
//! ```sh
//! cargo run -p overture-to-graph --example overture-fixture -- fixtures/overture
//! ```
//!
//! The data is invented (see `src/fixture.rs`); nothing here comes from
//! Overture Maps.

#[allow(dead_code)]
#[path = "../src/fixture.rs"]
mod fixture;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out] = args.as_slice() else {
        eprintln!("usage: overture-fixture <directory>");
        std::process::exit(2);
    };
    let root = std::path::Path::new(out);
    for table in fixture::all() {
        table.write(root);
        println!(
            "{}: {} rows",
            root.join(table.path).display(),
            table.rows.len()
        );
    }
}
