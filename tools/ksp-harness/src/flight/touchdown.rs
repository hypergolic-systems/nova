//! What a touchdown did, judged from the server's own physics: the step
//! records of a replay (`nova-server replay --trace physics`), in the
//! ground's frame. Pure: steps in, figures out.
//! (docs/superpowers/specs/2026-12-21-flight-scenarios-design.md §3)
//!
//! Speeds are displacements over a step, never the trace's velocities: the
//! physics keeps those half a step off its positions, which on ground
//! turning at 175 m/s is half a millimetre a second at rest.

use anyhow::{bail, Context, Result};
use nova_autopilot::{Body, Inertia};
use nova_physics::FRICTION;
use nova_sim::Vec3d;
use serde_json::Value;

/// A physics step of the vessel, body-fixed axes (they turn with the
/// ground): its motion at the step's end, and what acted in it.
#[derive(Clone, Debug)]
pub struct Step {
    pub ut: f64,
    /// The root part's origin and the vessel's centre of mass.
    pub root: Vec3d,
    pub com: Vec3d,
    /// Root axes into the body's.
    pub rotation: [f64; 4],
    /// Against the ground, rad/s.
    pub spin: Vec3d,
    pub mass: f64,
    /// What the engines, RCS and wheels did: force, N, and moment, N m.
    pub thrust: Vec3d,
    pub thrust_moment: Vec3d,
    /// What the ground did, N, and the points it was touched at.
    pub push: Vec3d,
    pub contacts: Vec<Vec3d>,
}

fn vec(v: &Value) -> Result<Vec3d> {
    let a = |i: usize| v[i].as_f64().context("not a vector");
    Ok(Vec3d::new(a(0)?, a(1)?, a(2)?))
}

fn turned(v: Vec3d, angle: f64) -> Vec3d {
    let (s, c) = angle.sin_cos();
    Vec3d::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z)
}

pub fn rotate(q: [f64; 4], v: Vec3d) -> Vec3d {
    let u = Vec3d::new(q[0], q[1], q[2]);
    let t = u.cross(v) * 2.0;
    v + t * q[3] + u.cross(t)
}

/// The quaternion product: `a` after `b`.
pub fn after(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]
}

/// The physics lists points that are only about to touch, too.
const TOUCHING_M: f64 = 0.005;

impl Step {
    /// One of the trace's `step` records.
    pub fn read(r: &Value, body: &Body) -> Result<Step> {
        let ut = r["ut"].as_f64().context("a step with no UT")?;
        let back = -(body.angle_at_zero + body.spin * ut);
        let q = &r["rotation"];
        let q = [0, 1, 2, 3].map(|i| q[i].as_f64().unwrap_or(f64::NAN));
        let (s, c) = (back / 2.0).sin_cos();
        let force = &r["forces"]["thrust"];
        let contacts = r["contacts"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        Ok(Step {
            ut,
            root: turned(vec(&r["position"])?, back),
            com: turned(vec(&r["com"])?, back),
            rotation: after([0.0, 0.0, s, c], q),
            spin: turned(vec(&r["spin"])?, back) - Vec3d::new(0.0, 0.0, body.spin),
            mass: r["mass_kg"].as_f64().context("a step with no mass")?,
            thrust: turned(vec(&force["force"])?, back),
            thrust_moment: turned(vec(&force["moment"])?, back),
            push: turned(vec(&r["forces"]["contact"]["force"])?, back),
            contacts: contacts.iter().filter(|c| c["depth_m"].as_f64().unwrap_or(f64::MIN) > -TOUCHING_M).map(|c| Ok(turned(vec(&c["point"])?, back))).collect::<Result<_>>()?,
        })
    }

    fn touches(&self) -> bool {
        self.push.norm() > 0.0
    }

    /// Whether anything of the vessel's own acts; `sas` is let its wheels,
    /// which turn it and do not push.
    fn acted_on(&self, sas: bool) -> bool {
        self.thrust.norm() > 0.0 || !sas && self.thrust_moment.norm() > 0.0
    }
}

/// What a flight's trace says of its vessel.
#[derive(Default)]
pub struct Traced {
    pub steps: Vec<Step>,
    /// Joints that broke and parts that crashed: when, and the record.
    pub losses: Vec<(f64, String)>,
}

impl Traced {
    pub fn read(text: impl std::io::BufRead, body: &Body, vessel: u32) -> Result<Traced> {
        let out = Traced::any(text, body, vessel)?;
        if out.steps.is_empty() {
            bail!("the trace has no step of vessel {vessel}");
        }
        Ok(out)
    }

    /// The same of a vessel that may never have been in the physics: it has
    /// no steps then.
    pub fn any(text: impl std::io::BufRead, body: &Body, vessel: u32) -> Result<Traced> {
        let mut out = Traced::default();
        for line in text.lines() {
            let r: Value = serde_json::from_str(&line?).context("a trace line that is not JSON")?;
            match r["kind"].as_str() {
                Some("step") if r["vessel"] == vessel => out.steps.push(Step::read(&r, body)?),
                Some("break" | "crash") if r["vessel"] == vessel => out.losses.push((r["ut"].as_f64().unwrap_or(f64::NAN), r.to_string())),
                _ => {}
            }
        }
        Ok(out)
    }

