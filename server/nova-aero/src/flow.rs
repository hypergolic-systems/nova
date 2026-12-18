//! The air's laws that do not depend on a vessel: viscosity and skin friction
//! (AERO-6), and the smooth step the angle laws blend with.

/// Sutherland's reference viscosity of air, Pa·s, at [`SUTHERLAND_T0_K`].
pub const SUTHERLAND_MU0_PA_S: f64 = 1.716e-5;
/// Sutherland's reference temperature, K.
pub const SUTHERLAND_T0_K: f64 = 273.15;
/// Sutherland's constant for air, K.
pub const SUTHERLAND_S_K: f64 = 110.4;

/// The Reynolds number at which the boundary layer is taken as turbulent.
pub const TRANSITION_REYNOLDS: f64 = 5.0e5;
/// The skin friction of fully rarefied flow, which FAR's blend tends to
/// before roughness.
pub const RAREFIED_SKIN_FRICTION: f64 = 0.075;
/// FAR's factor on every skin-friction coefficient for surface roughness.
pub const ROUGHNESS: f64 = 1.08;
/// The boundary layer's temperature recovery factor in Eckert's reference
/// temperature, FAR's.
pub const RECOVERY_FACTOR: f64 = 0.843;

/// The dynamic viscosity of air at `temperature_k` (Sutherland's law); 0 for
/// a temperature that is not above absolute zero.
pub fn viscosity_pa_s(temperature_k: f64) -> f64 {
    if temperature_k.is_nan() || temperature_k <= 0.0 {
        return 0.0;
    }
    let t = temperature_k;
    SUTHERLAND_MU0_PA_S
        * (t / SUTHERLAND_T0_K).powf(1.5)
        * ((SUTHERLAND_T0_K + SUTHERLAND_S_K) / (t + SUTHERLAND_S_K))
}

/// The mean skin-friction coefficient of a surface at `reynolds` (on its
/// length) and `mach`, FAR's (AERO-6; study §3.2, §5.D.1;
/// `FARAeroUtil.cs` 702–724): Blasius's laminar `1.328/√Re` below
/// [`TRANSITION_REYNOLDS`]; above it the turbulent `0.074·Re^-0.2` less the
/// laminar run before transition, `(5×10⁵/Re)·(0.074·(5×10⁵)^-0.2 −
/// 1.328/√(5×10⁵))`, which meets the laminar value at the transition. Where
/// `M/Re > 0.01` the flow is rarefied and the coefficient is blended toward
/// [`RAREFIED_SKIN_FRICTION`] by `(M/Re − 0.01)/(0.99 + M/Re)`. All of it
/// times [`ROUGHNESS`], after the blend as in FAR, so the rarefied limit is
/// `0.075·1.08`. Re is floored at 1.
///
/// FAR blends only in its laminar branch; here the blend applies on both
/// sides of the transition, so the coefficient has no jump there at any
/// Mach (the two differ only above Mach 5000, where FAR jumps).
pub fn skin_friction(reynolds: f64, mach: f64) -> f64 {
    let re = if reynolds >= 1.0 {
        reynolds.min(f64::MAX)
    } else {
        1.0
    };
    let laminar = |re: f64| 1.328 / re.sqrt();
    let mut cf = if re < TRANSITION_REYNOLDS {
        laminar(re)
    } else {
        let turbulent = |re: f64| 0.074 * re.powf(-0.2);
        turbulent(re)
            - (TRANSITION_REYNOLDS / re)
                * (turbulent(TRANSITION_REYNOLDS) - laminar(TRANSITION_REYNOLDS))
    };
    let rarefied = mach / re;
    if rarefied > 0.01 {
        let rarefied = rarefied.min(f64::MAX);
        cf += (RAREFIED_SKIN_FRICTION - cf) * (rarefied - 0.01) / (0.99 + rarefied);
    }
    cf * ROUGHNESS
}

/// Eckert's reference temperature, as FAR takes it for the Reynolds
/// number's viscosity (AERO-6; study §5.D.1, `FARAeroUtil.cs` 652–683):
/// `T·(1 + 0.58·r·(γ − 1)/2·M² + 0.032·M²)` with the recovery factor
/// `r = 0.843`.
pub fn reference_temperature_k(temperature_k: f64, mach: f64, adiabatic_index: f64) -> f64 {
    let m2 = mach * mach;
    temperature_k * (1.0 + 0.58 * RECOVERY_FACTOR * (adiabatic_index - 1.0) / 2.0 * m2 + 0.032 * m2)
}

/// The air's ratio of specific heats, for what is built before a flight
/// knows its air (the stagnation pressure's bound, [`crate::sections`]).
pub const ADIABATIC_INDEX_AIR: f64 = 1.4;

