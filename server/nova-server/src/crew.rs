//! Who goes up in which seat (CREW-2, CREW-14, CREW-15): the seats of a craft
//! about to be launched, the server's pre-fill, the checks of the player's
//! picks and what is worth a warning. Pure functions over a craft and the
//! roster; [`crate::core`] wires them to the Launch dialog and the launch.

use std::collections::BTreeSet;

use crate::catalog::{Catalog, Console, CraftDef};
use crate::world::{self, Fate, Kerbal, PartId, Trait};

/// The seat titles that are a trait's name: a seat with one is pre-filled
/// with a kerbal of that trait, and a kerbal of another trait in it is
/// worth a warning.
const PRESETS: [Trait; 3] = [Trait::Pilot, Trait::Engineer, Trait::Scientist];

/// One seat of a craft about to be launched.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatRow {
    /// The part's index in [`CraftDef::parts`].
    pub index: usize,
    /// The part as the Launch dialog names it ([`crate::catalog::CraftPart::source`]).
    pub source: (u32, PartId),
    pub seat: u32,
    pub part_title: String,
    /// The payload craft's title for a payload's seat; empty for the launcher's.
    pub payload: String,
    /// The seat's title; empty is untitled.
    pub title: String,
    pub console: Option<Console>,
}

/// A kerbal the player put in a seat, named as [`SeatRow::source`] and
/// [`SeatRow::seat`] name it.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatPick {
    pub slot: u32,
    pub part: PartId,
    pub seat: u32,
    pub kerbal: String,
}

impl From<&nova_proto::topics::SeatPick> for SeatPick {
    fn from(p: &nova_proto::topics::SeatPick) -> SeatPick {
        SeatPick { slot: p.slot, part: p.part, seat: p.seat, kerbal: p.kerbal.clone() }
    }
}

impl From<&nova_proto::control::LaunchSeatPick> for SeatPick {
    fn from(p: &nova_proto::control::LaunchSeatPick) -> SeatPick {
        SeatPick { slot: p.slot, part: p.part, seat: p.seat, kerbal: p.kerbal.clone() }
    }
}

/// The trait a seat's title names, if it is a preset, in any case (as
/// "Passenger" is read in any case).
fn preset(title: &str) -> Option<Trait> {
    PRESETS.into_iter().find(|t| t.name().eq_ignore_ascii_case(title))
}

/// `noun` with its indefinite article: "an Engineer", "a Pilot".
fn a_or_an(noun: &str) -> String {
    let vowel = noun.chars().next().is_some_and(|c| "aeiouAEIOU".contains(c));
    format!("{} {noun}", if vowel { "an" } else { "a" })
}

/// Every seat of `craft`: the titled ones first, then the untitled, each
/// in part order and then seat order. `payload_titles[i]` is the title of
/// the payload craft in slot `i`.
pub fn seat_rows(catalog: &Catalog, craft: &CraftDef, payload_titles: &[String]) -> Vec<SeatRow> {
    let mut rows = Vec::new();
    for (index, p) in craft.parts.iter().enumerate() {
        let Some(def) = catalog.part(&p.part) else { continue };
        let titles = p.launch_seat_titles(def);
        let payload = match p.source.0 {
            0 => String::new(),
            slot => payload_titles.get(slot as usize - 1).cloned().unwrap_or_default(),
        };
        for (seat, (s, title)) in def.seats.iter().zip(titles).enumerate() {
            rows.push(SeatRow {
                index,
                source: p.source,
                seat: seat as u32,
                part_title: def.title.clone(),
                payload: payload.clone(),
                title,
                console: s.console,
            });
        }
    }
    // Stable: each group keeps its order.
    rows.sort_by_key(|r| r.title.is_empty());
    rows
}

