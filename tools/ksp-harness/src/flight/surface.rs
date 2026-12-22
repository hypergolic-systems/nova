//! What is under a vessel: terrain quads and launch sites' scenery, as the
//! server is sent them, asked for heights, slopes and level places. Metres,
//! radians, body-fixed axes.

use anyhow::{bail, Result};
use nova_autopilot::Place;
use nova_proto::control as cp;
use nova_server::ground::{quad_of, QuadKey};
use nova_sim::Vec3d;
use std::collections::{BTreeMap, HashMap};

/// One terrain facet or scenery triangle.
#[derive(Clone, Copy, Debug)]
struct Triangle([Vec3d; 3]);

impl Triangle {
    /// Unit, away from the body's centre.
    fn normal(&self) -> Vec3d {
        let [a, b, c] = self.0;
        let n = (b - a).cross(c - a).normalize();
        if n.dot(a) < 0.0 { n * -1.0 } else { n }
    }

    /// Where the line from the centre along `up` meets it: the distance.
    fn along(&self, up: Vec3d) -> Option<f64> {
        let [a, b, c] = self.0;
        // Each edge's plane through the centre: `up` on one side of all.
        let side = |p: Vec3d, q: Vec3d| p.cross(q).dot(up);
        let (s, t, u) = (side(a, b), side(b, c), side(c, a));
        let inside = (s >= 0.0 && t >= 0.0 && u >= 0.0) || (s <= 0.0 && t <= 0.0 && u <= 0.0);
        let n = (b - a).cross(c - a);
        let across = n.dot(up);
        // On its edge as seen from the centre (a wall): nothing to stand on.
        if !inside || across.abs() < 1e-9 * n.norm() {
            return None;
        }
        Some(n.dot(a) / across).filter(|d| *d > 0.0)
    }

    /// How far the line along `up` is from its nearest edge, m at the
    /// height it meets it; for a line inside it.
    fn margin(&self, up: Vec3d) -> f64 {
        let Some(r) = self.along(up) else { return 0.0 };
        let p = up * r;
        let [a, b, c] = self.0;
        let to = |p0: Vec3d, p1: Vec3d| (p - p0).cross(p1 - p0).norm() / (p1 - p0).norm();
        to(a, b).min(to(b, c)).min(to(c, a))
    }
}

/// The ground at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Under {
    /// Above the body's radius.
    pub height: f64,
    /// Unit, body-fixed.
    pub normal: Vec3d,
    /// Scenery (the pad), not terrain.
    pub scenery: bool,
}

/// A level place to land on.
#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub place: Place,
    /// m from the start, east and north.
    pub east: f64,
    pub north: f64,
    pub slope: f64,
    /// To the facet's nearest edge.
    pub margin: f64,
    pub height: f64,
}

/// The surface near a launch site.
pub struct Surface {
    pub radius: f64,
    lattice: nova_sim::QuadLattice,
    /// The sea is ground too.
    ocean: bool,
    origin: Place,
    quads: HashMap<QuadKey, Vec<Triangle>>,
    /// Scenery, by the cells each triangle's box touches, about `origin`.
    scenery: BTreeMap<(i32, i32), Vec<Triangle>>,
}

const CELL_M: f64 = 20.0;
/// How far round the origin scenery counts.
const REACH_M: f64 = 4000.0;

pub fn direction(p: Place) -> Vec3d {
    let ((sl, cl), (so, co)) = (p.latitude.sin_cos(), p.longitude.sin_cos());
    Vec3d::new(cl * co, cl * so, sl)
}

fn v(p: &cp::Vec3d) -> Vec3d {
    Vec3d::new(p.x, p.y, p.z)
}

fn triangles<'a>(vertices: &'a [cp::Vec3d], indices: &'a [u32]) -> impl Iterator<Item = Triangle> + 'a {
    indices.chunks_exact(3).filter_map(|t| Some(Triangle([v(vertices.get(t[0] as usize)?), v(vertices.get(t[1] as usize)?), v(vertices.get(t[2] as usize)?)])))
}

impl Surface {
    pub fn new(body: &nova_sim::Body, origin: Place) -> Result<Surface> {
        let Some(lattice) = body.surface.lattice.clone() else { bail!("{} has no terrain", body.name) };
        Ok(Surface { radius: body.radius, lattice, ocean: body.surface.ocean, origin, quads: HashMap::new(), scenery: BTreeMap::new() })
    }

    /// East and north of the origin, m, of a direction or point near it.
    fn plan(&self, p: Vec3d) -> (f64, f64) {
        let place = Place { latitude: p.z.atan2(p.x.hypot(p.y)), longitude: p.y.atan2(p.x) };
        ((place.longitude - self.origin.longitude) * self.radius * self.origin.latitude.cos(), (place.latitude - self.origin.latitude) * self.radius)
    }

