//! The replay's tracer (docs/superpowers/specs/2026-12-19-black-box-design.md):
//! timestamped records of what a subsystem has just computed, for
//! `nova-server replay --trace`.
//!
//! The core holds one only when a replay sets it ([`crate::core::Core::set_tracer`]);
//! a live server has none. It is write-only: the core never reads it back,
//! so a traced run gives the outputs an untraced one does. Its records are
//! drained into [`crate::core::Output::trace`] at the end of each input, in
//! the order they were made, which is the same on any number of workers.

use std::collections::BTreeSet;

/// A subsystem whose records a trace may ask for: one file each,
/// `<out>/<name>.jsonl`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subsystem {
    Physics,
    Attitude,
    Aero,
    Resources,
    Trajectory,
    Structure,
}

impl Subsystem {
    pub const ALL: [Subsystem; 6] =
        [Subsystem::Physics, Subsystem::Attitude, Subsystem::Aero, Subsystem::Resources, Subsystem::Trajectory, Subsystem::Structure];

    pub fn name(self) -> &'static str {
        match self {
            Subsystem::Physics => "physics",
            Subsystem::Attitude => "attitude",
            Subsystem::Aero => "aero",
            Subsystem::Resources => "resources",
            Subsystem::Trajectory => "trajectory",
            Subsystem::Structure => "structure",
        }
    }
}

impl std::fmt::Display for Subsystem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Subsystem {
    type Err = String;

    fn from_str(s: &str) -> Result<Subsystem, String> {
        Subsystem::ALL.into_iter().find(|x| x.name() == s).ok_or_else(|| {
            let names: Vec<&str> = Subsystem::ALL.iter().map(|x| x.name()).collect();
            format!("{s:?} is no subsystem: one of {}", names.join(", "))
        })
    }
}

/// One record: what `subsystem` computed at `tick` and `ut`, about a vessel
/// or a resource group where it is about one.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceRecord {
    pub subsystem: Subsystem,
    pub tick: u64,
    pub ut: f64,
    pub vessel: Option<u32>,
    pub group: Option<u32>,
    pub kind: &'static str,
    /// The record's own fields: an object, flattened into the line.
    pub data: serde_json::Value,
}

/// What a trace asks for, and the records made since they were last taken.
#[derive(Clone, Debug, Default)]
pub struct Tracer {
    pub subsystems: BTreeSet<Subsystem>,
    /// Only records about these vessels (and those about no vessel); `None`
    /// for every vessel.
    pub vessels: Option<BTreeSet<u32>>,
    records: Vec<TraceRecord>,
}

impl Tracer {
    pub fn new(subsystems: BTreeSet<Subsystem>, vessels: Option<BTreeSet<u32>>) -> Tracer {
        Tracer { subsystems, vessels, records: Vec::new() }
    }

    /// Whether a record of `s` about `vessel` is wanted.
    pub fn wants(&self, s: Subsystem, vessel: Option<u32>) -> bool {
        self.subsystems.contains(&s) && match (&self.vessels, vessel) {
            (Some(only), Some(v)) => only.contains(&v),
            _ => true,
        }
    }

    pub fn push(&mut self, r: TraceRecord) {
        self.records.push(r);
    }

    /// The records made since the last take, oldest first.
    pub fn take(&mut self) -> Vec<TraceRecord> {
        std::mem::take(&mut self.records)
    }
}

/// A record as one line of its subsystem's file: `tick`, `ut`, `vessel`
/// (or null), `group` (or null), `kind`, then the record's own fields
/// (a field of its own by one of those names gives way to them).
pub fn to_json_line(r: &TraceRecord) -> String {
    let mut map = serde_json::Map::new();
    map.insert("tick".into(), r.tick.into());
    map.insert("ut".into(), r.ut.into());
    map.insert("vessel".into(), r.vessel.into());
    map.insert("group".into(), r.group.into());
    map.insert("kind".into(), r.kind.into());
    match &r.data {
        serde_json::Value::Object(fields) => {
            for (k, v) in fields {
                if !map.contains_key(k) {
                    map.insert(k.clone(), v.clone());
                }
            }
        }
        serde_json::Value::Null => {}
        other => {
            map.insert("data".into(), other.clone());
        }
    }
    serde_json::Value::Object(map).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse() {
        for s in Subsystem::ALL {
            assert_eq!(s.name().parse::<Subsystem>(), Ok(s));
        }
        assert!("Physics".parse::<Subsystem>().is_err());
    }

    #[test]
    fn wants_filters_by_subsystem_and_vessel() {
        let t = Tracer::new([Subsystem::Structure].into(), Some([3].into()));
        assert!(t.wants(Subsystem::Structure, Some(3)));
        assert!(t.wants(Subsystem::Structure, None), "a record about no vessel");
        assert!(!t.wants(Subsystem::Structure, Some(4)));
        assert!(!t.wants(Subsystem::Physics, Some(3)));
    }

    #[test]
    fn line_has_the_keys_then_the_fields() {
        let r = TraceRecord {
            subsystem: Subsystem::Structure,
            tick: 7,
            ut: 1.5,
            vessel: Some(2),
            group: None,
            kind: "separate",
            data: serde_json::json!({ "part": 9, "tick": 99 }),
        };
        let v: serde_json::Value = serde_json::from_str(&to_json_line(&r)).unwrap();
        assert_eq!(v["tick"], 7, "the record's own `tick` gives way");
        assert_eq!(v["ut"], 1.5);
        assert_eq!(v["vessel"], 2);
        assert!(v["group"].is_null());
        assert_eq!(v["kind"], "separate");
        assert_eq!(v["part"], 9);
    }
}
