//! A release index is a pruning hint. Never follow a URL outside the
//! validated release/type prefix, or drop an object on unknown extents.
use crate::remote::{self, Traffic};
use bytes::Bytes;
use geo::Rect;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::{Field, Row};
use relate_geo_io::remote::{s3_base, OVERTURE_BUCKET, OVERTURE_REGION};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

type Bounds = [f64; 4];
type Index = BTreeMap<String, Option<Bounds>>;
thread_local! {
    static CACHE: RefCell<BTreeMap<String,Rc<Index>>> = const { RefCell::new(BTreeMap::new()) };
}

fn field<'a>(r: &'a Row, path: &[&str]) -> Option<&'a Field> {
    let v = r.get_column_iter().find(|(k, _)| *k == path[0])?.1;
    match (v, path.len()) {
        (_, 1) => Some(v),
        (Field::Group(group), _) => field(group, &path[1..]),
        _ => None,
    }
}

fn parse(bytes: Vec<u8>, release: &str) -> Result<Index, String> {
    let reader = SerializedFileReader::new(Bytes::from(bytes)).map_err(|e| e.to_string())?;
    let meta = reader.metadata();
    if !(1..=50_000).contains(&meta.file_metadata().num_rows())
        || meta
            .row_groups()
            .iter()
            .map(|g| g.total_byte_size() as u64)
            .sum::<u64>()
            > 64 * 1024 * 1024
    {
        return Err("index outside size bounds".into());
    }
    let base = format!(
        "{}/release/{release}/theme=",
        s3_base(OVERTURE_BUCKET, OVERTURE_REGION)
    );
    let mut index = Index::new();
    for row in reader.get_row_iter(None).map_err(|e| e.to_string())? {
        let row = row.map_err(|e| e.to_string())?;
        let (Some(Field::Str(href)), Some(Field::Str(kind))) = (
            field(&row, &["assets", "aws", "href"]),
            field(&row, &["collection"]),
        ) else {
            return Err("unsupported STAC assets or collection schema".into());
        };
        let valid = href
            .strip_prefix(&base)
            .and_then(|s| s.split_once('/'))
            .and_then(|(_, s)| s.strip_prefix(&format!("type={kind}/")))
            .is_some_and(|name| {
                name.ends_with(".parquet") && !name.contains(['/', '?', '#', '%', '\\'])
            });
        if !valid {
            return Err("unexpected STAC object prefix".into());
        }
        let coord = |k: &str| match field(&row, &["bbox", k]) {
            Some(Field::Double(v)) if v.is_finite() => Some(*v),
            _ => None,
        };
        let bounds = (|| {
            Some([
                coord("xmin")?,
                coord("ymin")?,
                coord("xmax")?,
                coord("ymax")?,
            ])
        })();
        if index.insert(href.to_owned(), bounds).is_some() {
            return Err("duplicate STAC asset".into());
        }
    }
    Ok(index)
}

fn touches([w, s, e, n]: Bounds, r: Rect<f64>) -> bool {
    if w.abs() > 180. || e.abs() > 180. || s < -90. || n > 90. || n < s {
        return true;
    }
    n >= r.min().y
        && s <= r.max().y
        && if w <= e {
            w <= r.max().x && e >= r.min().x
        } else {
            w <= r.max().x || e >= r.min().x
        }
}

async fn lookup(release: &str, traffic: &Traffic) -> Result<Rc<Index>, String> {
    if let Some(found) = CACHE.with(|c| c.borrow().get(release).cloned()) {
        return Ok(found);
    }
    let url = format!("https://stac.overturemaps.org/{release}/collections.parquet");
    let data = remote::fetch_all(&url, traffic).await?;
    let parsed = Rc::new(parse(data, release)?);
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if cache.len() >= 2 {
            cache.pop_first();
        }
        cache.insert(release.to_owned(), parsed.clone());
    });
    Ok(parsed)
}

pub(crate) async fn urls(
    path: &str,
    clip: Option<Rect<f64>>,
    traffic: &Traffic,
) -> Result<Vec<(String, String)>, String> {
    let root = format!("s3://{OVERTURE_BUCKET}/release/");
    if let Some((release, suffix)) = path
        .strip_prefix(&root)
        .and_then(|s| s.split_once('/'))
        .filter(|(r, s)| {
            r.len() >= 12
                && r.bytes()
                    .all(|c| c.is_ascii_digit() || c == b'-' || c == b'.')
                && s.starts_with("theme=")
                && s.contains("/type=")
                && !s.ends_with(".parquet")
        })
    {
        let prefix = format!(
            "{}/release/{release}/{}/",
            s3_base(OVERTURE_BUCKET, OVERTURE_REGION),
            suffix.trim_end_matches('/')
        );
        let reason = match lookup(release, traffic).await {
            Ok(index) => {
                let mut total = 0;
                let mut candidates = Vec::new();
                for (url, bounds) in index.iter() {
                    if let Some(name) = url.strip_prefix(&prefix) {
                        total += 1;
                        if !bounds.zip(clip).is_some_and(|(b, r)| !touches(b, r)) {
                            candidates.push((name.to_owned(), url.clone()));
                        }
                    }
                }
                if total > 0 {
                    traffic.tell("index",json!({"prefix":suffix,"candidates":candidates.len(),"skippedFooters":total-candidates.len()}))?;
                    return Ok(candidates);
                }
                "collection absent".to_owned()
            }
            Err(e) => e,
        };
        traffic.tell("index", json!({"prefix":suffix,"fallback":reason}))?;
    }
    remote::parquet_urls(path, traffic).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inclusive_edges_and_wrapped_items() {
        let r = Rect::new((178., 2.), (179., 5.));
        assert!(touches([179., 5., 180., 6.], r));
        assert!(touches([179., 1., -179., 3.], r));
        assert!(!touches([0., 2., 1., 4.], r));
        assert!(touches([0., 5., 1., 1.], r));
    }
}
