//! The relationships between stops that do not come from the timetable:
//! `TRANSFER` (transfers.txt and proximity), `PART_OF` (parent stations)
//! and `WALK` (the stop's access point on a street network). All of it is
//! computed without a session.

use crate::feed::{Feed, Notes};
use crate::schedule::Plan;
use geo::Coord;
use relate_geo::index::PointIndex;
use relate_geo::measure::geodesic_distance_m;
use relate_geo::profile::Profile;
use std::collections::{BTreeMap, HashMap};

/// Where a `TRANSFER` came from: the convention's `source` values.
pub const FROM_FEED: &str = "transfers.txt";
pub const FROM_PROXIMITY: &str = "proximity";

/// One directed `TRANSFER` relationship.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferEdge {
    /// Stop indexes.
    pub from: u32,
    pub to: u32,
    pub distance_m: f64,
    pub min_transfer_s: i64,
    pub source: &'static str,
}

/// The day's `TRANSFER` relationships and how they came about.
#[derive(Debug, Default)]
pub struct Transfers {
    /// In (from, to) order.
    pub edges: Vec<TransferEdge>,
    pub from_feed: u64,
    pub proximity: u64,
    /// Directed pairs transfers.txt marks "not possible" (type 3): not
    /// written, and not bridged by proximity either.
    pub not_possible: u64,
    /// Rows that link two trips or routes in-seat (types 4 and 5): not a
    /// walk between stops, so not a `TRANSFER`.
    pub in_seat: u64,
    /// Stops transfers.txt pairs with themselves without a minimum time:
    /// nothing to write.
    pub same_stop: u64,
}

/// Seconds to walk `metres` at the walk profile's pace, rounded up.
pub fn walk_seconds(metres: f64) -> i64 {
    let mps = Profile::Walk.speed_kph("footway", None) / 3.6;
    (metres / mps).ceil() as i64
}

fn round_dm(metres: f64) -> f64 {
    (metres * 10.0).round() / 10.0
}

#[derive(Default)]
struct Rule {
    allowed: bool,
    forbidden: bool,
    timed: bool,
    min_time: Option<i64>,
}

/// Build the `TRANSFER` relationships.
///
/// transfers.txt first: each row is one direction. A stop id that names
/// a station stands for its platforms. `min_transfer_time` becomes
/// `minTransferS`; without one, a timed transfer (type 1) needs no time
/// and any other takes the walk between the two stops. Type 3 writes
/// nothing. A stop paired with itself is written only when the row gives
/// a minimum time (the time to change vehicles at that stop).
///
/// Then proximity: every ordered pair of boardable stops within
/// `transfer_m` metres that transfers.txt did not already rule on, with
/// the walk between them as `minTransferS`. Zero disables it.
pub fn plan_transfers(plan: &Plan, transfer_m: f64, notes: &mut Notes) -> Transfers {
    let feed: &Feed = plan.feed;
    let index: HashMap<&str, u32> = feed
        .stops
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i as u32))
        .collect();
    let boardable = |i: u32| plan.usable[i as usize] && feed.stops[i as usize].location_type == 0;
    let mut platforms: HashMap<u32, Vec<u32>> = HashMap::new();
    for (i, s) in feed.stops.iter().enumerate() {
        if s.parent.is_empty() || !boardable(i as u32) {
            continue;
        }
        if let Some(parent) = index.get(s.parent.as_str()) {
            platforms.entry(*parent).or_default().push(i as u32);
        }
    }
    // A station stands for its platforms; anything else for itself.
    let expand = |id: &str| -> Option<Vec<u32>> {
        let i = *index.get(id)?;
        if feed.stops[i as usize].location_type == 1 {
            if let Some(children) = platforms.get(&i) {
                return Some(children.clone());
            }
        }
        plan.usable[i as usize].then(|| vec![i])
    };

    let mut out = Transfers::default();
    let mut rules: BTreeMap<(u32, u32), Rule> = BTreeMap::new();
    for (n, row) in feed.transfers.iter().enumerate() {
        if matches!(row.kind, 4 | 5) {
            out.in_seat += 1;
            continue;
        }
        let (Some(from), Some(to)) = (expand(&row.from), expand(&row.to)) else {
            notes.skip(|| {
                format!(
                    "transfers.txt row {}: '{}' to '{}' names a stop that is not in the graph",
                    n + 1,
                    row.from,
                    row.to
                )
            });
            continue;
        };
        for a in &from {
            for b in &to {
                let rule = rules.entry((*a, *b)).or_default();
                if row.kind == 3 {
                    // A rule for particular routes or trips does not close
                    // the pair to everything else.
                    rule.forbidden |= !row.specific;
                    continue;
                }
                rule.allowed = true;
                rule.timed |= row.kind == 1;
                rule.min_time = match (rule.min_time, row.min_time) {
                    (Some(x), Some(y)) => Some(x.min(y)),
                    (x, y) => x.or(y),
                };
            }
        }
    }
    let coord = |i: u32| feed.stops[i as usize].coord;
    for ((a, b), rule) in &rules {
        if rule.forbidden {
            out.not_possible += 1;
            continue;
        }
        if !rule.allowed {
            continue;
        }
        if a == b && rule.min_time.is_none() {
            // A stop "transferring" to itself says something only when
            // it carries a minimum time to change vehicles there.
            out.same_stop += 1;
            continue;
        }
        let (Some(ca), Some(cb)) = (coord(*a), coord(*b)) else {
            continue;
        };
        let d = geodesic_distance_m(ca, cb);
        out.edges.push(TransferEdge {
            from: *a,
            to: *b,
            distance_m: round_dm(d),
            min_transfer_s: match rule.min_time {
                Some(s) => s,
                None if rule.timed => 0,
                None => walk_seconds(d),
            },
            source: FROM_FEED,
        });
        out.from_feed += 1;
    }

    if transfer_m > 0.0 {
        let members: Vec<u32> = (0..feed.stops.len() as u32)
            .filter(|i| boardable(*i))
            .collect();
        let points: Vec<Coord<f64>> = members.iter().filter_map(|i| coord(*i)).collect();
        let near = PointIndex::bulk_load(&points);
        for (m, a) in members.iter().enumerate() {
            for (other, d) in near.within_m(points[m], transfer_m) {
                let b = members[other];
                if b == *a || rules.contains_key(&(*a, b)) {
                    continue;
                }
                out.edges.push(TransferEdge {
                    from: *a,
                    to: b,
                    distance_m: round_dm(d),
                    min_transfer_s: walk_seconds(d),
                    source: FROM_PROXIMITY,
                });
                out.proximity += 1;
            }
        }
    }
    out.edges.sort_by_key(|e| (e.from, e.to));
    out
}

