//! The scripted client's world below the vessels: what KSP would report of
//! its bodies' surfaces, and answer when the server asks for ground
//! (architecture §5.10, D33).
//!
//! The ground is synthetic. On a body with a sea it is a plateau round each
//! launch site, [`PLATEAU_M`] in radius, its top [`PAD_DEPTH_M`] below the
//! site's altitude, and beyond it a sea floor [`SEA_FLOOR_M`] under the
//! water, so that the sea (the server's, at the body's radius) is the
//! surface there; on a body with none it is the plateau and, elsewhere,
//! ground at the body's radius. It is answered as KSP answers: each quad
//! of the body's lattice asked for, built as stock builds one
//! (`nova_server::ground::build_quad`: stock's vertices along the lattice's
//! directions, each on the synthetic ground, and stock's triangles).
//!
//! Each launch site's scenery ([`site_scenery`]) is a square slab, its top
//! at the site's altitude, [`PAD_HALF_M`] each way and [`PAD_DEPTH_M`]
//! thick, sunk into the plateau: a flight starts from a pad that came over
//! the protocol, as KSP sends its launch site's colliders.

use nova_physics::V3;
use nova_proto::control as cp;
use nova_server::catalog::LaunchSite;

/// The radius of each launch site's plateau, metres along the surface.
pub const PLATEAU_M: f64 = 3000.0;
/// Half the side of a launch site's pad, metres.
pub const PAD_HALF_M: f64 = 30.0;
/// How far the pad reaches down into the plateau, metres: the plateau's top
/// is this far below the site's altitude.
pub const PAD_DEPTH_M: f64 = 2.0;
/// The sea floor's depth below the body's radius, metres.
pub const SEA_FLOOR_M: f64 = 50.0;

/// The direction of latitude `lat`, longitude `lon` (radians) in the body's
/// fixed axes.
pub fn up(lat: f64, lon: f64) -> V3 {
    V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin())
}

/// The synthetic ground's height above `body`'s radius at the body-fixed
/// direction `dir` (unit), among `sites`.
pub fn height(body: &nova_sim::Body, sites: &[LaunchSite], dir: V3) -> f64 {
    for s in sites.iter().filter(|s| s.body == body.id.0) {
        let angle = dir.angle_between(up(s.latitude, s.longitude));
        if angle * body.radius <= PLATEAU_M {
            return s.altitude - PAD_DEPTH_M;
        }
    }
    if body.surface.ocean {
        -SEA_FLOOR_M
    } else {
        0.0
    }
}

/// The height above `body`'s radius of the pad under the body-fixed
/// direction `dir` (unit), if it is over one of `sites`' ([`site_scenery`]):
/// the same whosever ground the pad is on.
pub fn pad_top(body: &nova_sim::Body, sites: &[LaunchSite], dir: V3) -> Option<f64> {
    for s in sites.iter().filter(|s| s.body == body.id.0) {
        let up_v = up(s.latitude, s.longitude);
        let east = V3::new(-s.longitude.sin(), s.longitude.cos(), 0.0);
        let north = up_v.cross(east);
        // Where the line from the centre meets the pad's plane.
        let across = dir.dot(up_v);
        let at = dir * ((body.radius + s.altitude) / across);
        if across > 0.0 && at.dot(east).abs() <= PAD_HALF_M && at.dot(north).abs() <= PAD_HALF_M {
            return Some(at.length() - body.radius);
        }
    }
    None
}

/// The height above `body`'s radius of what a vessel over the body-fixed
/// direction `dir` (unit) would land on: a site's pad where there is one,
/// else the ground, or the sea over it.
pub fn top(body: &nova_sim::Body, sites: &[LaunchSite], dir: V3) -> f64 {
    if let Some(pad) = pad_top(body, sites, dir) {
        return pad;
    }
    let ground = height(body, sites, dir);
    if body.surface.ocean {
        ground.max(0.0)
    } else {
        ground
    }
}

/// KSP's answer to `w`: every quad asked for, built on the synthetic
/// ground. `None` for a body that is not in `bodies` or has no lattice.
pub fn quads(w: &cp::TerrainWanted, bodies: &nova_sim::Ephemeris, sites: &[LaunchSite]) -> Option<cp::TerrainQuads> {
    let body = bodies.bodies().iter().find(|b| b.id.0 == w.body)?;
    let lattice = body.surface.lattice.as_ref()?;
    let radius_at = |d: V3| body.radius + height(body, sites, d);
    let quads = w
        .quads
        .iter()
        .map(|k| {
            let key = nova_server::ground::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y };
            let q = nova_server::ground::build_quad(lattice, key, &radius_at);
            cp::TerrainQuad {
                key: Some(k.clone()),
                vertices: q.vertices.iter().map(|v| cp::Vec3d { x: v[0], y: v[1], z: v[2] }).collect(),
                triangles: q.triangles.iter().flatten().copied().collect(),
            }
        })
        .collect();
    Some(cp::TerrainQuads { request_id: w.request_id, body: w.body, quads })
}

/// Scenery with its name: a digest of what it holds, as KSP's is.
pub fn named(s: cp::Scenery) -> cp::Scenery {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    prost::Message::encode_to_vec(&s).hash(&mut h);
    cp::Scenery { name: h.finish().to_le_bytes().to_vec(), ..s }
}

