//! Extra axes of a stacked band, such as time and pressure level, and the
//! choice of slices along them. Coordinates are plain numbers. Units and a
//! calendar are carried as text and never interpreted.
use super::{Band, Raster, Reader};
use relate_geo::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Extra axes one band can have.
pub const MAX_AXES: usize = 4;

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Axis {
    pub name: String,
    /// One coordinate per slice, strictly increasing or decreasing.
    pub values: Vec<f64>,
    /// For example `days since 1850-01-01`, `hPa`, or `1`.
    pub units: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<String>,
}

pub(crate) fn validate(axes: &[Axis]) -> Result<()> {
    if axes.len() > MAX_AXES {
        return Err(Error::msg(format!(
            "a band has at most {MAX_AXES} extra axes"
        )));
    }
    for (i, axis) in axes.iter().enumerate() {
        if axis.name.trim().is_empty() || axes[..i].iter().any(|a| a.name == axis.name) {
            return Err(Error::msg("axis names must be unique and non-empty"));
        }
        if axis.units.trim().is_empty()
            || axis.calendar.as_ref().is_some_and(|c| c.trim().is_empty())
        {
            return Err(Error::msg(format!(
                "supply units for axis {}, and a calendar name or none",
                axis.name
            )));
        }
        let v = &axis.values;
        let ordered = v.windows(2).all(|w| w[0] < w[1]) || v.windows(2).all(|w| w[0] > w[1]);
        if v.is_empty()
            || v.len() > i32::MAX as usize
            || v.iter().any(|x| !x.is_finite())
            || !ordered
        {
            return Err(Error::msg(format!(
                "axis {} needs finite, strictly increasing or decreasing values",
                axis.name
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Match {
    /// The coordinate itself.
    #[default]
    Exact,
    /// The closest coordinate, ties to the higher index.
    Nearest,
}

/// One slice of an axis, by zero-based index or by coordinate.
#[derive(Debug, Default, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selector {
    pub index: Option<u32>,
    pub value: Option<f64>,
    #[serde(rename = "match")]
    pub matching: Option<Match>,
}

/// Selectors by axis name.
pub type Select = BTreeMap<String, Selector>;

/// A run of neighbouring slices, all of them by default.
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Along {
    pub axis: String,
    /// Every slice whose coordinate lies in this closed interval.
    pub range: Option<[f64; 2]>,
    /// First and last index, both included.
    pub indices: Option<[u32; 2]>,
}

/// The slice a request read along one axis.
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Slice {
    pub axis: String,
    pub index: u32,
    pub value: f64,
}

/// The slices of one axis that a series visits.
pub(crate) struct Run {
    pub axis: usize,
    pub first: u32,
    pub coordinates: Vec<f64>,
}

impl Axis {
    fn pick(&self, s: &Selector) -> Result<u32> {
        let fail = |why: &str| Err(Error::msg(format!("axis {}: {why}", self.name)));
        match (s.index, s.value, s.matching) {
            (Some(i), None, None) => {
                if i as usize >= self.values.len() {
                    return fail("slice index out of range");
                }
                Ok(i)
            }
            (None, Some(v), matching) => {
                let (a, b) = (self.values[0], self.values[self.values.len() - 1]);
                if !(a.min(b)..=a.max(b)).contains(&v) {
                    return fail("coordinate out of range");
                }
                let (mut best, mut distance) = (0, f64::INFINITY);
                for (i, x) in self.values.iter().enumerate() {
                    if (x - v).abs() <= distance {
                        (best, distance) = (i, (x - v).abs());
                    }
                }
                if matching.unwrap_or_default() == Match::Exact && distance != 0. {
                    return fail("no slice at this coordinate, use match nearest");
                }
                Ok(best as u32)
            }
            _ => fail("select by index, or by value with an optional match"),
        }
    }

    fn run(&self, along: &Along) -> Result<(u32, u32)> {
        let n = self.values.len() as u32;
        match (along.range, along.indices) {
            (None, None) => Ok((0, n - 1)),
            (None, Some([first, last])) if first <= last && last < n => Ok((first, last)),
            (Some([low, high]), None) if low <= high => {
                let within = |v: &f64| (low..=high).contains(v);
                // Coordinates are monotonic, so the matches are neighbours.
                let first = self.values.iter().position(within);
                let last = self.values.iter().rposition(within);
                first
                    .zip(last)
                    .map(|(a, b)| (a as u32, b as u32))
                    .ok_or_else(|| {
                        Error::msg(format!("axis {}: no slice in this range", self.name))
                    })
            }
            _ => Err(Error::msg(format!(
                "axis {}: expected range [low, high] or indices [first, last] on the axis",
                self.name
            ))),
        }
    }
}

impl Band {
    /// Two-dimensional slices in the stack, 1 without extra axes.
    pub fn slices(&self) -> Option<usize> {
        self.axes
            .iter()
            .try_fold(1_usize, |n, axis| n.checked_mul(axis.values.len()))
    }
}

impl<R: Reader> Raster<R> {
    /// The slice the last request read along each axis, except the axis
    /// of a series.
    pub fn selection(&self) -> &[Slice] {
        &self.selection
    }

    /// Point later cell reads at one slice. An axis of a single slice may
    /// be left out.
    pub(crate) fn choose(&mut self, select: &Select, along: Option<&Along>) -> Result<Option<Run>> {
        let axes = &self.band.axes;
        let along_name = along.map(|a| &a.axis);
        for name in select.keys().chain(along_name) {
            if !axes.iter().any(|a| &a.name == name) {
                return Err(Error::msg(format!("the band has no axis {name}")));
            }
        }
        let mut index = [0; MAX_AXES];
        let mut selection = vec![];
        let mut run = None;
        for (i, axis) in axes.iter().enumerate() {
            let selector = select.get(&axis.name);
            if let Some(along) = along.filter(|a| a.axis == axis.name) {
                if selector.is_some() {
                    return Err(Error::msg(format!(
                        "axis {} is both selected and the axis of the series",
                        axis.name
                    )));
                }
                let (first, last) = axis.run(along)?;
                index[i] = first;
                run = Some(Run {
                    axis: i,
                    first,
                    coordinates: axis.values[first as usize..=last as usize].to_vec(),
                });
                continue;
            }
            index[i] = match selector {
                Some(s) => axis.pick(s)?,
                None if axis.values.len() == 1 => 0,
                None => {
                    return Err(Error::msg(format!(
                        "select an index or value along axis {}",
                        axis.name
                    )))
                }
            };
            selection.push(Slice {
                axis: axis.name.clone(),
                index: index[i],
                value: axis.values[index[i] as usize],
            });
        }
        self.index = index;
        self.selection = selection;
        Ok(run)
    }
}