    /// The touchdown after `from`: the first contact after a second in the
    /// air, with what came before it and up to `to`, or to the step before
    /// it first lost something: what is left is another body, whose centre
    /// of mass is elsewhere, and says nothing of the motion of this one.
    pub fn touchdown(&self, from: f64, to: f64) -> Result<Landing<'_>> {
        let start = self.steps.partition_point(|s| s.ut < from);
        let whole = self.losses.iter().map(|(ut, _)| *ut).filter(|ut| *ut >= from).fold(f64::INFINITY, f64::min);
        let end = self.steps.partition_point(|s| s.ut <= to && s.ut < whole);
        let (mut last, mut found) = (from, None);
        for (i, s) in self.steps[start..end].iter().enumerate() {
            if s.touches() {
                if s.ut - last > 1.0 {
                    found = Some(start + i);
                    break;
                }
                last = s.ut;
            }
        }
        let contact = found.with_context(|| format!("no touchdown between UT {from:.2} and {to:.2}"))?;
        if contact < 2 {
            bail!("the trace begins at the touchdown");
        }
        Ok(Landing { before: &self.steps[contact - 2..contact], after: &self.steps[contact..end] })
    }
}

/// A touchdown: the two steps before the ground first pushed, and
/// everything from the step it did.
pub struct Landing<'a> {
    before: &'a [Step],
    after: &'a [Step],
}

/// What it came down on.
#[derive(Clone, Copy, Debug)]
pub struct Ground {
    pub mu: f64,
    /// rad/s.
    pub spin: f64,
    /// Unit, body-fixed.
    pub normal: Vec3d,
}

/// How a vessel stood after a touchdown, whatever was done at it: for
/// studying one, where [`Figures`] judges.
#[derive(Clone, Debug)]
pub struct Stood {
    /// The most it leaned from square to the ground in each of [`SPANS`],
    /// degrees; `None` for a span it was not whole through.
    pub lean: Vec<Option<f64>>,
    /// Over the first second: its centre of mass's fastest speed along the
    /// ground and how far it got, and how far the point of its foot that
    /// first touched did.
    pub sideways: f64,
    pub went: f64,
    pub slid: f64,
    /// Over that second, what the ground pushed along itself as a share of
    /// what it pushed square to itself: friction's coefficient bounds it.
    pub friction: f64,
    /// From contact to the last step it was whole in, s, and its lean then.
    pub whole_for: f64,
    pub lean_at_last: f64,
}

/// Seconds after contact.
pub const SPANS: [(f64, f64); 7] = [(0.0, 1.0), (1.0, 2.0), (2.0, 5.0), (5.0, 10.0), (10.0, 20.0), (20.0, 40.0), (40.0, 65.0)];

impl Landing<'_> {
    pub fn stood(&self, ground: &Ground) -> Stood {
        let up = ground.normal;
        let t0 = self.before[1].ut;
        let lean = |s: &Step| degrees_between(rotate(s.rotation, Vec3d::new(0.0, 0.0, 1.0)), up);
        let across = |v: Vec3d| v - up * v.dot(up);
        let first: Vec<&Step> = std::iter::once(&self.before[1]).chain(self.after).take_while(|s| s.ut <= t0 + 1.0).collect();
        // The point of the vessel that touched, in its own axes.
        let foot = self.after.iter().find(|s| !s.contacts.is_empty()).map(|s| {
            let [x, y, z, w] = s.rotation;
            (s.ut, rotate([-x, -y, -z, w], s.contacts[0] - s.root))
        });
        let slid = foot.map_or(0.0, |(from, foot)| {
            let at = |s: &Step| s.root + rotate(s.rotation, foot);
            let on: Vec<Vec3d> = first.iter().filter(|s| s.ut >= from).map(|s| at(s)).collect();
            on.iter().map(|p| across(*p - on[0]).norm()).fold(0.0, f64::max)
        });
        let (along, square) = first.iter().fold((0.0, 0.0), |(a, q), s| (a + across(s.push).norm(), q + s.push.dot(up)));
        let last = self.after.last().unwrap_or(&self.before[1]);
        let most_lean = |from: f64, to: f64| self.after.iter().filter(|s| s.ut > t0 + from && s.ut <= t0 + to).map(lean).fold(0.0, f64::max);
        Stood {
            lean: SPANS.iter().map(|(from, to)| (last.ut > t0 + to - 0.05).then(|| most_lean(*from, *to))).collect(),
            sideways: first.windows(2).map(|w| across((w[1].com - w[0].com) / (w[1].ut - w[0].ut)).norm()).fold(0.0, f64::max),
            went: first.iter().map(|s| across(s.com - first[0].com).norm()).fold(0.0, f64::max),
            slid,
            friction: if square > 0.0 { along / square } else { 0.0 },
            whole_for: last.ut - t0,
            lean_at_last: lean(last),
        }
    }
}

impl std::fmt::Display for Stood {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let spans: Vec<String> = SPANS.iter().zip(&self.lean).filter_map(|((a, b), l)| l.map(|l| format!("{a:.0}-{b:.0} s {l:.3}"))).collect();
        write!(
            f,
            "most lean, degrees: {}; in the first second its centre of mass reached {:.3} m/s sideways and went {:.0} mm, its foot slid {:.1} mm, friction {:.2} of the load",
            spans.join(", "), self.sideways, self.went * 1e3, self.slid * 1e3, self.friction
        )
    }
}

