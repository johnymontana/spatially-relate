//! A bounded search over a single materialized service day.
//! Surveyed access and egress use whole seconds, including policy allowances.
mod updates;
use super::{key, read, Graph, Request, Tree};
use crate::transit::{decode_call, Call, Footpath, Journey, Timetable};
use crate::{clock, parse_clock};
use relate_geo_child::{statements, Session};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Transit {
    service_date: String,
    depart: String,
    platforms: BTreeMap<String, String>,
    wheelchair: Option<Survey>,
    realtime: Option<updates::Overlay>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Survey {
    source: String,
    trips: BTreeSet<String>,
    transfers: BTreeSet<[String; 2]>,
}

struct Choice<'a> {
    arrival: i64,
    start: &'a str,
    end: &'a str,
    trip: Journey,
}

fn validate_times(calls: &mut [Call]) -> Result<(), String> {
    calls.sort_by(|a, b| (&a.trip, a.seq).cmp(&(&b.trip, b.seq)));
    if calls.iter().any(|c| {
        c.seq < 0
            || c.arrives_s < 0
            || c.arrives_s > c.departs_s
            || c.departs_s > 604800
            || c.stop.is_empty()
            || c.trip.is_empty()
    }) || calls.windows(2).any(|p| {
        p[0].trip == p[1].trip && (p[0].seq == p[1].seq || p[0].departs_s > p[1].arrives_s)
    }) {
        return Err("invalid or duplicate service calls, check sequences and times".into());
    }
    Ok(())
}

impl Transit {
    fn service(&self, session: &mut impl Session) -> Result<Value, String> {
        let stmt = statements::paged_read(
            "ServiceDay",
            &["agency", "revision", "timezone", "coverage"],
            None,
        )
        .map_err(|e| e.to_string())?;
        let rows = read(session, &stmt, 1)?;
        let day = rows
            .first()
            .ok_or("add a ServiceDay marker for the loaded agency and day")?;
        let date = key(day, "key")?;
        let coverage = key(day, "coverage")?;
        let revision = key(day, "revision")?;
        crate::diagnostics::validate(&revision, &coverage, &date, true)?;
        if self.service_date != date {
            return Err("serviceDate does not match the stored ServiceDay".into());
        }
        Ok(
            json!({"agency":key(day,"agency")?,"revision":revision,"serviceDate":date,
           "timezone":key(day,"timezone")?,"coverage":coverage,"coverageSource":"ServiceDay",
           "exceptions":"applied-at-import","consecutiveTransfers":1,
           "accessibilitySource":self.wheelchair.as_ref().map(|s|&s.source)}),
        )
    }

    fn transfers(&self, session: &mut impl Session, budget: i64) -> Result<Vec<Footpath>, String> {
        let mut paths = vec![];
        for row in read(session, statements::route::transfers(), 10000)? {
            let (from, to) = (key(&row, "a")?, key(&row, "b")?);
            if row["minTransferS"].as_f64().is_some_and(|n| n < 0.) {
                return Err("negative transfer time".into());
            }
            let seconds =
                Footpath::duration(row["minTransferS"].as_f64(), row["distanceM"].as_f64())
                    .filter(|v| *v <= 86400)
                    .ok_or("invalid transfer time")?;
            // Self minimums always bind, including under a wheelchair profile.
            if from != to
                && (seconds > budget
                    || self
                        .wheelchair
                        .as_ref()
                        .is_some_and(|s| !s.transfers.contains(&[from.clone(), to.clone()])))
            {
                continue;
            }
            paths.push(Footpath { from, to, seconds });
        }
        Ok(paths)
    }

