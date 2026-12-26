//! Directed transition policy for ordered journeys. Keys survive an
//! in-memory closure, even when the remaining arcs are renumbered.
use super::positions::{Journey, Leg, Pin, Position, Span};
use super::Network;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

#[derive(Default, Debug, Clone)]
pub struct Rules {
    pub forbidden: HashSet<String>,
    pub only: HashSet<String>,
    /// A stored mandatory exit is missing or ambiguous after filtering.
    pub unresolved_only: bool,
    pub penalties: HashMap<String, f64>,
}

#[derive(Default, Debug, Clone)]
pub struct Policy {
    pub rules: HashMap<String, Rules>,
    pub names: HashMap<String, String>,
    pub circles: HashSet<String>,
    pub applied: usize,
    pub unresolved: usize,
    pub exempt: usize,
}

impl Policy {
    pub fn transition(&self, incoming: &str, outgoing: &str) -> Option<f64> {
        let Some(rule) = self.rules.get(incoming) else {
            return Some(0.);
        };
        if rule.forbidden.contains(outgoing)
            || ((!rule.only.is_empty() || rule.unresolved_only) && !rule.only.contains(outgoing))
        {
            return None;
        }
        let value = rule.penalties.get(outgoing).copied().unwrap_or(0.);
        (value.is_finite() && value >= 0.).then_some(value)
    }
}

#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq, PartialOrd, Ord)]
struct State {
    /// Index of the last satisfied mandatory stop.
    stage: usize,
    /// node_count is the current stop inside an arc.
    at: usize,
    incoming: Option<usize>,
}

#[derive(Clone, Copy)]
struct Pending {
    cost: f64,
    state: State,
}
impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Pending {}
impl PartialOrd for Pending {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Pending {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.state.cmp(&self.state))
    }
}

struct Label {
    cost: f64,
    parent: Option<(State, Span, f64)>,
}

impl Network {
    pub fn set_turn_policy(&mut self, policy: Policy) {
        self.turns = Some(Box::new(policy));
    }

    pub fn turn_policy(&self) -> Option<&Policy> {
        self.turns.as_deref()
    }

    /// Search the product of ordered-stop progress and directed arrival.
    /// Crossing a mandatory stop retains the arrival arc. Partial spans
    /// continue on the same direction until the next real junction.
    pub(super) fn ordered_turns(&self, pins: &[Pin], blocked: &[usize]) -> Result<Journey, usize> {
        if pins.len() < 2 {
            return Ok(vec![]);
        }
        let policy = self.turn_policy().expect("selected turn routing");
        let interior = self.node_count();
        let skip_repeats = |mut i: usize| {
            while i + 1 < pins.len() && pins[i + 1].position == pins[i].position {
                i += 1;
            }
            i
        };
        let start = State {
            stage: skip_repeats(0),
            at: match pins[0].position {
                Position::Junction(n) => n,
                Position::Interior(..) => interior,
            },
            incoming: None,
        };
        let mut queue = BinaryHeap::from([Pending {
            cost: 0.,
            state: start,
        }]);
        let mut labels = HashMap::from([(
            start,
            Label {
                cost: 0.,
                parent: None,
            },
        )]);
        let mut furthest = 0;
        while let Some(Pending { state, cost }) = queue.pop() {
            if labels[&state].cost < cost {
                continue;
            }
            furthest = furthest.max(state.stage);
            if state.stage + 1 == pins.len() {
                return Ok(self.trace(pins, &labels, state));
            }
            let target = pins[state.stage + 1].position;
            let mut travel = |mut span: Span| {
                if blocked.contains(&span.arc) {
                    return;
                }
                let a = self.arc(span.arc);
                let penalty = if let Some(prev) = state.incoming {
                    if state.at == interior {
                        // A stop on the road does not create a U-turn facility.
                        if prev != span.arc {
                            return;
                        }
                        0.
                    } else {
                        let (Some(i), Some(o)) = (self.arc(prev).key.as_deref(), a.key.as_deref())
                        else {
                            return;
                        };
                        let Some(p) = policy.transition(i, o) else {
                            return;
                        };
                        p
                    }
                } else {
                    0.
                };
                let mut next = State {
                    at: a.to,
                    stage: state.stage,
                    incoming: Some(span.arc),
                };
                let arrived = match target {
                    Position::Junction(n) => n == a.to,
                    Position::Interior(id, f) => {
                        let t = if id == span.arc {
                            Some(f)
                        } else if self.arc(id).from == a.to
                            && self.arc(id).to == a.from
                            && self.opposite(id) == Some(span.arc)
                        {
                            Some(1. - f)
                        } else {
                            None
                        };
                        if let Some(end) = t.filter(|t| *t > span.start) {
                            span.end = end;
                            next.at = interior;
                            true
                        } else {
                            false
                        }
                    }
                };
                if arrived {
                    next.stage = skip_repeats(state.stage + 1)
                }
                let total = cost + span.cost(self) + penalty;
                if total.is_finite() && labels.get(&next).is_none_or(|known| total < known.cost) {
                    labels.insert(
                        next,
                        Label {
                            cost: total,
                            parent: Some((state, span, penalty)),
                        },
                    );
                    queue.push(Pending {
                        cost: total,
                        state: next,
                    });
                }
            };
            if state.at == interior {
                for (_, part) in self.ends(pins[state.stage].position, true) {
                    if let Some(part) = part {
                        travel(part)
                    }
                }
            } else {
                for &id in &self.out[state.at] {
                    travel(Span {
                        arc: id as usize,
                        start: 0.,
                        end: 1.,
                    })
                }
            }
        }
        Err(furthest)
    }

