using System;
using System.Collections.Generic;
using Nova.Protocol.Realtime;

namespace Nova.Client.Viewer {

  // The playout of the real-time channel's snapshots (design 2026-12-17
  // server physics §5.7; architecture §5.11; the viewer notes,
  // docs/research/2026-12-17-ksp-as-networked-viewer.md §1–§4): a clock in
  // the server's time, and every materialised vessel's pose at it. Ported
  // from the viewer spike's Core/Viewer.cs; its Rust twin, which the
  // scripted client runs, is tools/scripted-client/src/viewer.rs. Plain
  // .NET (no UnityEngine, no KSP): `just viewer-cases` replays a recorded
  // stream through it (plugins/Nova.ViewerCases).
  //
  // - Baseline: the earliest-arrival offset of server time from the
  //   client's clock, the largest `server_time − arrival` seen, forgotten
  //   at 1 ms a second.
  // - Delay: one snapshot interval, plus the 99th percentile over the last
  //   3 s of each arrival's lateness against the baseline, plus 1 ms. Only
  //   what is surely late counts: a snapshot that waited in the socket while
  //   the client's own process stood (Arrival.Since) is late by no more than
  //   it was before that. The Rust twin leaves this rule out: the process it
  //   runs in loads no scenes, and it is given one arrival time.
  // - Clock: render τ = wall + offset, the offset pulled toward
  //   `baseline − delay` at up to ±2 % of real time with a gain of 2/s, and
  //   snapped to it only when more than 250 ms off.
  // - Pose: between the two snapshots around τ, position a cubic Hermite
  //   through their positions and velocities and attitude a Hermite in
  //   rotation vectors through their attitudes and spins; never across a
  //   `cut` or a change of structure revision. One that leaves the vessel
  //   where it was (an impulse, a split) happened as the span began: the
  //   vessel goes straight from the one place to the other. Across one that
  //   puts it somewhere else the motion before it is carried on; past the newest snapshot, extrapolated with its
  //   acceleration and spin for at most 0.5 s (one cut snapshot after
  //   snapshot, with what those cuts make of its velocity: Pushed); before
  //   the oldest, the oldest.
  // - Corrections: when new data moves a pose that was drawn from an
  //   extrapolation, the difference is carried as an offset decaying with a
  //   60 ms half-life; an interpolated pose meets the next segment smoothly
  //   and is never corrected; and nothing is carried across a cut that puts
  //   the vessel somewhere else, which is drawn as the jump it is (one that
  //   only changes its velocity, an impulse or a split, is no jump).
  // - Lead (for tagging input, Realtime.Tag): how much later than the
  //   baseline says a sample reaches the server, from the snapshots' echo
  //   of the newest client packet: the 99th percentile over 3 s, plus 1 ms,
  //   plus one input interval.
  // - A clock that held (a pause: the server sends nothing while its clock
  //   stands, and its time stands with it): the client that resumes calls
  //   Restart; a pause it did not ask for is found when every arrival for
  //   a second has an offset below the baseline by more than the snap, and
  //   the statistics restart from them (Restarts counts both). Without it
  //   the baseline, forgotten at 1 ms a second, would keep the tags and the
  //   prediction a pause's length ahead. A snapshot merely late (a burst
  //   follows it) is not a pause.
  // - The flown vessel, given a Prediction, is drawn from it where it holds
  //   and from the playout where it does not, the corrections the same.
  // - Instants: what is drawn has an instant of its own (Instant), the
  //   scene's (Tau, Ut) and each vessel's, which only goes forward. Where
  //   it belongs is the playout clock's time, or the prediction's for the
  //   flown vessel while it is predicted. When that moves at once (the
  //   clocks restart after a pause, the prediction gives way or takes over)
  //   the instant goes on from where it was and eases there, running at
  //   half to one and a half times real time; the pose is the vessel's at
  //   that instant, whichever source has it. While there is nothing to go
  //   on from (a restart, no snapshot yet) what was drawn stands.
  // - Staging: the drawing stands too from the press until what the stage
  //   did has arrived (Hold, StageHold.cs), the clocks and the input's tags
  //   running on underneath. A piece that parts from a vessel is drawn from
  //   then on at that vessel's instant (Part): the stage left behind is seen
  //   where it is to the flown vessel, not where it was a prediction's lead
  //   ago. Before the first snapshot of the new structure the pieces are
  //   where they were in the whole.
  //
  // - Pace: server time is tick × 0.02 s, and the server runs more ticks a
  //   second at physics warp (architecture §6): its time then passes at the
  //   warp rate times real time, and a UT second is a server second; above
  //   physics warp ticks are 50 a second and each covers the rate's UT. So
  //   the clock and every offset above are kept on the wall scaled by the
  //   pace the newest snapshot gives (Paced), and a change of pace restarts
  //   the statistics as a pause does; poses are carried at the UT a server
  //   second covers (Rate).
  //
  // Times are seconds: `wall` on the client's monotonic clock (Clock.Now,
  // the receive thread's stamps), τ in server time (tick × 0.02 s). Not
  // thread-safe: one thread (KSP's main) calls it.

  public struct Pose {
    public Vec3 Position, Velocity;
    public Quat Rotation;
    public Vec3 AngularVelocity;
  }