/// The server's choice of crew (CREW-14): each seat titled with a trait's
/// name gets the first kerbal of that trait in `available`; then each
/// other titled seat any kerbal left, in the same order; untitled seats
/// stay empty. One entry per row.
pub fn prefill(rows: &[SeatRow], available: &[&Kerbal]) -> Vec<Option<String>> {
    let mut seated: Vec<Option<String>> = vec![None; rows.len()];
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        if let Some(t) = preset(&row.title) {
            if let Some(k) = available.iter().find(|k| k.r#trait == t && !taken.contains(k.name.as_str())) {
                taken.insert(&k.name);
                seated[i] = Some(k.name.clone());
            }
        }
    }
    for (i, row) in rows.iter().enumerate() {
        if row.title.is_empty() || preset(&row.title).is_some() {
            continue;
        }
        if let Some(k) = available.iter().find(|k| !taken.contains(k.name.as_str())) {
            taken.insert(&k.name);
            seated[i] = Some(k.name.clone());
        }
    }
    seated
}

/// The player's picks, seat by seat (one entry per row), or the first
/// reason they cannot go up, as the player reads it. A pick of a seat that
/// is not among `rows` is dropped; an empty name leaves its seat empty.
pub fn resolve(rows: &[SeatRow], picks: &[SeatPick], available: &[&Kerbal], roster: &[Kerbal]) -> Result<Vec<Option<String>>, String> {
    let mut seated: Vec<Option<String>> = vec![None; rows.len()];
    for pick in picks {
        let Some(i) = rows.iter().position(|r| r.source == (pick.slot, pick.part) && r.seat == pick.seat) else { continue };
        if pick.kerbal.is_empty() {
            seated[i] = None;
            continue;
        }
        let name = &pick.kerbal;
        let Some(kerbal) = roster.iter().find(|k| &k.name == name) else {
            return Err(format!("there is no kerbal called {name}"));
        };
        if kerbal.fate == Fate::Dead {
            return Err(format!("{name} is dead"));
        }
        if !available.iter().any(|k| &k.name == name) {
            return Err(format!("{name} is not available"));
        }
        if seated.iter().enumerate().any(|(j, s)| j != i && s.as_ref() == Some(name)) {
            return Err(format!("{name} is in two seats"));
        }
        seated[i] = Some(name.clone());
    }
    Ok(seated)
}

/// Who the picks put in each row's seat, unchecked: what the Launch dialog
/// shows while [`resolve`] refuses them.
pub fn placed(rows: &[SeatRow], picks: &[SeatPick]) -> Vec<Option<String>> {
    let mut seated: Vec<Option<String>> = vec![None; rows.len()];
    for pick in picks {
        if let Some(i) = rows.iter().position(|r| r.source == (pick.slot, pick.part) && r.seat == pick.seat) {
            seated[i] = (!pick.kerbal.is_empty()).then(|| pick.kerbal.clone());
        }
    }
    seated
}

