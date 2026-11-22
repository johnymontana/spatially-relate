//! Travel profiles: the one table of who may use a road and how fast,
//! shared by every network importer and by the router, so a street graph
//! built from OpenStreetMap and one built from Overture answer the same
//! question the same way (`docs/conventions.md`, "Network").
//!
//! The network contract stores one `SEGMENT` relationship per direction
//! of travel, each carrying `foot`, `bike` and `car` booleans for that
//! direction. A profile is a filter over those booleans plus a speed.

use std::str::FromStr;

use crate::error::{Error, Result};

/// A mode of travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Walk,
    Bike,
    Drive,
}

impl Profile {
    pub const ALL: &'static [&'static str] = &["walk", "bike", "drive"];

    /// The relationship property that says this profile may use an arc.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Walk => "foot",
            Self::Bike => "bike",
            Self::Drive => "car",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Walk => "walk",
            Self::Bike => "bike",
            Self::Drive => "drive",
        }
    }

    /// The fastest this profile ever travels, in km/h: the bound a
    /// time-weighted A* heuristic divides straight-line distance by.
    pub fn top_speed_kph(self) -> f64 {
        match self {
            Self::Walk => 5.0,
            Self::Bike => 25.0,
            Self::Drive => 130.0,
        }
    }

    /// The speed on a road of `class` in km/h: the profile's own pace for
    /// walking and cycling; for driving, the posted limit when known and
    /// otherwise a default for the class.
    pub fn speed_kph(self, class: &str, maxspeed_kph: Option<f64>) -> f64 {
        match self {
            Self::Walk => match class {
                "steps" => 2.5,
                _ => 5.0,
            },
            Self::Bike => match class {
                "steps" => 2.0,
                "footway" | "pedestrian" | "path" => 10.0,
                "track" => 12.0,
                _ => 16.0,
            },
            Self::Drive => {
                let default = match class {
                    "motorway" => 105.0,
                    "trunk" => 85.0,
                    "primary" => 65.0,
                    "secondary" => 55.0,
                    "tertiary" => 45.0,
                    "residential" | "unclassified" => 30.0,
                    "living_street" | "service" => 15.0,
                    _ => 30.0,
                };
                match maxspeed_kph {
                    Some(limit) if limit > 0.0 => limit.min(self.top_speed_kph()),
                    _ => default,
                }
            }
        }
    }

    /// Seconds to travel `length_m` of a road of `class`.
    pub fn seconds(self, length_m: f64, class: &str, maxspeed_kph: Option<f64>) -> f64 {
        length_m / (self.speed_kph(class, maxspeed_kph) / 3.6)
    }
}

impl FromStr for Profile {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "walk" | "foot" | "pedestrian" => Self::Walk,
            "bike" | "bicycle" | "cycle" => Self::Bike,
            "drive" | "car" | "auto" => Self::Drive,
            other => {
                return Err(Error::msg(format!(
                    "unknown profile '{other}' (one of: {})",
                    Self::ALL.join(", ")
                )))
            }
        })
    }
}

/// Who may use one direction of a road.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    pub foot: bool,
    pub bike: bool,
    pub car: bool,
}

impl Access {
    pub const ALL: Self = Self {
        foot: true,
        bike: true,
        car: true,
    };
    pub const NONE: Self = Self {
        foot: false,
        bike: false,
        car: false,
    };

    /// Whether any mode may use it; an arc nobody may use is not written.
    pub fn any(self) -> bool {
        self.foot || self.bike || self.car
    }

    /// Whether `profile` may use it.
    pub fn allows(self, profile: Profile) -> bool {
        match profile {
            Profile::Walk => self.foot,
            Profile::Bike => self.bike,
            Profile::Drive => self.car,
        }
    }
}

/// The road classes of the contract's `class` property: OpenStreetMap's
/// `highway` values, which Overture's `class` values already follow.
/// `*_link` ramps fold into their parent class.
pub fn normalize_class(raw: &str) -> &str {
    match raw {
        "motorway_link" => "motorway",
        "trunk_link" => "trunk",
        "primary_link" => "primary",
        "secondary_link" => "secondary",
        "tertiary_link" => "tertiary",
        "road" | "unknown" | "" => "unclassified",
        "bridleway" => "path",
        "sidewalk" | "crosswalk" => "footway",
        other => other,
    }
}

