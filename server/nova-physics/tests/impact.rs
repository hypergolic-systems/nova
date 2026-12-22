//! The speed a part strikes the ground at, which decides whether it is
//! destroyed (architecture §5.9, *Crash*): the speed it closes on what it
//! meets, whatever the ground's own motion. Kerbin's surface moves 3.5 m a
//! step, so a point and a motion taken from different ends of the step
//! disagree by the body's spin times that.

mod common;
use common::*;
use nova_physics::*;

/// The speed recorded for a bar 6 m long, 0.6 m in radius, lying level (its
/// axis east) 5 cm above the pad, when it first meets it: closing at `down`
/// m/s while it spins at `spin` rad/s about north, on ground turning with
/// Kerbin or still.
fn strike(down: f64, spin: f64, turning: bool) -> f64 {
    let w = if turning { omega() } else { V3::ZERO };
    let mut world = World::new(params());
    add_pad(&mut world, 1);
    // Up is +X, east +Y, north +Z: the prism's own axis (+Y) is east.
    let part = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![prism(16, -3.0, 3.0, 0.6)], mass_kg: 3000.0, joint: None, crash_tolerance_m_s: 0.0 };
    let position = V3::new(R + 0.65, 0.0, 0.0);
    let state = RigidState { position, velocity: w.cross(position) - V3::X * down, rotation: Q::IDENTITY, angular_velocity: w + V3::Z * spin };
    let v = world.add_vessel(vec![part], state, false);
    for k in 0..50 {
        world.set_planet_rotation(Q::from_scaled_axis(w * (k as f64 * 0.02)), w);
        let g = gravity(world.centre_of_mass(v));
        let r = world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: g }]);
        if let Some(&speed) = r.vessels[0].impact_speeds.first() {
            return speed;
        }
    }
    panic!("the bar never met the ground");
}

/// A spinning body strikes turning ground as it strikes still ground, and
/// no faster than any of its points moves. (An owner's landing: a craft
/// that tipped over at 3 rad/s was recorded striking at 16.3 m/s where it
/// struck at 5.7, and every part of it was destroyed.)
#[test]
fn an_impact_is_as_fast_as_the_parts_close_whatever_the_grounds_motion() {
    for down in [1.0, 4.0] {
        for spin in [0.0, 1.0, -1.0, 3.0, -3.0] {
            let (still, turning) = (strike(down, spin, false), strike(down, spin, true));
            println!("down {down} m/s, spin {spin} rad/s: {still:.3} m/s on still ground, {turning:.3} on turning");
            assert!((turning - still).abs() < 0.05, "down {down}, spin {spin}: {turning} m/s on turning ground, {still} on still");
            // A step of falling besides, and the reach of its corners.
            let most = down + 0.5 + f64::abs(spin) * f64::hypot(3.0, 0.6);
            assert!(turning <= most, "down {down}, spin {spin}: {turning} m/s, where no point moves faster than {most}");
            assert!(turning >= down - 0.05, "down {down}, spin {spin}: {turning} m/s, slower than its centre falls");
        }
    }
}
