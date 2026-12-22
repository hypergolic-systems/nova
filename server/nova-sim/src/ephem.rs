use crate::atmosphere::Atmosphere;
use crate::math::Vec3d;
use crate::orbit::OrbitalElements;

/// Stable identifier for a celestial body within a single Ephemeris.
/// Mirrors `FlightGlobals.Bodies` indexing on the KSP side.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyId(pub u32);

#[derive(Clone, Debug)]
pub struct Body {
    pub id: BodyId,
    pub name: String,
    /// `None` for the root star; `Some(parent)` otherwise.
    pub parent: Option<BodyId>,
    /// Gravitational parameter, m³/s².
    pub mu: f64,
    /// Equatorial radius, m.
    pub radius: f64,
    /// Sphere-of-influence radius, m. `f64::INFINITY` for the root.
    pub soi_radius: f64,
    pub atmosphere: Option<Atmosphere>,
    pub rotation: BodyRotation,
    /// Its ground's shape as KSP has it (architecture D33).
    pub surface: Surface,
    /// Orbit relative to `parent`. `None` for the root.
    pub orbit: Option<OrbitalElements>,
}

/// A body's surface as KSP has it, until the server makes its own planets
/// (architecture D33): whether it has a sea, whose level is the body's
/// radius, how far its highest ground reaches above the radius, m, and how
/// its ground is divided into quads (none: no terrain).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Surface {
    pub ocean: bool,
    pub highest_m: f64,
    /// How far its lowest ground is above the radius, m: 0, or below it on
    /// a body whose ground Nova makes and that has no sea.
    pub lowest_m: f64,
    pub lattice: Option<QuadLattice>,
}

/// How a body's ground is divided into quads, as stock's PQS lays them
/// (`nova_control.proto`, QuadLattice): six faces of a cube of half-side 1
/// about the centre, each split in four at every level down to
/// `max_level`. Body-fixed axes, unit vectors.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct QuadLattice {
    pub max_level: u32,
    pub faces: [LatticeFace; 6],
}

/// One face of a [`QuadLattice`]: its centre on the cube, and the
/// directions its quads' x and y run along.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LatticeFace {
    pub centre: [f64; 3],
    pub axis_x: [f64; 3],
    pub axis_z: [f64; 3],
}

