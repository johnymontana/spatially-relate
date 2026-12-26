//! Offline GTFS Realtime 2.0 JSON subset. Never update graph records.
//! Each trip is replaced atomically in the request's private call list.
use super::{validate_times, Call};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Overlay {
    source: String,
    agency: String,
    revision: String,
    service_epoch_s: i64,
    now_s: i64,
    ttl_s: i64,
    feed: Feed,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    header: Header,
    entity: Vec<Entity>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Header {
    gtfs_realtime_version: String,
    incrementality: String,
    timestamp: Seconds,
}

// ProtoJSON represents 64-bit fields as strings. Accept integers too.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
enum Seconds {
    Int(i64),
    Text(String),
}
impl Seconds {
    fn value(&self) -> Option<i64> {
        let n = match self {
            Self::Int(v) => *v,
            Self::Text(v) => v.parse().ok()?,
        };
        (0..=253_402_300_799).contains(&n).then_some(n)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entity {
    id: String,
    trip_update: Update,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Update {
    trip: Trip,
    timestamp: Seconds,
    #[serde(default)]
    stop_time_update: Vec<Change>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Trip {
    trip_id: String,
    start_date: String,
    schedule_relationship: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    stop_sequence: i64,
    stop_id: String,
    arrival: Option<Event>,
    departure: Option<Event>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    delay: i32,
    time: Option<Seconds>,
}

fn shift(event: &Event, base: i64, epoch: i64) -> Result<i64, &'static str> {
    let delay = i64::from(event.delay);
    if delay.abs() > 86400
        || event
            .time
            .as_ref()
            .is_some_and(|time| time.value() != Some(epoch + base + delay))
    {
        return Err("event-mismatch");
    }
    Ok(delay)
}

fn revised(update: &Update, slice: &[Call], epoch: i64) -> Result<Vec<Call>, &'static str> {
    if update.trip.schedule_relationship == "CANCELED" && update.stop_time_update.is_empty() {
        return Ok(vec![]);
    }
    if update.trip.schedule_relationship != "SCHEDULED" || update.stop_time_update.is_empty() {
        return Err("unsupported");
    }
    let mut revised = slice.to_vec();
    let mut changes = update.stop_time_update.iter().peekable();
    let mut delay = 0;
    for call in &mut revised {
        let here = changes.next_if(|u| u.stop_sequence == call.seq);
        if let Some(c) = here {
            if call.stop != c.stop_id || c.arrival.is_none() && c.departure.is_none() {
                return Err("stop-mismatch");
            }
            if let Some(a) = &c.arrival {
                delay = shift(a, call.arrives_s, epoch)?;
            }
        }
        call.arrives_s += delay;
        if let Some(d) = here.and_then(|c| c.departure.as_ref()) {
            delay = shift(d, call.departs_s, epoch)?;
        }
        call.departs_s += delay;
    }
    if changes.next().is_some() {
        return Err("sequence-mismatch");
    }
    validate_times(&mut revised).map_err(|_| "invalid-chronology")?;
    Ok(revised)
}

pub(super) fn apply(
    input: Option<&Overlay>,
    day: &Value,
    calls: &mut Vec<Call>,
) -> Result<Value, String> {
    let Some(o) = input else {
        return Ok(
            json!({"basis":"scheduled","reason":"absent","source":null,"ageS":null,"applied":[]}),
        );
    };
    if o.source.trim().is_empty()
        || o.source.len() > 192
        || !(1..=3600).contains(&o.ttl_s)
        || !(0..=253_402_300_799).contains(&o.now_s)
        || !(0..=253_402_300_799).contains(&o.service_epoch_s)
        || o.feed.entity.len() > 256
        || o.feed
            .entity
            .iter()
            .map(|e| e.trip_update.stop_time_update.len())
            .sum::<usize>()
            > 2048
    {
        return Err(
            "invalid realtime source, clock, TTL or feed size (256 entities, 2048 events)".into(),
        );
    }
    let header = &o.feed.header;
    let timestamp = header.timestamp.value().ok_or("invalid header timestamp")?;
    let age = o.now_s - timestamp;
    let mut report = json!({"basis":"scheduled","source":o.source,"timestamp":timestamp,"ageS":age,"ttlS":o.ttl_s,
         "asOf":o.now_s,"applied":[],"fallback":"scheduled-per-trip"});
    let reason = if header.gtfs_realtime_version != "2.0" || header.incrementality != "FULL_DATASET"
    {
        Some("unsupported-header")
    } else if day["agency"] != o.agency || day["revision"] != o.revision {
        Some("source-mismatch")
    } else if age < 0 {
        Some("future")
    } else if age > o.ttl_s {
        Some("expired")
    } else {
        None
    };
    if let Some(reason) = reason {
        report["reason"] = json!(reason);
        return Ok(report);
    }
    let mut rejected = BTreeMap::new();
    let mut reject = |why: &'static str| *rejected.entry(why).or_insert(0usize) += 1;
    let mut groups: BTreeMap<&str, Vec<(i64, &Update)>> = BTreeMap::new();
    for entity in &o.feed.entity {
        let u = &entity.trip_update;
        if entity.id.trim().is_empty() || day["serviceDate"] != u.trip.start_date {
            reject("unmatched");
            continue;
        }
        let Some(t) = u.timestamp.value() else {
            reject("invalid-time");
            continue;
        };
        if t > timestamp {
            reject("future");
            continue;
        }
        if o.now_s - t > o.ttl_s {
            reject("expired");
            continue;
        }
        groups.entry(&u.trip.trip_id).or_default().push((t, u));
    }
    let mut output = Vec::with_capacity(calls.len());
    let mut applied = vec![];
    for slice in calls.chunk_by(|a, b| a.trip == b.trip) {
        let trip = &slice[0].trip;
        if let Some(group) = groups.remove(trip.as_str()) {
            let &(t, u) = group.iter().max_by_key(|(time, _)| *time).unwrap();
            let mut conflict = false;
            for &(when, version) in &group {
                if when < t {
                    reject("superseded")
                } else if version != u {
                    conflict = true;
                }
            }
            if conflict {
                reject("conflict")
            } else {
                for _ in group.iter().filter(|(when, _)| *when == t).skip(1) {
                    reject("duplicate")
                }
                match revised(u, slice, o.service_epoch_s) {
                    Ok(changed) => {
                        applied.push(json!({"tripKey":trip,"timestamp":t,"ageS":o.now_s-t,
                            "action":if changed.is_empty(){"canceled"}else{"retimed"}}));
                        output.extend(changed);
                        continue;
                    }
                    Err(why) => reject(why),
                }
            }
        }
        output.extend_from_slice(slice);
    }
    for _ in groups.values().flatten() {
        reject("unmatched")
    }
    *calls = output;
    report["ignored"] = json!(rejected);
    if applied.is_empty() {
        report["reason"] = json!("no-applicable-updates")
    } else {
        report["basis"] = json!("schedule-with-updates");
        report["applied"] = json!(applied);
    }
    Ok(report)
}