  public enum PoseMode {
    Interpolated,
    Extrapolated,
    // Past the newest snapshot by more than the cap: held at the cap.
    Capped,
    // Older than anything held: the oldest snapshot as it is.
    Held,
    // The flown vessel, ahead of the stream (Prediction).
    Predicted,
  }

  public struct Drawn {
    public Pose Pose;
    public PoseMode Mode;
    // The server time the pose is for, and the UT there.
    public double Tau, Ut;
    // The structure revision of the motion it was drawn from: a client
    // holding another structure for the vessel does not place it so.
    public ulong Revision;
    // The body its position is relative to (VesselMotion.body).
    public uint Body;
    // The correction in Pose's rotation, still decaying: a rotation vector,
    // inertial frame, radians (the tests take it out again).
    public Vec3 Correction;
  }

  // A snapshot and when it arrived, on the client's clock: at `At`, or, if
  // the receive thread had been standing when it found it, at some moment
  // from `Since` to `At` (ReceiveWatch).
  public struct Arrival {
    public Snapshot Snapshot;
    public double At, Since;
    public Arrival(Snapshot s, double at) : this(s, at, at) { }
    public Arrival(Snapshot s, double at, double since) { Snapshot = s; At = at; Since = since; }
  }

  public sealed class PlayoutSettings {
    // The server's step, seconds.
    public const double Dt = 0.02;
    public double Window = 3.0;
    // Above it, warp is on rails: ticks are 50 a second (architecture §6).
    public const double MaxPhysicsWarp = 4.0;
    public double Safety = 0.001;
    public double LeadExtra = Dt;
    public double LeadUnknown = 0.1;
    public double SlewMax = 0.02;
    public double SlewGain = 2.0;
    public double Snap = 0.25;
    public double MaxExtrapolate = 0.5;
    public double HalfLife = 0.06;
    // How much of the past is kept to draw from, server seconds.
    public double Keep = 2.0;
    // How long every arrival must be a pause's worth late before the
    // statistics restart from them, seconds.
    public double LowFor = 1.0;
  }

  public sealed class Playout {
    public readonly PlayoutSettings Settings;

    struct Stamped { public double At, Value; public Stamped(double at, double v) { At = at; Value = v; } }

    sealed class Correction {
      public Vec3 Position, Rotation;
      // The last pose drawn could be contradicted by new data.
      public bool Open;
    }

    uint epoch;
    // Snapshots of the epoch, ascending tick, one per tick.
    List<Snapshot> buffer = new List<Snapshot>();
    // What was held before a frame's snapshots, while they are compared.
    List<Snapshot> bufferBefore = new List<Snapshot>();
    readonly Queue<Stamped> arrivals = new Queue<Stamped>();
    readonly Queue<Stamped> echoes = new Queue<Stamped>();
    readonly List<double> scratch = new List<double>();
    bool hasBaseline;
    double baseline, baselineAt;
    double lastEcho = double.NaN;
    bool hasOffset;
    double playOffset;
    bool hasWall;
    double lastWall;
    // Since when every arrival's offset has been below the baseline by more
    // than the snap, and the highest of them.
    bool low;
    double lowSince, lowHigh;
    // When the newest arrival came, and the highest offset since the last
    // silence (StageHold.Silence).
    double heardAt = double.NaN, sinceSilence;
    readonly Dictionary<uint, Correction> corrections = new Dictionary<uint, Correction>();

    // The server time something is drawn at. It goes forward with the
    // paced wall; `Carry` is how far it is from where it belongs.
    sealed class Instant {
      public double Shown = double.NaN, Carry;
      public long Source = -1;
      // The frame it was last moved in.
      public long Frame;
      // It was put where it belongs in one go: too far off to ease.
      public bool Leapt;

      // `dt` on, toward `target`, the time it belongs at as `source` has it:
      // another source than the last time's may have it anywhere.
      // Never past `end`, where nothing is drawn further: it stands there.
      public double Step(double target, long source, double dt, double leap, double end) {
        Leapt = false;
        if (double.IsNaN(Shown)) Carry = 0;
        else if (source != Source) Carry = Shown + dt - target;
        else Carry -= Num.Clamp(EaseGain * Carry, -EaseMax, EaseMax) * dt;
        if (Math.Abs(Carry) > leap) { Carry = 0; Leapt = true; }
        if (Math.Abs(Carry) < 1e-7) Carry = 0;
        Source = source;
        if (target + Carry > end) Carry = (Shown > end ? Shown : Math.Min(end, target + Carry)) - target;
        return Shown = target + Carry;
      }
    }
    // An instant's error halves in 0.35 s, at no more than half of real
    // time; one further off than EaseLeap (real seconds) is not eased.
    const double EaseGain = 2.0, EaseMax = 0.5, EaseLeap = 1.5;
    Instant scene = new Instant();

    // The stage under way, if any.
    public readonly StageHold Hold = new StageHold();
    // The structure revision the client holds for each vessel, set by it.
    // The vessel a split leaves its id to keeps its root part, which is what
    // a motion is of: one of an older structure is this one's as well.
    public readonly Dictionary<uint, ulong> Structure = new Dictionary<uint, ulong>();
    // Which vessel each piece parted from, and the vessels that were one:
    // each one's group, named by the first.
    readonly Dictionary<uint, uint> parents = new Dictionary<uint, uint>();
    readonly Dictionary<uint, uint> groups = new Dictionary<uint, uint>();
    readonly Dictionary<uint, Instant> instants = new Dictionary<uint, Instant>();
    // The poses the last frame drew.
    readonly Dictionary<uint, Drawn> shown = new Dictionary<uint, Drawn>();
    // How often the drawing stood and went on, and whether it stands.
    long resumes, frames;
    bool stood;
    // The last Frame's wall (NaN: none since a restart).
    double frameWall = double.NaN;
    long predictionRestarts;
    // Server seconds per wall second, and where the paced clock stood when
    // it last changed (NaN wall: never; Paced is the wall itself).
    double pace = 1, paceWall = double.NaN, pacedAt;

