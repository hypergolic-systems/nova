//! The rules of heat that are arithmetic (specs/design/thermal.md): what
//! sunlight costs a radiator, what a radiator is rated at in the air about
//! it, and the one attitude a vessel's panels and radiators are rated at
//! together (power.md POW-11). Pure functions of the vessel; what is handed
//! to the solver from them is `resources.rs`'s.

use std::collections::BTreeMap;

use nova_sim::Ephemeris;

use crate::catalog::{AttachNode, CoolantDef, PartDef, Placement, RadiatorDef};
use crate::trajectory;
use crate::world::{quat_rotate, quat_unit, Deploy, Level, Part, PartId, Tank, Vessel};

/// Which of a radiator's sides sunlight can fall on (THERM-2).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Faces {
    /// A flat panel, rejecting from its outward face.
    #[default]
    One,
    /// A fin with two broad faces, one of which the sun can reach.
    Two,
    /// A folding radiator, which turns edge-on to the sun.
    EdgeOn,
}

/// The share of sunlight a radiator's surface takes in, and the share of a
/// black body's heat it gives off.
const ABSORPTIVITY: f64 = 0.10;
const EMISSIVITY: f64 = 0.9;
/// The coolant's temperature, K.
const COOLANT_K: f64 = 290.0;
/// Sunlight at Kerbin's mean distance from the Sun, W/m².
const SUNLIGHT_W_M2: f64 = 1361.0;
/// The Stefan-Boltzmann constant, W/m²·K⁴.
const STEFAN_BOLTZMANN: f64 = 5.670_374_419e-8;
/// Sunlight taken in by a face square to it at Kerbin's distance, against
/// what the face radiates: about 0.377.
const SUN_LOSS: f64 =
    ABSORPTIVITY * SUNLIGHT_W_M2 / (EMISSIVITY * STEFAN_BOLTZMANN * COOLANT_K * COOLANT_K * COOLANT_K * COOLANT_K);

/// Samples of the sun's direction over the sphere in [`layout`] (the old
/// `SolarOptimizer.SampleCount`).
const SUN_SAMPLES: usize = 200;

/// Ambient pressure is handed over in twentieths of an atmosphere
/// (THERM-2).
const PRESSURE_STEPS_PER_ATM: f64 = 20.0;

/// A surface node this near the middle of its part's box, m, does not say
/// on which side of the part it attaches.
const NODE_SIDE_M: f64 = 1e-4;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// What sunlight costs a radiator, as a share of its vacuum rating, 0 to 1
/// (THERM-2): `normal` is its face's direction and `sun` the sun's, both
/// unit vectors in the same axes, and `s` the strength of sunlight against
/// Kerbin's. A fin radiates from two faces and is lit on one, so the same
/// sunlight is half the share of its rating.
pub fn sun_loss(faces: Faces, normal: [f64; 3], sun: [f64; 3], s: f64) -> f64 {
    let lit = match faces {
        Faces::One => dot(normal, sun).max(0.0),
        Faces::Two => 0.5 * dot(normal, sun).abs(),
        Faces::EdgeOn => 0.0,
    };
    (SUN_LOSS * s * lit).clamp(0.0, 1.0)
}

/// What a radiator, or an RTG by itself, can reject, watts (THERM-2,
/// THERM-4): between its vacuum figure, of which sunlight leaves `share`,
/// and its figure at one atmosphere, by ambient pressure. At one atmosphere
/// its own figure stands whatever the sun does.
pub fn rating_w(vacuum_w: f64, atm_w: f64, share: f64, ambient_atm: f64) -> f64 {
    if ambient_atm >= 1.0 {
        return atm_w.max(0.0);
    }
    let vacuum = vacuum_w * share;
    (vacuum + (atm_w - vacuum) * ambient_atm.max(0.0)).max(0.0)
}

/// What a radiator that is out can reject, watts, in sunlight that leaves
/// it `share` of its vacuum figure, and in shadow, where sunlight costs
/// nothing.
pub fn radiator_ratings(r: &RadiatorDef, share: f64, ambient_atm: f64) -> (f64, f64) {
    (rating_w(r.vacuum_w, r.atm_w, share, ambient_atm), rating_w(r.vacuum_w, r.atm_w, 1.0, ambient_atm))
}