/// The design's limits. They are what a rigid craft on flat ground must do;
/// none comes from what the physics does.
pub const FAIR_VERTICAL_M_S: f64 = 0.2;
pub const FAIR_SIDEWAYS_M_S: f64 = 0.1;
pub const FAIR_LEAN_DEG: f64 = 1.0;
/// Where a craft weighs what it does at Kerbin's sea level: [`rest_within`].
pub const REST_WITHIN_S: f64 = 5.0;
const KERBIN_GRAVITY: f64 = 9.81;
pub const REST_M_S: f64 = 1e-3;
pub const SQUARE_DEG: f64 = 0.2;
pub const STANDS_S: f64 = 60.0;
pub const CREEP_M: f64 = 1e-3;
/// Rounding in an energy of 1e10 J an engine's worth of figures long.
const ENERGY_NOISE_J: f64 = 1e-3;
/// What it may be seen to gain back after losing it. The air only takes, and
/// rounding is as above; but in the minute it is watched some 10 g of its
/// oxygen boils off low down, and its centre of mass is micrometres higher.
const REGAINED_J: f64 = 0.1;

/// How long a craft has to come to rest where `gravity` (m/s²) pulls. It
/// rocks from foot to foot, and a rock begun at a speed lasts as that speed
/// over the gravity that ends it, while what each fall takes of the speed is
/// the craft's shape's alone: with a sixth of the weight it all takes six
/// times as long.
pub fn rest_within(gravity: f64) -> f64 {
    REST_WITHIN_S * (KERBIN_GRAVITY / gravity).max(1.0)
}

/// A touchdown's figures, SI and degrees.
#[derive(Clone, Copy, Debug)]
pub struct Figures {
    pub contact_ut: f64,
    // Check 1, over the last step before the ground pushed.
    pub down: f64,
    pub sideways: f64,
    pub lean: f64,
    /// From contact to the first step nothing but the ground, the air and
    /// gravity acted in; and the most that acted after it.
    pub cut_off_after: f64,
    pub thrust_after: f64,
    pub moment_after: f64,
    // Check 3, J: the energy of its motion against the ground, height
    // included, from cut-off, above that at contact; how much it had to
    // lose; the most it gained back after having had less, beyond what a
    // step's mean motion hides of it.
    pub energy_above: f64,
    pub energy_at_contact: f64,
    pub energy_regained: f64,
    // Check 4.
    /// The speed at contact along the ground it came down on, which on a
    /// slope a fall straight down has too.
    pub along: f64,
    pub sideways_after: f64,
    pub tipping: f64,
    /// How far the middle of its foot went along the ground from contact to
    /// where it was at the end of `rest_within`, and the most it may.
    pub slid: f64,
    pub may_slide: f64,
    // Check 5. The time it has to come to rest, and that from contact until
    // it stayed at rest for a second.
    pub rest_within: f64,
    pub rest_after: Option<f64>,
    /// How far from square to the ground after that, and from upright at the
    /// end, degrees.
    pub off_square: f64,
    pub stands_at: f64,
    // Check 6, from `rest_within` on.
    pub creep: f64,
    pub rocking: f64,
    /// Its root's mean speed there: a rocking that is there all the time.
    pub rocking_mean: f64,
    /// How long it was watched from there, s.
    pub watched: f64,
}

/// Per kg, in the frame that turns with the ground.
fn potential(c: Vec3d, ground: &Ground) -> f64 {
    -ground.mu / c.norm() - 0.5 * ground.spin * ground.spin * (c.x * c.x + c.y * c.y)
}

/// The energy of a step's motion against the turning ground (midway in the
/// step): that of its centre of mass, its turning and its height, the
/// ground's own turning counted as the frame's. For a vessel of `mass`
/// throughout: what boils off takes its share along, and is no loss of motion.
fn energy(a: &Step, b: &Step, mass: f64, inertia: &Inertia, ground: &Ground) -> f64 {
    let (v, w) = motion(a, b, inertia);
    of_motion(v, w, mass, inertia) + mass * 0.5 * (potential(a.com, ground) + potential(b.com, ground))
}

/// How a step moved it: its centre of mass's velocity, and its spin in the
/// inertia's principal axes.
fn motion(a: &Step, b: &Step, inertia: &Inertia) -> (Vec3d, Vec3d) {
    let dt = b.ut - a.ut;
    // The turn it made, as its velocity is the way it went: the spin the
    // step ended with is half a step later, and in a swing by then some of
    // the height has become spin (a few joules, back and forth).
    let conj = |q: [f64; 4]| [-q[0], -q[1], -q[2], q[3]];
    let [x, y, z, turned] = after(b.rotation, conj(a.rotation));
    let (axis, sin) = (Vec3d::new(x, y, z) * turned.signum(), Vec3d::new(x, y, z).norm());
    let spin = axis * (2.0 / dt * if sin > 1e-9 { sin.asin() / sin } else { 1.0 });
    // In root axes, then in the inertia's principal ones.
    ((b.com - a.com) / dt, rotate(conj(inertia.axes), rotate(conj(b.rotation), spin)))
}

fn of_motion(v: Vec3d, w: Vec3d, mass: f64, inertia: &Inertia) -> f64 {
    let i = inertia.principal;
    0.5 * mass * v.dot(v) + 0.5 * (i.x * w.x * w.x + i.y * w.y * w.y + i.z * w.z * w.z)
}

/// How much of a step's energy its mean motion can hide: when the push goes
/// from one edge of the foot to the other the velocity turns about within the
/// step, and the mean of two velocities has less energy than the two have on
/// average, by a quarter of that of their difference. `was` and `then` are
/// the motions of the steps on either side.
fn hidden(was: (Vec3d, Vec3d), then: (Vec3d, Vec3d), mass: f64, inertia: &Inertia) -> f64 {
    0.25 * of_motion(then.0 - was.0, then.1 - was.1, mass, inertia)
}