    // Statistics.
    public double Interval = PlayoutSettings.Dt, Spread, Lead, Delay;
    public long Received, Stale, Duplicates, OutOfOrder, Snaps, Restarts, PaceChanges;

    public Playout(PlayoutSettings settings = null) {
      Settings = settings ?? new PlayoutSettings();
      Lead = Settings.LeadUnknown;
    }

    public uint Epoch => epoch;
    public bool HasBaseline => hasBaseline;
    public double Baseline => baseline;
    public Snapshot Newest => buffer.Count > 0 ? buffer[buffer.Count - 1] : null;
    public int Count => buffer.Count;
    // The render time the last Frame drew the scene at, and the UT there
    // (NaN before any).
    public double Tau { get; private set; } = double.NaN;
    public double Ut { get; private set; } = double.NaN;

    // The control channel's timeline (Reconcile.epoch): anything older is
    // dropped from here on. Only ever moves forward.
    public void SetEpoch(uint e) {
      if (e > epoch) NewEpoch(e);
    }

    void NewEpoch(uint e) {
      // A new timeline: nothing of the old one is drawn.
      epoch = e;
      buffer.Clear();
      corrections.Clear();
      scene = new Instant();
      instants.Clear();
      shown.Clear();
      stood = false;
      Hold.Cancel();
      Structure.Clear();
      parents.Clear();
      groups.Clear();
    }

    // `child` has parted from `parent` (a structure directive): it is drawn
    // from its parent's instant on, and from where it was in it.
    public void Part(uint parent, uint child) {
      if (parent == child || parents.ContainsKey(child)) return;
      parents[child] = parent;
      if (!groups.TryGetValue(parent, out uint group)) groups[parent] = group = parent;
      groups[child] = group;
    }

    // The stage command `id` was sent: the drawing stands until what it did
    // has arrived. Not on rails: nothing is predicted there.
    public void Stage(uint id) {
      if (Newest != null && Newest.WarpRate > PlayoutSettings.MaxPhysicsWarp) return;
      Hold.Press(id);
    }

    // The server's clock starts again after holding (the client resumed
    // it): what was measured of it before is of another clock. The caller
    // drops the samples it sent for it (Realtime.Sent) when Restarts moves.
    // The playout clock's offset is of the old clock too: kept, a pause too
    // short for the clock to snap would leave it a pause's length ahead of
    // the stream. What is drawn stands until the first snapshot after.
    public void Restart() {
      RestartStatistics();
      hasOffset = false;
      stood = true;
      frameWall = double.NaN;
    }

    void RestartStatistics() {
      hasBaseline = false;
      arrivals.Clear();
      echoes.Clear();
      lastEcho = double.NaN;
      low = false;
      Lead = Settings.LeadUnknown;
      Spread = 0;
      Restarts++;
    }

    // The server stood while it carried out a stage, and its clock with it:
    // everything since is late by that much, and nothing will make it up. A
    // packet merely late is followed by others that are not.
    void Resync() {
      if (!hasBaseline || sinceSilence >= baseline - Slip) return;
      double high = sinceSilence, at = heardAt, lead = Lead;
      RestartStatistics();
      // How long a sample travels is the network's, which did not stand.
      Lead = lead;
      baseline = high; baselineAt = at; hasBaseline = true;
      hasOffset = false;
    }
    // Less than this is within what the delay takes up, seconds.
    const double Slip = 0.03;

    // How many server seconds a wall second is while `s` is the newest:
    // the warp rate at physics warp and below real time (that many times
    // 50 ticks a second), 1 above (50 ticks a second).
    public static double PaceOf(Snapshot s) =>
      s.WarpRate > 0 && s.WarpRate <= PlayoutSettings.MaxPhysicsWarp ? s.WarpRate : 1.0;

    // `wall` on the paced clock: the wall scaled by the server's pace since
    // the pace last changed.
    public double Paced(double wall) => double.IsNaN(paceWall) ? wall : pacedAt + (wall - paceWall) * pace;

    // A snapshot that arrived at `wall` gives the pace: a new one restarts
    // the statistics, which were of the clock at the old one.
    void Pace(Snapshot s, double wall) {
      double p = PaceOf(s);
      if (p == pace) return;
      pacedAt = Paced(wall);
      paceWall = wall;
      pace = p;
      PaceChanges++;
      RestartStatistics();
    }

    // A snapshot that arrived at `wall`, taken in (no frame drawn). False
    // if it was not: of an older timeline, or not a usable snapshot.
    public bool Observe(Snapshot s, double wall) => Observe(new Arrival(s, wall));

    public bool Observe(Arrival a) {
      Snapshot s = a.Snapshot;
      if (!Stats(s, a.At, a.Since)) return false;
      Insert(s);
      return true;
    }