impl QuadLattice {
    /// A cube lattice of `max_level` levels, faces in stock's order (+X,
    /// −X, then stock's +Y and −Y, which are the protocol's +Z and −Z, then
    /// stock's +Z and −Z, the protocol's +Y and −Y), each face's `axis_z`
    /// its `axis_x` crossed with its centre. For tests and the scripted
    /// client; KSP reports its own.
    pub fn cube(max_level: u32) -> QuadLattice {
        let face = |centre: [f64; 3], axis_x: [f64; 3]| {
            let c = centre;
            let a = axis_x;
            let axis_z = [a[1] * c[2] - a[2] * c[1], a[2] * c[0] - a[0] * c[2], a[0] * c[1] - a[1] * c[0]];
            LatticeFace { centre, axis_x, axis_z }
        };
        QuadLattice {
            max_level,
            faces: [
                face([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                face([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
                face([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                face([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]),
                face([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
                face([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
            ],
        }
    }
}

#[derive(Copy, Clone, Debug, Default)]
pub struct BodyRotation {
    pub rotates: bool,
    pub period_seconds: f64,
    pub initial_rotation_rad: f64,
    pub tidally_locked: bool,
}

/// Read-only celestial-body database for a given save / scenario.
/// Static once built — no setters; bodies don't dock or stage.
#[derive(Clone, Debug)]
pub struct Ephemeris {
    bodies: Vec<Body>,
    by_id: Vec<usize>, // BodyId.0 → index into `bodies`
    /// Direct children per body, keyed by `BodyId.0`. Precomputed at
    /// construction so `OccluderSet` can walk down the SOI tree
    /// without rebuilding an index per query.
    children_by_id: Vec<Vec<BodyId>>,
}

impl Ephemeris {
    pub fn new(bodies: Vec<Body>) -> Self {
        let max_id = bodies.iter().map(|b| b.id.0).max().unwrap_or(0) as usize;
        let mut by_id = vec![usize::MAX; max_id + 1];
        for (i, b) in bodies.iter().enumerate() {
            let slot = b.id.0 as usize;
            assert!(by_id[slot] == usize::MAX, "duplicate BodyId {}", b.id.0);
            by_id[slot] = i;
        }
        let mut children_by_id: Vec<Vec<BodyId>> = vec![Vec::new(); max_id + 1];
        for b in &bodies {
            if let Some(parent) = b.parent {
                children_by_id[parent.0 as usize].push(b.id);
            }
        }
        Ephemeris { bodies, by_id, children_by_id }
    }

    pub fn bodies(&self) -> &[Body] { &self.bodies }

    pub fn body(&self, id: BodyId) -> &Body {
        let i = self
            .by_id
            .get(id.0 as usize)
            .copied()
            .filter(|&i| i != usize::MAX)
            .unwrap_or_else(|| panic!("unknown BodyId {}", id.0));
        &self.bodies[i]
    }

    /// Walk up the parent chain until a body with no parent is found.
    pub fn root(&self, mut id: BodyId) -> BodyId {
        loop {
            match self.body(id).parent {
                Some(p) => id = p,
                None => return id,
            }
        }
    }

    /// Direct children of `id` in the SOI tree. Empty for leaf bodies.
    pub fn children(&self, id: BodyId) -> &[BodyId] {
        self.children_by_id
            .get(id.0 as usize)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Append `id` plus every descendant in `id`'s subtree to `out`.
    /// Order: pre-order DFS. Used by `OccluderSet` to enumerate the
    /// subtree of a penultimate body.
    pub fn descendants(&self, id: BodyId, out: &mut Vec<BodyId>) {
        out.push(id);
        for &child in self.children(id) {
            self.descendants(child, out);
        }
    }

    /// Position of `id` in its parent's inertial frame at `ut`.
    /// Returns `Vec3d::ZERO` for the root body.
    pub fn body_position_relative(&self, id: BodyId, ut: f64) -> Vec3d {
        let body = self.body(id);
        match (body.orbit.as_ref(), body.parent) {
            (Some(orbit), Some(parent)) => {
                let mu = self.body(parent).mu;
                orbit.position_at(mu, ut)
            }
            _ => Vec3d::ZERO,
        }
    }

    /// Position of `id` in the root inertial frame at `ut`.
    /// Recursively composes parent positions.
    pub fn body_position_absolute(&self, id: BodyId, ut: f64) -> Vec3d {
        let mut accum = Vec3d::ZERO;
        let mut cur = id;
        loop {
            let body = self.body(cur);
            accum += self.body_position_relative(cur, ut);
            match body.parent {
                Some(p) => cur = p,
                None => return accum,
            }
        }
    }

    /// Pressure (atm) at the given altitude above the body's surface.
    /// Returns 0 for bodies with no atmosphere, or above the top.
    pub fn pressure_atm(&self, body: BodyId, altitude_m: f64) -> f64 {
        match &self.body(body).atmosphere {
            Some(atm) => atm.pressure_atm(altitude_m),
            None => 0.0,
        }
    }

    /// Sidereal orbital period of `body` around its parent (s).
    /// `f64::INFINITY` for the root.
    pub fn orbital_period(&self, body: BodyId) -> f64 {
        let b = self.body(body);
        match (b.orbit.as_ref(), b.parent) {
            (Some(orbit), Some(parent)) => orbit.period(self.body(parent).mu),
            _ => f64::INFINITY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{ids, kerbol_bodies};

    #[test]
    fn children_index_links_kerbol_tree() {
        let ephem = Ephemeris::new(kerbol_bodies());

        let sun_children = ephem.children(ids::SUN);
        assert!(sun_children.contains(&ids::KERBIN));
        assert!(sun_children.contains(&ids::DUNA));
        assert!(!sun_children.contains(&ids::MUN));

        let kerbin_children = ephem.children(ids::KERBIN);
        assert!(kerbin_children.contains(&ids::MUN));
        assert!(kerbin_children.contains(&ids::MINMUS));

        assert!(ephem.children(ids::MUN).is_empty());
    }

    #[test]
    fn descendants_kerbin_subtree_includes_mun_and_minmus() {
        let ephem = Ephemeris::new(kerbol_bodies());
        let mut out = Vec::new();
        ephem.descendants(ids::KERBIN, &mut out);
        assert!(out.contains(&ids::KERBIN));
        assert!(out.contains(&ids::MUN));
        assert!(out.contains(&ids::MINMUS));
        assert!(!out.contains(&ids::DUNA));
    }

    #[test]
    fn descendants_sun_includes_full_tree() {
        let ephem = Ephemeris::new(kerbol_bodies());
        let mut out = Vec::new();
        ephem.descendants(ids::SUN, &mut out);
        assert_eq!(out.len(), ephem.bodies().len());
    }
}
