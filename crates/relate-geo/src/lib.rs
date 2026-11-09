//! `relate-geo` — the shared geometry kernel for the spatially-relate
//! extension packages (plan §5).
//!
//! Pure Rust, no MCP, no file formats, no engine dependency. Everything a
//! package *computes* lives here so the packages stay thin:
//!
//! - [`model`] — the `Feature` type and the geometry-as-properties encoder
//!   that produces the §3.1 property set (`loc`, `geom`, `geomType`,
//!   `bbox`, measures) from a geometry.
//! - [`measure`] — geodesic length/area/perimeter (Karney) and a haversine
//!   fast path.
//! - [`predicate`] — the named DE-9IM predicates with a bbox
//!   short-circuit, plus overlap area / shared boundary measures.
//! - [`index`] — an `rstar` R-tree wrapper: bulk load, bbox query, kNN,
//!   radius query in metres.
//! - [`crs`] — reprojection to WGS 84 (`proj4rs` + `crs-definitions`),
//!   `.prj` sniffing, UTM zone picking.
//! - [`simplify`] — Douglas-Peucker / Visvalingam with metre tolerances and
//!   vertex caps.
//! - [`grid`] — H3 cell, ring, parent.
//! - [`budget`] — byte accounting against the session stream cap and the
//!   window planner (§3.3).
//! - [`wire`] — decode Relate's wire-JSON point forms, encode `point()`
//!   parameter maps.
//! - [`wkt_io`] — the one WKT codec: rounding writer (7 decimals) and a
//!   parser into `geo::Geometry`.

pub mod budget;
pub mod crs;
pub mod error;
pub mod grid;
pub mod hull;
pub mod index;
pub mod measure;
pub mod mesh;
pub mod model;
pub mod network;
pub mod predicate;
pub mod simplify;
pub mod wire;
pub mod wkt_io;

pub use error::{Error, Result};
pub use model::{Feature, StoredGeometry};
