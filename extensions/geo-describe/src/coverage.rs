//! Optional paged field audit. Count observations per row, but union reported
//! ranges in digitization order before charging metres to a physical piece.
use super::Envelope;
use relate_geo_child::{statements::admin, Session};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Range = [f64; 2];

#[derive(Default)]
struct Piece {
    length: f64,
    directions: [bool; 2],
    ambiguous: bool,
    observed: Vec<Range>,
    inferred: Vec<Range>,
}

#[derive(Default)]
struct Field {
    total: u64,
    known: u64,
    inferred: u64,
    zero: u64,
    missing_length: u64,
    missing_identity: u64,
    invalid_intervals: u64,
    pieces: BTreeMap<String, Piece>,
}

fn present(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => true,
    }
}

fn ratio(a: f64, b: f64) -> Option<f64> {
    if b > 0.0 {
        Some((a / b).clamp(0.0, 1.0))
    } else {
        None
    }
}

fn union(mut ranges: Vec<Range>) -> f64 {
    ranges.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
    let (mut end, mut sum) = (0.0_f64, 0.0_f64);
    for [lo, hi] in ranges {
        sum += (hi - lo.max(end)).max(0.0);
        end = end.max(hi);
    }
    sum.min(1.0)
}

/// Only the shared directed key schema is sufficient for physical weighting.
fn piece_id(row: &Value) -> Option<(&str, bool)> {
    let (id, dir) = row["key"].as_str()?.rsplit_once('/')?;
    let (source, ordinal) = id.rsplit_once('/')?;
    if source.is_empty()
        || row["sourceKey"].as_str() != Some(source)
        || ordinal.parse::<usize>().ok()?.to_string() != ordinal
    {
        return None;
    }
    match dir {
        "f" => Some((id, false)),
        "r" => Some((id, true)),
        _ => None,
    }
}

fn interval_field(name: &str) -> Option<&'static str> {
    match name {
        "roadSurface" => Some("roadSurface"),
        "width" => Some("width"),
        "level" => Some("level"),
        "roadFlags" => Some("roadFlags"),
        "speed" | "maxspeedKph" => Some("speed"),
        "access" => Some("access"),
        _ => None,
    }
}

fn interval(row: &Value) -> Option<Range> {
    let arr = row["local"].as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let (a, b) = (arr[0].as_f64()?, arr[1].as_f64()?);
    (a >= 0.0 && a < b && b <= 1.0).then_some([a, b])
}

impl Field {
    fn ranges(
        &mut self,
        value: &Value,
        field: &str,
        evidence: Option<&Value>,
    ) -> (Vec<Range>, bool) {
        if let (Some(key), Some(data)) = (interval_field(field), evidence) {
            if data["version"] != 1 || !data["fields"].is_object() {
                self.invalid_intervals += 1;
                return (vec![], false);
            }
            if let Some(entries) = data["fields"].get(key) {
                let Some(rules) = entries.as_array() else {
                    self.invalid_intervals += 1;
                    return (vec![], false);
                };
                let mut zero = false;
                let ranges = rules
                    .iter()
                    .filter_map(|rule| {
                        if rule["applies"] == false {
                            return None;
                        }
                        let prop = match key {
                            "roadFlags" => "values",
                            "speed" => "max_speed",
                            "access" => "access_type",
                            _ => "value",
                        };
                        if !present(&rule["rule"][prop]) || rule["applies"] != true {
                            self.invalid_intervals += 1;
                            return None;
                        }
                        let local = interval(rule);
                        self.invalid_intervals += u64::from(local.is_none());
                        if local.is_some() {
                            zero |= rule["rule"][prop].as_f64() == Some(0.0);
                        }
                        local
                    })
                    .collect();
                return (ranges, zero);
            }
        }
        if present(value) {
            (vec![[0.0, 1.0]], value.as_f64() == Some(0.0))
        } else {
            (vec![], false)
        }
    }

    fn observe(
        &mut self,
        row: &Value,
        value: &Value,
        field: &str,
        evidence: Option<&Value>,
        weighted: bool,
    ) {
        self.total += 1;
        let (ranges, zero) = self.ranges(value, field, evidence);
        let inferred = row["inferred"] == true;
        if !ranges.is_empty() {
            if inferred {
                self.inferred += 1;
            } else {
                self.known += 1;
                self.zero += u64::from(zero);
            }
        }
        if !weighted {
            return;
        }
        let Some(length) = row["lengthM"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.0)
        else {
            self.missing_length += 1;
            return;
        };
        let Some((id, reverse)) = piece_id(row) else {
            self.missing_identity += 1;
            return;
        };
        let piece = self.pieces.entry(id.to_owned()).or_insert_with(|| Piece {
            length,
            ..Piece::default()
        });
        let previous = std::mem::replace(&mut piece.directions[usize::from(reverse)], true);
        piece.ambiguous |= previous || (piece.length - length).abs() > 0.001;
        let out = if inferred {
            &mut piece.inferred
        } else {
            &mut piece.observed
        };
        out.extend(
            ranges
                .into_iter()
                .map(|[a, b]| if reverse { [1.0 - b, 1.0 - a] } else { [a, b] }),
        );
    }

