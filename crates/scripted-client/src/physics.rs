//! The stand-in for KSP's physics: a point mass under one body's gravity and
//! a thrust force. No collision, no aerodynamics.

pub type V3 = [f64; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: V3) -> V3 {
    let n = norm(a);
    if n == 0.0 {
        [0.0; 3]
    } else {
        scale(a, 1.0 / n)
    }
}

/// What the client knows about a celestial body, as KSP would.
#[derive(Copy, Clone, Debug)]
pub struct Body {
    pub index: u32,
    pub mu: f64,
    pub radius: f64,
    /// Sidereal rotation period, seconds.
    pub rotation_period: f64,
}

/// Stock Kerbin; index as in `FlightGlobals.Bodies`.
pub const KERBIN: Body = Body { index: 1, mu: 3.5316e12, radius: 600_000.0, rotation_period: 21_549.425 };

impl Body {
    pub fn gravity(&self, r: V3) -> V3 {
        let d = norm(r);
        scale(r, -self.mu / (d * d * d))
    }

    /// Angular speed about +Z, rad/s.
    pub fn omega(&self) -> f64 {
        std::f64::consts::TAU / self.rotation_period
    }

    /// Velocity of the ground under `r`.
    pub fn surface_velocity(&self, r: V3) -> V3 {
        let w = self.omega();
        [-w * r[1], w * r[0], 0.0]
    }

    /// `r` carried round with the surface for `dt` seconds.
    pub fn rotate_with_surface(&self, r: V3, dt: f64) -> V3 {
        let (s, c) = (self.omega() * dt).sin_cos();
        [c * r[0] - s * r[1], s * r[0] + c * r[1], r[2]]
    }

    /// Specific orbital energy, J/kg.
    pub fn energy(&self, r: V3, v: V3) -> f64 {
        dot(v, v) / 2.0 - self.mu / norm(r)
    }
}

/// One step of velocity Verlet under gravity plus a constant thrust
/// acceleration `a_thrust` (already divided by mass).
pub fn step(body: &Body, r: V3, v: V3, a_thrust: V3, dt: f64) -> (V3, V3) {
    let a0 = add(body.gravity(r), a_thrust);
    let r1 = add(r, add(scale(v, dt), scale(a0, 0.5 * dt * dt)));
    let a1 = add(body.gravity(r1), a_thrust);
    let v1 = add(v, scale(add(a0, a1), 0.5 * dt));
    (r1, v1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coasting_orbit_conserves_energy_and_angular_momentum() {
        let mut r = [700_000.0, 0.0, 0.0];
        let mut v = [0.0, 2400.0, 300.0];
        let e0 = KERBIN.energy(r, v);
        let h0 = r[0] * v[1] - r[1] * v[0];
        for _ in 0..50_000 {
            (r, v) = step(&KERBIN, r, v, [0.0; 3], 0.02);
        }
        assert!(((KERBIN.energy(r, v) - e0) / e0).abs() < 1e-7);
        assert!(((r[0] * v[1] - r[1] * v[0] - h0) / h0).abs() < 1e-9);
    }

    #[test]
    fn thrust_in_free_space_gives_the_ideal_velocity_change() {
        // Far from the body gravity is negligible; a = F/m exactly.
        let far = Body { mu: 0.0, ..KERBIN };
        let (_, v) = (0..500).fold(([1e9, 0.0, 0.0], [0.0; 3]), |(r, v), _| step(&far, r, v, [0.0, 3.0, 0.0], 0.02));
        assert!((v[1] - 30.0).abs() < 1e-9);
    }

    #[test]
    fn the_ground_moves_with_the_body() {
        let r = [600_000.0, 0.0, 0.0];
        let quarter = KERBIN.rotate_with_surface(r, KERBIN.rotation_period / 4.0);
        assert!(quarter[0].abs() < 1e-6 && (quarter[1] - 600_000.0).abs() < 1e-6);
        let v = KERBIN.surface_velocity(r);
        assert!((v[1] - 174.94).abs() < 0.01, "{v:?}");
    }
}