    // Whether a snapshot can be used at all: what is malformed but parsed
    // (no finite time, a vessel without a finite place) is dropped whole.
    static bool Usable(Snapshot s) {
      if (s == null || !Num.IsFinite(s.ServerTime) || !Num.IsFinite(s.Ut) || !Num.IsFinite(s.WarpRate)) return false;
      foreach (VesselMotion m in s.Vessels) {
        if (m == null) return false;
        Pose p = PoseOf(m);
        if (!p.Position.IsFinite || !p.Velocity.IsFinite || !p.AngularVelocity.IsFinite || !Acceleration(m).IsFinite) return false;
      }
      return true;
    }

    bool Stats(Snapshot s, double wall, double since) {
      if (!Usable(s) || !Num.IsFinite(wall)) return false;
      if (s.Epoch < epoch) { Stale++; return false; }
      if (s.Epoch > epoch) NewEpoch(s.Epoch);
      Received++;
      Pace(s, wall);
      double o = s.ServerTime - Paced(wall);
      // The highest it can be: what the client did not hear for standing
      // itself is not late by it.
      double most = Math.Max(o, s.ServerTime - Paced(since));
      sinceSilence = wall - heardAt < StageHold.Silence ? Math.Max(sinceSilence, o) : o;
      heardAt = double.IsNaN(heardAt) ? wall : Math.Max(heardAt, wall);
      // The server's clock held: every offset since is lower by the pause.
      if (hasBaseline && o < baseline - Settings.Snap) {
        if (!low && most < baseline - Settings.Snap) { low = true; lowSince = wall; lowHigh = o; }
        lowHigh = Math.Max(lowHigh, o);
        if (low && wall - lowSince >= Settings.LowFor) {
          double high = lowHigh;
          RestartStatistics();
          baseline = high; baselineAt = wall; hasBaseline = true;
        }
      } else {
        low = false;
      }
      if (!hasBaseline) {
        baseline = o; baselineAt = wall; hasBaseline = true;
      } else {
        baseline = Math.Max(o, baseline - 0.001 * Math.Max(0, wall - baselineAt));
        baselineAt = Math.Max(baselineAt, wall);
      }
      arrivals.Enqueue(new Stamped(wall, most));
      if (s.EchoClientTime != 0 && s.EchoClientTime != lastEcho && Num.IsFinite(s.EchoClientTime)) {
        lastEcho = s.EchoClientTime;
        double late = s.EchoArrivedTick * PlayoutSettings.Dt - (Paced(s.EchoClientTime) + baseline);
        echoes.Enqueue(new Stamped(wall, late));
      }
      while (arrivals.Count > 0 && arrivals.Peek().At < wall - Settings.Window) arrivals.Dequeue();
      while (echoes.Count > 0 && echoes.Peek().At < wall - Settings.Window) echoes.Dequeue();
      scratch.Clear();
      foreach (Stamped a in arrivals) scratch.Add(Math.Max(0, baseline - a.Value));
      Spread = P99(scratch);
      if (echoes.Count == 0) {
        Lead = Settings.LeadUnknown;
      } else {
        scratch.Clear();
        foreach (Stamped e in echoes) scratch.Add(e.Value);
        Lead = P99(scratch) + Settings.Safety + Settings.LeadExtra;
      }
      return true;
    }

    static double P99(List<double> xs) {
      if (xs.Count == 0) return 0;
      xs.Sort();
      return xs[Math.Min(xs.Count - 1, (int)(xs.Count * 0.99))];
    }

    // Hold a snapshot of the current timeline in tick order; false if it
    // was not held (a duplicate of a tick held).
    bool Insert(Snapshot s) {
      int i = buffer.Count;
      while (i > 0 && buffer[i - 1].Tick > s.Tick) i--;
      if (i > 0 && buffer[i - 1].Tick == s.Tick) { Duplicates++; return false; }
      if (i < buffer.Count) OutOfOrder++;
      buffer.Insert(i, s);
      double newest = buffer[buffer.Count - 1].ServerTime;
      int keep = 0;
      while (keep < buffer.Count - 2 && buffer[keep].ServerTime < newest - Settings.Keep) keep++;
      if (keep > 0) buffer.RemoveRange(0, keep);
      double iv = double.MaxValue;
      for (int k = 1; k < buffer.Count; k++) {
        double d = buffer[k].ServerTime - buffer[k - 1].ServerTime;
        if (d > 1e-6 && d < iv) iv = d;
      }
      if (iv != double.MaxValue) Interval = iv;
      return true;
    }

    // Move the clock to `wall`: the render time, or NaN before any
    // snapshot.
    public double Clock(double wall) {
      if (!hasBaseline) return double.NaN;
      double dw = hasWall ? Math.Max(0, Paced(wall) - Paced(lastWall)) : 0;
      hasWall = true;
      lastWall = wall;
      Delay = Interval + Spread + Settings.Safety;
      double target = baseline - Delay;
      if (!hasOffset || Math.Abs(target - playOffset) > Settings.Snap) {
        if (hasOffset) Snaps++;
        playOffset = target;
        hasOffset = true;
      } else {
        playOffset += Num.Clamp(Settings.SlewGain * (target - playOffset), -Settings.SlewMax, Settings.SlewMax) * dw;
      }
      return Paced(wall) + playOffset;
    }

    // ---- Poses --------------------------------------------------------------