    fn report(self, weighted: bool) -> Value {
        let mut result = json!({"total":self.total,"known":self.known,"inferred":self.inferred,
            "absent":self.total-self.known-self.inferred,"zero":self.zero,
            "fraction":ratio(self.known as f64,self.total as f64),
            "invalidIntervals":self.invalid_intervals});
        if weighted {
            let (mut total, mut known, mut inferred) = (0.0, 0.0, 0.0);
            let (mut count, mut ambiguous) = (0u64, 0u64);
            for piece in self.pieces.into_values() {
                if piece.ambiguous {
                    ambiguous += 1;
                    continue;
                }
                count += 1;
                let observed = union(piece.observed.clone());
                let all = union(piece.observed.into_iter().chain(piece.inferred).collect());
                total += piece.length;
                known += observed * piece.length;
                inferred += (all - observed).max(0.0) * piece.length;
            }
            result["pieces"] = json!(count);
            result["totalM"] = json!(total);
            result["knownM"] = json!(known);
            result["inferredM"] = json!(inferred);
            result["absentM"] = json!((total - known - inferred).max(0.0));
            result["lengthFraction"] = json!(ratio(known, total));
            result["excluded"] = json!({"invalidLengthRows":self.missing_length,
                "unidentifiedRows":self.missing_identity,"ambiguousPieces":ambiguous});
        }
        result
    }
}

pub fn scan(session: &mut impl Session, opts: &Envelope) -> Result<Value, String> {
    if opts.field.is_empty() || opts.rel_type.is_empty() == opts.label.is_empty() {
        return Err("field coverage needs --field and exactly one of --label or --rel-type".into());
    }
    if opts.field.iter().collect::<BTreeSet<_>>().len() != opts.field.len() {
        return Err("each --field may be supplied only once".into());
    }
    let relationships = !opts.rel_type.is_empty();
    if opts.length_weighted && !relationships {
        return Err("--length-weighted needs --rel-type and directed source-piece keys".into());
    }
    let name = if relationships {
        &opts.rel_type
    } else {
        &opts.label
    };
    let statement = admin::coverage(
        name,
        relationships,
        &opts.field,
        &opts.inferred_field,
        opts.length_weighted,
    )
    .map_err(|e| e.to_string())?;
    let mut fields: Vec<_> = opts
        .field
        .iter()
        .enumerate()
        .map(|(i, name)| (name, format!("f{i}"), Field::default()))
        .collect();
    for item in session.read_paged(&statement, 1024)? {
        let row = item?;
        let evidence = row["roadIntervals"]
            .as_str()
            .map(|s| serde_json::from_str::<Value>(s).unwrap_or_default());
        for (key, column, field) in &mut fields {
            field.observe(
                &row,
                &row[column.as_str()],
                key,
                evidence.as_ref(),
                opts.length_weighted,
            );
        }
    }
    let report: BTreeMap<_, _> = fields
        .into_iter()
        .map(|(key, _, field)| (key, field.report(opts.length_weighted)))
        .collect();
    Ok(
        json!({"target":name,"unit":if relationships{"directed relationships"}else{"nodes"},
              "lengthUnit":opts.length_weighted.then_some("m"),"fields":report}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directed_counts_and_physical_lengths_have_distinct_denominators() {
        let mut field = Field::default();
        for dir in ["f", "r"] {
            for (key, length, value) in [("a", 100, json!("sand")), ("b", 900, Value::Null)] {
                let row = json!({"key":format!("{key}/0/{dir}"),"sourceKey":key,"lengthM":length});
                field.observe(&row, &value, "roadSurface", None, true);
            }
        }
        let report = field.report(true);
        assert_eq!(report["fraction"], 0.5);
        assert_eq!(report["lengthFraction"], 0.1);
        assert_eq!(report["totalM"], 1000.0);
        assert_eq!(report["total"], 4);
    }

    #[test]
    fn reversed_and_overlapping_intervals_are_charged_once() {
        let mut field = Field::default();
        for (dir, ranges) in [
            ("f", [[0., 0.2], [0.1, 0.25]]),
            ("r", [[0.75, 1.], [0.8, 1.]]),
        ] {
            let rules =
                ranges.map(|pair| json!({"local":pair,"applies":true,"rule":{"value":"sand"}}));
            let data = json!({"version":1,"fields":{"roadSurface":rules}});
            let row = json!({"key":format!("a/0/{dir}"),"sourceKey":"a","lengthM":100});
            field.observe(&row, &json!("sand"), "roadSurface", Some(&data), true);
        }
        let report = field.report(true);
        assert_eq!(report["knownM"], 25.0);
        assert_eq!(report["absentM"], 75.0);
    }

    #[test]
    fn parallel_pieces_are_distinct_and_ambiguous_identities_are_excluded() {
        let mut f = Field::default();
        let zero = json!({"version":1,"fields":{"level":[{"applies":true,"local":[0,1],"rule":{"value":0}}]}});
        for (id, ordinal) in [("a", 0), ("a", 1), ("b", 0), ("c", 0), ("c", 0)] {
            let row = json!({"key":format!("{id}/{ordinal}/f"),"sourceKey":id,"lengthM":100});
            f.observe(&row, &Value::Null, "level", Some(&zero), true);
        }
        let report = f.report(true);
        assert_eq!(report["zero"], 5);
        assert_eq!(report["knownM"], 300.0);
        assert_eq!(report["pieces"], 3);
        assert_eq!(report["excluded"]["ambiguousPieces"], 1);
    }

    #[test]
    fn absent_inferred_zero_unavailable_and_invalid_are_distinct() {
        let empty = Field::default().report(true);
        assert!(empty["fraction"].is_null() && empty["lengthFraction"].is_null());
        let mut f = Field::default();
        f.observe(&json!({}), &json!(0), "height", None, true);
        f.observe(
            &json!({"inferred":true,"lengthM":2}),
            &json!(1),
            "height",
            None,
            true,
        );
        f.observe(&json!({}), &Value::Null, "height", None, true);
        let result = f.report(true);
        for key in ["known", "zero", "inferred", "absent"] {
            assert_eq!(result[key], 1);
        }
        assert_eq!(result["excluded"]["unidentifiedRows"], 1);
        assert_eq!(result["excluded"]["invalidLengthRows"], 2);
    }
}
