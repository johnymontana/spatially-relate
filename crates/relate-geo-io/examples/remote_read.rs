//! Read remote GeoParquet and print what it cost.
//!
//! ```sh
//! cargo run --release -p relate-geo-io --example remote_read -- \
//!     s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/ \
//!     --bbox -122.70,45.50,-122.64,45.54
//! ```
//!
//! * `<URL>`: an `https://` object, an `s3://bucket/key.parquet`, or an
//!   `s3://bucket/prefix/` of part files (public buckets only).
//! * `--bbox minLon,minLat,maxLon,maxLat`: the clip. Without one a remote
//!   read is refused unless `--all` is given.
//! * `--columns a,b`: decode only these property columns.
//! * `--exact`: also apply the exact bbox test a package applies (the
//!   reader's clip is a hint that works on the covering bbox).
//! * `--list`: only list the objects under an `s3://` prefix.
//! * `--latest`: print the newest Overture release id and stop.
//!
//! The reader's clip is in the source CRS; this driver assumes lon/lat
//! (true of Overture), which is all a demonstration needs.

use geo::BoundingRect;
use relate_geo_io::{open, rects_intersect, remote, ReadOptions, Window};
use std::path::Path;
use std::time::Instant;

fn mb(bytes: u64) -> String {
    format!("{:.2} MB", bytes as f64 / 1e6)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if flag("--latest") {
        println!("{}", remote::overture_latest_release()?);
        return Ok(());
    }
    let Some(url) = args.first().filter(|a| !a.starts_with("--")) else {
        eprintln!(
            "usage: remote_read <URL> [--bbox minLon,minLat,maxLon,maxLat] [--columns a,b] \
             [--exact] [--all] [--list] | --latest"
        );
        std::process::exit(2);
    };
    if flag("--list") {
        let started = Instant::now();
        let objects = remote::list(url)?;
        let total: u64 = objects.iter().map(|o| o.size).sum();
        for o in &objects {
            println!("{:>14}  {}", o.size, o.url);
        }
        println!(
            "{} objects, {} in {:.2} s",
            objects.len(),
            mb(total),
            started.elapsed().as_secs_f64()
        );
        return Ok(());
    }

    let bbox = value("--bbox")
        .map(|b| Window::parse_bbox(&b))
        .transpose()?;
    let opts = ReadOptions {
        clip: bbox,
        columns: value("--columns").map(|c| c.split(',').map(str::to_string).collect()),
        allow_full_remote: flag("--all"),
        ..Default::default()
    };
    let exact = flag("--exact");

    let started = Instant::now();
    let mut source = open(Path::new(url), &opts)?;
    let opened = started.elapsed();
    let schema = source.schema()?;
    let described = started.elapsed();
    println!("source     {url}");
    println!(
        "schema     {} · crs {} · {} property columns{}",
        schema.format,
        schema
            .crs
            .as_ref()
            .map(|c| c.label())
            .unwrap_or_else(|| "undeclared".into()),
        schema.columns.len(),
        schema
            .feature_count
            .map(|n| format!(" · {n} features"))
            .unwrap_or_default()
    );

    let (mut features, mut kept, mut bad) = (0u64, 0u64, 0u64);
    let mut first = None;
    let mut first_at = None;
    for item in source.features()? {
        match item {
            Ok(f) => {
                features += 1;
                first_at.get_or_insert_with(|| started.elapsed());
                let inside = bbox.is_none_or(|b| {
                    f.geometry
                        .bounding_rect()
                        .is_some_and(|r| rects_intersect(&r, &b))
                });
                kept += u64::from(inside);
                if first.is_none() {
                    first = Some(f);
                }
            }
            Err(e) if relate_geo_io::is_record_error(&e) => bad += 1,
            Err(e) => return Err(e.into()),
        }
    }
    let done = started.elapsed();
    let s = source.stats();

    println!("features   {features} from the reader ({bad} bad records)");
    if exact {
        println!("           {kept} whose geometry's bounding box intersects --bbox");
    }
    if let Some(f) = &first {
        let mut names: Vec<&str> = f.props.keys().map(String::as_str).collect();
        names.truncate(12);
        println!("first      key {} · props {}", f.key, names.join(", "));
        if let Some(n) = f.props.get("names") {
            println!("           names {n}");
        }
    }
    println!(
        "time       {:.2} s  (open/list {:.2} s, first footer {:.2} s, first feature {:.2} s)",
        done.as_secs_f64(),
        opened.as_secs_f64(),
        (described - opened).as_secs_f64(),
        first_at.unwrap_or(done).as_secs_f64()
    );
    println!(
        "requests   {}  (footers {}, listing and data {})",
        s.requests,
        s.footer_requests,
        s.requests - s.footer_requests
    );
    println!(
        "bytes      {}  (footers {}, listing and data {})",
        mb(s.bytes_fetched),
        mb(s.footer_bytes),
        mb(s.bytes_fetched - s.footer_bytes)
    );
    println!(
        "files      {} footers read, {} with rows in the clip",
        s.files,
        s.files_read.unwrap_or(0)
    );
    println!(
        "row groups {} total, {} passed the statistics, {} held rows in the clip",
        s.row_groups_total.unwrap_or(0),
        s.row_groups_read.unwrap_or(0),
        s.row_groups_matched.unwrap_or(0)
    );
    println!(
        "rows       {} bboxes tested, {} outside the clip",
        s.rows_scanned, s.rows_clipped
    );
    Ok(())
}
