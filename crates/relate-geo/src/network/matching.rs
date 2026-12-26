//! Viterbi matching with an additive error in metres. A state is one
//! projected road position. A transition must be a legal directed path.
//! Flush independent runs at missing observations and implausible jumps.

use super::{
    positions::{Candidate, Leg},
    Network, Path, Snapper,
};
use crate::{linear::valid_point, Error, Result};
use geo::Coord;

#[derive(Clone, Copy, Debug)]
pub struct MatchOptions {
    pub candidates: usize,
    pub max_jump_m: f64,
    pub ambiguity_m: f64,
}

impl Default for MatchOptions {
    fn default() -> Self {
        Self {
            candidates: 4,
            max_jump_m: 1000.,
            ambiguity_m: 3.,
        }
    }
}

struct State {
    candidate: Candidate,
    score: f64,
    previous: Option<(usize, Leg)>,
}

pub struct Observation {
    pub sample: usize,
    pub selected: Candidate,
    pub alternatives: Vec<Candidate>,
    pub ambiguous: bool,
    /// Best competing prefix score minus the chosen prefix. No competitor
    /// gives None. A later fix can favor a previously inferior prefix.
    pub prefix_margin_m: Option<f64>,
    /// Path from the preceding observation, absent after every gap.
    pub incoming: Option<Leg>,
}

#[derive(Debug, PartialEq)]
pub struct Gap {
    pub sample: usize,
    pub reason: &'static str,
}

#[derive(Default)]
pub struct Matches {
    pub observations: Vec<Observation>,
    pub gaps: Vec<Gap>,
}

impl Network {
    // Never allocate a network-sized distance vector per sample pair.
    fn transition(&self, from: usize, to: usize, limit: f64) -> Option<Path> {
        let mut pred = std::collections::HashMap::new();
        let mut cost = None;
        self.walk_within(from, limit, |node, g, arc| {
            pred.insert(node, arc);
            if node == to {
                cost = Some(g);
                false
            } else {
                true
            }
        });
        let cost = cost?;
        let mut nodes = vec![to];
        let mut arcs = vec![];
        let mut at = to;
        while at != from {
            let id = pred[&at];
            arcs.push(id);
            at = self.arc(id).from;
            nodes.push(at);
        }
        nodes.reverse();
        arcs.reverse();
        Some(Path { cost, nodes, arcs })
    }

    /// Matching transition scores compare observed metres with travelled
    /// metres regardless of the original query's weight.
    pub fn for_matching(&self) -> Self {
        let mut net = self.without_arcs(|_| false);
        for id in 0..net.arc_count() {
            net.arcs[id].cost = self.road_length(id);
        }
        net
    }
}

/// Constraints for a single fix. The caller translates consecutive timestamps
/// to a bound on travel and never needs to pass an absolute timestamp.
#[derive(Default)]
pub struct Fix<'a> {
    pub heading: Option<f64>,
    pub accuracy_m: Option<f64>,
    pub travel_limit_m: Option<f64>,
    pub time_gap: bool,
    /// Levels are labels in one caller-defined vertical reference.
    pub level: Option<(i32, &'a std::collections::HashMap<String, i32>)>,
}

pub struct Matcher<'a> {
    snapper: Snapper<'a>,
    opts: MatchOptions,
    layers: Vec<Vec<State>>,
    result: Matches,
    last: Option<Coord>,
    samples: usize,
}

impl<'a> Matcher<'a> {
    pub fn new(snapper: Snapper<'a>, opts: MatchOptions) -> Result<Self> {
        if !(1..=12).contains(&opts.candidates)
            || !opts.max_jump_m.is_finite()
            || opts.max_jump_m <= 0.
            || !opts.ambiguity_m.is_finite()
            || opts.ambiguity_m < 0.
        {
            return Err(Error::msg(
                "expected 1 to 12 candidates, positive maxJumpM and nonnegative ambiguityM",
            ));
        }
        Ok(Self {
            snapper,
            opts,
            layers: vec![],
            result: Matches::default(),
            last: None,
            samples: 0,
        })
    }

    /// Push samples in source order. Only the last coordinate survives
    /// until the next call. None of the output contains raw observations.
    pub fn push(&mut self, point: Coord, heading: Option<f64>) -> Result<()> {
        self.push_fix(
            point,
            Fix {
                heading,
                ..Default::default()
            },
        )
    }

