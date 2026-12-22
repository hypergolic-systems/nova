//! One touchdown with one thing about it changed: for finding what makes
//! the ground misbehave. It judges nothing (`landing` does).
//!
//! The craft is put over a level place, brought down by the autopilot, and
//! given what was asked just above the ground: a sideways speed, a lean,
//! SAS, the throttle left open.

use super::touchdown::{after, rotate, Ground};
use super::{Below, Flight, Helper, Settings};
use crate::scenario::Report;
use anyhow::{bail, Context, Result};
use nova_autopilot::{Command, Limits, Program, Vec3d};
use nova_proto::control as cp;
use std::path::PathBuf;
use std::time::Instant;

/// How the craft comes down, and what its pilot does wrong.
#[derive(clap::Args, Clone, Debug)]
pub struct Touch {
    #[arg(long, default_value = nova_server::crafts::ATTITUDE_STOCK)]
    pub craft: String,
    /// m/s, down.
    #[arg(long, default_value_t = 2.0)]
    pub speed: f64,
    /// m/s along the ground, toward `heading`.
    #[arg(long, default_value_t = 0.0)]
    pub sideways: f64,
    /// Degrees north of east.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub heading: f64,
    /// Degrees it leans toward `heading`.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub lean: f64,
    /// SAS on from just above the ground, and left on.
    #[arg(long)]
    pub sas: bool,
    #[arg(long)]
    pub rcs: bool,
    /// The throttle stays where it was for this long after contact, s.
    #[arg(long, default_value_t = 0.0)]
    pub cut_after: f64,
    /// Hands on the throttle after that: from this long after contact, for
    /// this long, at this much of it.
    #[arg(long, value_delimiter = ',')]
    pub pulse: Vec<f64>,
    /// What it burns before it comes down, kg.
    #[arg(long, default_value_t = 0.0)]
    pub burn: f64,
    /// Metres from the level place.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub east: f64,
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub north: f64,
    /// How long it is watched, s.
    #[arg(long, default_value_t = 66.0)]
    pub watch: f64,
}

fn turn(axis: Vec3d, angle: f64, q: [f64; 4]) -> [f64; 4] {
    let (s, c) = (angle / 2.0).sin_cos();
    after([axis.x * s, axis.y * s, axis.z * s, c], q)
}

fn vec(v: Vec3d) -> Option<cp::Vec3d> {
    Some(cp::Vec3d { x: v.x, y: v.y, z: v.z })
}

fn quat([x, y, z, w]: [f64; 4]) -> Option<cp::Quatd> {
    Some(cp::Quatd { x, y, z, w })
}

/// Where it is put down to begin with, and where it is given what was asked,
/// m up.
const FROM_M: f64 = 10.0;
const JUST_ABOVE_S: f64 = 0.06;
/// The engine bell's radius: how far a lean lowers its edge is by this.
const BELL_M: f64 = 0.32;

