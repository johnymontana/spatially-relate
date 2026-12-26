//! Machine-readable assumptions. An extent is a bound on loaded junctions,
//! never evidence that a dataset has every road inside it.
use crate::{Mode, Opts, Street};
use relate_geo_child::Session;
use serde_json::{json, Value};

pub fn validate(revision: &str, coverage: &str, date: &str, transit: bool) -> Result<(), String> {
    if revision.len() > 128 || revision.chars().any(char::is_control) || revision.trim() != revision
    {
        return Err(
            "--network-revision must be a short edition identifier (up to 128 bytes)".into(),
        );
    }
    if !matches!(
        coverage,
        "" | "unknown" | "sampled" | "clipped" | "complete"
    ) {
        return Err("--coverage expects unknown, clipped, sampled or complete".into());
    }
    if !date.is_empty() {
        if !transit || date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
            return Err("--service-date requires transit and YYYYMMDD".into());
        }
        let y = date[..4].parse::<u32>().unwrap();
        let m = date[4..6].parse::<usize>().unwrap();
        let d = date[6..].parse::<u8>().unwrap();
        let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
        let days = [
            0,
            31,
            28 + u8::from(leap),
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        if y == 0 || d == 0 || d > days.get(m).copied().unwrap_or(0) {
            return Err("--service-date is not a valid calendar date".into());
        }
    }
    Ok(())
}

pub fn initial(opts: &Opts) -> Value {
    json!({"schema":1,"outcome":"network-unavailable",
      "revision":opts.revision,"coverage":opts.coverage,"coverageSource":"caller",
      "turnRestrictions":"not-evaluated","accessIncluded":false,"approachM":null,
      "outsideExtent":0,"ambiguous":0,"unsnapped":0,"unreachable":0})
}

pub fn street(opts: &Opts, network: &Street, mode: &str) -> Value {
    let mut d = initial(opts);
    d["outcome"] = json!("ready");
    d["network"] = json!({"nodeLabel":opts.node_label,"edgeType":opts.edge_type,"frame":network.frame.as_deref().unwrap_or("WGS84"),
         "junctions":network.net.node_count(),"arcs":network.net.arc_count(),
         "junctionBounds":network.extent,"weakComponents":network.comps.count(),
         "load":"all-profile-arcs","directed":true});
    d["profile"] = json!(opts.costing.profile.as_str());
    d["weight"] = json!(opts.costing.weight_name());
    d["unit"] = json!(opts.costing.unit());
    d["speedMps"] = json!(opts.costing.speed_mps);
    d["turnRestrictions"] = json!("ignored");
    if let Some(policy) = network.net.turn_policy() {
        d["turnRestrictions"] = json!("stored-via-node");
        d["turnCoverage"] = json!({"applied":policy.applied,"unresolved":policy.unresolved,
            "exempt":policy.exempt,"penalties":opts.penalties.len(),"complete":false,
            "unsupported":["conditional","via-way","mode-specific"]});
    }
    d["approximateHull"] = json!(mode == "isochrone");
    d["snap"] = json!({"method":if mode=="match-track" {"edge-candidates"} else if opts.edge_snap&&matches!(mode,"pairs"|"waypoints"|"alternatives"|"router") {"edge"} else {"nearer-end"},
                     "maxM":opts.max_snap_m,"coordinateComponents":if opts.any_component{"any"}else{"largest-weak"},
                     "keyComponents":"any"});
    d
}

pub fn outside(street: &Street, x: f64, y: f64) -> bool {
    street
        .extent
        .is_some_and(|[w, s, e, n]| x < w || y < s || x > e || y > n)
}

pub fn add_approach(d: &mut Value, metres: f64) {
    if metres.is_finite() {
        d["approachM"] = json!(metres.max(d["approachM"].as_f64().unwrap_or(0.)));
    }
}

