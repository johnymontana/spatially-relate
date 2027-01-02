//! Optional, read-only raster kernel. All coordinates are in one named
//! frame. Windows expose decoded row-major samples, never transport bytes.
use geo::{Coord, LineString, Polygon};
use relate_geo::{Error, Result, Space};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

use axes::{Axis, Slice, MAX_AXES};

pub mod axes;
pub mod horizon;
pub mod sample;
pub mod series;
pub mod stats;
pub mod visibility;
#[cfg(target_arch = "wasm32")]
mod web;

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Ground,
    Surface,
    Height,
    Continuous,
    Class,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Pixel {
    Center,
    Corner,
}

fn identity() -> f64 {
    1.
}

/// Corner longitudes of a WGS 84 grid lie within one and a half turns.
const MAX_LONGITUDE: f64 = 540.;
/// Fraction of a cell allowed when a grid closes the circle or meets a
/// pole. It absorbs a single-precision step in the source metadata up to
/// 160,000 columns, whose error is at most one part in 2^24 of the span.
const EDGE_TOLERANCE: f64 = 0.01;
/// WGS 84 semi-major axis in metres, and flattening.
const SEMI_MAJOR_M: f64 = 6_378_137.;
const FLATTENING: f64 = 1. / 298.257223563;

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Band {
    pub source: String,
    pub layer: String,
    pub kind: Kind,
    pub frame: String,
    pub datum: String,
    pub units: String,
    /// x=a*column+b*row+c, y=d*column+e*row+f.
    pub affine: [f64; 6],
    pub pixel: Pixel,
    pub width: u32,
    pub height: u32,
    #[serde(default = "identity")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    pub no_data: Option<f64>,
    /// Axes of a stack of grids, slowest first. Empty for a single grid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<Axis>,
}