pub fn run(settings: &Settings, touch: &Touch, dir: PathBuf) -> Result<()> {
    let mut report = Report::new(Instant::now(), dir.clone());
    let link = super::lockstep::Lockstep::start(settings, &dir.join("server"))?;
    let mut flight = Flight::new(&mut report, Box::new(link));
    let pad = flight.to_pad(&touch.craft)?;
    let body = flight.body()?;
    let place = flight.level_place(pad, 0.2f64.to_radians(), 20.0, 1500.0)?.place.offset(body.radius, touch.east, touch.north);
    let ground = flight.surface()?.under(place, 1000.0).context("no ground there")?;
    flight.stage()?;

    let foot = Vec3d::new(0.0, 0.0, flight.site()?.foot.z);
    let spin = Vec3d::new(0.0, 0.0, body.spin);
    let s = flight.vessel_state()?;
    let up = place.direction(&body, s.ut);
    let at = up * (body.radius + ground.height + FROM_M - foot.z);
    let was = s.position.normalize();
    let axis = was.cross(up);
    // As upright as it stood on the pad.
    let upright = if axis.norm() > 1e-12 { turn(axis.normalize(), axis.norm().atan2(was.dot(up)), s.rotation) } else { s.rotation };
    let vessel = flight.vessel;
    // Held 500 m up while it burns what it is to burn, then put 10 m up.
    let full = s.mass;
    let mut burning = 0;
    while flight.vessel_state()?.mass > full - touch.burn {
        let turned = turn(Vec3d::new(0.0, 0.0, 1.0), body.spin * (flight.ut()? - s.ut), upright);
        let up = place.direction(&body, flight.ut()?);
        let high = up * (body.radius + ground.height + 500.0);
        if burning % 25 == 0 {
            flight.link.put(cp::DevSetMotion { vessel, position: vec(high), velocity: vec(spin.cross(high)), rotation: quat(turned), angular_velocity: vec(spin), translation_only: false })?;
        }
        burning += 1;
        if burning > 10_000 {
            bail!("it does not burn {} kg", touch.burn);
        }
        flight.link.give(&Command { throttle: 1.0, ..Command::HANDS_OFF })?;
    }
    let now = flight.ut()?;
    let upright = turn(Vec3d::new(0.0, 0.0, 1.0), body.spin * (now - s.ut), upright);
    let at = place.direction(&body, now) * at.norm();
    flight.link.put(cp::DevSetMotion { vessel, position: vec(at), velocity: vec(spin.cross(at)), rotation: quat(upright), angular_velocity: vec(spin), translation_only: false })?;
    flight.link.give(&Command::HANDS_OFF)?;
    let from = flight.ut()?;

    let down = vec![Program::Descend { speed: touch.speed, onto: Some(place) }];
    let last = flight.steered(down, Limits::default(), Below::Real, |s| s.height() < touch.speed * JUST_ABOVE_S)?.1;
    if touch.sas {
        flight.link.toggle(Helper::Sas)?;
    }
    if touch.rcs {
        flight.link.toggle(Helper::Rcs)?;
    }
    let s = flight.vessel_state()?;
    if touch.sideways != 0.0 || touch.lean != 0.0 {
        let up = s.position.normalize();
        let east = Vec3d::new(-up.y, up.x, 0.0).normalize();
        let (sin, cos) = touch.heading.to_radians().sin_cos();
        let way = east * cos + up.cross(east) * sin;
        let foot_at = s.position + rotate(s.rotation, foot);
        // Leant about its foot, and raised by what that lowers its edge.
        let rotation = turn(up.cross(way), touch.lean.to_radians(), s.rotation);
        let position = foot_at + up * (BELL_M * touch.lean.to_radians().sin().abs()) - rotate(rotation, foot);
        let velocity = spin.cross(position) - up * touch.speed + way * touch.sideways;
        flight.link.put(cp::DevSetMotion { vessel, position: vec(position), velocity: vec(velocity), rotation: quat(rotation), angular_velocity: vec(spin), translation_only: false })?;
    }
    // Nobody at the stick; the throttle as it was, until it is cut.
    let held = Command { throttle: last.throttle, ..Command::HANDS_OFF };
    let mut contact = None;
    for _ in 0..200 + (touch.cut_after / 0.02) as usize {
        flight.link.give(&held)?;
        let s = flight.link.snapshot()?.0;
        if contact.is_none() && s.response.as_ref().is_some_and(|r| r.contact) {
            contact = Some(s.ut);
        }
        if contact.is_some_and(|t| s.ut >= t + touch.cut_after - 1e-6) {
            break;
        }
    }
    if let &[from, long, throttle] = touch.pulse.as_slice() {
        flight.wait((from - touch.cut_after).max(0.0))?;
        for _ in 0..(long / 0.02).round() as usize {
            flight.link.give(&Command { throttle, ..Command::HANDS_OFF })?;
        }
    }
    let there = flight.wait(touch.watch)?;
    let until = flight.ut()?;
    let traced = flight.trace()?;
    let stood = traced.touchdown(from - 1.1, until)?.stood(&Ground { mu: body.mu, spin: body.spin, normal: ground.normal });
    let end = match traced.losses.first() {
        None if there => format!("whole, leaning {:.2} at the end", stood.lean_at_last),
        lost => format!("LOST after {:.2} s, leaning {:.1}: {}", stood.whole_for, stood.lean_at_last, lost.map_or("the vessel", |(_, w)| w)),
    };
    println!("RESULT {touch:?} without {:?} at {:.0} kg, throttle {:.2} | {end} | {stood}", settings.without, s.mass, last.throttle);
    Ok(())
}
