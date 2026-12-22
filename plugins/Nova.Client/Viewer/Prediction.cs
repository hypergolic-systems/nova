using System;
using System.Collections.Generic;
using Nova.Protocol.Realtime;

namespace Nova.Client.Viewer {

  // Prediction of the flown vessel (architecture §5.11; design 2026-12-17
  // server physics §5.7; the viewer notes, docs/research/2026-12-17-ksp-as-
  // networked-viewer.md §6): from the newest snapshot, the vessel stepped
  // tick by tick with the server's response model (proto/nova_realtime.proto
  // `ResponseModel`) over the samples the client has sent for the ticks the
  // server has not applied, to the present plus the lead. Stepped exactly as
  // the server's physics steps a body: the torque through the start-of-tick
  // inertia in eight substeps, each with the gyroscopic term and the
  // momentum's size kept, the turn linearised as Rapier turns a body; the
  // force and the client's own gravity on the centre of mass, with the
  // server's velocity-Verlet correction. A port of the Rust twin
  // (tools/scripted-client/src/viewer.rs `predict`, `Viewer::predict_tick`,
  // `predict_at`), which tools/scripted-client/tests/prediction.rs measures
  // against a real server; `just viewer-cases` replays the C# against the
  // same recording. Plain .NET: no UnityEngine, no KSP.
  //
  // The vessel is not predicted (it is drawn from the playout) while the
  // model says it touches something (`contact`) or an actuator's supply
  // limits it (`supply_limited`, issue #222), or, with SAS on, while a
  // sample crosses zero on a rotation axis against the model's controls:
  // SAS leaves an axis alone while it has input and steadies it when it has
  // none, which no derivative follows.
  public sealed class Prediction {
    public const double Dt = PlayoutSettings.Dt;
    // Substeps of the server's physics in a tick (its solver iterations).
    public const int Substeps = 8;

    readonly Playout playout;
    // Samples sent, by tick (Realtime.Sent).
    readonly SortedList<ulong, ControlSample> sent;
    // Each body's μ, by the snapshots' body index; 0 for one not known.
    readonly Func<uint, double> mu;
    // Per vessel, whether SAS is on (the control channel's VesselControl).
    public readonly Dictionary<uint, bool> Sas = new Dictionary<uint, bool>();

    bool hasOffset;
    double offset;
    // The prediction clock's time the last Clock gave (NaN before any).
    public double Tau { get; private set; } = double.NaN;

    public Prediction(Playout playout, SortedList<ulong, ControlSample> sent, Func<uint, double> mu) {
      this.playout = playout;
      this.sent = sent;
      this.mu = mu;
    }

    // ---- Stepping ---------------------------------------------------------

    static Vec3 V(Vec3f v) => v == null ? Vec3.Zero : new Vec3(v.X, v.Y, v.Z);
    static Vec3 Row(IList<Vec3f> rows, int i) => i < rows.Count ? V(rows[i]) : Vec3.Zero;
    static Vec3 Mul(Vec3 a, Vec3 b) => new Vec3(a.X * b.X, a.Y * b.Y, a.Z * b.Z);
    static Vec3 Div(Vec3 a, Vec3 b) => new Vec3(a.X / b.X, a.Y / b.Y, a.Z / b.Z);
    static double Get(Vec3 v, int j) => j == 0 ? v.X : j == 1 ? v.Y : v.Z;

    // A body's gravity at `r` from its centre.
    public static Vec3 Gravity(double mu, Vec3 r) {
      double d = r.Length;
      return d > 0 ? r * (-mu / (d * d * d)) : Vec3.Zero;
    }

    // A sample's controls in the response model's row order.
    public static double[] Controls(ControlSample s) =>
      s == null ? new double[7] : new double[] { s.Pitch, s.Yaw, s.Roll, s.X, s.Y, s.Z, s.Throttle };

