//! `landing`: flown from the pad to level ground and down, and what the
//! ground then does to the craft
//! (docs/superpowers/specs/2026-12-21-flight-scenarios-design.md §3).

use super::touchdown::{Figures, Ground, REST_WITHIN_S, STANDS_S};
use super::{Below, Flight};
use crate::scenario::Scenario;
use anyhow::{Context, Result};
use nova_autopilot::{Inertia, Limits, Program, Status};

pub const ALL: &[Scenario] = &[Scenario {
    name: "landing/flat",
    about: "attitude-stock hops from the pad to level ground and lands on its engine bell at 0.5, 1 and 2 m/s, then back on the pad at 1 m/s: after each it must lose energy, not slide, be at rest and square within 5 s, and stand still for a minute",
    ..Scenario::flight(flat)
}];

fn flat(flight: &mut Flight) -> Result<()> {
    land(flight, nova_server::crafts::ATTITUDE_STOCK)
}

/// One touchdown asked for.
struct Asked {
    what: &'static str,
    speed: f64,
}

/// One flown, and what it needs to be judged.
struct Flown {
    asked: Asked,
    from: f64,
    status: Status,
    until: f64,
    ground: Ground,
    inertia: Inertia,
}

/// How long it is left alone after each: what checks 5 and 6 look at.
const LEFT_ALONE_S: f64 = REST_WITHIN_S + STANDS_S + 1.0;