fn degrees_between(a: Vec3d, b: Vec3d) -> f64 {
    a.cross(b).norm().atan2(a.dot(b)).to_degrees()
}

/// How fast tipping flat may move the centre of mass sideways, m/s: the
/// vessel comes down at `down` on one edge of its foot, `lever` m from under
/// its centre of mass and `height` below it, turns about that edge (the fall
/// becomes a turn: the angular momentum about the edge is kept), and gains
/// what its weight does while it turns through `lean` radians to flat.
/// `gyration` is its radius of gyration about the axis it tips on.
pub fn tipping(down: f64, lever: f64, height: f64, lean: f64, gyration: f64, gravity: f64) -> f64 {
    let about_edge = gyration * gyration + lever * lever + height * height;
    let struck = down * lever / about_edge;
    let fallen = lever * lean.sin() + height * (1.0 - lean.cos());
    (struck * struck + 2.0 * gravity * fallen / about_edge).sqrt() * height
}

impl Landing<'_> {
    /// `sas`: it is on, and its wheels act throughout.
    pub fn figures(&self, inertia: &Inertia, ground: &Ground, sas: bool) -> Result<Figures> {
        let up = ground.normal;
        let axis = |s: &Step| rotate(s.rotation, Vec3d::new(0.0, 0.0, 1.0));
        let [b0, b1] = [&self.before[0], &self.before[1]];
        let first = self.after.first().context("no contact")?;
        // The points it stood on once it had them: the first push may be
        // from points still a few millimetres off.
        let points = |s: &Step| s.contacts.iter().map(|p| (s.com - *p).dot(up)).fold(0.0, f64::max);
        let contact_ut = b1.ut;
        let vertical = b1.com.normalize();
        let speed = |a: &Step, b: &Step| (b.com - a.com) / (b.ut - a.ut);
        let across = |v: Vec3d, n: Vec3d| (v - n * v.dot(n)).norm();
        let v = speed(b0, b1);

        let cut = self.after.iter().position(|s| !s.acted_on(sas)).context("the engine was never cut: the ground cannot be judged")?;
        let free = &self.after[cut..];
        let all: Vec<&Step> = std::iter::once(b1).chain(self.after).collect();

        // The speed of the last step, which is steady under thrust, and the
        // height at its end: no half step of falling is added to it.
        let fallen = potential(b1.com, ground) - 0.5 * (potential(b0.com, ground) + potential(b1.com, ground));
        let at_contact = energy(b0, b1, b1.mass, inertia, ground) + b1.mass * fallen;
        let (mut above, mut least, mut regained) = (f64::MIN, f64::MAX, 0.0f64);
        let moves: Vec<_> = all.windows(2).map(|w| motion(w[0], w[1], inertia)).collect();
        for (i, w) in all.windows(2).enumerate().skip(cut) {
            let e = energy(w[0], w[1], b1.mass, inertia, ground);
            above = above.max(e - at_contact);
            regained = regained.max(e - least);
            let on_either_side = (moves[i.saturating_sub(1)], moves[(i + 1).min(moves.len() - 1)]);
            least = least.min(e + hidden(on_either_side.0, on_either_side.1, b1.mass, inertia));
        }
        if above == f64::MIN {
            bail!("nothing recorded after the cut-off");
        }
        // Down to where it lies at last, at rest: what there was to lose.
        let to_lose = at_contact - energy(all[all.len() - 2], all[all.len() - 1], b1.mass, inertia, ground);

        let gravity = ground.mu / b1.com.dot(b1.com);
        let rest_within = rest_within(gravity);
        // The foot it can tip on: the farthest point that ever pushed in the
        // time it has to come to rest, from under the centre of mass.
        let lever = all
            .iter()
            .take_while(|s| s.ut <= contact_ut + rest_within)
            .flat_map(|s| s.contacts.iter().map(move |p| across(*p - s.com, up)))
            .fold(0.0, f64::max);
        let height = self.after.iter().map(points).find(|h| *h > 0.0).context("it was pushed, and touched nowhere")?;
        // About the axis it turns on most easily across its stack: the most.
        let least_across = inertia.principal.x.min(inertia.principal.y);
        let lean = degrees_between(axis(b1), up);
        let tip = tipping(-v.dot(up), lever, height, lean.to_radians(), (least_across / b1.mass).sqrt(), gravity);
        let sideways_after = all.windows(2).map(|w| across(speed(w[0], w[1]), up)).fold(0.0, f64::max);

        let moved = |w: &[&Step]| (w[1].root - w[0].root).norm() / (w[1].ut - w[0].ut);
        // At rest from the first moment it then keeps still a second.
        let mut rest_after = None;
        let mut still_from = contact_ut;
        for w in all.windows(2) {
            if moved(w) >= REST_M_S {
                still_from = w[1].ut;
            } else if w[1].ut - still_from >= 1.0 {
                rest_after = Some(still_from - contact_ut);
                break;
            }
        }
        // Where it stands: on the axis, as far down as what touched first.
        let along = across(v, up);
        let slope = degrees_between(up, vertical).to_radians();
        let low = self.after.iter().find(|s| !s.contacts.is_empty()).map_or(0.0, |s| (s.contacts[0] - s.root).dot(axis(s)));
        let middle = |s: &Step| s.root + axis(s) * low;
        let settled = all.partition_point(|s| s.ut < contact_ut + rest_within);
        let stood: Vec<&Step> = all[settled..].iter().copied().take_while(|s| s.ut <= contact_ut + rest_within + STANDS_S).collect();
        let (Some(from), Some(to)) = (stood.first(), stood.last()) else { bail!("it was not watched for {rest_within:.0} s") };
        // Not where it first kept still: it may go again. What it does after
        // this is check 6's.
        let slid = across(middle(from) - middle(b1), up);
        let speeds: Vec<f64> = stood.windows(2).map(moved).collect();
        Ok(Figures {
            contact_ut,
            down: -v.dot(vertical),
            sideways: across(v, vertical),
            lean: degrees_between(axis(b1), vertical),
            cut_off_after: self.after[cut].ut - first.ut,
            thrust_after: free.iter().map(|s| s.thrust.norm()).fold(0.0, f64::max),
            moment_after: free.iter().map(|s| s.thrust_moment.norm()).fold(0.0, f64::max),
            energy_above: above,
            energy_at_contact: to_lose,
            energy_regained: regained,
            along,
            sideways_after,
            tipping: tip,
            slid,
            may_slide: slides(along + tip, gravity, slope),
            rest_within,
            rest_after,
            off_square: degrees_between(axis(from), up),
            stands_at: degrees_between(axis(to), to.com.normalize()),
            creep: stood.iter().map(|s| (s.root - from.root).norm()).fold(0.0, f64::max),
            rocking: speeds.iter().copied().fold(0.0, f64::max),
            rocking_mean: speeds.iter().sum::<f64>() / speeds.len().max(1) as f64,
            watched: to.ut - from.ut,
        })
    }
}