/// Which way a radiator faces, in its part's axes: the thinnest axis of the
/// part's box as KSP reports it, for a flat panel pointing away from where
/// the part attaches to a surface. `None` where nothing says (no box, or a
/// flat panel with no surface node to one side of it), and for a folding
/// radiator, which has no way of its own to face.
pub fn facing(faces: Faces, bounds: Option<([f64; 3], [f64; 3])>, surface: Option<&AttachNode>) -> Option<[f64; 3]> {
    let (min, max) = bounds?;
    let across = |i: usize| max[i] - min[i];
    let thin = (1..3).fold(0, |a, i| if across(i) < across(a) { i } else { a });
    let mut normal = [0.0; 3];
    normal[thin] = match faces {
        Faces::EdgeOn => return None,
        Faces::Two => 1.0,
        Faces::One => {
            let outward = 0.5 * (min[thin] + max[thin]) - surface?.position[thin];
            if outward.is_nan() || outward.abs() < NODE_SIDE_M {
                return None;
            }
            outward.signum()
        }
    };
    Some(normal)
}

/// The pressure of the air about `v` at `ut`, atmospheres, as it is handed
/// to the simulation (THERM-2): the nearest twentieth, and one for any
/// more, from the server's own air (architecture D29). A function of where
/// the vessel is and of nothing held before, so that a world that was
/// loaded has what the one that went on has.
pub fn ambient_atm(bodies: &Ephemeris, v: &Vessel, ut: f64) -> f64 {
    let body = v.orbit.map_or(v.kinematics.body, |o| o.body);
    let Some(b) = trajectory::body(bodies, body) else { return 0.0 };
    let Some(air) = b.atmosphere.as_ref() else { return 0.0 };
    // An orbit that stays above the air needs no working out where on it.
    if v.orbit.is_some_and(|o| o.elements.periapsis() > b.radius + air.depth_m) {
        return 0.0;
    }
    let p = v.position_at(bodies, ut).1;
    let atm = air.pressure_atm(dot(p, p).sqrt() - b.radius);
    if atm.is_nan() {
        return 0.0;
    }
    (atm.clamp(0.0, 1.0) * PRESSURE_STEPS_PER_ATM).round() / PRESSURE_STEPS_PER_ATM
}

/// What a vessel's panels and radiators give at its one attitude, in
/// sunlight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shares {
    /// What every panel that is making power gives, as a share of its
    /// rating times the strength of sunlight (POW-11).
    pub solar: f64,
    /// What sunlight leaves each radiator that is out of its vacuum figure.
    pub radiators: BTreeMap<PartId, f64>,
}

impl Shares {
    /// What sunlight leaves `part` of its vacuum figure: all of it for a
    /// radiator that is not out, which rejects nothing in any case.
    pub fn radiator(&self, part: PartId) -> f64 {
        self.radiators.get(&part).copied().unwrap_or(1.0)
    }
}

/// A panel that is making power: its face or axis in the vessel's axes, its
/// rating, and whether it tracks.
#[derive(Clone, Debug, PartialEq)]
struct Panel {
    axis: [f64; 3],
    watts: f64,
    tracking: bool,
}

/// A radiator that is out: its face in the vessel's axes, `None` where
/// sunlight costs it nothing at any attitude, and its vacuum figure.
#[derive(Clone, Debug, PartialEq)]
struct Radiator {
    part: PartId,
    faces: Faces,
    normal: Option<[f64; 3]>,
    watts: f64,
}

/// How a vessel's panels that are making power and radiators that are out
/// are mounted: all that [`layout`] depends on besides the strength of
/// sunlight, so that the shares worked out from an equal one still stand.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mounting {
    /// `None` until KSP has said which way every such panel faces (POW-40).
    panels: Option<Vec<Panel>>,
    radiators: Vec<Radiator>,
}

/// A part as [`Mounting`] looks at it.
struct Mounted<'a> {
    id: PartId,
    def: &'a PartDef,
    placement: &'a Placement,
    /// A panel: it is making power. A radiator: it is out.
    making: bool,
    out: bool,
}