    static Vec3 V(Vec3d v) => v == null ? Vec3.Zero : new Vec3(v.X, v.Y, v.Z);
    static Vec3 V(Vec3f v) => v == null ? Vec3.Zero : new Vec3(v.X, v.Y, v.Z);

    public static Vec3 Acceleration(VesselMotion m) => V(m.Acceleration);

    // A snapshot's motion as a pose.
    public static Pose PoseOf(VesselMotion m) {
      Quatd q = m.Rotation;
      return new Pose {
        Position = V(m.Position),
        Velocity = V(m.Velocity),
        Rotation = q == null ? Quat.Identity : new Quat(q.X, q.Y, q.Z, q.W).Normalized(),
        AngularVelocity = V(m.AngularVelocity),
      };
    }

    static VesselMotion Find(Snapshot s, uint vessel) {
      foreach (VesselMotion m in s.Vessels) if (m.Vessel == vessel) return m;
      return null;
    }

    // `m`'s motion carried on for `dt` of UT.
    static Pose Carry(VesselMotion m, double dt) => Carry(m, dt, Acceleration(m));

    static Pose Carry(VesselMotion m, double dt, Vec3 a) {
      Pose p = PoseOf(m);
      return new Pose {
        Position = p.Position + p.Velocity * dt + a * (0.5 * dt * dt),
        Velocity = p.Velocity + a * dt,
        Rotation = (Quat.Exp(p.AngularVelocity * dt) * p.Rotation).Normalized(),
        AngularVelocity = p.AngularVelocity,
      };
    }

    // `vessel`'s acceleration at the snapshot `at`. One that is cut says
    // none: an impulse is no acceleration. But impulse after impulse, tick
    // after tick, is one: the stage left behind pressing on the piece the
    // air brakes, tens of m/s². It is what they made of the velocity over
    // the last few.
    Vec3 Pushed(int at, uint vessel) {
      VesselMotion m = Find(buffer[at], vessel);
      if (!m.Cut || Rate(buffer[at]) != 1) return Acceleration(m);
      int first = at;
      for (int k = at - 1; k >= 0 && at - k <= PushedOver; k--) {
        VesselMotion before = Find(buffer[k], vessel);
        if (before == null || !before.Cut || before.Body != m.Body || before.StructureRevision != m.StructureRevision || Displaced(buffer[k + 1], vessel)) break;
        first = k;
      }
      if (at - first < 2) return Acceleration(m);
      return (V(m.Velocity) - V(Find(buffer[first], vessel).Velocity)) * (1 / (buffer[at].ServerTime - buffer[first].ServerTime));
    }
    // Snapshots back.
    const int PushedOver = 5;

    // UT seconds per server second while `s` is the newest: the warp rate
    // on rails, 1 at physics warp and below (each tick one step of UT).
    public static double Rate(Snapshot s) => s.WarpRate > PlayoutSettings.MaxPhysicsWarp ? s.WarpRate : 1.0;

