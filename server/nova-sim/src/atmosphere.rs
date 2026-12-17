/// Cubic Hermite spline matching KSP's FloatCurve evaluation.
/// Tangents are baked in (extracted from the live curve at
/// serialization time); the evaluator does not auto-derive them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FloatCurve {
    pub keys: Vec<FloatCurveKey>,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FloatCurveKey {
    pub time: f64,
    pub value: f64,
    pub in_tangent: f64,
    pub out_tangent: f64,
}

impl FloatCurve {
    pub fn new(keys: Vec<FloatCurveKey>) -> Self {
        FloatCurve { keys }
    }

    /// Evaluate at `x`. Outside the curve domain, returns the first /
    /// last value (clamped, matching KSP's FloatCurve behavior). An `x`
    /// that is not a number gives the first value. Keys are expected in
    /// increasing time (checked where they are read,
    /// `nova_server::defs`); out of order they give a wrong value, never a
    /// panic.
    ///
    /// Written as plain products, one operation for one, so that the C#
    /// port (`plugins/Nova.Client`) can mirror it exactly.
    pub fn evaluate(&self, x: f64) -> f64 {
        let keys = &self.keys;
        if keys.is_empty() { return 0.0; }
        if keys.len() == 1 || x.is_nan() || x <= keys[0].time { return keys[0].value; }
        let last = &keys[keys.len() - 1];
        if x >= last.time { return last.value; }

        // Binary search for the segment containing x.
        let i = keys.partition_point(|k| k.time <= x).clamp(1, keys.len() - 1) - 1;
        let k0 = &keys[i];
        let k1 = &keys[i + 1];
        let dt = k1.time - k0.time;
        if dt == 0.0 { return k0.value; }
        let t = (x - k0.time) / dt;

        let h00 = (1.0 + 2.0 * t) * ((1.0 - t) * (1.0 - t));
        let h10 = t * ((1.0 - t) * (1.0 - t));
        let h01 = t * t * (3.0 - 2.0 * t);
        let h11 = t * t * (t - 1.0);

        h00 * k0.value
            + h10 * dt * k0.out_tangent
            + h01 * k1.value
            + h11 * dt * k1.in_tangent
    }
}

/// The molar gas constant, J/(mol·K) (CODATA 2018, exact). KSP's
/// `PhysicsGlobals.IdealGasConstant` is 8.31447, 1.4e-6 away.
pub const GAS_CONSTANT: f64 = 8.31446261815324;

/// Pascals in one atmosphere.
pub const PA_PER_ATM: f64 = 101_325.0;

/// A body's atmosphere: Nova's data (`data/Bodies`, read by
/// `nova_server::defs`), stock's transcribed. Pressure and temperature
/// are curves against altitude above the body's radius; density and the
/// speed of sound follow from them by the ideal gas law. The air varies
/// with altitude only. At or above the top, at an altitude that is not a
/// number, or with no gas, there is no air: every figure is 0, as KSP's
/// `GetPressure`, `GetTemperature`, `GetDensity` and `GetSpeedOfSound`
/// give above the top.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Atmosphere {
    /// The top, above the body's radius.
    pub depth_m: f64,
    pub pressure_curve_pa: FloatCurve,
    pub temperature_curve_k: FloatCurve,
    pub molar_mass_kg_per_mol: f64,
    /// The gas's ratio of specific heats, cp/cv.
    pub adiabatic_index: f64,
}

impl Atmosphere {
    /// Below the top (false for an altitude that is not a number).
    fn inside(&self, altitude_m: f64) -> bool {
        altitude_m < self.depth_m
    }

    /// Pressure at altitude (m), Pa: 0 at or above the top, at no
    /// altitude, and never below 0.
    pub fn pressure_pa(&self, altitude_m: f64) -> f64 {
        if !self.inside(altitude_m) { return 0.0; }
        self.pressure_curve_pa.evaluate(altitude_m).max(0.0)
    }

    /// Pressure at altitude (m), atm.
    pub fn pressure_atm(&self, altitude_m: f64) -> f64 {
        self.pressure_pa(altitude_m) / PA_PER_ATM
    }

