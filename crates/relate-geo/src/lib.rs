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
//! - [`index`] — two `rstar` R-trees: feature bboxes for predicate
//!   candidates, and points on the unit sphere for exact kNN and radius
//!   queries at any latitude.
//! - [`crs`] — reprojection to WGS 84 (`proj4rs` + `crs-definitions`),
//!   structural `.prj` parsing, UTM zone picking.
//! - [`simplify`] — guarded Douglas-Peucker in a local metric frame, with
//!   metre tolerances and vertex caps.
//! - [`grid`] — H3 cell, ring, parent.
//! - [`profile`] — the walk/bike/drive access and speed table every
//!   network importer and the router share.
//! - [`arcs`] — the one builder of `SEGMENT` relationship rows (the
//!   network contract).
//! - [`budget`] — row sizing for chunked writes and the read pager.
//! - [`wide`] — pair joins for features at least 180° wide or around a
//!   pole, cut into windows whose edges never act as boundaries.
//! - [`wire`] — decode Relate's wire-JSON point forms, encode `point()`
//!   parameter maps.
//! - [`wkt_io`] — the one WKT codec: rounding writer (7 decimals) and a
//!   parser into `geo::Geometry`.

pub mod arcs;
pub mod budget;
pub mod crossing;
pub mod crs;
pub mod derivatives;
pub mod error;
pub mod grid;
pub mod hull;
pub mod index;
pub mod linear;
pub mod longitude;
pub mod measure;
pub mod mesh;
pub mod model;
pub mod network;
pub mod overlay;
pub mod predicate;
pub mod profile;
pub mod rejections;
pub mod seam;
pub mod simplify;
pub mod space;
pub mod wide;
pub mod wire;
pub mod wkt_io;

pub use error::{Error, Result};
pub use model::{Feature, StoredGeometry};
pub use space::{Georeference, Space};