/// How far a craft that `gravity` (m/s²) pulls on may slide, m, down ground
/// of `slope` (rad) that it moves along at `speed`: as far as friction takes
/// to stop it. The ground bears its weight, and at first its fall besides, so
/// on average from the first strike on friction has no less than its weight
/// to work with, though it rocks and hops meanwhile.
pub fn slides(speed: f64, gravity: f64, slope: f64) -> f64 {
    let slows = gravity * (FRICTION * slope.cos() - slope.sin());
    if slows <= 0.0 {
        return f64::INFINITY;
    }
    speed * speed / (2.0 * slows) + SETTLES_M
}

/// What a craft's foot may shift without sliding, m: feet 2 m out that come
/// down square on 3° go 2 to 3 mm to the side, and in the tick it touches in
/// a craft goes 1 mm along such a slope and 2 mm at the 0.1 m/s sideways that
/// is still fair; to the next centimetre.
const SETTLES_M: f64 = 0.01;

impl Figures {
    /// Check 1: whether the pilot brought it down as asked.
    pub fn fair(&self, asked: f64) -> bool {
        (self.down - asked).abs() < FAIR_VERTICAL_M_S && self.sideways < FAIR_SIDEWAYS_M_S && self.lean < FAIR_LEAN_DEG
    }

    /// Nothing but the ground, the air and gravity acts after the cut-off;
    /// and with `sas` its wheels.
    pub fn let_go(&self, sas: bool) -> bool {
        self.thrust_after == 0.0 && (sas || self.moment_after == 0.0)
    }