impl Band {
    fn det(&self) -> f64 {
        let [a, b, _, d, e, _] = self.affine;
        a * e - b * d
    }
    fn shift(&self) -> f64 {
        if self.pixel == Pixel::Corner {
            0.5
        } else {
            0.
        }
    }
    /// Metres per native axis in a local frame, degrees in WGS 84.
    pub fn resolution(&self) -> [f64; 2] {
        let [a, b, _, d, e, _] = self.affine;
        [a.hypot(d), b.hypot(e)]
    }
    pub fn space(&self) -> Space {
        if self.frame == "WGS84" {
            Space::Geographic
        } else {
            Space::Planar
        }
    }
    /// Columns in one turn of longitude. Only a WGS 84 grid whose columns
    /// run along parallels has one: a rotated or skewed geographic grid
    /// and a local frame are never wrapped.
    fn period(&self) -> Option<f64> {
        let [a, b, _, d, _, _] = self.affine;
        (self.space() == Space::Geographic && b == 0. && d == 0.).then(|| 360. / a.abs())
    }
    /// Whether the columns close the circle of longitude, which makes the
    /// last column a neighbour of the first.
    pub fn full_circle(&self) -> bool {
        self.period()
            .is_some_and(|p| (self.width as f64 - p).abs() <= EDGE_TOLERANCE)
    }
    /// Move a fractional column by whole turns of longitude onto the
    /// footprint. A column no turn brings there stays outside it.
    fn wrap(&self, x: f64) -> f64 {
        let w = self.width as f64;
        let Some(period) = self.period() else {
            return x;
        };
        let cyclic = self.full_circle();
        // Steps such as 360/2040 have no exact binary form, which can put
        // a position on the seam just short of the last column's outer edge.
        let seam = |x: f64| cyclic && w - 0.5 - x <= 4. * f64::EPSILON * w;
        if (-0.5..w - 0.5).contains(&x) {
            return if seam(x) { -0.5 } else { x };
        }
        let period = if cyclic { w } else { period };
        let turned = (x + 0.5).rem_euclid(period);
        // A position a rounding error west of the first column's edge
        // leaves a remainder that rounds up to the period itself. On a
        // full circle that edge is the seam. Otherwise it stays outside.
        if seam(turned - 0.5) {
            -0.5
        } else if turned < period {
            turned - 0.5
        } else {
            x
        }
    }
    fn check(&self, frame: &str) -> Result<()> {
        if frame != self.frame {
            return Err(Error::msg("raster and query coordinate frames differ"));
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        if [
            &self.frame,
            &self.source,
            &self.layer,
            &self.datum,
            &self.units,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
        {
            return Err(Error::msg(
                "supply frame, source, layer, datum (or unknown) and units",
            ));
        }
        if self.width == 0
            || self.height == 0
            || self.width > i32::MAX as u32
            || self.height > i32::MAX as u32
            || self.affine.iter().any(|x| !x.is_finite())
            || !self.det().is_finite()
            || self.det() == 0.
            || !self.scale.is_finite()
            || self.scale == 0.
            || !self.offset.is_finite()
        {
            return Err(Error::msg(
                "invalid grid dimensions, affine transform, scale or offset",
            ));
        }
        axes::validate(&self.axes)?;
        if self.kind == Kind::Class && (self.scale != 1. || self.offset != 0.) {
            return Err(Error::msg("class codes require scale 1 and offset 0"));
        }
        if self.space() == Space::Geographic {
            let mut corners = [-0.5, self.width as f64 - 0.5]
                .into_iter()
                .flat_map(|x| [-0.5, self.height as f64 - 0.5].map(|y| self.world(x, y)));
            let Some(period) = self.period() else {
                // Without a seam along a meridian there is nothing to wrap.
                if corners.any(|c| c.x.abs() > 180. || c.y.abs() > 90.) {
                    return Err(Error::msg(
                        "rotated or skewed WGS84 grid crosses longitude wrap or pole",
                    ));
                }
                return Ok(());
            };
            if self.width as f64 > period + EDGE_TOLERANCE {
                return Err(Error::msg(
                    "WGS84 grid spans more than 360° of longitude, drop the repeated columns \
                     or write the step as 360° / width in double precision",
                ));
            }
            // A row of samples on a pole has cells that nominally pass it.
            // They are polar caps, so accept the row and clamp its cells.
            let reach = 90. + (0.5 + EDGE_TOLERANCE) * self.affine[4].abs();
            for c in corners {
                if c.x.abs() > MAX_LONGITUDE {
                    return Err(Error::msg(
                        "WGS84 grid longitudes must lie between -540° and 540°",
                    ));
                }
                if c.y.abs() > reach {
                    return Err(Error::msg("WGS84 grid has row centres beyond a pole"));
                }
            }
        }
        Ok(())
    }
    /// Reject ambiguous height arithmetic before reading any pixels.
    pub fn compatible(&self, other: &Band) -> Result<()> {
        self.validate()?;
        other.validate()?;
        self.check(&other.frame)?;
        if self.affine != other.affine
            || self.pixel != other.pixel
            || self.width != other.width
            || self.height != other.height
        {
            return Err(Error::msg(
                "align raster dimensions, transform and pixel convention first",
            ));
        }
        if self.axes != other.axes {
            return Err(Error::msg("raster time, level or other axes differ"));
        }
        if self.datum != other.datum
            || self.datum.eq_ignore_ascii_case("unknown")
            || self.units != other.units
        {
            return Err(Error::msg(
                "incompatible or unknown vertical datum or units",
            ));
        }
        Ok(())
    }
    /// Convert a world position to fractional zero-based centre indices.
    pub fn pixel_at(&self, p: Coord) -> Coord {
        let [a, b, c, d, e, f] = self.affine;
        let (x, y) = (p.x - c, p.y - f);
        Coord {
            x: (e * x - b * y) / self.det() - self.shift(),
            y: (a * y - d * x) / self.det() - self.shift(),
        }
    }
    pub fn world(&self, col: f64, row: f64) -> Coord {
        let [a, b, c, d, e, f] = self.affine;
        let (i, j) = (col + self.shift(), row + self.shift());
        Coord {
            x: a * i + b * j + c,
            y: d * i + e * j + f,
        }
    }
    /// The area of one cell. In WGS 84 a cell whose sides follow parallels
    /// and meridians is its share of the ellipsoidal band between its two
    /// parallels: Δλ b²/2 (q(φ₂) - q(φ₁)), with
    /// q(φ) = sin φ / (1 - e² sin² φ) + atanh(e sin φ) / e. This is exact at
    /// any width, whichever of the two the grid's columns follow. A cell at
    /// another angle is the geodesic polygon through its four corners,
    /// which suits cells up to a few degrees only.
    fn area_m2(&self, col: f64, row: f64) -> f64 {
        #[cfg(test)]
        AREAS.set(AREAS.get() + 1);
        if self.space() == Space::Planar {
            return self.det().abs();
        }
        let [a, b, _, d, e, _] = self.affine;
        if b == 0. && d == 0. || a == 0. && e == 0. {
            // A cell that nominally passes a pole ends there.
            let [p, q] =
                [-0.5, 0.5].map(|h| self.world(col + h, row + h).y.clamp(-90., 90.).to_radians());
            let (s, t) = (p.sin(), q.sin());
            // Differences in closed form keep small cells precise.
            let rise = 2. * ((p + q) / 2.).cos() * ((q - p) / 2.).sin().abs();
            let e2 = FLATTENING * (2. - FLATTENING);
            let (ecc, polar) = (e2.sqrt(), SEMI_MAJOR_M * (1. - FLATTENING));
            let band = rise * (1. + e2 * s * t) / ((1. - e2 * s * s) * (1. - e2 * t * t))
                + (ecc * rise / (1. - e2 * s * t)).atanh() / ecc;
            return (a.abs() + b.abs()).to_radians() * polar * polar / 2. * band;
        }
        let coords = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|(x, y)| {
            let mut c = self.world(col + x, row + y);
            // A cell beyond the grid may pass a pole. It ends there.
            c.y = c.y.clamp(-90., 90.);
            c
        });
        Space::Geographic.area_m2(&Polygon::new(LineString(coords.to_vec()), vec![]))
    }
}

#[cfg(test)]
thread_local! {
    /// How many cell areas this test has worked out.
    static AREAS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Limits {
    pub tile_size: u32,
    pub cache_tiles: usize,
    pub max_bytes: u64,
    pub max_cells: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            tile_size: 128,
            cache_tiles: 8,
            max_bytes: 64 << 20,
            max_cells: 1_000_000,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub reads: u64,
    pub decoded_bytes: u64,
    pub peak_cache_bytes: u64,
    pub cells: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// The slice along each of the band's axes, in their order. Entries
    /// past the last axis are zero.
    pub index: [u32; MAX_AXES],
}

/// Reads one clipped tile of one slice, with invalid cells represented as NaN.
/// Cancellation may be reported as an error at either await point.
#[allow(async_fn_in_trait)]
pub trait Reader {
    async fn read(&mut self, window: Window) -> Result<Vec<f64>>;
    async fn checkpoint(&mut self) -> Result<()> {
        Ok(())
    }
}

struct Tile {
    window: Window,
    values: Vec<f64>,
}

pub struct Raster<R> {
    band: Band,
    reader: R,
    limits: Limits,
    cache: VecDeque<Tile>,
    usage: Usage,
    index: [u32; MAX_AXES],
    selection: Vec<Slice>,
}

impl<R: Reader> Raster<R> {
    pub fn new(band: Band, reader: R, limits: Limits) -> Result<Self> {
        band.validate()?;
        if !(1..=2048).contains(&limits.tile_size) || !(1..=256).contains(&limits.cache_tiles) {
            return Err(Error::msg("expected tileSize 1..2048, cacheTiles 1..256"));
        }
        Ok(Self {
            band,
            reader,
            limits,
            cache: VecDeque::new(),
            usage: Usage::default(),
            index: [0; MAX_AXES],
            selection: vec![],
        })
    }
    pub fn usage(&self) -> &Usage {
        &self.usage
    }
    pub fn band(&self) -> &Band {
        &self.band
    }

    /// Refuse work that the cell budget cannot finish before any read.
    fn reserve(&self, work: u64) -> Result<()> {
        if work > (self.limits.max_cells - self.usage.cells) as u64 {
            return Err(Error::msg(
                "raster cell budget exceeded, a series counts every slice",
            ));
        }
        Ok(())
    }

    async fn tick(&mut self) -> Result<()> {
        if self.usage.cells >= self.limits.max_cells {
            return Err(Error::msg("raster cell budget exceeded"));
        }
        if self.usage.cells.is_multiple_of(2048) {
            self.reader.checkpoint().await?;
        }
        self.usage.cells += 1;
        Ok(())
    }

    /// Fetch a decoded cell. The caller checks coordinates and charges
    /// work separately so excluded pixels also count against CPU limits.
    async fn cell(&mut self, col: u32, row: u32) -> Result<Option<f64>> {
        let n = self.limits.tile_size;
        let (x, y) = (col / n * n, row / n * n);
        let width = n.min(self.band.width - x);
        let height = n.min(self.band.height - y);
        let window = Window {
            x,
            y,
            width,
            height,
            index: self.index,
        };
        let tile = if let Some(pos) = self.cache.iter().position(|t| t.window == window) {
            self.cache.remove(pos).unwrap()
        } else {
            let bytes = width as u64 * height as u64 * 8;
            if self.limits.max_bytes - self.usage.decoded_bytes < bytes {
                return Err(Error::msg(
                    "decoded raster byte budget exceeded before window read",
                ));
            }
            if self.cache.len() == self.limits.cache_tiles {
                self.cache.pop_back();
            }
            let values = self.reader.read(window).await?;
            if values.len() != (width * height) as usize {
                return Err(Error::msg("wrong raster window size"));
            }
            self.usage.decoded_bytes += bytes;
            self.usage.reads += 1;
            let resident = bytes
                + self
                    .cache
                    .iter()
                    .map(|t| t.values.len() as u64 * 8)
                    .sum::<u64>();
            self.usage.peak_cache_bytes = self.usage.peak_cache_bytes.max(resident);
            Tile { window, values }
        };
        let v = tile.values[((row - y) * width + (col - x)) as usize];
        self.cache.push_front(tile);
        if !v.is_finite() || self.band.no_data == Some(v) {
            return Ok(None);
        }
        let value = v * self.band.scale + self.band.offset;
        if !value.is_finite() || self.band.kind == Kind::Class && value.fract() != 0. {
            return Err(Error::msg("invalid decoded value or noninteger class"));
        }
        Ok(Some(value))
    }
}

pub struct Array<'a> {
    width: usize,
    /// Values in one slice.
    cells: usize,
    /// Length of each extra axis.
    shape: Vec<usize>,
    values: &'a [f64],
    valid: Option<&'a [u8]>,
}

impl Reader for Array<'_> {
    async fn read(&mut self, w: Window) -> Result<Vec<f64>> {
        let mut out = Vec::with_capacity((w.width * w.height) as usize);
        let slice = self.shape.iter().zip(w.index);
        let start = slice.fold(0, |at, (&n, i)| at * n + i as usize) * self.cells;
        for y in w.y..w.y + w.height {
            for x in w.x..w.x + w.width {
                let i = start + y as usize * self.width + x as usize;
                out.push(if self.valid.is_some_and(|v| v[i] == 0) {
                    f64::NAN
                } else {
                    self.values[i]
                });
            }
        }
        Ok(out)
    }
}

impl<'a> Raster<Array<'a>> {
    /// Row-major values. A band with axes takes its slices one after the
    /// other, the last axis varying fastest.
    pub fn from_array(
        band: Band,
        values: &'a [f64],
        valid: Option<&'a [u8]>,
        limits: Limits,
    ) -> Result<Self> {
        let width = band.width as usize;
        let cells = width.checked_mul(band.height as usize);
        let total = cells.zip(band.slices()).and_then(|(a, b)| a.checked_mul(b));
        if total != Some(values.len()) || valid.is_some_and(|v| v.len() != values.len()) {
            return Err(Error::msg("array dimensions do not match the band"));
        }
        let shape = band.axes.iter().map(|a| a.values.len()).collect();
        Self::new(
            band,
            Array {
                width,
                cells: cells.unwrap_or(0),
                shape,
                values,
                valid,
            },
            limits,
        )
    }
}