/// The default access of a road class before any explicit tag or
/// restriction is applied: motorways are for cars; footways, steps and
/// pedestrian streets for people on foot; cycleways for bikes and feet;
/// paths and tracks for both; everything else for everyone.
pub fn class_access(class: &str) -> Access {
    match normalize_class(class) {
        "motorway" => Access {
            foot: false,
            bike: false,
            car: true,
        },
        "trunk" => Access {
            foot: false,
            bike: true,
            car: true,
        },
        "footway" | "pedestrian" | "steps" => Access {
            foot: true,
            bike: false,
            car: false,
        },
        "cycleway" | "path" => Access {
            foot: true,
            bike: true,
            car: false,
        },
        "track" => Access {
            foot: true,
            bike: true,
            car: false,
        },
        "construction" | "proposed" | "abandoned" | "raceway" | "platform" => Access::NONE,
        _ => Access::ALL,
    }
}

/// Parse a posted speed limit into km/h: `50`, `50 km/h`, `30 mph`,
/// `20 knots`, and the country-zone forms (`DE:urban`, `RU:rural`, …).
/// `none`, `signals`, `variable` and anything unreadable give `None`,
/// which means "use the class default".
pub fn parse_maxspeed(raw: &str) -> Option<f64> {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    if s == "walk" {
        return Some(5.0);
    }
    if let Some((_, zone)) = s.split_once(':') {
        return match zone {
            "urban" => Some(50.0),
            "rural" => Some(90.0),
            "living_street" | "walk" => Some(10.0),
            "motorway" => Some(120.0),
            "trunk" => Some(100.0),
            z if z.starts_with("zone") => z[4..].trim_start_matches(':').parse().ok(),
            _ => None,
        };
    }
    // Several limits ("50;30"): take the first.
    let first = s.split(';').next().unwrap_or(&s).trim();
    let number: String = first
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let value: f64 = number.parse().ok()?;
    let unit = first[number.len()..].trim();
    let kph = match unit {
        "" | "km/h" | "kph" | "kmh" => value,
        "mph" => value * 1.609_344,
        "knots" | "kn" => value * 1.852,
        _ => return None,
    };
    (kph > 0.0 && kph < 400.0).then_some(kph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_parse_and_name_their_flag() {
        assert_eq!("walk".parse::<Profile>().unwrap().flag(), "foot");
        assert_eq!("drive".parse::<Profile>().unwrap().flag(), "car");
        assert_eq!("bicycle".parse::<Profile>().unwrap(), Profile::Bike);
        assert!("teleport".parse::<Profile>().is_err());
    }

    #[test]
    fn class_defaults() {
        assert!(!class_access("motorway").foot);
        assert!(class_access("motorway_link").car);
        assert!(!class_access("footway").car);
        assert!(class_access("steps").foot && !class_access("steps").bike);
        assert_eq!(class_access("residential"), Access::ALL);
        assert!(!class_access("construction").any());
    }

    #[test]
    fn speeds_and_times() {
        // 1 km on foot at 5 km/h is 12 minutes.
        let s = Profile::Walk.seconds(1000.0, "residential", None);
        assert!((s - 720.0).abs() < 1e-9, "{s}");
        // Driving honours a posted limit and never exceeds the top speed.
        assert_eq!(Profile::Drive.speed_kph("residential", Some(40.0)), 40.0);
        assert_eq!(Profile::Drive.speed_kph("motorway", Some(300.0)), 130.0);
        assert_eq!(Profile::Drive.speed_kph("motorway", None), 105.0);
        // No speed anywhere exceeds the profile's top speed (the A* bound).
        for class in [
            "motorway",
            "trunk",
            "primary",
            "residential",
            "steps",
            "path",
        ] {
            for p in [Profile::Walk, Profile::Bike, Profile::Drive] {
                assert!(p.speed_kph(class, None) <= p.top_speed_kph());
            }
        }
    }

    #[test]
    fn maxspeed_forms() {
        assert_eq!(parse_maxspeed("50"), Some(50.0));
        assert_eq!(parse_maxspeed("50 km/h"), Some(50.0));
        let mph = parse_maxspeed("30 mph").unwrap();
        assert!((mph - 48.28).abs() < 0.01, "{mph}");
        assert_eq!(parse_maxspeed("DE:urban"), Some(50.0));
        assert_eq!(parse_maxspeed("DE:zone30"), Some(30.0));
        assert_eq!(parse_maxspeed("walk"), Some(5.0));
        assert_eq!(parse_maxspeed("50;30"), Some(50.0));
        assert_eq!(parse_maxspeed("none"), None);
        assert_eq!(parse_maxspeed("signals"), None);
        assert_eq!(parse_maxspeed(""), None);
    }
}
