//! The air and the aerodynamic models as the server hands them out
//! (specs/design/aero.md; `specs/architecture.md` D28).
//!
//! Each body's atmosphere is Nova's (`data/Bodies`, [`crate::defs`]); the
//! server sends every table to KSP once ([`atmospheres_to_proto`], the
//! `SetAtmospheres` directive), and KSP evaluates it at each part's
//! altitude with a line-by-line port of `nova_sim::atmosphere`
//! (`plugins/Nova.Client/Aero/Air.cs`, checked against
//! `tests/atmosphere-cases.txt`). [`air`] is the one way the server and the
//! scripted client turn an atmosphere into the evaluator's air.

use nova_aero::eval::Air;
use nova_proto::control as cp;
use nova_sim::{Atmosphere, FloatCurve, FloatCurveKey};

/// The air at an altitude above the body's radius (AERO-2): density, speed
/// of sound and temperature from the atmosphere, and its gas's ratio of
/// specific heats. Every field is 0 with no atmosphere (Decision 5: no
/// force); at or above the top, or at an altitude that is not a number,
/// the atmosphere's own figures are 0 and only the gas's ratio is kept.
pub fn air(atmosphere: Option<&Atmosphere>, altitude_m: f64) -> Air {
    match atmosphere {
        None => Air { density_kg_m3: 0.0, speed_of_sound_m_s: 0.0, temperature_k: 0.0, adiabatic_index: 0.0 },
        Some(a) => Air {
            density_kg_m3: a.density_kg_m3(altitude_m),
            speed_of_sound_m_s: a.speed_of_sound_m_s(altitude_m),
            temperature_k: a.temperature_k(altitude_m),
            adiabatic_index: a.adiabatic_index,
        },
    }
}

fn keys_to_proto(c: &FloatCurve) -> Vec<cp::CurveKey> {
    c.keys
        .iter()
        .map(|k| cp::CurveKey { altitude_m: k.time, value: k.value, in_tangent: k.in_tangent, out_tangent: k.out_tangent })
        .collect()
}

/// Every body's air that has any, by ascending body id: what KSP and every
/// other control client is sent (`SetAtmospheres`).
pub fn atmospheres_to_proto(bodies: &nova_sim::Ephemeris) -> cp::SetAtmospheres {
    let mut out: Vec<cp::BodyAtmosphere> = bodies
        .bodies()
        .iter()
        .filter_map(|b| {
            let a = b.atmosphere.as_ref()?;
            Some(cp::BodyAtmosphere {
                body: b.id.0,
                depth_m: a.depth_m,
                pressure_pa: keys_to_proto(&a.pressure_curve_pa),
                temperature_k: keys_to_proto(&a.temperature_curve_k),
                molar_mass_kg_per_mol: a.molar_mass_kg_per_mol,
                adiabatic_index: a.adiabatic_index,
            })
        })
        .collect();
    out.sort_by_key(|b| b.body);
    cp::SetAtmospheres { bodies: out }
}

/// The most keys a curve from a peer may have.
const MAX_KEYS: usize = 4096;

/// A curve from the protocol, held to the rules the definition reader
/// holds a body file to (`defs.rs`, "Bodies"): at least two keys, the first
/// at altitude 0, altitudes strictly increasing and none above `depth`,
/// every number finite, no value below `min` (nor equal to it if `strict`).
fn curve_from_proto(keys: &[cp::CurveKey], depth: f64, min: f64, strict: bool) -> Option<FloatCurve> {
    if keys.len() < 2 || keys.len() > MAX_KEYS {
        return None;
    }
    let mut previous: Option<f64> = None;
    let mut out = Vec::with_capacity(keys.len());
    for k in keys {
        if ![k.altitude_m, k.value, k.in_tangent, k.out_tangent].iter().all(|x| x.is_finite()) {
            return None;
        }
        if k.value < min || (strict && k.value == min) {
            return None;
        }
        match previous {
            None if k.altitude_m != 0.0 => return None,
            Some(p) if k.altitude_m <= p => return None,
            _ => {}
        }
        if k.altitude_m > depth {
            return None;
        }
        previous = Some(k.altitude_m);
        out.push(FloatCurveKey { time: k.altitude_m, value: k.value, in_tangent: k.in_tangent, out_tangent: k.out_tangent });
    }
    Some(FloatCurve::new(out))
}

/// A body's air as the protocol carries it, or `None` for a table the
/// server's reader would refuse in a body file (the scripted client's
/// guard: what a peer sends is never trusted blindly).
pub fn atmosphere_from_proto(p: &cp::BodyAtmosphere) -> Option<Atmosphere> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(p.depth_m) || !positive(p.molar_mass_kg_per_mol) || !(p.adiabatic_index.is_finite() && p.adiabatic_index > 1.0) {
        return None;
    }
    Some(Atmosphere {
        depth_m: p.depth_m,
        pressure_curve_pa: curve_from_proto(&p.pressure_pa, p.depth_m, 0.0, false)?,
        temperature_curve_k: curve_from_proto(&p.temperature_k, p.depth_m, 0.0, true)?,
        molar_mass_kg_per_mol: p.molar_mass_kg_per_mol,
        adiabatic_index: p.adiabatic_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AERO-2, Decision 5: no atmosphere is no air at all; one gives its
    /// own figures, zero above its top.
    #[test]
    fn the_air_is_the_atmosphere_s_or_none() {
        let none = air(None, 0.0);
        assert_eq!((none.density_kg_m3, none.speed_of_sound_m_s, none.temperature_k, none.adiabatic_index), (0.0, 0.0, 0.0, 0.0));
        let kerbin = nova_sim::fixtures::kerbin_atmosphere();
        let sea = air(Some(&kerbin), 0.0);
        assert_eq!(sea.density_kg_m3, kerbin.density_kg_m3(0.0));
        assert_eq!(sea.speed_of_sound_m_s, kerbin.speed_of_sound_m_s(0.0));
        assert_eq!(sea.temperature_k, kerbin.temperature_k(0.0));
        assert_eq!(sea.adiabatic_index, kerbin.adiabatic_index);
        for alt in [kerbin.depth_m, f64::NAN] {
            let top = air(Some(&kerbin), alt);
            assert_eq!((top.density_kg_m3, top.speed_of_sound_m_s, top.temperature_k), (0.0, 0.0, 0.0));
        }
    }
}