/// A launch site's pad as KSP sends its colliders (`Scenery`): a square
/// slab, its top face at the site's altitude, body-fixed axes.
pub fn site_scenery(body: &nova_sim::Body, site: &LaunchSite) -> cp::Scenery {
    let up_v = up(site.latitude, site.longitude);
    let east = V3::new(-site.longitude.sin(), site.longitude.cos(), 0.0);
    let north = up_v.cross(east);
    let top = body.radius + site.altitude;
    let mut vertices = Vec::new();
    for depth in [PAD_DEPTH_M * 2.0, 0.0] {
        for e in [-PAD_HALF_M, PAD_HALF_M] {
            for n in [-PAD_HALF_M, PAD_HALF_M] {
                let p = up_v * (top - depth) + east * e + north * n;
                vertices.push(cp::Vec3d { x: p.x, y: p.y, z: p.z });
            }
        }
    }
    // Index = 4·(top) + 2·(east high) + (north high); faces outward.
    let quads: [[u32; 4]; 6] = [[4, 6, 7, 5], [0, 1, 3, 2], [2, 3, 7, 6], [0, 4, 5, 1], [1, 5, 7, 3], [0, 2, 6, 4]];
    let mut triangles = Vec::new();
    for [a, b, c, d] in quads {
        triangles.extend([a, b, c, a, c, d]);
    }
    named(cp::Scenery { site: site.name.clone(), vertices, triangles, ..Default::default() })
}

/// A body's quad lattice as KSP reports it (`BodyDef.lattice`).
pub fn lattice_to_proto(l: &nova_sim::QuadLattice) -> cp::QuadLattice {
    let v = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    cp::QuadLattice { max_level: l.max_level, faces: l.faces.iter().map(|f| cp::LatticeFace { centre: v(f.centre), axis_x: v(f.axis_x), axis_z: v(f.axis_z) }).collect() }
}

/// The body table as KSP reports it in `ReportInstall`, from `bodies`:
/// every body with its sea and its highest ground, which the server
/// requires.
pub fn body_table(bodies: &nova_sim::Ephemeris) -> Vec<cp::BodyDef> {
    bodies
        .bodies()
        .iter()
        .map(|b| cp::BodyDef {
            index: b.id.0,
            name: b.name.clone(),
            parent: b.parent.map_or(-1, |p| p.0 as i32),
            mu: b.mu,
            radius: b.radius,
            soi_radius: if b.soi_radius.is_finite() { b.soi_radius } else { 0.0 },
            rotates: b.rotation.rotates,
            rotation_period: b.rotation.period_seconds,
            initial_rotation: b.rotation.initial_rotation_rad,
            tidally_locked: b.rotation.tidally_locked,
            orbit: b.orbit.map(|o| cp::Orbit {
                body: b.parent.map_or(0, |p| p.0),
                semi_major_axis: o.semi_major_axis,
                eccentricity: o.eccentricity,
                inclination: o.inclination,
                lan: o.lan,
                argument_of_periapsis: o.arg_periapsis,
                mean_anomaly_at_epoch: o.mean_anomaly_at_epoch,
                epoch: o.epoch,
            }),
            ocean: Some(b.surface.ocean),
            highest_terrain_m: Some(b.surface.highest_m),
            lattice: b.surface.lattice.as_ref().map(lattice_to_proto),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kerbin() -> nova_sim::Body {
        nova_sim::fixtures::kerbol_bodies().into_iter().find(|b| b.id.0 == 1).unwrap()
    }

    /// Every vertex of a quad the scripted client sends lies on the
    /// synthetic ground, and the server takes the quad as one of the body's.
    #[test]
    fn quads_lie_on_the_ground() {
        let ephemeris = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let sites = nova_server::catalog::Catalog::builtin().sites().to_vec();
        let k = kerbin();
        let lattice = k.surface.lattice.unwrap();
        let s = &sites[0];
        for offset in [0.0, 0.0005, 0.01] {
            let key = nova_server::ground::quad_of(&lattice, up(s.latitude + offset, s.longitude)).unwrap();
            let w = cp::TerrainWanted { request_id: 1, body: 1, quads: vec![cp::QuadKey { face: key.face, level: key.level, x: key.x, y: key.y }] };
            let t = quads(&w, &ephemeris, &sites).unwrap();
            assert_eq!(t.quads.len(), 1);
            let q = &t.quads[0];
            for v in &q.vertices {
                let at = V3::new(v.x, v.y, v.z);
                let want = k.radius + height(&k, &sites, at.normalize());
                assert!((at.length() - want).abs() < 1e-6, "{} against {want}", at.length());
            }
            let quad_in = nova_server::ground::QuadIn { key: Some(key), vertices: q.vertices.iter().map(|v| [v.x, v.y, v.z]).collect(), triangles: q.triangles.clone() };
            assert!(nova_server::ground::check_quad(&lattice, k.radius, &quad_in).is_ok());
        }
    }

    /// The pad's top is at the site's altitude, above the plateau; far off
    /// on Kerbin, the sea floor is below the sea.
    #[test]
    fn the_pad_stands_on_its_plateau_and_the_sea_is_elsewhere() {
        let sites = nova_server::catalog::Catalog::builtin().sites().to_vec();
        let k = kerbin();
        let s = &sites[0];
        let pad = site_scenery(&k, s);
        let top = pad.vertices.iter().map(|v| V3::new(v.x, v.y, v.z).length()).fold(0.0, f64::max);
        assert!((top - (k.radius + s.altitude)).abs() < 0.1, "{top}");
        assert!(height(&k, &sites, up(s.latitude, s.longitude)) < s.altitude);
        assert!(height(&k, &sites, up(s.latitude + 0.5, s.longitude)) < 0.0);
        let table = body_table(&nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies()));
        assert!(table.iter().all(|b| b.ocean.is_some() && b.highest_terrain_m.is_some()));
        assert!(table.iter().filter(|b| b.highest_terrain_m.unwrap() > 0.0).all(|b| b.lattice.is_some()), "a body with terrain has a lattice");
    }
}