/// The stagnation pressure coefficient `(p₀ − p)/q` at `mach`: isentropic
/// below Mach 1, `((1 + (γ−1)/2·M²)^(γ/(γ−1)) − 1)/(γ/2·M²)`, and behind a
/// normal shock above it (Rayleigh's pitot formula), the two meeting at
/// Mach 1. 1 at Mach 0, about 1.28 at Mach 1, 1.66 at Mach 2, rising to
/// `((γ+1)²/4γ)^(γ/(γ−1))·4/(γ+1)` (1.839 for γ = 1.4) hypersonic. The most
/// pressure air brought to rest can put on a face (AERO-7).
pub fn stagnation_pressure_coefficient(mach: f64, adiabatic_index: f64) -> f64 {
    let g = adiabatic_index;
    let e = g / (g - 1.0);
    let m = if mach.is_finite() { mach.abs() } else { 1e6 };
    if m < 1e-4 {
        return 1.0;
    }
    let m2 = m * m;
    let q = g / 2.0 * m2;
    if m <= 1.0 {
        ((1.0 + (g - 1.0) / 2.0 * m2).powf(e) - 1.0) / q
    } else {
        let pitot = ((g + 1.0).powi(2) * m2 / (4.0 * g * m2 - 2.0 * (g - 1.0))).powf(e)
            * (1.0 - g + 2.0 * g * m2)
            / (g + 1.0);
        (pitot - 1.0) / q
    }
}

/// FAR's transonic blend, `s(M)` from Mach 0.8 to 1.4 (audit row 21;
/// study §5.B.3): of a wing's lift, induced drag and aerodynamic centre.
pub const TRANSONIC_FROM: f64 = 0.8;
pub const TRANSONIC_TO: f64 = 1.4;
/// A wing's profile drag is this times its skin friction: two faces and
/// FAR's 1.1 for thickness (study §5.D.1).
pub const PROFILE_SKIN_FACTOR: f64 = 2.2;