    pub fn add_scenery(&mut self, s: &cp::Scenery) {
        for t in triangles(&s.vertices, &s.triangles) {
            let at = t.0.map(|p| self.plan(p));
            let lo = (at.iter().map(|a| a.0).fold(f64::MAX, f64::min), at.iter().map(|a| a.1).fold(f64::MAX, f64::min));
            let hi = (at.iter().map(|a| a.0).fold(f64::MIN, f64::max), at.iter().map(|a| a.1).fold(f64::MIN, f64::max));
            if lo.0 > REACH_M || lo.1 > REACH_M || hi.0 < -REACH_M || hi.1 < -REACH_M {
                continue;
            }
            let cell = |x: f64| (x.clamp(-REACH_M, REACH_M) / CELL_M).floor() as i32;
            for e in cell(lo.0)..=cell(hi.0) {
                for n in cell(lo.1)..=cell(hi.1) {
                    self.scenery.entry((e, n)).or_default().push(t);
                }
            }
        }
    }

    pub fn add_quad(&mut self, q: &cp::TerrainQuad) {
        let Some(k) = &q.key else { return };
        let key = QuadKey { face: k.face, level: k.level, x: k.x, y: k.y };
        self.quads.insert(key, triangles(&q.vertices, &q.triangles).collect());
    }

