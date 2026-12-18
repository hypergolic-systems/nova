//! Coefficients against Mach, tabulated at fixed knots (design Decision 4):
//! interpolated linearly between knots, held at the end values outside.

/// The Mach numbers every curve is tabulated at.
pub const MACH_KNOTS: [f64; 25] = [
    0.0, 0.3, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.2, 1.35, 1.5, 1.75, 2.0, 2.5,
    3.0, 4.0, 5.0, 7.0, 10.0, 15.0, 25.0,
];

/// A quantity's value at each of [`MACH_KNOTS`].
#[derive(Clone, Debug, PartialEq)]
pub struct MachCurve(pub [f64; 25]);

impl MachCurve {
    /// The value at `mach`: linear between knots, the end values outside (a
    /// Mach that is not a number reads as the first knot).
    pub fn at(&self, mach: f64) -> f64 {
        let k = &MACH_KNOTS;
        if mach.is_nan() || mach <= k[0] {
            return self.0[0];
        }
        if mach >= k[k.len() - 1] {
            return self.0[k.len() - 1];
        }
        let i = k.partition_point(|&m| m <= mach) - 1;
        let t = (mach - k[i]) / (k[i + 1] - k[i]);
        self.0[i] + (self.0[i + 1] - self.0[i]) * t
    }

    /// `f` sampled at every knot.
    pub fn from_fn(f: impl Fn(f64) -> f64) -> MachCurve {
        MachCurve(MACH_KNOTS.map(f))
    }

    pub fn zero() -> MachCurve {
        MachCurve([0.0; 25])
    }

    /// `self += k · other`, knot by knot.
    pub fn add_scaled(&mut self, other: &MachCurve, k: f64) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a += b * k;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mach_curves_interpolate_linearly_and_hold_outside() {
        assert!(MACH_KNOTS.windows(2).all(|w| w[0] < w[1]));
        let c = MachCurve::from_fn(|m| 2.0 * m + 1.0);
        for &m in &MACH_KNOTS {
            assert_eq!(c.at(m), 2.0 * m + 1.0);
        }
        // A linear function is reproduced between knots.
        for m in [0.1, 0.55, 0.97, 1.27, 3.3, 12.0, 20.0] {
            assert!((c.at(m) - (2.0 * m + 1.0)).abs() < 1e-12, "at {m}");
        }
        // A non-linear one is interpolated between its knot values.
        let sq = MachCurve::from_fn(|m| m * m);
        assert!((sq.at(4.5) - (16.0 + 25.0) / 2.0).abs() < 1e-12);
        // Held outside.
        assert_eq!(c.at(-1.0), 1.0);
        assert_eq!(c.at(f64::NAN), 1.0);
        assert_eq!(c.at(30.0), 51.0);
        assert_eq!(c.at(f64::INFINITY), 51.0);

        let mut sum = MachCurve::zero();
        sum.add_scaled(&c, 2.0);
        sum.add_scaled(&sq, -1.0);
        assert!((sum.at(1.5) - (2.0 * 4.0 - 2.25)).abs() < 1e-12);
    }
}