impl Mounting {
    /// A vessel's, as it is now.
    pub fn of(v: &Vessel) -> Mounting {
        Mounting::from(v.parts.iter().filter_map(|p| {
            let making = p.deploy.as_ref().is_none_or(Deploy::generating);
            Some(Mounted { id: p.id, def: p.def()?, placement: &p.placement, making, out: p.radiator_out() })
        }))
    }

    /// A craft's in the editor, with everything that unfolds out (THERM-9).
    pub fn designed<'a>(parts: impl Iterator<Item = (PartId, &'a PartDef, &'a Placement)>) -> Mounting {
        Mounting::from(parts.map(|(id, def, placement)| Mounted { id, def, placement, making: true, out: true }))
    }

    fn from<'a>(parts: impl Iterator<Item = Mounted<'a>>) -> Mounting {
        let mut panels = Some(Vec::new());
        let mut radiators = Vec::new();
        for Mounted { id, def, placement, making, out } in parts {
            if let Some(solar) = def.solar.as_ref().filter(|s| making && s.watts > 0.0) {
                match solar.axis {
                    Some(axis) => {
                        if let Some(known) = panels.as_mut() {
                            known.push(Panel { axis: turned(placement, axis), watts: solar.watts, tracking: solar.tracking });
                        }
                    }
                    None => panels = None,
                }
            }
            if let Some(r) = def.radiator.as_ref().filter(|r| out && r.vacuum_w > 0.0) {
                let normal = r.normal.filter(|_| r.faces != Faces::EdgeOn).map(|n| turned(placement, n));
                radiators.push(Radiator { part: id, faces: r.faces, normal, watts: r.vacuum_w });
            }
        }
        Mounting { panels, radiators }
    }

    /// The shares at the attitude that is best for all of them together, in
    /// sunlight of strength `s` ([`layout`]).
    pub fn shares(&self, s: f64) -> Shares {
        let rated: f64 = self.panels.iter().flatten().map(|p| p.watts).sum();
        // Only a radiator the sun can cost something has a say.
        let choosy = self.radiators.iter().any(|r| r.normal.is_some());
        let cooling: f64 = self.radiators.iter().map(|r| r.watts).sum();
        let losses = |sun: [f64; 3]| self.radiators.iter().map(move |r| r.normal.map_or(0.0, |n| sun_loss(r.faces, n, sun, s)));

        let mut best: Option<((f64, f64), f64, [f64; 3])> = None;
        if rated > 0.0 || choosy {
            let golden = std::f64::consts::PI * (3.0 - 5.0f64.sqrt());
            for i in 0..SUN_SAMPLES {
                let y = 1.0 - (2.0 * i as f64 + 1.0) / SUN_SAMPLES as f64;
                let r = (1.0 - y * y).sqrt();
                let theta = golden * i as f64;
                let sun = [theta.cos() * r, y, theta.sin() * r];
                let solar = if rated > 0.0 { self.given(sun) / rated } else { 1.0 };
                let kept = if choosy {
                    self.radiators.iter().zip(losses(sun)).map(|(r, loss)| r.watts * (1.0 - loss)).sum::<f64>() / cooling
                } else {
                    1.0
                };
                // The greatest product, the first direction on a tie. Where
                // none leaves both anything (radiators drowned in sunlight
                // close to the Sun) the panels' own best is taken.
                let product = solar * kept;
                let rank = (product, if product > 0.0 { 0.0 } else { solar });
                if best.is_none_or(|(b, ..)| rank > b) {
                    best = Some((rank, solar, sun));
                }
            }
        }
        let solar = match (&self.panels, best) {
            (None, _) => 1.0,
            (Some(_), Some((_, solar, _))) if rated > 0.0 => solar.clamp(0.0, 1.0),
            _ => 0.0,
        };
        let radiators = match best {
            Some((.., sun)) => self.radiators.iter().zip(losses(sun)).map(|(r, loss)| (r.part, 1.0 - loss)).collect(),
            None => self.radiators.iter().map(|r| (r.part, 1.0)).collect(),
        };
        Shares { solar, radiators }
    }

    /// What the panels give together with the sun in direction `sun`, watts
    /// at Kerbin's sunlight.
    fn given(&self, sun: [f64; 3]) -> f64 {
        let mut total = 0.0;
        for Panel { axis, watts, tracking } in self.panels.iter().flatten() {
            let dot = dot(sun, *axis);
            if *tracking {
                let perp = 1.0 - dot * dot;
                if perp > 0.0 {
                    total += watts * perp.sqrt();
                }
            } else if dot > 0.0 {
                total += watts * dot;
            }
        }
        total
    }
}