    // The flown vessel stepped from `motion` (the snapshot's, at the end of
    // its tick) over one tick per entry of `inputs` (the controls in force
    // in each), with `model`, in `mu`'s gravity. The pose after each tick.
    public static List<Pose> Step(VesselMotion motion, ResponseModel model, double mu, IList<double[]> inputs) {
      Pose start = Playout.PoseOf(motion);
      Quat q = start.Rotation;
      Vec3 w = start.AngularVelocity;
      Vec3 localCom = V(model.CentreOfMass);
      Vec3 com = start.Position + q.Rotate(localCom);
      // The centre of mass's velocity: the root's less the spin's share.
      Vec3 v = start.Velocity + w.Cross(q.Rotate(localCom));
      Vec3 v0 = v;
      Quat q0 = q;
      double mass = model.Mass;
      Vec3 inertia = V(model.Inertia);
      Quatf a = model.InertiaAxes;
      Quat axes = a == null ? Quat.Identity : new Quat(a.X, a.Y, a.Z, a.W).Normalized();
      double[] u0 = Controls(model.Controls);
      // What the actuators do is the vessel's: kept in its root axes, it
      // turns with it. The air's dependence on velocity and attitude is the
      // model's, about the snapshot.
      Quat toRoot = q0.Conj;
      Vec3 force0 = V(model.Force), torque0 = V(model.Torque);
      // The gravity of the tick before the first (velocity Verlet's
      // correction): where the centre of mass was a tick earlier.
      Vec3 lastG = Gravity(mu, com - v * Dt);
      double h = Dt / Substeps, n = Substeps;
      var output = new List<Pose>(inputs.Count);
      foreach (double[] u in inputs) {
        Vec3 f = force0, t = torque0;
        for (int i = 0; i < 7; i++) {
          f = f + Row(model.DForceDControls, i) * (u[i] - u0[i]);
          t = t + Row(model.DTorqueDControls, i) * (u[i] - u0[i]);
        }
        f = q.Rotate(toRoot.Rotate(f));
        t = q.Rotate(toRoot.Rotate(t));
        Vec3 dv = v - v0;
        Vec3 turned = (q * q0.Conj).Log();
        for (int j = 0; j < 3; j++) {
          f = f + Row(model.DForceDVelocities, j) * Get(dv, j);
          t = t + Row(model.DTorqueDAttitudes, j) * Get(turned, j);
        }
        // Translation: gravity at the tick's start, the Verlet correction
        // of the last tick's, then the substeps' semi-implicit steps, then
        // the correction of their extra (n+1)/(2n)·g·dt² to ½·g·dt².
        Vec3 g = Gravity(mu, com);
        v = v + (g - lastG) * (Dt / 2);
        lastG = g;
        Vec3 acc = f * (1.0 / mass) + g;
        for (int k = 0; k < Substeps; k++) {
          v = v + acc * h;
          com = com + v * h;
        }
        com = com - g * (Dt * Dt / (2 * n));
        // Rotation: the torque's change of spin through the inertia at the
        // tick's start, in substeps, each with the gyroscopic term (the
        // momentum's size kept) and the turn.
        Quat principal = q * axes;
        Vec3 dw = principal.Rotate(Div(principal.Conj.Rotate(t), inertia) * h);
        for (int k = 0; k < Substeps; k++) {
          w = w + dw;
          Quat p = q * axes;
          Vec3 wp = p.Conj.Rotate(w);
          Vec3 momentum = Mul(inertia, wp);
          Vec3 total = momentum - wp.Cross(momentum) * h;
          double tt = total.Dot(total);
          if (tt != 0) w = p.Rotate(Div(total * Math.Sqrt(momentum.Dot(momentum) / tt), inertia));
          // Rapier's linearised turn: (ωh/2, 1) times q, normalised.
          Vec3 half = w * (h * 0.5);
          q = (new Quat(half.X, half.Y, half.Z, 1) * q).Normalized();
        }
        Vec3 arm = q.Rotate(localCom);
        output.Add(new Pose { Position = com - arm, Velocity = v - w.Cross(arm), Rotation = q, AngularVelocity = w });
      }
      return output;
    }

    // ---- From the stream ----------------------------------------------------

    static VesselMotion Find(Snapshot s, uint vessel) {
      foreach (VesselMotion m in s.Vessels) if (m.Vessel == vessel) return m;
      return null;
    }

    // The controls in force at each tick after the newest snapshot up to
    // `last`: the sample sent for the tick, else the one before it, else
    // the model's (the last the server applied). A sample for a tick the
    // snapshot ran that the server did not apply came too late: not in
    // force.
    List<double[]> InputsTo(Snapshot s, ResponseModel model, ulong last) {
      double[] u = Controls(model.Controls);
      var list = new List<double[]>();
      for (ulong tick = s.Tick + 1; tick <= last; tick++) {
        if (sent.TryGetValue(tick, out ControlSample sample)) u = Controls(sample);
        list.Add(u);
      }
      return list;
    }

    // Why the vessel was not predicted the last time it was asked for
    // (PredictTick), or null if it was.
    public string LastFallback { get; private set; }

    // Why the vessel is not predicted from the newest snapshot whatever the
    // samples, or null.
    public string Fallback(uint vessel) {
      Snapshot s = playout.Newest;
      if (s == null) return "no snapshot";
      ResponseModel model = s.Response;
      if (model == null || model.Vessel != vessel) return "no model";
      if (Find(s, vessel) == null) return "no motion";
      if (model.Contact) return "contact";
      if (model.SupplyLimited) return "supply limited";
      return null;
    }

