//! H3 grids (plan §5 `grid`): cell of a point at a resolution, ring, and
//! parent — the `h3r<res>` property encoder and the `geo-enrich --predicate
//! h3` lattice.

use geo::Coord;
use h3o::{CellIndex, LatLng, Resolution};

use crate::error::{Error, Result};

/// Parse and validate a resolution flag value (0–15).
pub fn resolution(res: i64) -> Result<Resolution> {
    Resolution::try_from(u8::try_from(res).map_err(|_| Error::H3(format!("resolution {res}")))?)
        .map_err(|e| Error::H3(e.to_string()))
}

/// The H3 cell of a lon/lat point at `res`, as its hex string (the form
/// stored in `h3r<res>` properties and `H3Cell.key`).
pub fn cell_of(point: Coord<f64>, res: Resolution) -> Result<String> {
    let ll = LatLng::new(point.y, point.x).map_err(|e| Error::H3(e.to_string()))?;
    Ok(ll.to_cell(res).to_string())
}

/// Parse a cell from its hex string.
pub fn parse_cell(cell: &str) -> Result<CellIndex> {
    cell.parse::<CellIndex>()
        .map_err(|e| Error::H3(format!("'{cell}': {e}")))
}

/// The cell's parent at `res` (a coarser resolution), as a hex string.
pub fn parent(cell: &str, res: Resolution) -> Result<String> {
    let c = parse_cell(cell)?;
    c.parent(res).map(|p| p.to_string()).ok_or_else(|| {
        let r = u8::from(res);
        Error::H3(format!("'{cell}' has no parent at res {r}"))
    })
}

/// The k-ring around a cell (including the cell itself), as hex strings.
pub fn grid_disk(cell: &str, k: u32) -> Result<Vec<String>> {
    Ok(parse_cell(cell)?
        .grid_disk::<Vec<_>>(k)
        .iter()
        .map(|c| c.to_string())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_cell() {
        // h3o's own example point: the Eiffel Tower at res 9.
        let cell = cell_of(
            Coord {
                x: 2.2945,
                y: 48.8584,
            },
            resolution(9).unwrap(),
        )
        .unwrap();
        assert_eq!(cell, "891fb46741bffff");
    }

    #[test]
    fn parent_and_ring() {
        let cell = cell_of(
            Coord {
                x: -122.6765,
                y: 45.5231,
            },
            resolution(9).unwrap(),
        )
        .unwrap();
        let p = parent(&cell, resolution(8).unwrap()).unwrap();
        assert_eq!(p.len(), 15);
        let ring = grid_disk(&cell, 1).unwrap();
        assert_eq!(ring.len(), 7);
        assert!(ring.contains(&cell));
    }

    #[test]
    fn bad_resolution_refuses() {
        assert!(resolution(16).is_err());
    }
}