    /// Checks 3 to 6 and how far it slid: whether each holds, and what it
    /// found.
    /// A craft `on_legs` springs back by what they had stored.
    pub fn judged(&self, on_legs: bool) -> Vec<(bool, String)> {
        let rest = self.rest_after.map_or(format!("not at rest for a second at any time in {:.0} s", self.rest_within + self.watched), |t| format!("at rest after {t:.2} s"));
        let energy = if on_legs {
            (self.energy_above <= ENERGY_NOISE_J, format!("3. from cut-off its energy never rises above what it had at contact ({:+.3} J at most; it had {:.1} J to lose; its legs gave back at most {:.1} J)", self.energy_above, self.energy_at_contact, self.energy_regained))
        } else {
            (
                self.energy_above <= ENERGY_NOISE_J && self.energy_regained <= REGAINED_J,
                format!("3. from cut-off its energy never rises above what it had at contact, nor by more than {REGAINED_J} J from what it had got down to ({:+.3} J at most; it had {:.1} J to lose, and gained back at most {:.3} J)", self.energy_above, self.energy_at_contact, self.energy_regained),
            )
        };
        vec![
            energy,
            (
                self.sideways_after <= self.along + self.tipping,
                format!("4. its centre of mass goes sideways no faster than at contact and tipping flat account for ({:.4} m/s; {:.4} and {:.4})", self.sideways_after, self.along, self.tipping),
            ),
            (
                self.rest_after.is_some_and(|t| t <= self.rest_within) && self.off_square < SQUARE_DEG,
                format!("5. within {:.0} s it is at rest and square to the ground within {SQUARE_DEG} degrees ({rest}; {:.3} degrees)", self.rest_within, self.off_square),
            ),
            (
                self.creep < CREEP_M && self.rocking < REST_M_S && self.watched > STANDS_S - 0.1,
                format!("6. for the next {STANDS_S} s it creeps under 1 mm and moves under 1 mm/s ({:.3} mm; {:.3} mm/s at most, {:.3} on average, over {:.1} s)", self.creep * 1e3, self.rocking * 1e3, self.rocking_mean * 1e3, self.watched),
            ),
            (
                self.slid <= self.may_slide,
                format!("in the {:.0} s it has to come to rest it slides no farther than friction takes to stop it from the speed check 4 allows ({:.1} mm; {:.1})", self.rest_within, self.slid * 1e3, self.may_slide * 1e3),
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.02;
    const RADIUS: f64 = 600_000.0;
    const MASS: f64 = 3000.0;
    const FOOT: f64 = 2.0;
    const HALF_BASE: f64 = 0.3;

    fn body() -> Body {
        let kerbin = nova_sim::fixtures::kerbol_bodies().into_iter().find(|b| b.id.0 == 1).unwrap();
        Body::of(&kerbin)
    }

    fn inertia() -> Inertia {
        Inertia { principal: Vec3d::new(3000.0, 3000.0, 400.0), axes: [0.0, 0.0, 0.0, 1.0] }
    }

    fn ground() -> Ground {
        Ground { mu: body().mu, spin: body().spin, normal: Vec3d::new(1.0, 0.0, 0.0) }
    }

    /// A made-up landing on level ground at the equator, as the trace has
    /// it: 2 s down at 1 m/s, touching at `ut` 2, then what `then` gives
    /// for each second after: (east m, up m, lean rad).
    fn flown(then: impl Fn(f64) -> (f64, f64, f64), thrust_after: f64) -> Traced {
        let b = body();
        let mut lines = String::new();
        let mut last = 0.0;
        for tick in 0..=(70.0 / DT) as u64 {
            let ut = tick as f64 * DT;
            let t = ut - 2.0;
            let (east, up, lean) = if t < 0.0 { (0.0, -t, 0.0) } else { then(t) };
            let about = b.angle_at_zero + b.spin * ut;
            let at = turned(Vec3d::new(RADIUS + FOOT + up, east, 0.0), about);
            // Root +Z along the local up (body-fixed +X), leaned east.
            let half = (std::f64::consts::FRAC_PI_2) / 2.0;
            let (sz, cz) = ((about + lean) / 2.0).sin_cos();
            let q = after([0.0, 0.0, sz, cz], [0.0, half.sin(), 0.0, half.cos()]);
            let spin = b.spin + (lean - last) / DT;
            last = lean;
            let contacts: Vec<Value> = if t < 1e-9 {
                vec![]
            } else {
                [-HALF_BASE, HALF_BASE].iter().map(|e| { let p = turned(Vec3d::new(RADIUS, east + e, 0.0), about); serde_json::json!({"part": 1, "point": [p.x, p.y, p.z], "normal": [0, 0, 0], "depth_m": 0, "impulse_n_s": 0.0}) }).collect()
            };
            let thrust = if t < 0.03 { 29_000.0 } else { thrust_after };
            let f = turned(Vec3d::new(thrust, 0.0, 0.0), about);
            lines += &serde_json::json!({
                "tick": tick, "ut": ut, "vessel": 7, "kind": "step", "position": [at.x, at.y, at.z], "com": [at.x, at.y, at.z], "rotation": q,
                "spin": [0.0, 0.0, spin], "mass_kg": MASS, "contacts": contacts,
                "forces": {"thrust": {"force": [f.x, f.y, f.z], "moment": [0.0, 0.0, 0.0]}, "contact": {"force": [if t < 1e-9 { 0.0 } else { 29_000.0 }, 0.0, 0.0]}},
            }).to_string();
            lines.push('\n');
        }
        Traced::read(lines.as_bytes(), &b, 7).unwrap()
    }

    fn figures(then: impl Fn(f64) -> (f64, f64, f64)) -> Figures {
        flown(then, 0.0).touchdown(0.0, 68.0).unwrap().figures(&inertia(), &ground(), false).unwrap()
    }

    /// Which of checks 3 to 6 fail, and 7 for a slide.
    fn failing(f: &Figures) -> Vec<usize> {
        f.judged(false).iter().enumerate().filter(|(_, (ok, _))| !ok).map(|(i, _)| i + 3).collect()
    }

    #[test]
    fn a_craft_that_comes_down_and_stands_passes_everything() {
        let f = figures(|_| (0.0, 0.0, 0.0));
        assert!((f.down - 1.0).abs() < 1e-6 && f.sideways < 1e-6 && f.lean < 1e-6, "{f:?}");
        assert!(f.fair(1.0) && !f.fair(0.5) && f.let_go(false), "{f:?}");
        assert_eq!(failing(&f), Vec::<usize>::new(), "{f:?}");
        // The ground turns at 175 m/s under it and it is seen to stand still.
        assert!(f.rocking < 1e-6 && f.creep < 1e-6, "{f:?}");
        // What it had to lose is its fall's.
        assert!((f.energy_at_contact - 0.5 * MASS).abs() < 0.05 * MASS, "{f:?}");
    }

    #[test]
    fn a_craft_that_rocks_forever_is_never_at_rest() {
        let f = figures(|t| (0.0004 * (t * 9.0).sin(), 0.0, 0.0));
        assert_eq!(f.rest_after, None);
        assert_eq!(failing(&f), vec![5, 6], "{f:?}");
    }

    /// Begun as fast, it goes on as much longer as it weighs less.
    #[test]
    fn a_craft_has_longer_to_come_to_rest_where_it_weighs_less() {
        let t = flown(|t| (if t < 7.0 { 0.0004 * (t * 9.0).sin() } else { 0.0 }, 0.0, 0.0), 0.0);
        let on = |share: f64| t.touchdown(0.0, 69.0).unwrap().figures(&inertia(), &Ground { mu: ground().mu * share, ..ground() }, false).unwrap();
        assert!(failing(&on(1.0)).contains(&5));
        let light = on(0.5);
        assert!((light.rest_within - 2.0 * REST_WITHIN_S).abs() < 0.01 && !failing(&light).contains(&5), "{light:?}");
        assert!((rest_within(20.0) - REST_WITHIN_S).abs() < 1e-9, "never less than was asked at first");
    }

    #[test]
    fn a_craft_that_creeps_slowly_is_caught_by_how_far_it_went() {
        let f = figures(|t| (0.00005 * t, 0.0, 0.0));
        assert!(f.rocking < REST_M_S && (f.creep - 0.003).abs() < 1e-4, "{f:?}");
        assert_eq!(failing(&f), vec![6], "{f:?}");
    }

    #[test]
    fn a_craft_thrown_up_by_the_ground_has_gained_energy() {
        // Off the ground at 1.5 m/s, having come down at 1.
        let g = 9.8;
        let f = figures(|t| (0.0, if t < 3.0 / g { 1.5 * t - 0.5 * g * t * t } else { 0.0 }, 0.0));
        assert!(f.energy_above > 0.5 * MASS, "{f:?}");
        assert!(failing(&f).contains(&3), "{f:?}");
        // At the same speed it came down with, it has only bounced.
        let f = figures(|t| (0.0, if t < 1.9 / g { 0.95 * t - 0.5 * g * t * t } else { 0.0 }, 0.0));
        assert!(!failing(&f).contains(&3), "{f:?}");
    }

    #[test]
    fn a_craft_that_moves_again_by_itself_has_gained_energy() {
        // Far less than it came down with; but it had come to rest.
        let f = figures(|t| (if t > 1.0 && t < 1.7 { 0.01 * ((t - 1.0) * 9.0).sin() } else { 0.0 }, 0.0, 0.0));
        assert!(f.energy_above < 0.0 && f.energy_regained > 5.0, "{f:?}");
        assert!(failing(&f).contains(&3), "{f:?}");
        // One that goes to and fro at one speed has the same energy all the
        // time, wherever in a step it turns about.
        let f = figures(|t| {
            let there = t % 0.731;
            (0.05 * there.min(0.731 - there), 0.0, 0.0)
        });
        assert!(f.energy_regained < 1e-3, "{f:?}");
        assert!(!failing(&f).contains(&3), "{f:?}");
    }

    #[test]
    fn a_craft_kicked_sideways_moves_faster_than_tipping_explains() {
        let f = figures(|t| (0.5 * t.min(0.5), 0.0, 0.0));
        assert!((f.sideways_after - 0.5).abs() < 1e-6 && f.tipping < 0.4, "{f:?}");
        assert!(failing(&f).contains(&4), "{f:?}");
    }

    /// Straight down on a slope is sideways along it: that speed it had.
    #[test]
    fn what_a_slope_makes_of_a_fall_is_no_kick() {
        let slope = 0.05f64;
        let g = Ground { normal: Vec3d::new(slope.cos(), slope.sin(), 0.0), ..ground() };
        let t = flown(|_| (0.0, 0.0, 0.0), 0.0);
        let f = t.touchdown(0.0, 68.0).unwrap().figures(&inertia(), &g, false).unwrap();
        assert!(f.sideways < 1e-6 && f.fair(1.0), "to the pilot it came straight down: {f:?}");
        assert!((f.along - slope.sin()).abs() < 1e-6, "{f:?}");
        let after = |v: f64| !failing(&Figures { sideways_after: v, ..f }).contains(&4);
        assert!(after(f.tipping + 0.9 * slope.sin()) && !after(f.tipping + 1.1 * slope.sin()), "{f:?}");
    }

    /// Slower than check 4 allows, and at rest in time: a slide all the same.
    #[test]
    fn a_craft_that_slides_a_while_and_stops_has_slid() {
        let f = figures(|t| (0.05 * t.min(3.0), 0.0, 0.0));
        assert!((f.slid - 0.15).abs() < 1e-3, "{f:?}");
        assert_eq!(failing(&f), vec![7], "{f:?}");
        // One that kept still a while first has slid as far.
        let f = figures(|t| (0.05 * (t - 1.5).clamp(0.0, 3.0), 0.0, 0.0));
        assert!((f.slid - 0.15).abs() < 1e-3 && f.rest_after.is_some_and(|t| t < 0.1), "{f:?}");
        assert!(failing(&f).contains(&7), "{f:?}");
        // Rocking on a foot that stays where it is is none.
        let f = figures(|t| {
            let lean = if t < 3.0 { 0.01 * (t * 4.0).sin() } else { 0.01 * 12f64.sin() };
            (FOOT * lean, 0.0, lean)
        });
        assert!(f.slid < 1e-3 && !failing(&f).contains(&7), "{f:?}");
    }

    /// As far as friction lets it go from the speed it may have: a quarter
    /// for half the speed, farther where it weighs less or the ground falls,
    /// and nowhere at rest where the ground is as steep as friction holds.
    #[test]
    fn a_slide_may_be_as_long_as_friction_makes_it() {
        let d = |v, g, slope| slides(v, g, slope) - SETTLES_M;
        assert!((d(1.0, 9.81, 0.0) - 1.0 / (2.0 * FRICTION * 9.81)).abs() < 1e-12);
        assert!((d(0.5, 9.81, 0.0) * 4.0 - d(1.0, 9.81, 0.0)).abs() < 1e-12);
        assert!((d(1.0, 1.635, 0.0) - 6.0 * d(1.0, 9.81, 0.0)).abs() < 1e-9);
        assert!(d(1.0, 1.6, 0.05) > d(1.0, 1.6, 0.0));
        assert!(slides(0.1, 1.6, FRICTION.atan() + 0.01).is_infinite());
    }

    #[test]
    fn a_vessel_never_in_the_physics_has_no_steps_and_a_torn_trace_is_an_error() {
        let b = body();
        let other = r#"{"kind": "crash", "vessel": 8, "ut": 1.0}"#;
        assert!(Traced::any(other.as_bytes(), &b, 7).unwrap().steps.is_empty());
        assert!(Traced::read(other.as_bytes(), &b, 7).is_err());
        assert!(Traced::any(&br#"{"kind": "step", "vess"#[..], &b, 7).is_err());
    }

    #[test]
    fn a_craft_left_leaning_is_not_square() {
        // About its foot, which stays where it is.
        let f = figures(|t| {
            let lean = 0.01 * (t / 0.5).min(1.0);
            (FOOT * lean, 0.0, lean)
        });
        assert!((f.off_square - 0.573).abs() < 0.01, "{f:?}");
        assert_eq!(failing(&f), vec![5], "{f:?}");
    }

    #[test]
    fn a_ground_that_leans_wants_a_craft_that_leans_with_it() {
        let lean = 0.01f64;
        let t = flown(|t| (0.0, 0.0, lean * (t / 0.5).min(1.0)), 0.0);
        let g = Ground { normal: Vec3d::new(lean.cos(), lean.sin(), 0.0), ..ground() };
        let f = t.touchdown(0.0, 68.0).unwrap().figures(&inertia(), &g, false).unwrap();
        assert!(f.off_square < 0.001 && f.lean < 0.001, "{f:?}");
    }

    #[test]
    fn a_craft_still_held_by_its_engine_cannot_be_judged() {
        let t = flown(|_| (0.0, 0.0, 0.0), 10.0);
        for sas in [false, true] {
            assert!(t.touchdown(0.0, 68.0).unwrap().figures(&inertia(), &ground(), sas).is_err());
        }
    }

    #[test]
    fn a_trace_with_no_landing_has_none() {
        let t = flown(|_| (0.0, 0.0, 0.0), 0.0);
        assert!(t.touchdown(0.0, 1.5).is_err());
        assert!(t.touchdown(10.0, 60.0).is_err(), "it stands: that is no touchdown");
    }

    /// What a craft that broke does is judged while it is whole: the jump
    /// of its centre of mass as parts go is no motion.
    #[test]
    fn a_loss_ends_what_is_judged() {
        let mut t = flown(|t| (if t > 20.0 { 5.0 } else { 0.0 }, 0.0, 0.0), 0.0);
        let f = |t: &Traced| t.touchdown(0.0, 68.0).unwrap().figures(&inertia(), &ground(), false).unwrap();
        assert!(f(&t).energy_above > 1e6);
        t.losses.push((22.0, "a part".into()));
        let cut = f(&t);
        assert!(cut.energy_above < 0.0 && cut.sideways_after < 1e-6, "{cut:?}");
        assert!(failing(&cut).contains(&6), "it did not stand for the time asked: {cut:?}");
    }

    /// A swing that grows is told from one that dies down.
    #[test]
    fn a_growing_swing_shows_in_its_leans() {
        let swing = |grow: f64| flown(move |t| (0.0, 0.0, 0.01 * (grow * t).exp() * (t * 6.0).sin()), 0.0).touchdown(0.0, 69.0).unwrap().stood(&ground());
        let leans = |s: &Stood| s.lean.iter().map(|l| l.unwrap()).collect::<Vec<_>>();
        let (grows, dies) = (swing(0.05), swing(-0.05));
        assert!(leans(&grows).windows(2).all(|w| w[1] > w[0]), "{grows:?}");
        assert!(leans(&dies).windows(2).all(|w| w[1] < w[0]), "{dies:?}");
    }

    /// Sliding and leaning are told apart: the foot is where it touches.
    #[test]
    fn a_slide_moves_the_foot() {
        let s = flown(|t| (0.2 * t.min(0.5), 0.0, 0.0), 0.0).touchdown(0.0, 69.0).unwrap().stood(&ground());
        assert!((s.slid - 0.1).abs() < 0.005 && (s.went - 0.1).abs() < 0.005 && (s.sideways - 0.2).abs() < 1e-6, "{s:?}");
    }

    /// Tipping can give no more than the fall and the drop to flat hold.
    #[test]
    fn tipping_gives_no_more_than_there_was() {
        for down in [0.0, 0.5, 2.0] {
            for lever in [0.0, 0.3, 1.0] {
                for lean in [0.0f64, 0.01, 0.1] {
                    let (height, gravity) = (2.0, 9.8);
                    let v = tipping(down, lever, height, lean, 1.0, gravity);
                    let had = 0.5 * down * down + gravity * (lever * lean.sin() + height * (1.0 - lean.cos()));
                    assert!(0.5 * v * v <= had + 1e-12, "{down} {lever} {lean}: {v}");
                }
            }
        }
        assert_eq!(tipping(2.0, 0.0, 2.0, 0.0, 1.0, 9.8), 0.0, "square onto a point under it, nothing tips");
    }
}