    // The flown vessel predicted to the end of tick `tick` (after the
    // newest snapshot); false when it is to be drawn from the playout.
    public bool PredictTick(uint vessel, ulong tick, out Pose pose) {
      pose = default(Pose);
      Snapshot s = playout.Newest;
      LastFallback = s == null ? "no snapshot" : tick <= s.Tick ? "not ahead of the snapshot" : Fallback(vessel);
      if (LastFallback != null) return false;
      ResponseModel model = s.Response;
      VesselMotion motion = Find(s, vessel);
      if (tick - s.Tick > 1000) return false;
      List<double[]> inputs = InputsTo(s, model, tick);
      if (Sas.TryGetValue(vessel, out bool sas) && sas) {
        double[] u0 = Controls(model.Controls);
        foreach (double[] u in inputs) {
          for (int i = 0; i < 3; i++) {
            if (u[i] * u0[i] < 0 || (u[i] == 0) != (u0[i] == 0)) {
              LastFallback = "SAS and a sample crossing zero";
              return false;
            }
          }
        }
      }
      double m = mu(motion.Body);
      if (!(m >= 0) || model.Mass <= 0) {
        LastFallback = "no body or mass";
        return false;
      }
      List<Pose> poses = Step(motion, model, m, inputs);
      pose = poses.Count > 0 ? poses[poses.Count - 1] : default(Pose);
      bool ok = poses.Count > 0 && pose.Position.IsFinite && pose.Velocity.IsFinite && pose.AngularVelocity.IsFinite;
      LastFallback = ok ? null : "not finite";
      return ok;
    }

    // The flown vessel predicted to server time `tau`: the whole ticks,
    // then the rest of the last one carried on its motion. Behind the newest
    // snapshot (Clock is trimmed slowly, and can stand there for seconds
    // after a change of lead), where the snapshots have it.
    public bool PredictAt(uint vessel, double tau, out Drawn drawn) {
      drawn = default(Drawn);
      Snapshot s = playout.Newest;
      if (s == null || double.IsNaN(tau)) return false;
      tau = Math.Min(tau, s.ServerTime + playout.Settings.MaxExtrapolate);
      double whole = Math.Floor(tau / Dt);
      if (!Num.IsFinite(whole) || whole < 0) return false;
      Pose b;
      double at;
      if ((ulong)whole > s.Tick) {
        if (!PredictTick(vessel, (ulong)whole, out b)) return false;
        at = whole * Dt;
      } else {
        if (!PredictTick(vessel, s.Tick + 1, out _)) return false;
        if (tau < s.ServerTime) {
          if (!playout.Sample(vessel, tau, out drawn)) return false;
          drawn.Mode = PoseMode.Predicted;
          return true;
        }
        // Within the tick after the snapshot: from it.
        b = Playout.PoseOf(Find(s, vessel));
        at = s.ServerTime;
      }
      double rate = Playout.Rate(s);
      double dt = Math.Max(0, tau - at) * rate;
      b.Position = b.Position + b.Velocity * dt;
      b.Rotation = (Quat.Exp(b.AngularVelocity * dt) * b.Rotation).Normalized();
      drawn = new Drawn { Pose = b, Mode = PoseMode.Predicted, Tau = tau, Ut = s.Ut + (tau - s.ServerTime) * rate, Revision = Find(s, vessel).StructureRevision, Body = Find(s, vessel).Body };
      return true;
    }

    // How often the clock below was put right at once.
    public long Snaps;

    // The prediction clock at `wall` (the playout's paced wall, Playout.Paced;
    // `dw` of it since the last frame): server
    // time at wall + offset, the offset pulled toward `baseline + lead` as
    // the playout clock is pulled toward its target (±2 %, gain 2/s, snap
    // past 250 ms). NaN before any snapshot.
    public double Clock(double wall, double dw) {
      if (!playout.HasBaseline) return Tau = double.NaN;
      PlayoutSettings set = playout.Settings;
      double target = playout.Baseline + playout.Lead;
      if (!hasOffset || Math.Abs(target - offset) > set.Snap) {
        if (hasOffset) Snaps++;
        offset = target;
        hasOffset = true;
      } else {
        offset += Num.Clamp(set.SlewGain * (target - offset), -set.SlewMax, set.SlewMax) * dw;
      }
      return Tau = wall + offset;
    }

    // The server's clock starts again: the prediction clock with it.
    public void Restart() {
      hasOffset = false;
      Tau = double.NaN;
    }
  }
}
