//! `landing`: flown from the pad to level ground and down, and what the
//! ground then does to the craft
//! (docs/superpowers/specs/2026-12-21-flight-scenarios-design.md §3).

use super::touchdown::{Figures, Ground, REST_WITHIN_S, STANDS_S};
use super::{Below, Flight, Helper};
use crate::scenario::Scenario;
use anyhow::{Context, Result};
use nova_autopilot::{Inertia, Limits, Program, Status};
use nova_server::crafts::{ATTITUDE_STOCK, POD_HOPPER};

/// A touchdown of the pod craft: one a flight, so that one it does not
/// survive hides no other.
macro_rules! pod {
    ($name:literal, $speed:literal, $sas:literal, $cut_after:literal, $blocked_by:expr, $about:literal) => {
        Scenario {
            name: $name,
            about: $about,
            blocked_by: $blocked_by,
            ..Scenario::flight(|flight| land(flight, POD_HOPPER, vec![Asked { on: On::Grass, speed: $speed, sas: $sas, cut_after: $cut_after }]))
        }
    };
}

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "landing/flat",
        about: "attitude-stock hops from the pad to level ground and lands on its engine bell at 0.5, 1 and 2 m/s, then back on the pad at 1 m/s: after each it must lose energy, not slide, be at rest and square within 5 s, and stand still for a minute",
        blocked_by: Some(229),
        ..Scenario::flight(flat)
    },
    pod!("landing/pod-2", 2.0, false, 0.0, None, "a Mk1 pod, an FL-T400 and a Swivel, SAS off, on grass on its engine bell at 2 m/s: judged as landing/flat is"),
    pod!("landing/pod-2.5", 2.5, false, 0.0, None, "the same at 2.5 m/s"),
    pod!("landing/pod-3", 3.0, false, 0.0, None, "the same at 3 m/s"),
    pod!("landing/pod-sas-2", 2.0, true, 0.0, None, "the same at 2 m/s, SAS on from just above the ground"),
    pod!("landing/pod-sas-2.5", 2.5, true, 0.0, None, "the same at 2.5 m/s, SAS on"),
    pod!("landing/pod-sas-3", 3.0, true, 0.0, None, "the same at 3 m/s, SAS on"),
    pod!("landing/pod-late-2.5", 2.5, false, 0.3, Some(229), "the same at 2.5 m/s, SAS off, the engine cut 0.3 s after contact: its swing must die, not grow"),
    pod!("landing/pod-late-3", 3.0, false, 0.3, Some(229), "the same at 3 m/s, the engine cut 0.3 s late"),
];

fn flat(flight: &mut Flight) -> Result<()> {
    let to = |on, speed| Asked { on, speed, sas: false, cut_after: 0.0 };
    land(flight, ATTITUDE_STOCK, vec![to(On::Grass, 0.5), to(On::Grass, 1.0), to(On::Grass, 2.0), to(On::Pad, 1.0)])
}

#[derive(Clone, Copy, PartialEq)]
enum On {
    Grass,
    Pad,
}

/// One touchdown asked for.
struct Asked {
    on: On,
    speed: f64,
    /// SAS on from just above the ground, and while it stands. The pilot
    /// steers with it off: they would work against each other.
    sas: bool,
    /// How long the throttle is left as it was once the pilot is done, s.
    cut_after: f64,
}