/// The `PART_OF` pairs `(child, parent)` by stop index, and how many
/// stops name a parent that is not in the graph.
pub fn plan_part_of(plan: &Plan) -> (Vec<(u32, u32)>, u64) {
    let feed = plan.feed;
    let index: HashMap<&str, u32> = feed
        .stops
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i as u32))
        .collect();
    let mut pairs = Vec::new();
    let mut orphans = 0;
    for (i, s) in feed.stops.iter().enumerate() {
        if s.parent.is_empty() || !plan.usable[i] {
            continue;
        }
        match index.get(s.parent.as_str()) {
            Some(p) if plan.usable[*p as usize] && *p as usize != i => pairs.push((i as u32, *p)),
            _ => orphans += 1,
        }
    }
    (pairs, orphans)
}

/// One stop's snap to the street network: the target's node id and the
/// distance, or `None` when nothing is within reach.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    pub stop: u32,
    pub target: Option<(i64, f64)>,
}

/// Snap each stop to the nearest target (geodesic) within `max_m`
/// metres. `targets` are `(node id, location)`.
pub fn plan_walk(
    stops: &[(u32, Coord<f64>)],
    targets: &[(i64, Coord<f64>)],
    max_m: f64,
) -> Vec<Snap> {
    let points: Vec<Coord<f64>> = targets.iter().map(|t| t.1).collect();
    let near = PointIndex::bulk_load(&points);
    stops
        .iter()
        .map(|(stop, c)| Snap {
            stop: *stop,
            target: near
                .nearest(*c, 1, |_| false)
                .first()
                .filter(|(_, d)| *d <= max_m)
                .map(|(i, d)| (targets[*i].0, round_dm(*d))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_snaps_to_the_nearest_target_within_reach() {
        let stops = vec![
            (
                0,
                Coord {
                    x: -122.677,
                    y: 45.518,
                },
            ),
            (
                3,
                Coord {
                    x: -122.65,
                    y: 45.53,
                },
            ),
        ];
        let targets = vec![
            (
                70,
                Coord {
                    x: -122.6771,
                    y: 45.5181,
                },
            ),
            (
                71,
                Coord {
                    x: -122.6775,
                    y: 45.5181,
                },
            ),
            // ~80 m from the second stop.
            (
                72,
                Coord {
                    x: -122.651,
                    y: 45.5301,
                },
            ),
        ];
        let snaps = plan_walk(&stops, &targets, 250.0);
        assert_eq!(snaps[0].target.unwrap().0, 70);
        assert!(snaps[0].target.unwrap().1 < 20.0);
        assert_eq!(snaps[1].target.unwrap().0, 72);
        // A tighter reach leaves the second stop without an access point
        // rather than tying it to something far away.
        let snaps = plan_walk(&stops, &targets, 50.0);
        assert!(snaps[0].target.is_some());
        assert_eq!(
            snaps[1],
            Snap {
                stop: 3,
                target: None
            }
        );
        // No targets at all: nothing snaps.
        assert!(plan_walk(&stops, &[], 250.0)
            .iter()
            .all(|s| s.target.is_none()));
    }

    #[test]
    fn walking_pace_sets_the_minimum_transfer() {
        // 5 km/h: 100 m takes 72 s.
        assert_eq!(walk_seconds(100.0), 72);
        assert_eq!(walk_seconds(0.0), 0);
        assert_eq!(walk_seconds(1.0), 1);
    }
}
