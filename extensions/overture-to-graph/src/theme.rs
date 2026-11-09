//! The theme runners. places/buildings/divisions read through
//! `relate-geo-io`'s `GeoparquetSource`; transportation decodes its own
//! narrow column set (`id`, `geometry`, `connectors`) because the
//! connector list is nested data the generic property reader flattens
//! away.

pub mod transportation;

pub mod places {
    //! Overture places → `(:Place {key: gersId, loc, name, categories})`.
    use crate::cypher;
    use crate::{parquet_files, starters, stop_status, Opts, ThemeOutcome};
    use relate_geo::model::StoredGeometry;
    use relate_geo_child::{session::RealSession, WriteStatus};
    use relate_geo_io::geoparquet::GeoparquetSource;
    use relate_geo_io::FeatureSource;
    use serde_json::Value;

    pub fn run(session: &mut RealSession, opts: &Opts) -> Result<ThemeOutcome, String> {
        let mut written = 0u64;
        let mut next_offset = None;
        for file in parquet_files(&opts.path, "place")? {
            let mut src = GeoparquetSource::new(&file);
            let rows = src.read(&opts.window).map_err(|e| e.to_string())?;
            let rows: Vec<Value> = rows
                .map(|f| -> Result<Value, String> {
                    let f = f.map_err(|e| e.to_string())?;
                    let stored = StoredGeometry::encode(&f.geometry).map_err(|e| e.to_string())?;
                    let mut props = f.props.clone();
                    // Overture's names struct → a flat `name`.
                    if let Some(Value::Object(names)) = props.remove("names") {
                        if let Some(primary) = names.get("primary") {
                            props.insert("name".into(), primary.clone());
                        }
                    }
                    Ok(stored.row(&f.key, Some(4326), props, Default::default()))
                })
                .collect::<Result<_, _>>()?;
            let status = session
                .write_budgeted(cypher::merge_place(), rows.into_iter())
                .map_err(String::from)?;
            let (w, next) = stop_status(status, written, opts.offset);
            written = w;
            if let Some(n) = next {
                next_offset = Some(n);
                break;
            }
        }
        Ok(ThemeOutcome {
            written,
            next_offset,
            summary: format!("imported {written} Overture places"),
            starters: starters("Place"),
        })
    }

    #[allow(dead_code)]
    fn _t(_: WriteStatus) {}
}

pub mod buildings {
    //! Overture buildings → `(:Building)` polygons with the §3.1 set.
    use crate::cypher;
    use crate::{parquet_files, starters, stop_status, Opts, ThemeOutcome};
    use relate_geo::model::StoredGeometry;
    use relate_geo_child::session::RealSession;
    use relate_geo_io::geoparquet::GeoparquetSource;
    use relate_geo_io::FeatureSource;
    use serde_json::Value;

    pub fn run(session: &mut RealSession, opts: &Opts) -> Result<ThemeOutcome, String> {
        let mut written = 0u64;
        let mut next_offset = None;
        for file in parquet_files(&opts.path, "building")? {
            let mut src = GeoparquetSource::new(&file);
            let rows = src.read(&opts.window).map_err(|e| e.to_string())?;
            let rows: Vec<Value> = rows
                .map(|f| -> Result<Value, String> {
                    let f = f.map_err(|e| e.to_string())?;
                    let stored = StoredGeometry::encode(&f.geometry).map_err(|e| e.to_string())?;
                    Ok(stored.row(&f.key, Some(4326), f.props, Default::default()))
                })
                .collect::<Result<_, _>>()?;
            let status = session
                .write_budgeted(cypher::merge_building(), rows.into_iter())
                .map_err(String::from)?;
            let (w, next) = stop_status(status, written, opts.offset);
            written = w;
            if let Some(n) = next {
                next_offset = Some(n);
                break;
            }
        }
        Ok(ThemeOutcome {
            written,
            next_offset,
            summary: format!("imported {written} Overture buildings"),
            starters: starters("Building"),
        })
    }
}

pub mod divisions {
    //! Overture divisions → `(:Division)` with `PART_OF` resolved in a
    //! second pass over the in-memory division set.
    use crate::cypher;
    use crate::{parquet_files, starters, Opts, ThemeOutcome};
    use relate_geo::model::StoredGeometry;
    use relate_geo_child::session::RealSession;
    use relate_geo_io::geoparquet::GeoparquetSource;
    use relate_geo_io::FeatureSource;
    use serde_json::{json, Value};
    use std::collections::HashSet;

    pub fn run(session: &mut RealSession, opts: &Opts) -> Result<ThemeOutcome, String> {
        let mut features = Vec::new();
        for file in parquet_files(&opts.path, "division")? {
            let mut src = GeoparquetSource::new(&file);
            for f in src.read(&opts.window).map_err(|e| e.to_string())? {
                features.push(f.map_err(|e| e.to_string())?);
            }
        }
        let keys: HashSet<&str> = features.iter().map(|f| f.key.as_str()).collect();
        let rows: Vec<Value> = features
            .iter()
            .map(|f| -> Result<Value, String> {
                let stored = StoredGeometry::encode(&f.geometry).map_err(|e| e.to_string())?;
                Ok(stored.row(&f.key, Some(4326), f.props.clone(), Default::default()))
            })
            .collect::<Result<_, _>>()?;
        session
            .write_budgeted(cypher::merge_division(), rows.into_iter())
            .map_err(String::from)?;
        // PART_OF: division.parent_id → edge when the parent was imported.
        let mut edges = 0u64;
        let edge_rows: Vec<Value> = features
            .iter()
            .filter_map(|f| {
                let parent = f.props.get("parent_id")?.as_str()?;
                keys.contains(parent)
                    .then(|| json!({"a": f.key, "b": parent}))
            })
            .collect();
        if !edge_rows.is_empty() {
            edges = edge_rows.len() as u64;
            session
                .write_budgeted(cypher::merge_part_of(), edge_rows.into_iter())
                .map_err(String::from)?;
        }
        Ok(ThemeOutcome {
            written: features.len() as u64 + edges,
            next_offset: None,
            summary: format!(
                "imported {} divisions with {edges} PART_OF edges",
                features.len()
            ),
            starters: starters("Division"),
        })
    }
}