    fn choose(
        &self,
        board: &Tree,
        egress: &Tree,
        depart: i64,
        table: &Timetable,
    ) -> Option<Choice<'_>> {
        let mut best: Option<Choice<'_>> = None;
        for (start, from) in &self.platforms {
            let Some(&(walk, ..)) = board.labels.get(start) else {
                continue;
            };
            for (end, to) in &self.platforms {
                if from == to {
                    continue;
                }
                let Some(&(finish, ..)) = egress.labels.get(end) else {
                    continue;
                };
                let Some(trip) = table.platform_journey(from, to, depart + walk) else {
                    continue;
                };
                let arrival = trip.arrive_s + finish;
                if best
                    .as_ref()
                    .is_none_or(|b| (arrival, trip.transfers()) < (b.arrival, b.trip.transfers()))
                {
                    best = Some(Choice {
                        arrival,
                        start,
                        end,
                        trip,
                    });
                }
            }
        }
        best
    }

    pub(super) fn plan(
        &self,
        session: &mut impl Session,
        graph: &Graph,
        r: &Request,
        access: &Tree,
    ) -> Result<Value, String> {
        let depart = parse_clock(&self.depart)?;
        if depart > 604800 {
            return Err("departure outside service week".into());
        }
        if self.platforms.is_empty()
            || self.platforms.len() > 8
            || self.platforms.iter().any(|(k, v)| {
                v.trim().is_empty() || graph.nodes.get(k).is_none_or(|p| p.kind != "platform")
            })
        {
            return Err("supply 1 to 8 platform point keys mapped to stop keys".into());
        }
        if (r.profile == "wheelchair") != self.wheelchair.is_some()
            || self
                .wheelchair
                .as_ref()
                .is_some_and(|s| s.source.trim().is_empty())
        {
            return Err("wheelchair journeys require a wheelchair survey of trips and transfers, omit it for walk".into());
        }
        let mut service = self.service(session)?;
        let mut calls = read(session, statements::route::stop_times(), 50000)?
            .iter()
            .map(|row| decode_call(row).ok_or("malformed StopTime"))
            .collect::<Result<Vec<_>, _>>()?;
        validate_times(&mut calls)?;
        service["storedCalls"] = json!(calls.len());
        let freshness = updates::apply(self.realtime.as_ref(), &service, &mut calls)?;
        service["freshness"] = freshness;
        if let Some(s) = &self.wheelchair {
            calls.retain(|c| s.trips.contains(&c.trip));
        }
        let paths = self.transfers(session, r.budget())?;
        service["eligibleCalls"] = json!(calls.len());
        service["eligibleTransfers"] = json!(paths.len());
        let table = Timetable::build(calls, paths);
        let egress = graph.search(&r.to, true, r.budget());
        let candidates = |tree: &Tree| {
            self.platforms
                .keys()
                .filter_map(|k| {
                    tree.labels
                        .get(k)
                        .map(|(s, _)| json!({"point":k,"stop":self.platforms[k],"seconds":s}))
                })
                .collect::<Vec<_>>()
        };
        let first = candidates(access);
        let last = candidates(&egress);
        let reason = if first.is_empty() {
            "no-boarding-access"
        } else if last.is_empty() {
            "no-egress"
        } else {
            "no-stored-journey"
        };
        service["boarding"] = json!(first);
        service["alighting"] = json!(last);
        let Some(best) = self.choose(access, &egress, depart, &table) else {
            return Ok(json!({"service":service,"reason":reason,"departS":depart}));
        };
        let start = access
            .path(graph, best.start)
            .ok_or("missing boarding access")?;
        let end = egress
            .path(graph, best.end)
            .ok_or("missing alighting access")?;
        let mut legs = vec![];
        let mut t = depart;
        let mut append = |kind: &str, a: &str, b: &str, trip: Option<&str>, when: i64| {
            legs.push(json!({"kind":kind,"from":a,"to":b,"tripKey":trip,
                "depart":clock(t),"arrive":clock(when),"departS":t,"arriveS":when,"seconds":when-t}));
            t = when;
        };
        append("access", &r.from, best.start, None, best.trip.depart_s);
        let mut ready = best.trip.depart_s;
        for l in &best.trip.legs {
            if l.depart_s > ready {
                append("wait", &l.from, &l.from, None, l.depart_s)
            }
            append(
                if l.trip.is_some() { "ride" } else { "transfer" },
                &l.from,
                &l.to,
                l.trip.as_deref(),
                l.arrive_s,
            );
            ready = l.arrive_s;
        }
        append("egress", best.end, &r.to, None, best.arrival);
        let unknown = start["status"] == "unknown" || end["status"] == "unknown";
        let links = start["links"]
            .as_array()
            .unwrap()
            .iter()
            .chain(end["links"].as_array().unwrap())
            .collect::<Vec<_>>();
        Ok(
            json!({"service":service,"access":start,"egress":end,"legs":legs,
          "status":if unknown{"unknown"}else{"verified"},"links":links,
          "lengthM":start["lengthM"].as_f64().unwrap()+end["lengthM"].as_f64().unwrap(),
          "departS":depart,"arriveS":best.arrival,"seconds":best.arrival-depart,
          "transfers":best.trip.transfers()}),
        )
    }
}