    // `vessel`'s pose at server time `tau` from the snapshots held; false
    // if no snapshot held has it.
    public bool Sample(uint vessel, double tau, out Drawn drawn) {
      drawn = default(Drawn);
      // The newest and the two around τ, among the snapshots that have it.
      int last = buffer.Count - 1;
      while (last >= 0 && Find(buffer[last], vessel) == null) last--;
      if (last < 0) return false;
      Snapshot ls = buffer[last];
      if (tau >= ls.ServerTime) {
        double dt = (tau - ls.ServerTime) * Rate(ls);
        PoseMode mode = PoseMode.Extrapolated;
        if (dt > Settings.MaxExtrapolate) { dt = Settings.MaxExtrapolate; mode = PoseMode.Capped; }
        VesselMotion lm = Find(ls, vessel);
        drawn = new Drawn { Pose = Carry(lm, dt, Pushed(last, vessel)), Mode = mode, Tau = tau, Ut = ls.Ut + dt, Revision = lm.StructureRevision, Body = lm.Body };
        return true;
      }
      // The latest snapshot at or before τ that has the vessel, and the
      // next after it.
      int c = last, a = -1;
      for (int k = last - 1; k >= 0; k--) {
        if (Find(buffer[k], vessel) == null) continue;
        if (buffer[k].ServerTime <= tau) { a = k; break; }
        c = k;
      }
      if (a < 0) {
        Snapshot fs = buffer[c];
        VesselMotion fm = Find(fs, vessel);
        if (parents.TryGetValue(vessel, out uint parent) && Find(fs, parent) is VesselMotion pm && Sample(parent, tau, out Drawn whole)) {
          // Not yet a vessel: where it was in the one it parted from.
          Pose child = PoseOf(fm), root = PoseOf(pm), then = whole.Pose;
          Quat turn = then.Rotation * root.Rotation.Conj;
          Vec3 arm = turn.Rotate(child.Position - root.Position);
          drawn = whole;
          drawn.Pose.Position = then.Position + arm;
          drawn.Pose.Velocity = then.Velocity + then.AngularVelocity.Cross(arm);
          drawn.Pose.Rotation = (turn * child.Rotation).Normalized();
          drawn.Revision = fm.StructureRevision;
          return true;
        }
        drawn = new Drawn { Pose = PoseOf(fm), Mode = PoseMode.Held, Tau = tau, Ut = fs.Ut, Revision = fm.StructureRevision, Body = fm.Body };
        return true;
      }
      Snapshot sa = buffer[a], sc = buffer[c];
      VesselMotion ma = Find(sa, vessel), mc = Find(sc, vessel);
      if (mc.Cut || ma.StructureRevision != mc.StructureRevision) {
        double span = sc.Ut - sa.Ut, dt = (tau - sa.ServerTime) * Rate(sa);
        if (span > 0 && span <= Settings.MaxExtrapolate && !Displaced(ma, mc, span)) {
          // The server moves a vessel through a tick at the speed the
          // tick's impulses leave it. Carried on as it went before, it
          // would be behind at the next snapshot by all they made in the
          // tick, and jump.
          Pose from = PoseOf(ma), to = PoseOf(mc);
          double part = (tau - sa.ServerTime) / (sc.ServerTime - sa.ServerTime);
          Vec3 velocity = (to.Position - from.Position) * (1 / span), turn = (to.Rotation * from.Rotation.Conj).Log();
          drawn = new Drawn {
            Pose = new Pose {
              Position = from.Position + velocity * (part * span), Velocity = velocity,
              Rotation = (Quat.Exp(turn * part) * from.Rotation).Normalized(), AngularVelocity = turn * (1 / span),
            },
            Mode = PoseMode.Interpolated, Tau = tau, Ut = sa.Ut + part * span, Revision = ma.StructureRevision, Body = ma.Body,
          };
          return true;
        }
        // Not across a jump: the motion before it, carried on, as far as
        // any extrapolation goes.
        PoseMode mode = PoseMode.Extrapolated;
        if (dt > Settings.MaxExtrapolate) { dt = Settings.MaxExtrapolate; mode = PoseMode.Capped; }
        drawn = new Drawn { Pose = Carry(ma, dt, Pushed(a, vessel)), Mode = mode, Tau = tau, Ut = sa.Ut + dt, Revision = ma.StructureRevision, Body = ma.Body };
        return true;
      }
      double s = (tau - sa.ServerTime) / (sc.ServerTime - sa.ServerTime);
      double h = sc.Ut - sa.Ut;
      Pose pa = PoseOf(ma), pc = PoseOf(mc);
      drawn = new Drawn {
        Pose = new Pose {
          Position = Interp.Hermite(pa.Position, pa.Velocity, pc.Position, pc.Velocity, h, s),
          Velocity = Interp.HermiteVelocity(pa.Position, pa.Velocity, pc.Position, pc.Velocity, h, s),
          Rotation = Interp.HermiteRotation(pa.Rotation, pa.AngularVelocity, pc.Rotation, pc.AngularVelocity, h, s),
          AngularVelocity = pa.AngularVelocity * (1 - s) + pc.AngularVelocity * s,
        },
        Mode = PoseMode.Interpolated,
        Tau = tau,
        Ut = sa.Ut + s * h,
        Revision = ma.StructureRevision,
        Body = ma.Body,
      };
      return true;
    }

    // A landing leg of `vessel` at server time `tau`, as its pose is drawn
    // there (VesselMotion.legs): between the two snapshots around τ, past
    // the newest or up to a cut as the last had it. A snapshot that says
    // nothing of the leg has it still and with nothing on it. False if none
    // around τ says anything: it is where its PartOutput.deploy has it.
    public bool Leg(uint vessel, double tau, uint part, out double position, out double pressed) {
      position = pressed = 0;
      VesselMotion a = null, c = null;
      double at = 0, ct = 0;
      foreach (Snapshot s in buffer) {
        VesselMotion m = Find(s, vessel);
        if (m == null) continue;
        if (s.ServerTime <= tau || a == null) { a = m; at = s.ServerTime; continue; }
        c = m;
        ct = s.ServerTime;
        break;
      }
      if (a == null) return false;
      if (c != null && (at > tau || c.Cut || a.StructureRevision != c.StructureRevision)) c = null;
      LegMotion la = LegOf(a, part), lc = c != null ? LegOf(c, part) : null;
      if (la == null && lc == null) return false;
      double share = c == null ? 0 : (tau - at) / (ct - at);
      position = la == null ? lc.Position : lc == null ? la.Position : la.Position + (lc.Position - la.Position) * share;
      double pa = la != null ? la.Pressed : 0, pc = c == null ? pa : lc != null ? lc.Pressed : 0;
      pressed = pa + (pc - pa) * share;
      return Num.IsFinite(position) && Num.IsFinite(pressed);
    }

    static LegMotion LegOf(VesselMotion m, uint part) {
      foreach (LegMotion l in m.Legs) if (l.Part == part) return l;
      return null;
    }

    // The UT at server time `tau`: between the snapshots around it, as the
    // clock ran between them; past the newest, on at its rate for at most
    // the extrapolation cap; before the oldest, the oldest's. NaN with no
    // snapshot. KSP's UT follows it (architecture §5.11).
    public double UtAt(double tau) {
      if (buffer.Count == 0 || double.IsNaN(tau)) return double.NaN;
      Snapshot last = buffer[buffer.Count - 1];
      if (tau >= last.ServerTime) return last.Ut + Math.Min(tau - last.ServerTime, Settings.MaxExtrapolate) * Rate(last);
      if (tau <= buffer[0].ServerTime) return buffer[0].Ut;
      int c = 1;
      while (buffer[c].ServerTime < tau) c++;
      Snapshot a = buffer[c - 1], b = buffer[c];
      double s = (tau - a.ServerTime) / (b.ServerTime - a.ServerTime);
      return a.Ut + s * (b.Ut - a.Ut);
    }

