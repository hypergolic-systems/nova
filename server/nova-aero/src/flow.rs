//! The air's laws that do not depend on a vessel: viscosity and skin friction
//! (AERO-5), and the smooth step the angle laws blend with.

/// Sutherland's reference viscosity of air, Pa·s, at [`SUTHERLAND_T0_K`].
pub const SUTHERLAND_MU0_PA_S: f64 = 1.716e-5;
/// Sutherland's reference temperature, K.
pub const SUTHERLAND_T0_K: f64 = 273.15;
/// Sutherland's constant for air, K.
pub const SUTHERLAND_S_K: f64 = 110.4;

/// The Reynolds number at which the boundary layer is taken as turbulent.
pub const TRANSITION_REYNOLDS: f64 = 5.0e5;
/// The most skin friction there is: the rarefied limit.
pub const MAX_SKIN_FRICTION: f64 = 0.075;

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
/// length) and `mach`: Blasius's laminar `1.328/√Re` below
/// [`TRANSITION_REYNOLDS`], Prandtl–Schlichting's turbulent
/// `0.455/(log₁₀Re)^2.58 − 1700/Re` above it, the turbulent value times
/// `(1 + 0.144 M²)^-0.65` for compressibility. Re is floored at 1, and the
/// result capped at [`MAX_SKIN_FRICTION`].
pub fn skin_friction(reynolds: f64, mach: f64) -> f64 {
    let re = reynolds.max(1.0);
    let cf = if re < TRANSITION_REYNOLDS {
        1.328 / re.sqrt()
    } else {
        let m2 = if mach.is_finite() { mach * mach } else { 0.0 };
        (0.455 / re.log10().powf(2.58) - 1700.0 / re) * (1.0 + 0.144 * m2).powf(-0.65)
    };
    cf.min(MAX_SKIN_FRICTION)
}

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

    /// AERO-5: laminar below transition, turbulent above, compressible.
    #[test]
    fn skin_friction_follows_blasius_below_transition_and_schlichting_above_it() {
        assert!(rel(skin_friction(1e5, 0.0), 1.328 / 1e5f64.sqrt()) < 1e-15);
        let turbulent = 0.455 / 7f64.powf(2.58) - 1700.0 / 1e7;
        assert!(rel(skin_friction(1e7, 0.0), turbulent) < 1e-15);
        // Decreasing decade by decade, except across the transition: there the
        // laminar law ends, and the mixed-flow correction (−1700/Re, the
        // laminar run before transition) makes Schlichting's curve rise again
        // up to about Re 3×10⁶, so the decade 10⁶→10⁷ is part of it.
        let decades: Vec<f64> = (3..=9).map(|e| skin_friction(10f64.powi(e), 0.0)).collect();
        for (i, w) in decades.windows(2).enumerate() {
            let below = 10f64.powi(3 + i as i32);
            let crosses = below < 10.0 * TRANSITION_REYNOLDS && below * 10.0 >= TRANSITION_REYNOLDS;
            if !crosses {
                assert!(w[1] < w[0], "not decreasing from Re {below:e}");
            }
        }
        let ratio = skin_friction(1e7, 2.0) / skin_friction(1e7, 0.0);
        assert!(rel(ratio, (1.0 + 0.144 * 4.0f64).powf(-0.65)) < 1e-12);
        // Laminar flow takes no compressibility factor.
        assert_eq!(skin_friction(1e5, 2.0), skin_friction(1e5, 0.0));
        // The floor and the rarefied cap.
        assert_eq!(skin_friction(0.0, 0.0), MAX_SKIN_FRICTION);
        assert_eq!(skin_friction(f64::NAN, 0.0), MAX_SKIN_FRICTION);
        assert!(skin_friction(1e9, f64::NAN).is_finite());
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