pub fn request(d: &mut Value, result: &Value) {
    if let Some(reason) = result["reason"].as_str().filter(|_| result["ok"] == false) {
        d["outcome"] = json!(reason);
        if matches!(reason, "unsnapped" | "unreachable") {
            d[reason] = json!(1)
        }
    }
    if let Some(legs) = result["legs"]
        .as_array()
        .or_else(|| result["routes"][0]["legs"].as_array())
    {
        for leg in legs {
            for end in ["from", "to"] {
                if let Some(m) = leg[end]["approachM"].as_f64() {
                    add_approach(d, m)
                }
            }
        }
    }
    if let Some(parts) = result["parts"].as_array() {
        let (mut ambiguous, mut unsnapped, mut gaps) = (0, 0, 0);
        for part in parts {
            for sample in part["samples"].as_array().into_iter().flatten() {
                ambiguous += u64::from(sample["ambiguous"] == true);
                if let Some(m) = sample["residualM"].as_f64() {
                    add_approach(d, m)
                }
            }
            for gap in part["gaps"].as_array().into_iter().flatten() {
                gaps += 1;
                unsnapped += u64::from(gap["reason"] == "unsnapped");
            }
        }
        d["ambiguous"] = json!(ambiguous);
        d["unsnapped"] = json!(unsnapped);
        d["gaps"] = json!(gaps);
    }
}

pub fn finish(session: &mut impl Session, opts: &Opts) {
    let details = session.run().details_mut();
    let Some(mut d) = details.remove("diagnostics") else {
        return;
    };
    if let Some(result) = details.get("result") {
        request(&mut d, result)
    }
    for k in ["loadMs", "unsnapped", "unreachable"] {
        if let Some(v) = details.get(k) {
            d[k] = v.clone()
        }
    }
    if d["outcome"] == "ready" {
        d["outcome"] = json!(if details.get("found") == Some(&Value::Bool(false)) {
            "no-stored-journey"
        } else if d["prohibited"].as_u64().unwrap_or(0) > 0 {
            "prohibited"
        } else if d["unreachable"].as_u64().unwrap_or(0) > 0 {
            "unreachable"
        } else if d["unsnapped"].as_u64().unwrap_or(0) > 0 {
            "unsnapped"
        } else if d["gaps"].as_u64().unwrap_or(0) > 0 {
            "gaps"
        } else if d["ambiguous"].as_u64().unwrap_or(0) > 0 {
            "ambiguous"
        } else if d["outsideExtent"].as_u64().unwrap_or(0) > 0 {
            "outside-extent"
        } else {
            "computed"
        });
    }
    details.insert("diagnostics".into(), d);
    if matches!(opts.mode, Mode::Transit { .. }) {
        session.run().warn(
            "Only stored calls and transfers were searched. Street access and egress are excluded."
                .to_string(),
        );
    } else if matches!(opts.mode, Mode::Access(_)) {
        session.run().warn("Access uses only explicit directed links. Check the source, unknown attributes and unverified approaches before travel.".to_string());
    } else if opts.turns {
        session.run().warn("Only resolved stored via-node rules are enforced. Check import omissions and unresolved turns. Approach distances are excluded.".to_string());
    } else {
        session.run().warn("Routing follows directed arcs. Stored turn restrictions are ignored. Approach distances are excluded from cost.".to_string());
    }
    if matches!(opts.mode, Mode::Isochrone { .. }) {
        session.run().warn(
            "Isochrone hulls approximate reached junctions and can cross barriers.".to_string(),
        );
    }
    if opts.coverage != "complete" {
        session.run().warn(format!(
            "Network coverage is {}. A missing path cannot establish absence outside this extract.",
            opts.coverage
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_declared_and_service_dates_are_calendar_days() {
        assert!(validate("v1", "complete", "20240229", true).is_ok());
        for day in ["20260229", "20240132", "20241301", "19000229", "🚌🚌"] {
            assert!(validate("v1", "sampled", day, true).is_err());
        }
        assert!(validate("v1", "sampled", "20240229", false).is_err());
        assert!(validate("v1", "all", "", true).is_err());
        assert!(validate("v1\n", "unknown", "", false).is_err());
    }
}