    /// Temperature at altitude (m), K: 0 at or above the top and at no
    /// altitude, as KSP's `GetTemperature`.
    pub fn temperature_k(&self, altitude_m: f64) -> f64 {
        if !self.inside(altitude_m) { return 0.0; }
        self.temperature_curve_k.evaluate(altitude_m)
    }

    /// Density at altitude (m), kg/m³: the ideal gas law, `p·M/(R·T)`.
    /// 0 unless pressure, temperature and molar mass are all above 0.
    pub fn density_kg_m3(&self, altitude_m: f64) -> f64 {
        let p = self.pressure_pa(altitude_m);
        let t = self.temperature_k(altitude_m);
        let m = self.molar_mass_kg_per_mol;
        if p > 0.0 && t > 0.0 && m > 0.0 && m.is_finite() && t.is_finite() {
            p * m / (GAS_CONSTANT * t)
        } else {
            0.0
        }
    }

    /// Speed of sound at altitude (m), m/s: `√(γ·R·T/M)`. 0 where the
    /// density is 0 or there is no adiabatic index.
    pub fn speed_of_sound_m_s(&self, altitude_m: f64) -> f64 {
        let g = self.adiabatic_index;
        if self.density_kg_m3(altitude_m) > 0.0 && g > 0.0 && g.is_finite() {
            (g * GAS_CONSTANT * self.temperature_k(altitude_m) / self.molar_mass_kg_per_mol).sqrt()
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn linear_curve() -> FloatCurve {
        // Straight line from (0, 1) to (10, 0).
        FloatCurve::new(vec![
            FloatCurveKey { time: 0.0, value: 1.0, in_tangent: -0.1, out_tangent: -0.1 },
            FloatCurveKey { time: 10.0, value: 0.0, in_tangent: -0.1, out_tangent: -0.1 },
        ])
    }

    #[test]
    fn endpoint_values_are_exact() {
        let c = linear_curve();
        assert_relative_eq!(c.evaluate(0.0), 1.0);
        assert_relative_eq!(c.evaluate(10.0), 0.0);
    }

    #[test]
    fn linear_curve_midpoint() {
        let c = linear_curve();
        // Hermite with matching slopes on both ends == straight line.
        assert_relative_eq!(c.evaluate(5.0), 0.5, max_relative = 1e-12);
    }

    #[test]
    fn out_of_domain_clamps() {
        let c = linear_curve();
        assert_relative_eq!(c.evaluate(-1.0), 1.0);
        assert_relative_eq!(c.evaluate(20.0), 0.0);
    }

    #[test]
    fn empty_curve_returns_zero() {
        let c = FloatCurve::default();
        assert_relative_eq!(c.evaluate(5.0), 0.0);
    }

    #[test]
    fn atmosphere_above_top_is_vacuum() {
        let atm = Atmosphere {
            depth_m: 70_000.0,
            pressure_curve_pa: linear_curve(),
            temperature_curve_k: linear_curve(),
            ..Default::default()
        };
        assert_relative_eq!(atm.pressure_atm(70_000.0), 0.0);
        assert_relative_eq!(atm.pressure_atm(100_000.0), 0.0);
    }

    /// AERO-2: the air at an altitude is an ideal gas, density
    /// `p·M/(R·T)` and speed of sound `√(γRT/M)`, from the same pressure
    /// and temperature (KSP's `GetDensity` and `GetSpeedOfSound`).
    #[test]
    fn density_and_speed_of_sound_follow_the_gas_law() {
        let kerbin = crate::fixtures::kerbin_atmosphere();
        for alt in [0.0, 10_000.0] {
            let (p, t) = (kerbin.pressure_pa(alt), kerbin.temperature_k(alt));
            let (m, g) = (kerbin.molar_mass_kg_per_mol, kerbin.adiabatic_index);
            assert!(p > 0.0 && t > 0.0);
            assert_relative_eq!(kerbin.density_kg_m3(alt), p * m / (GAS_CONSTANT * t), max_relative = 1e-12);
            assert_relative_eq!(kerbin.speed_of_sound_m_s(alt), (g * GAS_CONSTANT * t / m).sqrt(), max_relative = 1e-12);
        }
    }

    /// AERO-2: no air at or above the atmosphere's top (KSP's
    /// `GetTemperature` gives 0 there, and `GetDensity` and
    /// `GetSpeedOfSound` 0 with no pressure), at an altitude that is not a
    /// number, or with no gas; and no NaN anywhere.
    #[test]
    fn there_is_no_air_above_the_top_with_no_gas_or_at_no_altitude() {
        let kerbin = crate::fixtures::kerbin_atmosphere();
        for alt in [kerbin.depth_m, 1e9, f64::INFINITY, f64::NAN] {
            assert_eq!(kerbin.pressure_pa(alt), 0.0);
            assert_eq!(kerbin.pressure_atm(alt), 0.0);
            assert_eq!(kerbin.temperature_k(alt), 0.0);
            assert_eq!(kerbin.density_kg_m3(alt), 0.0);
            assert_eq!(kerbin.speed_of_sound_m_s(alt), 0.0);
        }
        let gasless = Atmosphere { molar_mass_kg_per_mol: 0.0, adiabatic_index: 0.0, ..kerbin.clone() };
        assert_eq!(gasless.density_kg_m3(0.0), 0.0);
        assert_eq!(gasless.speed_of_sound_m_s(0.0), 0.0);
        assert_eq!(FloatCurve::default().evaluate(f64::NAN), 0.0);
        assert_eq!(linear_curve().evaluate(f64::NAN), 1.0);
        for alt in [-1e9, -1.0, 0.0, 35_000.0, 69_999.999, f64::NEG_INFINITY] {
            for x in [kerbin.pressure_pa(alt), kerbin.temperature_k(alt), kerbin.density_kg_m3(alt), kerbin.speed_of_sound_m_s(alt)] {
                assert!(x.is_finite() && x >= 0.0, "{x} at {alt} m");
            }
        }
    }

    /// The curve is a Unity `AnimationCurve` of Hermite keys (KSP's
    /// `FloatCurve`): between keys the cubic through both values with the
    /// left key's out-tangent and the right key's in-tangent, so tangents
    /// that differ from the chord bend it. (0, 0, out 0) to (2, 8, in 12)
    /// is `y = x³`.
    #[test]
    fn a_curve_follows_its_tangents_as_unitys_does() {
        let c = FloatCurve::new(vec![
            FloatCurveKey { time: 0.0, value: 0.0, in_tangent: 0.0, out_tangent: 0.0 },
            FloatCurveKey { time: 2.0, value: 8.0, in_tangent: 12.0, out_tangent: 12.0 },
        ]);
        for x in [0.25, 0.5, 1.0, 1.5, 1.9] {
            assert_relative_eq!(c.evaluate(x), x * x * x, max_relative = 1e-12);
        }
    }

    /// Keys out of order (nothing read lets them through, but the curve is
    /// plain data) give a number, never a panic.
    #[test]
    fn a_curve_with_keys_out_of_order_gives_a_number_not_a_panic() {
        let key = |time: f64, value: f64| FloatCurveKey { time, value, in_tangent: 0.0, out_tangent: 0.0 };
        let curves = [
            FloatCurve::new(vec![key(10.0, 1.0), key(0.0, 2.0), key(5.0, 3.0)]),
            FloatCurve::new(vec![key(0.0, 1.0), key(10.0, 2.0), key(5.0, 3.0), key(1.0, 4.0)]),
            FloatCurve::new(vec![key(5.0, 1.0), key(5.0, 2.0), key(0.0, 3.0)]),
        ];
        let xs = [-1.0, 0.0, 0.5, 2.0, 5.0, 7.5, 9.0, 10.0, 11.0, f64::NAN, f64::INFINITY];
        for c in &curves {
            for x in xs {
                assert!(c.evaluate(x).is_finite(), "{x}");
            }
        }
        // A key at no time at all: no panic, whatever the value.
        let holed = FloatCurve::new(vec![key(0.0, 1.0), key(f64::NAN, 2.0), key(10.0, 3.0)]);
        for x in xs {
            let _ = holed.evaluate(x);
        }
    }
}