    fn trace(&self, pins: &[Pin], labels: &HashMap<State, Label>, mut at: State) -> Journey {
        let mut legs: Journey = pins[..pins.len() - 1]
            .iter()
            .map(|pin| Leg {
                nodes: match pin.position {
                    Position::Junction(n) => vec![n],
                    _ => vec![],
                },
                spans: Vec::new(),
                cost: 0.,
                length_m: 0.,
            })
            .collect();
        let mut path = vec![];
        while let Some((before, span, penalty)) = labels[&at].parent {
            path.push((before.stage, span, penalty));
            at = before;
        }
        for (stage, span, penalty) in path.into_iter().rev() {
            let leg = &mut legs[stage];
            leg.cost += span.cost(self) + penalty;
            leg.length_m += span.length_m(self);
            if span.end == 1. {
                leg.nodes.push(self.arc(span.arc).to);
            }
            leg.spans.push(span);
        }
        legs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{
        positions::{route, Alternatives},
        ArcInput,
    };
    use geo::Coord;
    fn example() -> Network {
        let nodes = ["a", "b", "c", "d", "e"]
            .into_iter()
            .enumerate()
            .map(|(i, k)| (k.into(), Coord { x: i as f64, y: 0. }));
        let mut net = Network::build(
            nodes,
            [
                ("a", "b", "ab", 1.),
                ("b", "c", "bc", 1.),
                ("b", "d", "bd", 2.),
                ("d", "c", "dc", 2.),
                ("a", "e", "ae", 1.),
                ("e", "b", "eb", 1.),
                ("c", "b", "cb", 1.),
            ]
            .into_iter()
            .map(|(a, b, k, cost)| ArcInput {
                from: a.into(),
                to: b.into(),
                key: Some(k.into()),
                cost,
                length_m: cost,
                geom: None,
            }),
        )
        .in_space(crate::Space::Planar);
        let mut rules = Policy::default();
        rules
            .rules
            .entry("ab".into())
            .or_default()
            .forbidden
            .insert("bc".into());
        net.set_turn_policy(rules);
        net
    }
    fn keys(net: &Network, legs: &Journey) -> Vec<String> {
        legs.iter()
            .flat_map(|l| &l.spans)
            .map(|s| net.arc(s.arc).key.as_deref().unwrap().to_owned())
            .collect()
    }
    fn on(id: usize, f: f64) -> Pin {
        Pin {
            position: Position::Interior(id, f),
            at: Coord { x: 0., y: 0. },
            approach_m: None,
        }
    }
    #[test]
    fn ordered_stops_do_not_reset_arrival_and_search_is_not_leg_greedy() {
        let n = example();
        let p = |i| n.junction_pin(i);
        let pins = [p(0), p(1), p(1), p(2)];
        let path = route(&n, &pins, None, &[]).unwrap();
        assert_eq!(keys(&n, &path), ["ae", "eb", "bc"]);
        assert_eq!(path[1].cost, 0.);
        let mut candidates = Alternatives::new(12, 1.);
        let mut count = 0;
        while !candidates.exhausted() {
            if let Some((journey, _)) = candidates.step(&n, &pins, None).unwrap() {
                assert!(!keys(&n, &journey).windows(2).any(|p| p == ["ab", "bc"]));
                count += 1;
            }
        }
        assert!(count >= 2);
    }
    #[test]
    fn partial_edges_cannot_evade_rules_or_closed_mandatory_exits() {
        let mut n = example();
        let b = n.junction_pin(1);
        let stops = [on(0, 0.3), on(0, 0.7), b, on(1, 0.6)];
        assert_eq!(route(&n, &stops, None, &[2]).unwrap_err(), 2);
        let mut policy = Policy::default();
        policy
            .rules
            .entry("ab".into())
            .or_default()
            .only
            .insert("bd".into());
        n.set_turn_policy(policy);
        let closed = n.without_arcs(|a| a.key.as_deref() == Some("bd"));
        assert!(route(&closed, &stops, None, &[]).is_err());
        assert_eq!(
            route(&closed, &[b, on(1, 0.6)], None, &[]).unwrap()[0].cost,
            0.6
        );
    }
    #[test]
    fn penalty_crosses_repeated_stops_once() {
        let mut n = example();
        let mut policy = Policy::default();
        policy
            .rules
            .entry("ab".into())
            .or_default()
            .penalties
            .insert("bc".into(), 0.25);
        n.set_turn_policy(policy);
        let b = n.junction_pin(1);
        let path = route(&n, &[on(0, 0.25), b, b, on(1, 0.5)], None, &[]).unwrap();
        assert_eq!(
            path.iter().map(|l| l.cost).collect::<Vec<_>>(),
            [0.75, 0., 0.75]
        );
        assert_eq!(path.iter().map(|l| l.length_m).sum::<f64>(), 1.25);
    }
}
