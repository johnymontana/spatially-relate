//! A release index is a pruning hint. Never follow a URL outside the
//! validated release/type prefix, or drop an object on unknown extents.
use super::{s3_base, OVERTURE_BUCKET, OVERTURE_REGION};
use bytes::Bytes;
use geo::Rect;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::{Field, Row};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[cfg(feature = "remote")]
pub(super) mod native;

pub const MAX_BYTES: usize = 8 * 1024 * 1024;
type Bounds = [f64; 4];
pub struct Index(BTreeMap<String, Option<Bounds>>);

/// One exact, pinned release/type directory in the public Overture bucket.
#[derive(Clone, Copy)]
pub struct Collection<'a> {
    pub release: &'a str,
    pub prefix: &'a str,
}

fn identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

impl<'a> Collection<'a> {
    pub fn from_path(path: &'a str) -> Option<Self> {
        let root = format!("s3://{OVERTURE_BUCKET}/release/");
        let (release, prefix) = path.strip_prefix(&root)?.split_once('/')?;
        let (date, revision) = release.split_once('.')?;
        let (theme, kind) = prefix
            .trim_end_matches('/')
            .strip_prefix("theme=")?
            .split_once("/type=")?;
        (date.len() == 10
            && date.bytes().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
            && !revision.is_empty()
            && revision.bytes().all(|c| c.is_ascii_digit())
            && identifier(theme)
            && identifier(kind))
        .then_some(Self { release, prefix })
    }

    pub fn index_url(&self) -> String {
        format!(
            "https://stac.overturemaps.org/{}/collections.parquet",
            self.release
        )
    }

    /// A missing collection requires listing the prefix. An indexed
    /// collection with zero candidates is a successful empty selection.
    pub fn select(&self, index: &Index, clip: Option<Rect<f64>>) -> Result<Selection, String> {
        let prefix = format!(
            "{}/release/{}/{}/",
            s3_base(OVERTURE_BUCKET, OVERTURE_REGION),
            self.release,
            self.prefix.trim_end_matches('/')
        );
        let mut skipped = 0;
        let mut urls = Vec::new();
        for (url, bounds) in &index.0 {
            if let Some(name) = url.strip_prefix(&prefix) {
                if bounds.zip(clip).is_some_and(|(b, r)| !touches(b, r)) {
                    skipped += 1;
                } else {
                    urls.push((name.to_owned(), url.clone()));
                }
            }
        }
        if skipped == 0 && urls.is_empty() {
            return Err("collection absent".to_owned());
        }
        Ok(Selection {
            report: json!({"prefix":self.prefix,"candidates":urls.len(),"skippedFooters":skipped}),
            urls,
        })
    }
}

pub struct Selection {
    pub urls: Vec<(String, String)>,
    pub report: Value,
}

fn field<'a>(r: &'a Row, path: &[&str]) -> Option<&'a Field> {
    let v = r.get_column_iter().find(|(k, _)| *k == path[0])?.1;
    match (v, path.len()) {
        (_, 1) => Some(v),
        (Field::Group(group), _) => field(group, &path[1..]),
        _ => None,
    }
}

pub fn parse(bytes: Vec<u8>, release: &str) -> Result<Index, String> {
    if bytes.len() > MAX_BYTES {
        return Err("STAC index too large".into());
    }
    let reader = SerializedFileReader::new(Bytes::from(bytes)).map_err(|e| e.to_string())?;
    let meta = reader.metadata();
    if !(1..=50_000).contains(&meta.file_metadata().num_rows())
        || meta
            .row_groups()
            .iter()
            .try_fold(0_u64, |sum, g| sum.checked_add(g.total_byte_size() as u64))
            .is_none_or(|n| n > 64 * 1024 * 1024)
    {
        return Err("index outside size bounds".into());
    }
    let base = format!(
        "{}/release/{release}/theme=",
        s3_base(OVERTURE_BUCKET, OVERTURE_REGION)
    );
    let mut index = BTreeMap::new();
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
            .filter(|(theme, _)| identifier(theme) && identifier(kind))
            .and_then(|(_, s)| s.strip_prefix(&format!("type={kind}/")))
            .is_some_and(|name| {
                name.ends_with(".parquet")
                    && !name.starts_with(['.', '_'])
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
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
    if index.len() as i64 != meta.file_metadata().num_rows() {
        return Err("incomplete STAC index".into());
    }
    Ok(Index(index))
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

    #[test]
    fn only_public_pinned_collections_are_indexed() {
        let path =
            "s3://overturemaps-us-west-2/release/2000-01-01.0/theme=buildings/type=building/";
        let collection = Collection::from_path(path).unwrap();
        assert_eq!(
            collection.index_url(),
            "https://stac.overturemaps.org/2000-01-01.0/collections.parquet"
        );
        for bad in [
            path.replace("2000-01-01.0", "latest"),
            path.replace("overturemaps-us-west-2", "private"),
            path.replace("buildings", "../places"),
            format!("{path}a.parquet"),
        ] {
            assert!(Collection::from_path(&bad).is_none());
        }
        let bytes = include_bytes!("../../../../fixtures/overture/collections.parquet");
        assert!(parse(bytes.to_vec(), "1999-01-01.0").is_err());
        let index = parse(bytes.to_vec(), collection.release).unwrap();
        let clip = Rect::new((-123., 45.), (-122., 46.));
        let selection = collection.select(&index, Some(clip)).unwrap();
        let names: Vec<_> = selection
            .urls
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, ["a.parquet", "c.parquet", "d.parquet"]);
        assert_eq!(selection.report["skippedFooters"], 1);
        assert!(selection.urls.iter().all(|(_, url)| url
            .starts_with("https://overturemaps-us-west-2.s3.us-west-2.amazonaws.com/")));
        let other = path.replace("type=building", "type=building_part");
        assert!(Collection::from_path(&other)
            .unwrap()
            .select(&index, Some(clip))
            .is_err());
    }
}