    // Whether a snapshot just taken in breaks `vessel`'s motion at or
    // before τ: a cut, or a change of structure revision from the snapshot
    // held before it.
    bool CutAtOrBefore(Snapshot fresh, uint vessel, double tau) {
      if (fresh.ServerTime > tau) return false;
      VesselMotion m = Find(fresh, vessel);
      if (m == null) return false;
      if (m.Cut) return true;
      int i = buffer.IndexOf(fresh);
      for (int k = i - 1; k >= 0; k--) {
        VesselMotion before = Find(buffer[k], vessel);
        if (before != null) return before.StructureRevision != m.StructureRevision;
      }
      return false;
    }

    // Whether `vessel` is somewhere else in `fresh` than the snapshot before
    // it had it going: a new body put there. An impulse, or a split, cuts
    // its motion and leaves it where it is, within what the change of its
    // velocity makes in the time between the two.
    bool Displaced(Snapshot fresh, uint vessel) {
      VesselMotion m = Find(fresh, vessel);
      for (int k = buffer.IndexOf(fresh) - 1; k >= 0; k--) {
        VesselMotion before = Find(buffer[k], vessel);
        if (before != null) return Displaced(before, m, (fresh.ServerTime - buffer[k].ServerTime) * Rate(fresh));
      }
      return true;
    }

    // The same of `m`, `dt` of UT after `before`.
    static bool Displaced(VesselMotion before, VesselMotion m, double dt) {
      if (before.Body != m.Body) return true;
      Pose on = Carry(before, dt), now = PoseOf(m);
      double turned = (now.Rotation * on.Rotation.Conj).Log().Length;
      return (now.Position - on.Position).Length > 0.1 + (now.Velocity - on.Velocity).Length * dt
        || turned > 0.05 + (now.AngularVelocity - on.AngularVelocity).Length * dt;
    }

    // One frame at `wall`: the snapshots that arrived since the last
    // (each stamped when it arrived) taken in, the clocks moved, and the
    // pose each of `vessels` is drawn at. A vessel no snapshot held has is
    // left out.
    public Dictionary<uint, Drawn> Frame(double wall, IList<Arrival> got, IList<uint> vessels) => Frame(wall, got, vessels, null, 0);