/// The design's flight, with `craft`.
fn land(flight: &mut Flight, craft: &str) -> Result<()> {
    let pad = flight.to_pad(craft)?;
    let parts = flight.parts()?;
    let (sas, rcs) = flight.helpers()?;
    flight.report.check(!sas && !rcs, "SAS and RCS are off, and stay off: nothing but the pilot steers, and at contact nothing is left to")?;

    let grass = flight.level_place(pad, 0.2f64.to_radians(), 20.0, 1500.0)?;
    flight.report.metric("grass", format!("{:.0} m east, {:.0} m north of the pad, {:.3} degrees off level, {:.1} m to its facet's edge", grass.east, grass.north, grass.slope.to_degrees(), grass.margin));
    let pad_ground = flight.site()?.ground;
    let slab = flight.surface()?.flat_near(pad, pad_ground + 1.0, 10.0).context("the pad has no flat spot to land on")?;
    flight.report.metric("pad_spot", format!("{:.3} m high, {:.3} degrees off level, {:.1} m to its facet's edge", slab.height, slab.slope.to_degrees(), slab.margin));

    let hold = Limits { climb_speed: 15.0, descent_speed: 15.0, sideways_speed: 15.0, vertical_acceleration: 3.0, ..Limits::default() };
    let (full, _) = flight.inertia()?;
    flight.stage()?;
    let mut flown: Vec<Flown> = Vec::new();
    let mut fell = None;
    for (n, (what, speed)) in [("grass, 0.5 m/s", 0.5), ("grass, 1 m/s", 1.0), ("grass, 2 m/s", 2.0), ("pad, 1 m/s", 1.0)].into_iter().enumerate() {
        flight.report.step(format!("touchdown {}: {what}", n + 1));
        let from = flight.ut()?;
        let status = match n {
            // Off the pad, over the step down from it, to the grass.
            0 => {
                flight.fly(vec![Program::Climb { height: 100.0 }], hold, Below::Level(pad_ground))?;
                flight.fly(vec![Program::Translate { to: grass.place }], hold, Below::Level(grass.height))?;
                flight.fly(vec![Program::Descend { speed, onto: Some(grass.place) }], hold, Below::Real)?
            }
            1 | 2 => flight.fly(vec![Program::Climb { height: 10.0 }, Program::Descend { speed, onto: Some(grass.place) }], hold, Below::Real)?,
            // And back.
            _ => {
                flight.fly(vec![Program::Climb { height: 40.0 }], hold, Below::Real)?;
                flight.fly(vec![Program::Translate { to: slab.place }], hold, Below::Level(slab.height))?;
                flight.fly(vec![Program::Descend { speed, onto: Some(slab.place) }], hold, Below::Real)?
            }
        };
        let (mass, inertia) = flight.inertia()?;
        flight.report.metric(&format!("propellant_burnt_by_touchdown_{}_kg", n + 1), format!("{:.0}", full - mass));
        let (_, under, _) = flight.standing()?;
        let body = flight.body()?;
        let there = flight.wait(LEFT_ALONE_S)?;
        let until = flight.ut()?;
        flown.push(Flown { asked: Asked { what, speed }, from, status, until, ground: Ground { mu: body.mu, spin: body.spin, normal: under.normal }, inertia });
        if !there {
            fell = Some(format!("(after {what} it broke up at UT {until:.1}, and flew no further)"));
            break;
        }
        let lean = flight.standing()?.2.to_degrees();
        if lean > 20.0 {
            fell = Some(format!("(after {what} it lay at {lean:.0} degrees, and flew no further)"));
            break;
        }
    }
    let (sas, rcs) = flight.helpers()?;
    let left = flight.parts()?;

    let traced = flight.trace()?;
    let report = &mut *flight.report;
    let (mut table, mut unfair) = (Vec::new(), Vec::new());
    for (n, t) in flown.iter().enumerate() {
        let landing = traced.touchdown(t.from, t.until)?;
        let (f, stood) = (landing.figures(&t.inertia, &t.ground)?, landing.stood(&t.ground));
        report.step(format!("touchdown {}, {}, at UT {:.2}", n + 1, t.asked.what, f.contact_ut));
        let at = |what: &str| format!("touchdown {} ({}): {what}", n + 1, t.asked.what);
        let fair = at(&format!("1. a fair landing: {:.3} m/s down of {} asked, {:.3} m/s sideways, {:.3} degrees of lean, {:.2} m off its place", f.down, t.asked.speed, f.sideways, f.lean, t.status.touchdown.map_or(f64::NAN, |d| d.off_place)));
        report.judge(f.fair(t.asked.speed), &fair);
        if !f.fair(t.asked.speed) {
            unfair.push(fair);
        }
        report.check(f.let_go(), at(&format!("the engine was cut {:.2} s after contact, and from then on no engine, wheel or thruster acts ({} N, {} N m)", f.cut_off_after, f.thrust_after, f.moment_after)))?;
        let lost: Vec<&str> = traced.losses.iter().filter(|(ut, _)| (t.from..=t.until).contains(ut)).map(|(_, what)| what.as_str()).collect();
        report.judge(lost.is_empty(), at(&format!("2. no part or joint is lost {}", lost.join("; "))));
        for (ok, what) in f.judged() {
            report.judge(ok, at(&what));
        }
        report.metric(&format!("touchdown_{}_swing", n + 1), &stood);
        if !lost.is_empty() {
            report.metric(&format!("touchdown_{}_lost", n + 1), format!("whole for {:.2} s after contact, leaning {:.1} degrees when it first lost something", stood.whole_for, stood.lean_at_last));
        }
        table.push(row(&f));
    }
    for (n, (row, t)) in table.iter().zip(&flown).enumerate() {
        report.metric(&format!("touchdown_{}", n + 1), format!("{}: {row}", t.asked.what));
    }
    report.judge(fell.is_none(), format!("it is standing after every touchdown {}", fell.unwrap_or_default()));
    report.judge(left == parts, format!("all {parts} parts are there at the end ({left})"));
    report.check(!sas && !rcs, "SAS and RCS are still off at the end")?;

    // Check 7, where KSP draws it.
    let drawn: Vec<Option<(f64, usize)>> = flown.iter().map(|t| flight.drawn_between(t.from, t.until)).collect();
    for (n, d) in drawn.iter().enumerate() {
        if let Some((off, readings)) = d {
            flight.report.judge(*off <= DRAWN_M && *readings > 0, format!("touchdown {}: 7. KSP draws it within 2 mm of the server, beyond the read-back's constant ({:.2} mm at most in {readings} readings)", n + 1, off * 1e3));
        }
    }
    // Said last, so that the rest is known; but a landing the pilot spoiled
    // says nothing of the ground, whatever this scenario is marked with.
    flight.report.check(unfair.is_empty(), format!("every landing was a fair one: the pilot's fault, not the ground's, if not {}", unfair.join("; ")))
}

const DRAWN_M: f64 = 2e-3;

fn row(f: &Figures) -> String {
    format!(
        "down {:.3} m/s, sideways {:.4} m/s, lean {:.3} deg | energy {:+.3} J (regained {:.3}) | sideways after {:.4} of {:.4} m/s | rest {} , {:.3} deg off square | creep {:.3} mm, {:.3} mm/s (mean {:.3})",
        f.down, f.sideways, f.lean, f.energy_above, f.energy_regained, f.sideways_after, f.sideways + f.tipping,
        f.rest_after.map_or("never".into(), |t| format!("{t:.2} s")), f.off_square, f.creep * 1e3, f.rocking * 1e3, f.rocking_mean * 1e3
    )
}
