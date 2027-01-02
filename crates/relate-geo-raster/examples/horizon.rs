//! Run one page over an uncompressed, row-major little-endian float32 grid.
//! cargo run -p relate-geo-raster --example horizon -- ground.f32 request.json
use relate_geo_raster::{horizon::HorizonQuery, Band, Limits, Raster, Reader, Window};
use serde::Deserialize;
use std::{
    env,
    fs::File,
    future::Future,
    io::{self, Read, Seek, SeekFrom},
    task::{Context, Poll, Waker},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    band: Band,
    input: HorizonQuery,
    #[serde(default)]
    limits: Limits,
}

struct Float32 {
    file: File,
    width: u32,
}

impl Float32 {
    fn window(&mut self, w: Window) -> io::Result<Vec<f64>> {
        let mut row = vec![0; 4 * w.width as usize];
        let mut out = Vec::with_capacity((w.width * w.height) as usize);
        for y in w.y..w.y + w.height {
            let offset = u64::from(y) * u64::from(self.width) + u64::from(w.x);
            self.file.seek(SeekFrom::Start(offset * 4))?;
            self.file.read_exact(&mut row)?;
            out.extend(
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&bytes| f64::from(f32::from_le_bytes(bytes))),
            );
        }
        Ok(out)
    }
}

impl Reader for Float32 {
    async fn read(&mut self, w: Window) -> relate_geo::Result<Vec<f64>> {
        self.window(w)
            .map_err(|e| relate_geo::Error::msg(e.to_string()))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 {
        return Err("expected ground.f32 request.json".into());
    }
    let Request {
        band,
        input,
        limits,
    } = serde_json::from_reader(File::open(&args[2])?)?;
    band.validate()?;
    let file = File::open(&args[1])?;
    let width = band.width;
    if !band.axes.is_empty()
        || file.metadata()?.len() != 4 * u64::from(width) * u64::from(band.height)
    {
        return Err("expected one float32 per ground cell and no extra axes".into());
    }
    let mut grid = Raster::new(band, Float32 { file, width }, limits)?;
    // All I/O in this example is synchronous.
    let report =
        match std::pin::pin!(grid.horizon(input)).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(result) => result?,
            Poll::Pending => return Err("synchronous reader unexpectedly suspended".into()),
        };
    let mut output = serde_json::to_value(report)?;
    output["usage"] = serde_json::to_value(grid.usage())?;
    output["band"] = serde_json::to_value(grid.band())?;
    output["limits"] = serde_json::to_value(limits)?;
    serde_json::to_writer(io::stdout().lock(), &output)?;
    Ok(())
}