impl Asked {
    fn what(&self) -> String {
        let late = if self.cut_after > 0.0 { format!(", cut {} s late", self.cut_after) } else { String::new() };
        format!("{}, {} m/s{}{late}", if self.on == On::Grass { "grass" } else { "pad" }, self.speed, if self.sas { ", SAS on" } else { "" })
    }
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

/// How long before the ground SAS is switched on, s.
const SAS_BEFORE_S: f64 = 0.06;

/// The design's flight, with `craft`: from the pad to each touchdown.
fn land(flight: &mut Flight, craft: &str, touchdowns: Vec<Asked>) -> Result<()> {
    let pad = flight.to_pad(craft)?;
    let parts = flight.parts()?;
    let (sas, rcs) = flight.helpers()?;
    flight.report.check(!sas && !rcs, "SAS and RCS are off: nothing but the pilot steers")?;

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
    let mut stands_on = None;
    for (n, asked) in touchdowns.into_iter().enumerate() {
        let what = asked.what();
        flight.report.step(format!("touchdown {}: {what}", n + 1));
        let from = flight.ut()?;
        let to = if asked.on == On::Grass { grass } else { slab };
        if flight.helpers()?.0 {
            flight.toggle(Helper::Sas)?;
        }
        flight.cut_after = asked.cut_after;
        flight.sas_below = asked.sas.then_some(asked.speed * SAS_BEFORE_S);
        let down = Program::Descend { speed: asked.speed, onto: Some(to.place) };
        let status = if stands_on == Some(asked.on) {
            flight.fly(vec![Program::Climb { height: 10.0 }, down], hold, Below::Real)?
        } else {
            // Over the step down from the pad to the grass, or back up it.
            match stands_on {
                None => flight.fly(vec![Program::Climb { height: 100.0 }], hold, Below::Level(pad_ground))?,
                Some(_) => flight.fly(vec![Program::Climb { height: 40.0 }], hold, Below::Real)?,
            };
            flight.fly(vec![Program::Translate { to: to.place }], hold, Below::Level(to.height))?;
            flight.fly(vec![down], hold, Below::Real)?
        };
        stands_on = Some(asked.on);
        let (mass, inertia) = flight.inertia()?;
        flight.report.metric(&format!("propellant_burnt_by_touchdown_{}_kg", n + 1), format!("{:.0}", full - mass));
        let (_, under, _) = flight.standing()?;
        let body = flight.body()?;
        let there = flight.wait(LEFT_ALONE_S)?;
        let until = flight.ut()?;
        flown.push(Flown { asked, from, status, until, ground: Ground { mu: body.mu, spin: body.spin, normal: under.normal }, inertia });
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
    // A vessel that is gone has no helpers.
    let sas_asked = fell.is_none() && flown.last().is_some_and(|t| t.asked.sas);
    let helpers = flight.helpers()?;
    let left = flight.parts()?;

    let traced = flight.trace()?;
    let report = &mut *flight.report;
    let (mut table, mut unfair, mut contacts) = (Vec::new(), Vec::new(), Vec::new());
    for (n, t) in flown.iter().enumerate() {
        let landing = traced.touchdown(t.from, t.until)?;
        let (f, stood) = (landing.figures(&t.inertia, &t.ground, t.asked.sas)?, landing.stood(&t.ground));
        report.step(format!("touchdown {}, {}, at UT {:.2}", n + 1, t.asked.what(), f.contact_ut));
        let at = |what: &str| format!("touchdown {} ({}): {what}", n + 1, t.asked.what());
        let fair = at(&format!("1. a fair landing: {:.3} m/s down of {} asked, {:.3} m/s sideways, {:.3} degrees of lean, {:.2} m off its place", f.down, t.asked.speed, f.sideways, f.lean, t.status.touchdown.map_or(f64::NAN, |d| d.off_place)));
        report.judge(f.fair(t.asked.speed), &fair);
        if !f.fair(t.asked.speed) {
            unfair.push(fair);
        }
        report.check(f.let_go(t.asked.sas), at(&format!("the engine was cut {:.2} s after contact, and from then on {} ({} N, {} N m)", f.cut_off_after, if t.asked.sas { "nothing but SAS's wheels acts" } else { "no engine, wheel or thruster acts" }, f.thrust_after, f.moment_after)))?;
        let lost: Vec<&str> = traced.losses.iter().filter(|(ut, _)| (t.from..=t.until).contains(ut)).map(|(_, what)| what.as_str()).collect();
        report.judge(lost.is_empty(), at(&format!("2. no part or joint is lost {}", lost.join("; "))));
        for (ok, what) in f.judged() {
            report.judge(ok, at(&what));
        }
        report.metric(&format!("touchdown_{}_swing", n + 1), &stood);
        if !lost.is_empty() {
            report.metric(&format!("touchdown_{}_lost", n + 1), format!("whole for {:.2} s after contact, leaning {:.1} degrees when it first lost something", stood.whole_for, stood.lean_at_last));
        }
        contacts.push(f.contact_ut);
        table.push(row(&f));
    }
    for (n, (row, t)) in table.iter().zip(&flown).enumerate() {
        report.metric(&format!("touchdown_{}", n + 1), format!("{}: {row}", t.asked.what()));
    }
    report.judge(fell.is_none(), format!("it is standing after every touchdown {}", fell.clone().unwrap_or_default()));
    report.judge(left == parts, format!("all {parts} parts are there at the end ({left})"));
    if fell.is_none() {
        report.check(helpers == (sas_asked, false), "SAS is as it was asked to be at the end, and RCS off")?;
    }

    // Whether the server keeps up as it touches: a tick has 20 ms.
    for (n, contact) in contacts.iter().enumerate() {
        if let Some((slowest, median)) = flight.slowest_ms(contact - 0.1, contact + 1.0) {
            flight.report.metric(&format!("touchdown_{}_slowest_tick", n + 1), format!("{slowest:.1} ms within a second of contact (median of the flight {median:.1} ms; with KSP, a frame's exchange)"));
        }
    }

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