/// The cubic smooth step: 0 at and below `x0`, 1 at and above `x1`, with zero
/// slope at both ends. With `x1 ≤ x0` it is a step at `x0`.
pub fn smoothstep(x0: f64, x1: f64, x: f64) -> f64 {
    if x0.is_nan() || x1.is_nan() || x1 <= x0 {
        return if x < x0 { 0.0 } else { 1.0 };
    }
    let t = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(a: f64, b: f64) -> f64 {
        ((a - b) / b).abs()
    }

    /// AERO-6: FAR's skin friction (study §3.2, §5.D.1;
    /// `FARAeroUtil.cs` 702–724): Blasius below the transition Reynolds
    /// number, the turbulent law less the laminar run above it, the rarefied
    /// blend toward 0.075, all times FAR's roughness factor 1.08.
    #[test]
    fn skin_friction_is_far_s() {
        // Re 10⁵, Mach 0: laminar.
        let laminar = 1.328 / 1e5f64.sqrt() * 1.08;
        assert!(rel(skin_friction(1e5, 0.0), laminar) < 1e-15);
        // Re 10⁷, Mach 0: turbulent, less the laminar run up to 5×10⁵.
        let turbulent = (0.074 * 1e7f64.powf(-0.2)
            - (5e5 / 1e7) * (0.074 * 5e5f64.powf(-0.2) - 1.328 / 5e5f64.sqrt()))
            * 1.08;
        assert!(rel(skin_friction(1e7, 0.0), turbulent) < 1e-15);
        // Continuous at the transition.
        let at = skin_friction(TRANSITION_REYNOLDS, 0.0);
        let below = skin_friction(TRANSITION_REYNOLDS * (1.0 - 1e-15), 0.0);
        assert!(rel(below, at) < 1e-12, "{below} vs {at}");
        assert!(rel(at, 1.328 / 5e5f64.sqrt() * 1.08) < 1e-12);
        // Mach does not change it in continuum flow.
        assert_eq!(skin_friction(1e7, 2.0), skin_friction(1e7, 0.0));
        assert_eq!(skin_friction(1e5, 2.0), skin_friction(1e5, 0.0));
        // M/Re = 0.5: the rarefied blend.
        let lam = 1.328 / 10f64.sqrt();
        let blended = (lam + (0.075 - lam) * (0.5 - 0.01) / (0.99 + 0.5)) * 1.08;
        assert!(rel(skin_friction(10.0, 5.0), blended) < 1e-15);
        // It tends to the rarefied limit as M/Re grows.
        assert!(rel(skin_friction(10.0, 1e12), 0.075 * 1.08) < 1e-9);
        // Never above the rarefied limit wherever Blasius is below it (Re
        // above (1.328/0.075)² ≈ 314; below that FAR's laminar law itself
        // is above 0.075, and the blend comes down to it from above).
        for e in 0..=40 {
            let re = 314.0 * 10f64.powf(e as f64 * 0.2);
            for m in [0.0, 0.5, 1.0, 3.0, 10.0, 25.0, 1e3, 1e6] {
                let cf = skin_friction(re, m);
                assert!(cf <= 0.075 * 1.08, "Re {re:e}, Mach {m}: {cf}");
                assert!(cf > 0.0);
            }
        }
        // Re is floored at 1; nothing that is not a number.
        assert_eq!(skin_friction(0.0, 0.0), 1.328 * 1.08);
        assert_eq!(skin_friction(-5.0, 0.0), 1.328 * 1.08);
        assert!(skin_friction(f64::NAN, 0.0).is_finite());
        assert!(skin_friction(1e9, f64::NAN).is_finite());
        assert!(skin_friction(f64::INFINITY, 0.0).is_finite());
    }

    /// AERO-6: the Reynolds number's viscosity is taken at Eckert's
    /// reference temperature, as FAR takes it (study §5.D.1,
    /// `FARAeroUtil.cs` 652–683, recovery factor 0.843).
    #[test]
    fn the_reference_temperature_is_eckert_s() {
        assert_eq!(reference_temperature_k(250.0, 0.0, 1.4), 250.0);
        let want = 250.0 * (1.0 + 0.58 * 0.843 * (1.4 - 1.0) / 2.0 * 4.0 + 0.032 * 4.0);
        assert!(rel(reference_temperature_k(250.0, 2.0, 1.4), want) < 1e-15);
        // Hotter the faster.
        assert!(
            reference_temperature_k(250.0, 5.0, 1.4) > reference_temperature_k(250.0, 2.0, 1.4)
        );
    }

    /// AERO-7: the stagnation pressure coefficient: 1 at rest, isentropic
    /// to Mach 1, the pitot pressure behind a normal shock above it,
    /// continuous at Mach 1, rising to its hypersonic limit.
    #[test]
    fn the_stagnation_pressure_coefficient_is_the_pitot_pressure() {
        let cp = |m: f64| stagnation_pressure_coefficient(m, 1.4);
        assert_eq!(cp(0.0), 1.0);
        assert!(rel(cp(1e-3), 1.0) < 1e-6);
        let at_one = (1.2f64.powf(3.5) - 1.0) / 0.7;
        assert!(rel(cp(1.0), at_one) < 1e-15);
        assert!(rel(cp(1.0 + 1e-9), at_one) < 1e-6);
        // Mach 2: p₀₂/p₁ = (5.76·4/21.6)^3.5 · 10.8/2.4.
        let pitot = (5.76f64 * 4.0 / 21.6).powf(3.5) * 10.8 / 2.4;
        assert!(rel(cp(2.0), (pitot - 1.0) / 2.8) < 1e-12);
        let limit = (2.4f64 * 2.4 / 5.6).powf(3.5) * 4.0 / 2.4;
        assert!(rel(cp(1e4), limit) < 1e-6);
        let knots = [0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 10.0, 25.0];
        for w in knots.windows(2) {
            assert!(cp(w[1]) > cp(w[0]), "Mach {} to {}", w[0], w[1]);
        }
        assert!(cp(f64::NAN).is_finite() && cp(f64::INFINITY).is_finite());
    }

    #[test]
    fn sutherland_matches_the_reference_viscosity() {
        assert_eq!(viscosity_pa_s(273.15), 1.716e-5);
        assert!(rel(viscosity_pa_s(300.0), 1.846e-5) < 0.005);
        assert_eq!(viscosity_pa_s(0.0), 0.0);
        assert_eq!(viscosity_pa_s(f64::NAN), 0.0);
    }

    #[test]
    fn smoothstep_is_flat_at_both_ends() {
        assert_eq!(smoothstep(1.0, 3.0, 0.0), 0.0);
        assert_eq!(smoothstep(1.0, 3.0, 1.0), 0.0);
        assert_eq!(smoothstep(1.0, 3.0, 2.0), 0.5);
        assert_eq!(smoothstep(1.0, 3.0, 3.0), 1.0);
        assert_eq!(smoothstep(1.0, 3.0, 9.0), 1.0);
        let h = 1e-6;
        assert!((smoothstep(1.0, 3.0, 1.0 + h) / h).abs() < 1e-5);
        assert!(((1.0 - smoothstep(1.0, 3.0, 3.0 - h)) / h).abs() < 1e-5);
        assert_eq!(smoothstep(2.0, 2.0, 1.9), 0.0);
        assert_eq!(smoothstep(2.0, 2.0, 2.0), 1.0);
    }
}