    // As Frame, the vessel `flown` drawn from `prediction` where it holds.
    public Dictionary<uint, Drawn> Frame(double wall, IList<Arrival> got, IList<uint> vessels, Prediction prediction, uint flown) {
      var fresh = new List<Snapshot>();
      if (got != null) {
        foreach (Arrival a in got) {
          if (Stats(a.Snapshot, a.At, a.Since)) fresh.Add(a.Snapshot);
        }
      }
      // A later arrival of this frame may have begun a new timeline: what
      // came before it of the old one is not held.
      fresh.RemoveAll(s => s.Epoch != epoch);
      if (!hasBaseline) return Standing(vessels);
      bufferBefore.Clear();
      bufferBefore.AddRange(buffer);
      var held = new List<Snapshot>();
      foreach (Snapshot s in fresh) if (Insert(s)) held.Add(s);
      double dw = double.IsNaN(frameWall) ? 0 : Math.Max(0, wall - frameWall);
      double pdw = double.IsNaN(frameWall) ? 0 : Math.Max(0, Paced(wall) - Paced(frameWall));
      frameWall = wall;

      double standing = double.NegativeInfinity;
      if (Hold.Holding) foreach (uint id in vessels) if (instants.TryGetValue(id, out Instant i) && i.Shown > standing) standing = i.Shown;
      bool holding = Hold.Holding, stands = Hold.Stands(dw, wall - heardAt, Newest, standing);
      if (holding && !stands) Resync();
      if (prediction != null && predictionRestarts != Restarts) prediction.Restart();
      predictionRestarts = Restarts;
      double target = Clock(wall);
      double ptau = prediction != null ? prediction.Clock(Paced(wall), pdw) : double.NaN;
      if (stands) {
        stood = true;
        return Standing(vessels);
      }
      bool resumed = stood;
      if (resumed) { stood = false; resumes++; }
      // Where an instant belongs is another place once a clock restarts or
      // snaps, or the drawing has stood.
      long source = 3 * (Restarts + resumes + Snaps + (prediction != null ? prediction.Snaps : 0));
      double leap = EaseLeap * Math.Max(1, pace);
      double end = Newest == null ? double.PositiveInfinity : Newest.ServerTime + Settings.MaxExtrapolate;
      // The first frame of a split shows what is known of it, however long
      // the frame was.
      if (holding && Hold.Parted) end = Newest.ServerTime;
      Tau = scene.Step(target, source, pdw, leap, end);
      Ut = UtAt(Tau);
      bool predicted = prediction != null && prediction.PredictAt(flown, ptau, out _);

      double k = Math.Exp(-Math.Log(2) * dw / Settings.HalfLife);
      var result = new Dictionary<uint, Drawn>();
      // The flown vessel first, then those drawn at its instant; a piece
      // after what it parted from.
      double flownTau = double.NaN;
      frames++;
      foreach (uint id in InOrder(vessels, flown)) {
        if (!instants.TryGetValue(id, out Instant at)) {
          instants[id] = at = new Instant();
          // A piece begins at the instant of what it parted from, which may
          // have moved to this frame's already.
          if (parents.TryGetValue(id, out uint from) && instants.TryGetValue(from, out Instant whence))
            at.Shown = whence.Frame == frames ? whence.Shown - pdw : whence.Shown;
        }
        bool ahead = predicted && id == flown;
        bool beside = id != flown && !double.IsNaN(flownTau) && groups.TryGetValue(id, out uint g) && groups.TryGetValue(flown, out uint fg) && g == fg;
        double tau = beside ? at.Step(flownTau, source + 2, pdw, leap, end)
          : at.Step(ahead ? Math.Max(ptau, Tau) : Tau, source + (ahead ? 1 : 0), pdw, leap, end);
        at.Frame = frames;
        if (id == flown) flownTau = tau;
        Prediction with = id == flown ? prediction : null;
        if (!Raw(id, tau, with, out Drawn raw)) continue;
        bool born = !corrections.TryGetValue(id, out Correction c);
        if (born) corrections[id] = c = new Correction();
        if (born && parents.TryGetValue(id, out uint parent) && result.TryGetValue(parent, out Drawn whole)
            && corrections.TryGetValue(parent, out Correction pc) && Math.Abs(whole.Tau - raw.Tau) < 1e-6) {
          // Moved with what it parted from, as one body.
          Vec3 arm = raw.Pose.Position - (whole.Pose.Position - pc.Position);
          c.Rotation = pc.Rotation;
          c.Position = pc.Position + Quat.Exp(pc.Rotation).Rotate(arm) - arm;
        } else if (resumed && !at.Leapt && shown.TryGetValue(id, out Drawn last) && last.Body == raw.Body) {
          // On from the pose that stood, whatever has happened since.
          double dt = raw.Ut - last.Ut;
          c.Position = last.Pose.Position + last.Pose.Velocity * dt - raw.Pose.Position;
          c.Rotation = (Quat.Exp(last.Pose.AngularVelocity * dt) * last.Pose.Rotation * raw.Pose.Rotation.Conj).Log();
        } else {
          bool cut = resumed;
          foreach (Snapshot s in held) if (CutAtOrBefore(s, id, raw.Tau) && Displaced(s, id)) { cut = true; break; }
          if (cut) {
            c.Position = Vec3.Zero; c.Rotation = Vec3.Zero;
          } else if (c.Open && held.Count > 0) {
            // What the data held before this frame's draws at the same
            // instant: the last pose drawn could be contradicted by new data.
            List<Snapshot> now = buffer;
            buffer = bufferBefore;
            bool had = Raw(id, tau, with, out Drawn b);
            buffer = now;
            if (had) {
              // Past the cap the old data's pose is for an earlier time.
              double dt = raw.Ut - b.Ut;
              c.Position = c.Position + (b.Pose.Position + b.Pose.Velocity * dt - raw.Pose.Position);
              c.Rotation = c.Rotation + (Quat.Exp(b.Pose.AngularVelocity * dt) * b.Pose.Rotation * raw.Pose.Rotation.Conj).Log();
            }
          }
          c.Position = c.Position * k;
          c.Rotation = c.Rotation * k;
        }
        c.Open = raw.Mode != PoseMode.Interpolated;
        Drawn drawn = raw;
        drawn.Pose.Position = raw.Pose.Position + c.Position;
        drawn.Pose.Rotation = (Quat.Exp(c.Rotation) * raw.Pose.Rotation).Normalized();
        drawn.Correction = c.Rotation;
        result[id] = drawn;
      }
      shown.Clear();
      foreach (KeyValuePair<uint, Drawn> d in result) shown[d.Key] = d.Value;
      return result;
    }

    // `vessels`, the flown one first and each piece after what it parted from.
    List<uint> InOrder(IList<uint> vessels, uint flown) {
      int Depth(uint id) {
        if (id == flown) return -1;
        int d = 0;
        while (d < 100 && parents.TryGetValue(id, out uint parent)) { id = parent; d++; }
        return d;
      }
      var list = new List<uint>(vessels);
      if (parents.Count > 0 || flown != 0) list.Sort((a, b) => { int o = Depth(a).CompareTo(Depth(b)); return o != 0 ? o : a.CompareTo(b); });
      return list;
    }

    // What the last frame drew of `vessels`, again: nothing moves.
    Dictionary<uint, Drawn> Standing(IList<uint> vessels) {
      var result = new Dictionary<uint, Drawn>();
      foreach (uint id in vessels) if (shown.TryGetValue(id, out Drawn d)) result[id] = d;
      return result;
    }

    // `vessel`'s pose at `tau` from the data held: past the newest snapshot
    // predicted where `prediction` (the flown vessel's) can; from the
    // snapshots otherwise.
    bool Raw(uint vessel, double tau, Prediction prediction, out Drawn drawn) {
      drawn = default(Drawn);
      bool ahead = prediction != null && buffer.Count > 0 && tau > Newest.ServerTime;
      if (!(ahead && prediction.PredictAt(vessel, tau, out drawn)) && !Sample(vessel, tau, out drawn)) return false;
      if (Structure.TryGetValue(vessel, out ulong revision) && revision > drawn.Revision) drawn.Revision = revision;
      return true;
    }
  }
}