    /// The quad `place` is in, for the caller to add if it is not here.
    pub fn lacks(&self, place: Place) -> Option<cp::QuadKey> {
        let d = direction(place);
        let k = quad_of(&self.lattice, nova_physics::V3::new(d.x, d.y, d.z))?;
        (!self.quads.contains_key(&k)).then_some(cp::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y })
    }

    fn facet(&self, up: Vec3d) -> Option<(f64, Triangle)> {
        let k = quad_of(&self.lattice, nova_physics::V3::new(up.x, up.y, up.z))?;
        self.quads.get(&k)?.iter().find_map(|t| t.along(up).map(|r| (r, *t)))
    }

    /// The highest scenery at `up` that is not above `below` m (a tower's
    /// arm over the pad is not what a vessel under it stands on).
    fn building(&self, up: Vec3d, below: f64) -> Option<(f64, Triangle)> {
        let (e, n) = self.plan(up);
        let near = self.scenery.get(&((e / CELL_M).floor() as i32, (n / CELL_M).floor() as i32))?;
        near.iter().filter_map(|t| t.along(up).map(|r| (r, *t))).filter(|(r, _)| r - self.radius <= below).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// What a vessel at `place`, its foot `foot` m above the body's radius,
    /// stands on or would come down on. `None` where the ground is unknown.
    pub fn under(&self, place: Place, foot: f64) -> Option<Under> {
        let up = direction(place);
        let (mut r, t) = self.facet(up)?;
        let mut normal = t.normal();
        if self.ocean && r < self.radius {
            (r, normal) = (self.radius, up);
        }
        let ground = Under { height: r - self.radius, normal, scenery: false };
        match self.building(up, foot + 0.5) {
            Some((b, t)) if b > r => Some(Under { height: b - self.radius, normal: t.normal(), scenery: true }),
            _ => Some(ground),
        }
    }

    /// Whether scenery stands or lies within `clear` m of `place`.
    fn built_on(&self, place: Place, clear: f64) -> bool {
        let (e, n) = self.plan(direction(place));
        let cell = |x: f64| (x / CELL_M).floor() as i32;
        (cell(e - clear)..=cell(e + clear)).any(|e| (cell(n - clear)..=cell(n + clear)).any(|n| self.scenery.contains_key(&(e, n))))
    }

    /// The place `east` and `north` m of the origin, if the terrain is known
    /// there: its slope and its margin inside its facet.
    pub fn look(&self, east: f64, north: f64) -> Option<Level> {
        let place = self.origin.offset(self.radius, east, north);
        let up = direction(place);
        let (r, t) = self.facet(up)?;
        Some(Level { place, east, north, slope: t.normal().dot(up).clamp(-1.0, 1.0).acos(), margin: t.margin(up), height: r - self.radius })
    }

    /// Whether a look at the ground found somewhere to land: level over
    /// `across` m, on one facet, above the sea, and clear of buildings by as
    /// much again.
    pub fn is_level(&self, l: &Level, slope: f64, across: f64) -> bool {
        l.slope < slope && l.margin >= across / 2.0 && (!self.ocean || l.height > 0.0) && !self.built_on(l.place, across)
    }

    /// The spot nearest `place`, within `reach` m, that is on one facet of
    /// scenery for a good two metres round, with nothing standing on it: for
    /// a pad whose top is of many facets.
    pub fn flat_near(&self, place: Place, below: f64, reach: f64) -> Option<Level> {
        const ROUND_M: f64 = 2.0;
        let spots = |ring: i32| (0..24).map(move |t| (ring as f64 * 0.5, t as f64 * std::f64::consts::TAU / 24.0));
        (0..=(reach * 2.0) as i32).flat_map(spots).find_map(|(r, turn)| {
            let at = place.offset(self.radius, r * turn.cos(), r * turn.sin());
            let up = direction(at);
            let (d, t) = self.building(up, below)?;
            let (normal, margin) = (t.normal(), t.margin(up));
            let clear = (0..24).all(|k| {
                let (s, c) = (k as f64 * std::f64::consts::TAU / 24.0).sin_cos();
                self.under(at.offset(self.radius, c * ROUND_M, s * ROUND_M), below).is_some_and(|u| u.scenery && u.normal.dot(normal) > 1.0 - 1e-12)
            });
            let (east, north) = self.plan(up);
            clear.then_some(Level { place: at, east, north, slope: normal.dot(up).clamp(-1.0, 1.0).acos(), margin, height: d - self.radius })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_scripted_client::ground;

    const DEGREE: f64 = std::f64::consts::PI / 180.0;

    /// A surface of one's own making: the pad's slab on terrain `rise`
    /// metres higher per metre east.
    fn made(rise: f64) -> (Surface, Place, f64) {
        let kerbin = nova_sim::fixtures::kerbol_bodies().into_iter().find(|b| b.id.0 == 1).unwrap();
        let catalog = nova_server::catalog::Catalog::builtin();
        let site = &catalog.sites()[0];
        let origin = Place { latitude: site.latitude, longitude: site.longitude };
        let mut s = Surface::new(&kerbin, origin).unwrap();
        s.add_scenery(&ground::site_scenery(&kerbin, site));
        let lattice = kerbin.surface.lattice.clone().unwrap();
        for east in (-3000..=3000).step_by(500) {
            for north in (-3000..=3000).step_by(500) {
                if let Some(k) = s.lacks(origin.offset(kerbin.radius, east as f64, north as f64)) {
                    let key = QuadKey { face: k.face, level: k.level, x: k.x, y: k.y };
                    let up = |d: nova_physics::V3| kerbin.radius + 50.0 + rise * (d.y.atan2(d.x) - origin.longitude) * kerbin.radius;
                    let q = nova_server::ground::build_quad(&lattice, key, &up);
                    s.add_quad(&cp::TerrainQuad { key: Some(k), vertices: q.vertices.iter().map(|v| cp::Vec3d { x: v[0], y: v[1], z: v[2] }).collect(), triangles: q.triangles.iter().flatten().copied().collect() });
                }
            }
        }
        (s, origin, site.altitude)
    }

    #[test]
    fn a_vessel_over_the_pad_is_over_the_pad_and_beside_it_over_the_ground() {
        let (s, origin, altitude) = made(0.0);
        let on = s.under(origin, altitude + 5.0).unwrap();
        assert!(on.scenery && (on.height - altitude).abs() < 1e-3, "{on:?}");
        assert!(on.normal.dot(direction(origin)) > 1.0 - 1e-9);
        let off = s.under(origin.offset(s.radius, 100.0, 0.0), altitude + 5.0).unwrap();
        assert!(!off.scenery && (off.height - 50.0).abs() < 0.02, "{off:?}");
        // From below the slab's top there is only the ground under it.
        assert!(s.under(origin, altitude - 10.0).is_some_and(|u| u.height < altitude - 1.0));
    }

    /// The slope found is the one the ground was made with, and only ground
    /// that is level, one facet wide and clear of the pad will do.
    #[test]
    fn a_level_place_is_level_whole_and_clear() {
        let (flat, ..) = made(0.0);
        let (tilted, ..) = made((1.0 * DEGREE).tan());
        let mut found = 0;
        for east in (0..1000).step_by(10) {
            let (a, b) = (flat.look(east as f64, 0.0).unwrap(), tilted.look(east as f64, 0.0).unwrap());
            assert!((b.slope / DEGREE - 1.0).abs() < 0.02, "{}°", b.slope / DEGREE);
            assert!(!tilted.is_level(&b, 0.2 * DEGREE, 20.0));
            if flat.is_level(&a, 0.2 * DEGREE, 20.0) {
                found += 1;
                assert!(a.margin >= 10.0 && a.east > ground::PAD_HALF_M + 10.0);
            }
        }
        assert!(found > 0);
    }
}
