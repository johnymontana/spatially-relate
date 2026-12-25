// The upstream from_code() is a 6,000-arm match. Inlining it into a hot
// importer can exhaust V8's optimizing compiler. Keep the same definitions
// as sorted data and ship only the PROJ strings the transformer consumes.
#[cfg(feature = "proj")]
fn main() -> std::io::Result<()> {
    use std::{
        env,
        fs::File,
        io::{BufWriter, Write},
        path::PathBuf,
    };
    println!("cargo:rerun-if-changed=build.rs");
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("epsg.rs");
    let mut out = BufWriter::new(File::create(path)?);
    writeln!(out, "&[")?;
    for code in u16::MIN..=u16::MAX {
        if let Some(definition) = crs_definitions::from_code(code) {
            writeln!(out, "({code}, {:?}),", definition.proj4)?;
        }
    }
    writeln!(out, "]")?;
    out.flush()
}

#[cfg(not(feature = "proj"))]
fn main() {}
