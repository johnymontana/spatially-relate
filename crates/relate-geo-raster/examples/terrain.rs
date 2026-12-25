//! Run against the same hand-counted fixtures as the module worker.
use relate_geo::{
    crossing::Crossing,
    overlay::{coverage, Overlay},
};
use relate_geo_raster::{Band, Limits, Raster};
use serde_json::Value;
use std::task::{Context, Poll, Waker};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input: Overlay =
        serde_json::from_str(include_str!("../../../fixtures/terrain/overlay.json"))?;
    println!("Woodland coverage {} m", coverage(&input.run()?)?);
    let crossing: Crossing =
        serde_json::from_str(include_str!("../../../fixtures/terrain/crossing.json"))?;
    println!("Crossing {:?}", crossing.assess()?);
    let mut fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/terrain/raster.json"))?;
    let band: Band = serde_json::from_value(fixture["band"].take())?;
    let values: Vec<f64> = serde_json::from_value(fixture["data"].take())?;
    let mut raster = Raster::from_array(
        band,
        &values,
        None,
        Limits {
            max_bytes: 200,
            ..Limits::default()
        },
    )?;
    let compute = async {
        let profile = raster
            .profile(serde_json::from_value(fixture["profile"].take())?)
            .await?;
        println!(
            "Elevations {:?} m, valid metres {:?}",
            profile.values, profile.valid_metres
        );
        println!(
            "Roof {:?}",
            raster
                .zones(serde_json::from_value(fixture["zones"].take())?)
                .await?[0]
        );
        println!("Working set {:?}", raster.usage());
        Ok(())
    };
    // An in-memory reader always completes on the first poll. Use your
    // application's normal async runtime for a remote reader.
    let pinned = std::pin::pin!(compute);
    match std::future::Future::poll(pinned, &mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => unreachable!("array reader does not perform I/O"),
    }
}