/// A direction in a part's axes in its vessel's, by the part's rest pose.
fn turned(placement: &Placement, axis: [f64; 3]) -> [f64; 3] {
    let rot = placement.org_rot.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |q| [q.x as f64, q.y as f64, q.z as f64, q.w as f64]);
    quat_rotate(quat_unit(rot), axis)
}

/// What a vessel's panels and radiators give in sunlight of strength `s`,
/// with the vessel held at the one attitude that is best for its layout
/// (POW-11, THERM-2), whether or not it is in sunlight now.
///
/// Of the panels that are making power, a fixed one gives its rating times
/// the cosine of the sun's angle to its face, a tracking one its rating
/// times the sine of the sun's angle to its axis; of the radiators that are
/// out, each loses [`sun_loss`]. The attitude is the one of 200 directions
/// of the sun, spread evenly over the sphere (a Fibonacci spiral, the old
/// design's `SolarOptimizer.ComputeOptimalRate`), with the greatest product
/// of what the panels give and what the radiators reject, each against
/// their ratings. With no such panels, or no radiator sunlight can cost
/// anything, that factor is 1. Every panel is given the same share.
///
/// A panel's face or axis is KSP's ([`crate::catalog::SolarDef::axis`]),
/// and a radiator's [`facing`], turned into the vessel's axes by the part's
/// rest pose. Until KSP has said where every such panel faces the panels'
/// layout is not known: each gives its full rating (POW-40) and has no say
/// in the attitude.
pub fn layout(v: &Vessel, s: f64) -> Shares {
    Mounting::of(v).shares(s)
}

/// A vessel's coolant: all that is in its tanks together, at one
/// temperature (THERM-7).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Coolant {
    /// What the tanks held when the capacity was last worked out.
    pub litres: f64,
    /// The heat that takes it from cold to warm, J.
    pub capacity_j: f64,
    /// The cold left, J: the room it has for heat. All of the capacity when
    /// it is cold, nothing when it is all warm.
    pub cold: Level,
}

impl Coolant {
    /// `litres` of coolant with `cold` left in it; `None` for no coolant,
    /// or an amount whose capacity is no number.
    pub fn of(litres: f64, def: &CoolantDef, cold: impl FnOnce(f64) -> Level) -> Option<Coolant> {
        let capacity_j = litres * def.held_j_per_l;
        (capacity_j > 0.0 && capacity_j.is_finite()).then(|| Coolant { litres, capacity_j, cold: cold(capacity_j) })
    }

    /// The coolant of a craft launched at `ut`: cold.
    pub fn launched(parts: &[Part], ut: f64) -> Option<Coolant> {
        Coolant::of(coolant_litres(parts, ut), &coolant_def(parts)?, |capacity| Level::constant(ut, capacity))
    }

    /// The coolant in the tanks of `parts` at `ut`, all warm: of a vessel
    /// that has lost count of how warm it was, so that no cooling is given
    /// away.
    pub fn warm(parts: &[Part], ut: f64) -> Option<Coolant> {
        Coolant::of(coolant_litres(parts, ut), &coolant_def(parts)?, |_| Level::constant(ut, 0.0))
    }

    /// The coolant of `parts`, all of its vessel or a piece of it, at `ut`:
    /// what their own tanks hold then, as warm as it is. Where that is what
    /// the capacity was worked out from it stays as it was, on the segment
    /// it was on. `None` where they hold none.
    pub fn piece(&self, parts: &[Part], ut: f64) -> Option<Coolant> {
        let litres = coolant_litres(parts, ut);
        if litres == self.litres {
            return Some(*self);
        }
        let left = self.cold.at(ut, self.capacity_j) / self.capacity_j;
        Coolant::of(litres, &coolant_def(parts)?, |capacity| Level::constant(ut, left * capacity))
    }
}

