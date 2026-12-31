//! The phases of a mission, and which of them a world can begin.

/// In the order they are flown. Each begins from a save of the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum Phase {
    /// From the pad to an orbit clear of the air.
    Ascent,
    /// Onto a path that meets the Mun.
    Transfer,
    /// Into a low orbit of the Mun.
    Capture,
    /// Down onto its legs.
    Landing,
    /// Standing there through a warp.
    Stay,
    /// Off the Mun, onto a path that comes down into Kerbin's air.
    Return,
    /// Down under its parachute.
    Home,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Ascent => "ascent",
            Phase::Transfer => "transfer",
            Phase::Capture => "capture",
            Phase::Landing => "landing",
            Phase::Stay => "stay",
            Phase::Return => "return",
            Phase::Home => "home",
        }
    }

    /// The name of the save it begins with.
    pub fn save(self) -> String {
        format!("mission-{}", self.name())
    }

    /// What a vessel must be doing for it to begin.
    fn wants(self) -> &'static str {
        match self {
            Phase::Ascent => "standing on Kerbin",
            Phase::Transfer => "in an orbit of Kerbin clear of its air",
            Phase::Capture => "on a path that meets the Mun",
            Phase::Landing => "in an orbit of the Mun clear of its ground",
            Phase::Stay | Phase::Return => "standing on the Mun",
            Phase::Home => "on a path that comes down into Kerbin's air",
        }
    }
}

/// Where a vessel is and where that takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Where {
    Standing,
    Flying {
        /// Above the body's radius, m; the apoapsis infinite for a path that
        /// leaves.
        periapsis: f64,
        apoapsis: f64,
        /// It comes to the Mun before anything else (or falls toward it now,
        /// from outside).
        meets_mun: bool,
        /// Its path round Kerbin, now or after the Mun, dips into the air.
        meets_air: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub vessel: String,
    pub body: String,
    pub is: Where,
}

const HOME: &str = "Kerbin";
const MUN: &str = "Mun";

impl Found {
    /// The phases a mission can go on with from here.
    pub fn begins(&self) -> &'static [Phase] {
        match (self.body.as_str(), self.is) {
            (HOME, Where::Standing) => &[Phase::Ascent],
            (MUN, Where::Standing) => &[Phase::Stay, Phase::Return],
            // A path past the Mun may well come back into the air: the Mun
            // is first.
            (HOME | MUN, Where::Flying { meets_mun: true, .. }) => &[Phase::Capture],
            (HOME | MUN, Where::Flying { meets_air: true, .. }) => &[Phase::Home],
            (HOME, Where::Flying { apoapsis, .. }) if apoapsis.is_finite() => &[Phase::Transfer],
            (MUN, Where::Flying { periapsis, apoapsis, .. }) if apoapsis.is_finite() && periapsis > 0.0 => &[Phase::Landing],
            _ => &[],
        }
    }

    /// Whether `phase` can begin here; if not, why, for a person.
    pub fn fits(&self, phase: Phase) -> Result<(), String> {
        let begins = self.begins();
        if begins.contains(&phase) {
            return Ok(());
        }
        let could = match begins {
            [] => "no phase of the mission begins there".to_string(),
            some => format!("that is where the {} begins", some.iter().map(|p| p.name()).collect::<Vec<_>>().join(" or the ")),
        };
        Err(format!("the {} cannot begin here: it needs a vessel {}, and {self}; {could}", phase.name(), phase.wants()))
    }
}

impl std::fmt::Display for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is ", self.vessel)?;
        match self.is {
            Where::Standing => write!(f, "standing on {}", self.body),
            Where::Flying { periapsis, apoapsis, meets_mun, meets_air } => {
                if apoapsis.is_finite() {
                    write!(f, "in an orbit of {} from {:.1} to {:.1} km up", self.body, periapsis / 1e3, apoapsis / 1e3)?;
                } else {
                    write!(f, "on a path away from {} whose lowest point is {:.1} km up", self.body, periapsis / 1e3)?;
                }
                match (meets_mun, meets_air) {
                    (true, _) => write!(f, ", which meets the Mun"),
                    (_, true) => write!(f, ", which comes down into Kerbin's air"),
                    _ => Ok(()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::ValueEnum;

    fn found(body: &str, is: Where) -> Found {
        Found { vessel: "Mun Rocket".into(), body: body.into(), is }
    }

    fn flying(periapsis: f64, apoapsis: f64, meets_mun: bool, meets_air: bool) -> Where {
        Where::Flying { periapsis, apoapsis, meets_mun, meets_air }
    }

    /// Where each phase ends is where the next begins, and no other does.
    #[test]
    fn a_mission_passes_through_each_phase_in_turn() {
        let away = f64::INFINITY;
        let way = [
            (found("Kerbin", Where::Standing), vec![Phase::Ascent]),
            (found("Kerbin", flying(99e3, 101e3, false, false)), vec![Phase::Transfer]),
            (found("Kerbin", flying(100e3, 11_500e3, true, false)), vec![Phase::Capture]),
            (found("Mun", flying(30e3, away, true, false)), vec![Phase::Capture]),
            (found("Mun", flying(15e3, 16e3, false, false)), vec![Phase::Landing]),
            (found("Mun", Where::Standing), vec![Phase::Stay, Phase::Return]),
            (found("Mun", flying(10e3, away, false, true)), vec![Phase::Home]),
            (found("Kerbin", flying(35e3, 11_500e3, false, true)), vec![Phase::Home]),
        ];
        for (f, can) in way {
            for phase in Phase::value_variants() {
                assert_eq!(f.fits(*phase).is_ok(), can.contains(phase), "{f}: {phase:?}");
            }
        }
    }

    #[test]
    fn a_free_return_meets_the_mun_first() {
        assert_eq!(found("Kerbin", flying(100e3, 11_500e3, true, true)).begins(), [Phase::Capture]);
    }

    #[test]
    fn a_save_of_another_phase_is_refused_by_name() {
        let why = found("Kerbin", flying(99e3, 101e3, false, false)).fits(Phase::Landing).unwrap_err();
        for said in ["the landing cannot begin", "in an orbit of the Mun", "Mun Rocket", "in an orbit of Kerbin from 99.0 to 101.0 km", "the transfer begins"] {
            assert!(why.contains(said), "{said:?} is not in: {why}");
        }
        let why = found("Duna", Where::Standing).fits(Phase::Ascent).unwrap_err();
        assert!(why.contains("standing on Duna") && why.contains("no phase"), "{why}");
    }
}
