//! The scripted client's world below the vessels: what KSP would report of
//! its bodies' surfaces, and answer when the server asks for ground
//! (architecture §5.10, D33).
//!
//! The ground is synthetic. On a body with a sea it is a plateau round each
//! launch site, [`PLATEAU_M`] in radius, its top [`PAD_DEPTH_M`] below the
//! site's altitude, and beyond it a sea floor [`SEA_FLOOR_M`] under the
//! water, so that the sea (the server's, at the body's radius) is the
//! surface there; on a body with none it is the plateau and, elsewhere,
//! ground at the body's radius. Heights follow the sphere: a patch's grid is
//! a plane tangent at its centre, and each sample is lowered by how far the
//! plane stands off the sphere there.
//!
//! Each launch site's scenery ([`site_scenery`]) is a square slab, its top
//! at the site's altitude, [`PAD_HALF_M`] each way and [`PAD_DEPTH_M`]
//! thick, sunk into the plateau: a flight starts from a pad that came over
//! the protocol, as KSP sends its launch site's colliders.

use nova_physics::{Q, V3};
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

/// KSP's answer to `w`: a grid tangent at the disc's centre, east along +X
/// and up along +Y, at the spacing asked, each sample the synthetic
/// ground's height (as the plane stands off the sphere there). `None` for a
/// body that is not in `bodies` or a disc that is not one.
pub fn patch(w: &cp::TerrainWanted, bodies: &nova_sim::Ephemeris, sites: &[LaunchSite]) -> Option<cp::TerrainPatch> {
    let body = bodies.bodies().iter().find(|b| b.id.0 == w.body)?;
    let c = w.centre_body_fixed.as_ref().map(|c| V3::new(c.x, c.y, c.z))?;
    if !(c.length() > 0.0 && w.spacing_m > 0.0 && w.radius_m > 0.0) {
        return None;
    }
    let up_c = c.normalize();
    let east = V3::Z.cross(up_c).try_normalize().unwrap_or(V3::Y);
    let back = east.cross(up_c);
    // Grid +Y up, then +X turned about up onto east (+Z is then east × up).
    let lift = Q::from_rotation_arc(V3::Y, up_c);
    let x = lift * V3::X;
    let angle = x.cross(east).dot(up_c).atan2(x.dot(east));
    let rotation = (Q::from_axis_angle(up_c, angle) * lift).normalize();
    let n = ((2.0 * w.radius_m / w.spacing_m).ceil() as u32 + 1).clamp(2, 1025);
    let half = (n - 1) as f64 * w.spacing_m / 2.0;
    let origin = c - east * half - back * half;
    let grid_x = rotation * V3::X;
    let grid_z = rotation * V3::Z;
    let mut heights = Vec::with_capacity((n * n) as usize);
    for iz in 0..n {
        for ix in 0..n {
            let on_plane = origin + grid_x * (ix as f64 * w.spacing_m) + grid_z * (iz as f64 * w.spacing_m);
            let off_sphere = on_plane.length() - body.radius;
            heights.push(height(body, sites, on_plane.normalize()) - off_sphere);
        }
    }
    Some(cp::TerrainPatch {
        request_id: w.request_id,
        body: w.body,
        origin: Some(cp::Vec3d { x: origin.x, y: origin.y, z: origin.z }),
        rotation: Some(cp::Quatd { x: rotation.x, y: rotation.y, z: rotation.z, w: rotation.w }),
        nx: n,
        nz: n,
        spacing_m: w.spacing_m,
        heights,
    })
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
    cp::Scenery { site: site.name.clone(), vertices, triangles }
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
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kerbin() -> nova_sim::Body {
        nova_sim::fixtures::kerbol_bodies().into_iter().find(|b| b.id.0 == 1).unwrap()
    }

    /// Every sample of a patch lies on the synthetic ground: its radius in
    /// the body's frame is the radius plus the ground's height there.
    #[test]
    fn a_patch_follows_the_sphere() {
        let ephemeris = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let sites = nova_server::catalog::Catalog::builtin().sites().to_vec();
        let k = kerbin();
        let s = &sites[0];
        for (offset, radius) in [(0.0, 400.0), (0.0005, 2000.0), (0.01, 1500.0)] {
            let c = up(s.latitude + offset, s.longitude) * k.radius;
            let w = cp::TerrainWanted { request_id: 1, body: 1, centre_body_fixed: Some(cp::Vec3d { x: c.x, y: c.y, z: c.z }), radius_m: radius, spacing_m: 8.0 };
            let p = patch(&w, &ephemeris, &sites).unwrap();
            let o = p.origin.unwrap();
            let r = p.rotation.unwrap();
            let (origin, rot) = (V3::new(o.x, o.y, o.z), Q::from_xyzw(r.x, r.y, r.z, r.w));
            for (i, h) in p.heights.iter().enumerate().step_by(97) {
                let (ix, iz) = ((i as u32 % p.nx) as f64, (i as u32 / p.nx) as f64);
                let at = origin + rot * V3::new(ix * p.spacing_m, *h, iz * p.spacing_m);
                let want = k.radius + height(&k, &sites, at.normalize());
                assert!((at.length() - want).abs() < 1e-3, "{} against {want}", at.length());
            }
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
    }
}