/// How warm the coolant is at `ut`: 0 cold, 1 all warm (THERM-7).
pub fn warm_share(c: &Coolant, ut: f64) -> f64 {
    1.0 - c.cold.at(ut, c.capacity_j) / c.capacity_j
}

/// The coolant in the tanks of `parts` at `ut`, litres.
pub fn coolant_litres(parts: &[Part], ut: f64) -> f64 {
    coolant_tanks(parts).map(|(_, t)| t.level.at(ut, t.capacity)).sum()
}

/// What a litre of the coolant in `parts` does with heat; `None` if they
/// have no tank of it. Only one resource is coolant, so any tank says.
pub fn coolant_def(parts: &[Part]) -> Option<CoolantDef> {
    coolant_tanks(parts).find_map(|(_, t)| t.coolant)
}

/// The tanks of coolant, with their parts.
pub fn coolant_tanks(parts: &[Part]) -> impl Iterator<Item = (PartId, &Tank)> {
    parts.iter().flat_map(|p| p.tanks.iter().map(|t| (p.id, t))).filter(|(_, t)| t.coolant.is_some())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::catalog::{CraftPart, NodeKind};
    use crate::power_tests::{about_y, edit, launch, part, shipped};

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const MINUS_X: [f64; 3] = [-1.0, 0.0, 0.0];

    #[track_caller]
    fn near(a: f64, b: f64, by: f64) {
        assert!((a - b).abs() <= by, "{a}, not {b} (within {by})");
    }

    #[test]
    fn therm_2_sunlight_costs_a_face_by_its_angle_and_a_radiator_edge_on_nothing() {
        near(sun_loss(Faces::One, X, X, 1.0), 0.377, 5e-4);
        assert_eq!(sun_loss(Faces::One, X, MINUS_X, 1.0), 0.0, "the sun behind it");
        assert_eq!(sun_loss(Faces::One, X, X, 6.7), 1.0, "never more than all of it");
        near(sun_loss(Faces::Two, X, X, 1.0), 0.1885, 5e-4);
        near(sun_loss(Faces::Two, X, MINUS_X, 1.0), 0.1885, 5e-4);
        for sun in [X, MINUS_X, [0.0, 1.0, 0.0]] {
            assert_eq!(sun_loss(Faces::EdgeOn, X, sun, 100.0), 0.0);
        }
        // At 60° half of what it is face on.
        near(sun_loss(Faces::One, X, [0.5, 0.75f64.sqrt(), 0.0], 1.0), 0.377 / 2.0, 5e-4);
    }

    #[test]
    fn therm_2_a_rating_goes_from_its_vacuum_figure_to_its_figure_at_one_atmosphere() {
        assert_eq!(rating_w(1500.0, 2100.0, 1.0, 0.0), 1500.0);
        assert_eq!(rating_w(1500.0, 2100.0, 1.0, 0.5), 1800.0);
        assert_eq!(rating_w(1500.0, 2100.0, 1.0, 1.0), 2100.0);
        // Sunlight costs the vacuum figure alone.
        assert_eq!(rating_w(1000.0, 1000.0, 0.62, 0.0), 620.0);
        assert_eq!(rating_w(1000.0, 1000.0, 0.62, 1.0), 1000.0);
        for k in 0..=20 {
            assert_eq!(rating_w(1000.0, 1000.0, 1.0, k as f64 / 20.0), 1000.0, "the same figure in any air");
        }
    }

    fn surface_node(position: [f64; 3]) -> AttachNode {
        AttachNode { id: "srfAttach".into(), kind: NodeKind::Surface, position, orientation: [0.0, 0.0, -1.0], size: 1 }
    }

    #[test]
    fn therm_2_a_radiator_faces_along_the_thinnest_side_of_its_box_away_from_where_it_attaches() {
        let node = surface_node([0.0; 3]);
        let thin_z = Some(([-0.5, -1.0, 0.0], [0.5, 1.0, 0.1]));
        assert_eq!(facing(Faces::One, thin_z, Some(&node)), Some([0.0, 0.0, 1.0]));
        let behind = Some(([-0.5, -1.0, -0.1], [0.5, 1.0, 0.0]));
        assert_eq!(facing(Faces::One, behind, Some(&node)), Some([0.0, 0.0, -1.0]));
        let thin_x = Some(([-0.02, -1.0, 0.0], [0.02, 1.0, 0.4]));
        assert_eq!(facing(Faces::Two, thin_x, Some(&node)).map(|n| n.map(f64::abs)), Some(X), "a fin's broad side");
        // Where nothing says which way it faces, or it has none.
        assert_eq!(facing(Faces::One, None, Some(&node)), None);
        assert_eq!(facing(Faces::One, thin_z, None), None);
        assert_eq!(facing(Faces::One, thin_x, Some(&node)), None, "attached at its middle");
        assert_eq!(facing(Faces::EdgeOn, thin_z, Some(&node)), None);
    }

    /// The panels' share as it was before radiators had a say, kept to
    /// compare with.
    fn panels_alone(v: &Vessel) -> f64 {
        let mut panels: Vec<([f64; 3], f64, bool)> = Vec::new();
        let mut rated = 0.0;
        for p in &v.parts {
            let Some(solar) = p.def().and_then(|d| d.solar.as_ref()) else { continue };
            if !p.deploy.as_ref().is_none_or(Deploy::generating) || !(solar.watts > 0.0) {
                continue;
            }
            let Some(axis) = solar.axis else { return 1.0 };
            let rot = p.placement.org_rot.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |q| [q.x as f64, q.y as f64, q.z as f64, q.w as f64]);
            panels.push((quat_rotate(quat_unit(rot), axis), solar.watts, solar.tracking));
            rated += solar.watts;
        }
        if !(rated > 0.0) {
            return 0.0;
        }
        let golden = std::f64::consts::PI * (3.0 - 5.0f64.sqrt());
        let mut best = 0.0f64;
        for i in 0..200 {
            let y = 1.0 - (2.0 * i as f64 + 1.0) / 200.0;
            let r = (1.0 - y * y).sqrt();
            let theta = golden * i as f64;
            let d = [theta.cos() * r, y, theta.sin() * r];
            let mut total = 0.0;
            for (axis, watts, tracking) in &panels {
                let dot = d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2];
                if *tracking {
                    let perp = 1.0 - dot * dot;
                    if perp > 0.0 {
                        total += watts * perp.sqrt();
                    }
                } else if dot > 0.0 {
                    total += watts * dot;
                }
            }
            best = best.max(total);
        }
        (best / rated).clamp(0.0, 1.0)
    }

    /// A vessel of an OKTO and these parts, each turned `degrees` about the
    /// stack: every fixed panel and radiator's face is its part's +X, a
    /// tracking panel's axis +Y, and everything that unfolds is out.
    fn vessel(craft: &[(&str, f64)]) -> Vessel {
        let mut c = shipped();
        assert!(c.set_solar_geometry("solarPanels5", X, 0.0));
        assert!(c.set_solar_geometry("solarPanels1", [0.0, 1.0, 0.0], 0.0));
        let mut all = vec![part("probeCoreOcto.v2", None)];
        all.extend(craft.iter().map(|(name, degrees)| CraftPart { placement: about_y(*degrees), ..part(name, Some(0)) }));
        let (mut w, v) = launch(&c, all, true);
        edit(&mut w, v, |v| {
            for p in &mut v.parts {
                if p.deploy.is_some() {
                    p.deploy = Some(Deploy::extended(0.0));
                }
                let mut def = p.def().unwrap().clone();
                if let Some(r) = def.radiator.as_mut().filter(|r| r.deploy.is_none()) {
                    r.normal = Some(X);
                    p.def = Some(Arc::new(def));
                }
            }
        });
        w.vessels[&v].clone()
    }

    fn radiator(v: &Vessel, name: &str) -> PartId {
        v.parts.iter().find(|p| p.name == name).unwrap().id
    }

    #[test]
    fn pow_11_no_fixed_radiator_changes_nothing() {
        let layouts: [&[(&str, f64)]; 5] = [
            &[],
            &[("solarPanels5", 0.0)],
            &[("solarPanels5", 0.0), ("solarPanels5", 90.0), ("solarPanels5", 180.0), ("solarPanels5", 270.0)],
            &[("solarPanels5", 17.0), ("solarPanels5", 141.0), ("solarPanels1", 33.0)],
            &[("solarPanels1", 0.0)],
        ];
        for panels in layouts {
            for folding in [&[][..], &[("foldingRadSmall", 25.0)], &[("foldingRadSmall", 25.0), ("foldingRadLarge", 90.0)]] {
                let v = vessel(&[panels, folding].concat());
                for s in [0.2, 1.0, 7.0] {
                    let shares = layout(&v, s);
                    assert_eq!(shares.solar.to_bits(), panels_alone(&v).to_bits(), "{panels:?} with {folding:?} at {s}");
                    assert_eq!(shares.radiators.len(), folding.len());
                    assert!(shares.radiators.values().all(|x| *x == 1.0), "edge-on: {shares:?}");
                }
            }
        }
    }

    #[test]
    fn pow_11_a_panel_and_a_radiator_on_one_face_share_the_sun() {
        let v = vessel(&[("solarPanels5", 0.0), ("radPanelLg", 0.0)]);
        let r = radiator(&v, "radPanelLg");
        let kerbin = layout(&v, 1.0);
        assert!(kerbin.solar > 0.99, "{kerbin:?}");
        near(kerbin.radiator(r), 0.62, 0.01);
        // At Moho the vessel turns away: 78° from the sun.
        let moho = layout(&v, 6.7);
        near(moho.solar, 0.20, 0.03);
        near(moho.radiator(r), 0.50, 0.05);
    }

    #[test]
    fn pow_11_a_panel_and_a_radiator_at_right_angles_both_give_all_they_have() {
        for name in ["radPanelLg", "radPanelEdge"] {
            let v = vessel(&[("solarPanels5", 0.0), (name, 90.0)]);
            let shares = layout(&v, 6.7);
            assert!(shares.solar > 0.95 && shares.radiator(radiator(&v, name)) > 0.95, "{name}: {shares:?}");
        }
    }

    #[test]
    fn pow_11_with_no_panels_a_radiator_turns_from_the_sun_and_with_none_known_it_does_too() {
        let v = vessel(&[("radPanelLg", 40.0)]);
        let shares = layout(&v, 6.7);
        assert_eq!((shares.solar, shares.radiator(radiator(&v, "radPanelLg"))), (0.0, 1.0));
        // POW-40: a panel whose face is not known gives its rating, and
        // has no say.
        let mut v = vessel(&[("solarPanels5", 0.0), ("radPanelLg", 0.0)]);
        let panel = v.parts.iter_mut().find(|p| p.name == "solarPanels5").unwrap();
        let mut def = panel.def().unwrap().clone();
        def.solar.as_mut().unwrap().axis = None;
        panel.def = Some(Arc::new(def));
        let shares = layout(&v, 6.7);
        assert_eq!((shares.solar, shares.radiator(radiator(&v, "radPanelLg"))), (1.0, 1.0));
    }

    #[test]
    fn therm_2_a_radiator_with_no_reported_box_loses_nothing_to_the_sun() {
        let mut v = vessel(&[("solarPanels5", 0.0), ("radPanelLg", 0.0)]);
        let alone = panels_alone(&v);
        let r = v.parts.iter_mut().find(|p| p.name == "radPanelLg").unwrap();
        let mut def = r.def().unwrap().clone();
        def.radiator.as_mut().unwrap().normal = None;
        r.def = Some(Arc::new(def));
        let shares = layout(&v, 6.7);
        assert_eq!((shares.solar, shares.radiator(radiator(&v, "radPanelLg"))), (alone, 1.0));
    }

    #[test]
    fn pow_11_an_attitude_is_found_wherever_the_vessel_is() {
        // A panel among fins the sun can reach from every side, from far
        // out to the Sun's surface.
        let v = vessel(&[("solarPanels5", 0.0), ("radPanelEdge", 0.0), ("radPanelEdge", 45.0), ("radPanelEdge", 90.0), ("radPanelLg", 0.0)]);
        for s in [1.0e-6, 0.2, 1.0, 6.7, 100.0, 1.0e4] {
            let shares = layout(&v, s);
            assert!(shares.solar > 0.0 && shares.solar <= 1.0, "at {s}: {shares:?}");
            assert!(shares.radiators.len() == 4 && shares.radiators.values().all(|x| (0.0..=1.0).contains(x)), "at {s}: {shares:?}");
        }
    }
}