    pub fn push_fix(&mut self, point: Coord, fix: Fix<'_>) -> Result<()> {
        let net = self.snapper.net;
        let heading = fix.heading;
        if [fix.accuracy_m, fix.travel_limit_m]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || v <= 0.)
        {
            return Err(Error::msg(
                "accuracyM and permitted travel must be finite and positive",
            ));
        }
        if !valid_point(point, net.space) || heading.is_some_and(|v| !v.is_finite()) {
            return Err(Error::msg(
                "invalid track point or heading in the declared frame",
            ));
        }
        let cap = self.snapper.max_snap_m();
        let low_accuracy = fix.accuracy_m.is_some_and(|a| a > cap);
        let radius = fix.accuracy_m.map_or(cap, |a| (3. * a).min(cap));
        let candidates = if low_accuracy {
            vec![]
        } else {
            self.snapper.candidates_where(point, |id| {
                fix.level.is_none_or(|(level, map)| {
                    net.arc(id).key.as_deref().and_then(|key| map.get(key)) == Some(&level)
                })
            })
        };
        let mut layer = candidates
            .into_iter()
            .filter(|c| c.pin.approach_m.unwrap() <= radius)
            .take(self.opts.candidates)
            .map(|candidate| {
                let mut score = candidate.pin.approach_m.unwrap();
                // Downweight a noisy fix relative to a 5 m reference.
                if let Some(a) = fix.accuracy_m {
                    score *= (5. / a).min(1.);
                }
                if let Some(angle) = heading {
                    let dot = (angle - candidate.heading_deg).to_radians().cos();
                    let alignment = if net.opposite(candidate.arc).is_some() {
                        dot.abs()
                    } else {
                        dot
                    };
                    score += 10. * (1. - alignment);
                }
                State {
                    candidate,
                    score,
                    previous: None,
                }
            })
            .collect::<Vec<_>>();
        let gap = if layer.is_empty() {
            Some(if low_accuracy {
                "low-accuracy"
            } else if fix.level.is_some() {
                "no-level-candidate"
            } else {
                "unsnapped"
            })
        } else if fix.time_gap && !self.layers.is_empty() {
            Some("time-gap")
        } else if let (Some(last), Some(prev)) = (self.last, self.layers.last()) {
            let straight = net.space.distance_m(last, point);
            let limit = self
                .opts
                .max_jump_m
                .min(3. * straight + 2. * self.snapper.max_snap_m())
                .min(fix.travel_limit_m.unwrap_or(f64::INFINITY));
            if straight <= self.opts.max_jump_m {
                for state in &mut layer {
                    let mut best = f64::INFINITY;
                    for (i, source) in prev.iter().enumerate() {
                        let a = source.candidate.pin;
                        let b = state.candidate.pin;
                        if net.space.distance_m(a.at, b.at) > limit {
                            continue;
                        }
                        let Some(leg) = net.leg_with(a.position, b.position, &[], |u, v| {
                            net.transition(u, v, limit)
                        }) else {
                            continue;
                        };
                        let score = source.score + (leg.length_m - straight).abs();
                        if leg.length_m <= limit && score < best {
                            state.previous = Some((i, leg));
                            best = score;
                        }
                    }
                    if state.previous.is_some() {
                        state.score += best;
                    }
                }
            }
            if layer.iter().any(|s| s.previous.is_some()) {
                layer.retain(|s| s.previous.is_some());
                None
            } else {
                Some(if fix.travel_limit_m.is_some() {
                    "no-transition-within-time"
                } else {
                    "no-plausible-transition"
                })
            }
        } else {
            None
        };
        if let Some(reason) = gap {
            self.flush();
            self.result.gaps.push(Gap {
                sample: self.samples,
                reason,
            });
        }
        self.last = if layer.is_empty() { None } else { Some(point) };
        if !layer.is_empty() {
            self.layers.push(layer);
        }
        self.samples += 1;
        Ok(())
    }

    fn flush(&mut self) {
        let Some(last) = self.layers.last() else {
            return;
        };
        let mut chosen = last
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.score.total_cmp(&b.score))
            .unwrap()
            .0;
        let start = self.samples - self.layers.len();
        let mut path = vec![];
        for (index, mut states) in self.layers.drain(..).enumerate().rev() {
            let state = states.remove(chosen);
            let prefix_margin_m = states
                .iter()
                .map(|s| s.score - state.score)
                .min_by(f64::total_cmp);
            let ambiguous = states
                .iter()
                .any(|s| s.score <= state.score + self.opts.ambiguity_m);
            let incoming = state.previous.map(|(i, leg)| {
                chosen = i;
                leg
            });
            path.push(Observation {
                sample: start + index,
                selected: state.candidate,
                ambiguous,
                prefix_margin_m,
                incoming,
                alternatives: states.into_iter().map(|s| s.candidate).collect(),
            });
        }
        self.result.observations.extend(path.into_iter().rev());
    }

    /// Backtrack a completed component and retain the spatial index.
    pub fn finish(&mut self) -> Matches {
        self.flush();
        self.last = None;
        self.samples = 0;
        std::mem::take(&mut self.result)
    }
}