/// What is odd about `kerbal` in `row`'s seat (never refusing): a trait
/// that is not the seat's preset title, someone who cannot fly at Flight
/// Controls.
pub fn warnings(row: &SeatRow, kerbal: Option<&Kerbal>) -> Vec<String> {
    let Some(k) = kerbal else { return Vec::new() };
    let mut out = Vec::new();
    if preset(&row.title).is_some_and(|t| t != k.r#trait) {
        out.push(format!("{} is {}, not {}", k.name, a_or_an(k.r#trait.name()), a_or_an(&row.title)));
    }
    if row.console == Some(Console::Flight) && !k.can_fly() {
        out.push(format!("{} cannot fly: this seat is the flight controls", k.name));
    }
    out
}

/// The warning for a craft that, crewed as `seated` (one entry per row),
/// could not be flown at launch: it has seats and something to command it
/// from, but no kerbal who can fly at its Flight Controls and no core
/// ([`crate::world::Vessel::controllable`], with its store full).
pub fn authority_warning(catalog: &Catalog, craft: &CraftDef, seated: &[Option<String>], rows: &[SeatRow], roster: &[Kerbal]) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    // Each part's seats as they would be filled: the vessel's rules, on the craft.
    let defs: Vec<_> = craft.parts.iter().map(|p| catalog.part(&p.part)).collect();
    let mut crews: Vec<Vec<Option<String>>> = defs.iter().map(|d| vec![None; d.map_or(0, |d| d.seats.len())]).collect();
    for (row, name) in rows.iter().zip(seated) {
        if let Some(seat) = crews.get_mut(row.index).and_then(|c| c.get_mut(row.seat as usize)) {
            seat.clone_from(name);
        }
    }
    let parts = || defs.iter().zip(&crews).filter_map(|(d, c)| d.map(|d| (&**d, c.as_slice())));
    let hardware = parts().any(|(d, _)| world::has_command_hardware(d));
    (hardware && !world::controllable(parts(), roster)).then(|| format!("{} has no pilot at its flight controls and no probe core: it cannot be flown", craft.title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::starting_roster;

    fn row(index: usize, seat: u32, title: &str, console: Option<Console>) -> SeatRow {
        SeatRow { index, source: (0, index as PartId + 1), seat, part_title: "Pod".into(), payload: String::new(), title: title.into(), console }
    }

    #[test]
    fn prefill_fills_presets_by_trait_then_other_titles_and_leaves_passengers() {
        let roster = starting_roster();
        let available: Vec<&Kerbal> = roster.iter().collect();
        let rows = [row(0, 0, "Pilot", None), row(0, 1, "Commander", None), row(0, 2, "", None), row(1, 0, "Pilot", None), row(1, 1, "Engineer", None)];
        let got = prefill(&rows, &available);
        let names: Vec<Option<&str>> = got.iter().map(|n| n.as_deref()).collect();
        assert_eq!(names, [Some("Jebediah Kerman"), Some("Bob Kerman"), None, Some("Valentina Kerman"), Some("Bill Kerman")]);
    }

    /// CREW-14: a preset title is read in any case, for the pre-fill and
    /// for the warning; the warning's articles follow their nouns.
    #[test]
    fn presets_are_read_in_any_case_and_warnings_are_grammatical() {
        let roster = starting_roster();
        let available: Vec<&Kerbal> = roster.iter().collect();
        let rows = [row(0, 0, "engineer", None), row(0, 1, "PILOT", None)];
        let names: Vec<Option<String>> = prefill(&rows, &available);
        assert_eq!(names, [Some("Bill Kerman".to_string()), Some("Jebediah Kerman".to_string())], "by trait, whatever the case");
        let k = |name: &str| roster.iter().find(|k| k.name == name).unwrap();
        assert_eq!(warnings(&row(0, 0, "Pilot", None), Some(k("Bill Kerman"))), vec!["Bill Kerman is an Engineer, not a Pilot"]);
        assert_eq!(warnings(&row(0, 0, "engineer", None), Some(k("Jebediah Kerman"))), vec!["Jebediah Kerman is a Pilot, not an engineer"]);
        assert!(warnings(&row(0, 0, "pilot", None), Some(k("Jebediah Kerman"))).is_empty(), "a match in another case is no mismatch");
        assert!(warnings(&row(0, 0, "Commander", None), Some(k("Bill Kerman"))).is_empty(), "not a preset");
    }

    #[test]
    fn resolve_refuses_in_the_order_of_its_rules() {
        let mut roster = starting_roster();
        roster[2].fate = Fate::Dead;
        let available: Vec<&Kerbal> = roster.iter().filter(|k| k.name != "Bill Kerman" && k.fate == Fate::Alive).collect();
        let rows = [row(0, 0, "Pilot", None), row(0, 1, "", None)];
        let pick = |seat: u32, name: &str| SeatPick { slot: 0, part: 1, seat, kerbal: name.into() };
        let r = |picks: &[SeatPick]| resolve(&rows, picks, &available, &roster);
        assert_eq!(r(&[pick(0, "Nobody Kerman")]), Err("there is no kerbal called Nobody Kerman".into()));
        assert_eq!(r(&[pick(0, "Bob Kerman")]), Err("Bob Kerman is dead".into()));
        assert_eq!(r(&[pick(0, "Bill Kerman")]), Err("Bill Kerman is not available".into()));
        assert_eq!(r(&[pick(0, "Jebediah Kerman"), pick(1, "Jebediah Kerman")]), Err("Jebediah Kerman is in two seats".into()));
        // A seat that is not there: dropped.
        assert_eq!(r(&[pick(7, "Jebediah Kerman")]), Ok(vec![None, None]));
    }
}
