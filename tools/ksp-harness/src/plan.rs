//! Which scenarios a command line means, and which share a KSP. Pure.

use crate::scenario::{Needs, Run, Scenario};
use anyhow::{bail, Result};

/// The scenarios `wanted` names, each a scenario (`landing/flat`) or a suite
/// (`landing`), once each and in the order of `all`.
pub fn select(wanted: &[String], all: &[&'static Scenario]) -> Result<Vec<&'static Scenario>> {
    for w in wanted {
        if !all.iter().any(|s| names(w, s)) {
            bail!("no scenario or suite '{w}' (`just scenarios` lists them)");
        }
    }
    Ok(all.iter().copied().filter(|s| wanted.iter().any(|w| names(w, s))).collect())
}

fn names(wanted: &str, s: &Scenario) -> bool {
    s.name == wanted || s.suite() == wanted
}

/// Runs that share one KSP, or need none.
pub struct Group {
    /// None: flights and missions, with no KSP.
    pub ksp: Option<Needs>,
    /// In order: each scenario and which repeat of it, from 1.
    pub runs: Vec<(&'static Scenario, usize)>,
}

/// The groups to run `selected` in, `repeat` times: missions with no KSP,
/// flights too (with `ksp`, in one), scenarios with the same needs in one KSP, and one
/// that asks for a KSP of its own in a new one each time. Within a KSP the
/// whole list goes round `repeat` times.
pub fn plan(selected: &[&'static Scenario], ksp: bool, repeat: usize) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for round in 1..=repeat {
        for s in selected {
            let needs = match s.run {
                Run::Flight(_) if !ksp => None,
                Run::Mission(_) => None,
                _ => Some(s.needs),
            };
            let shared = match needs {
                Some(n) if n.own_ksp => None,
                _ => groups.iter().position(|g| g.ksp == needs),
            };
            match shared {
                Some(i) => groups[i].runs.push((s, round)),
                None => groups.push(Group { ksp: needs, runs: vec![(s, round)] }),
            }
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenarios;

    fn all() -> Vec<&'static Scenario> {
        scenarios::all().collect()
    }

    fn select_ok(wanted: &[&str]) -> Vec<&'static Scenario> {
        select(&wanted.iter().map(|w| w.to_string()).collect::<Vec<_>>(), &all()).unwrap()
    }

    #[test]
    fn every_scenario_is_suite_slash_name_and_says_what_it_is() {
        let all = all();
        for (i, s) in all.iter().enumerate() {
            let parts: Vec<&str> = s.name.split('/').collect();
            assert!(parts.len() == 2 && parts.iter().all(|p| !p.is_empty()), "{}", s.name);
            assert!(!s.about.is_empty(), "{}", s.name);
            assert!(all[..i].iter().all(|other| other.name != s.name), "{} twice", s.name);
            assert!(all.iter().all(|other| other.name != s.suite()), "{} is a suite and a scenario", s.suite());
        }
    }

    #[test]
    fn a_name_is_a_scenario_or_a_whole_suite_and_nothing_is_run_twice() {
        let suite = select_ok(&["viewer"]);
        assert!(suite.iter().all(|s| s.suite() == "viewer"));
        assert_eq!(suite.len(), all().iter().filter(|s| s.suite() == "viewer").count());
        let both = select_ok(&["viewer/pad", "viewer", "editor/crew"]);
        assert_eq!(both.len(), suite.len() + 1);
        for wrong in ["pad", "viewer/", "view", ""] {
            assert!(select(&[wrong.to_string()], &all()).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_ksp_is_shared_by_equal_needs_only() {
        for ksp in [false, true] {
            let selected = all();
            let groups = plan(&selected, ksp, 2);
            for g in &groups {
                for (s, _) in &g.runs {
                    match g.ksp {
                        Some(needs) => assert_eq!(needs, s.needs, "{}", s.name),
                        None => assert!(matches!(s.run, Run::Mission(_)) || !ksp && matches!(s.run, Run::Flight(_)), "{} needs a KSP", s.name),
                    }
                    assert!(!(g.ksp.is_some() && s.needs.own_ksp) || g.runs.len() == 1, "{} has a KSP of its own", s.name);
                }
            }
            for (i, g) in groups.iter().enumerate() {
                assert!(g.ksp.is_some_and(|n| n.own_ksp) || groups[..i].iter().all(|other| other.ksp != g.ksp), "two KSPs for the same needs");
            }
            for s in &selected {
                let mut rounds: Vec<usize> = groups.iter().flat_map(|g| &g.runs).filter(|(x, _)| x.name == s.name).map(|(_, r)| *r).collect();
                rounds.sort();
                assert_eq!(rounds, [1, 2], "{}", s.name);
            }
        }
    }
}
