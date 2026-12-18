using System;
using System.Collections.Generic;

namespace Nova.Client.Aero {

  // The aerodynamic evaluator: each part's forces from its model and the
  // flow (aero.md AERO-2, AERO-6, AERO-7, AERO-9..AERO-12, AERO-16). A
  // line-by-line port of nova_aero's `eval::evaluate_part`, `flow` and
  // `curve` (server/nova-aero/src/eval.rs, flow.rs, curve.rs: the normative
  // definition, whose doc comments state the physics), checked against the
  // cases the Rust writes (server/nova-aero/tests/cases.txt,
  // `just aero-cases`). The same operations in the same order:
  //
  // - Rust's f64::max/min return the other operand where one is NaN; every
  //   such choice is written out as the Rust writes it, never Math.Max/Min.
  // - `x.clamp(lo, hi)` is `x < lo ? lo : (x > hi ? hi : x)`, which keeps a
  //   NaN as Rust's does.
  // - The two interpolation forms are kept: MachCurve.At takes `t` first;
  //   Table divides last.
  // - No fused multiply-add.
  //
  // It runs for every part every physics frame, and KSP's Mono runs the
  // Boehm collector: nothing here allocates per call. Plain .NET: no
  // UnityEngine, no protobuf, so the check console (plugins/Nova.AeroCases)
  // compiles it.

  // A vector in a part's axes (nova_aero::frame::V3).
  public struct Vec3d {
    public double X, Y, Z;

    public Vec3d(double x, double y, double z) {
      X = x;
      Y = y;
      Z = z;
    }

    public static Vec3d Add(Vec3d a, Vec3d b) => new Vec3d(a.X + b.X, a.Y + b.Y, a.Z + b.Z);
    public static Vec3d Sub(Vec3d a, Vec3d b) => new Vec3d(a.X - b.X, a.Y - b.Y, a.Z - b.Z);
    public static Vec3d Scale(Vec3d a, double k) => new Vec3d(a.X * k, a.Y * k, a.Z * k);
    public static double Dot(Vec3d a, Vec3d b) => a.X * b.X + a.Y * b.Y + a.Z * b.Z;

    // Componentwise as Unity's Vector3.Cross.
    public static Vec3d Cross(Vec3d a, Vec3d b) =>
      new Vec3d(a.Y * b.Z - a.Z * b.Y, a.Z * b.X - a.X * b.Z, a.X * b.Y - a.Y * b.X);

    public static double Norm(Vec3d a) => Math.Sqrt(Dot(a, a));

    // Scaled to unit length; the zero vector stays zero.
    public static Vec3d Unit(Vec3d a) {
      double n = Norm(a);
      return n > 0.0 ? Scale(a, 1.0 / n) : default(Vec3d);
    }

    // Every component 0 (-0 included), as Rust's `== [0.0; 3]`.
    public bool IsZero => X == 0.0 && Y == 0.0 && Z == 0.0;

    public bool IsFinite => Finite(X) && Finite(Y) && Finite(Z);

    internal static bool Finite(double x) => !double.IsNaN(x) && !double.IsInfinity(x);
  }

  // A quantity at each of the Mach knots (nova_aero::curve).
  public sealed class MachCurve {
    public static readonly double[] Knots = {
      0.0, 0.3, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.2, 1.35, 1.5, 1.75, 2.0, 2.5,
      3.0, 4.0, 5.0, 7.0, 10.0, 15.0, 25.0,
    };

    public readonly double[] Values;

    // `values` holds one per knot; the curve keeps it.
    public MachCurve(double[] values) {
      Values = values;
    }

    // Linear between knots, the end values outside (a Mach that is not a
    // number reads as the first knot).
    public double At(double mach) {
      double[] k = Knots;
      if (double.IsNaN(mach) || mach <= k[0]) return Values[0];
      if (mach >= k[k.Length - 1]) return Values[k.Length - 1];
      // `partition_point(|m| m <= mach) - 1`.
      int i = 0;
      while (k[i + 1] <= mach) i++;
      double t = (mach - k[i]) / (k[i + 1] - k[i]);
      return Values[i] + (Values[i + 1] - Values[i]) * t;
    }
  }

  // A part's share of the body model, in the part's axes
  // (nova_aero::model::BodyCoeffs).
  public sealed class BodyCoeffs {
    public Vec3d Axis, FlatNormal;
    public double Flatness, ReferenceLengthM;
    public MachCurve SkinM2, AxialForwardM2, AxialBackwardM2, BaseM2;
    public Vec3d AxialPoint;
    public double PotentialForwardM2;
    public Vec3d PotentialForwardPoint;
    public double PotentialBackwardM2;
    public Vec3d PotentialBackwardPoint;
    public double CrossflowM2;
    public Vec3d CrossflowPoint;
    public double CrossflowDiameterM;
    public MachCurve MomentForwardM3, MomentBackwardM3;
    public double RollDampingM;
  }

  // A wing panel's coefficients, in the part's axes
  // (nova_aero::model::WingCoeffs).
  public sealed class WingCoeffs {
    public Vec3d Normal, Chord, Span;
    public double AreaM2, MacM, AspectRatio, DownwashFactor, Exposure;
    public MachCurve LiftSlopePerRad, StallAngleRad, WaveDrag, InducedFactor, KLe;
    public Vec3d AcSubsonic, AcSupersonic;
  }

  // A parachute's canopy fully out (nova_aero::model::Canopy).
  public sealed class Canopy {
    public double AreaM2, DragCoefficient;
    public Vec3d Point;
    // The dynamic pressure, Pa, above which a canopy that is out breaks the
    // part off (AERO-17); 0 for no load check. Not the evaluator's.
    public double MaxDeployQPa;
  }

  // One part's model (nova_aero::model::PartModel).
  public sealed class PartModel {
    public uint Id;
    public BodyCoeffs Body;
    public BodyCoeffs Alone;
    public WingCoeffs Wing;      // null: not a wing
    public Canopy Canopy;        // null: no parachute
    public double[] ExposedFacesM2 = new double[6];  // +x, -x, +y, -y, +z, -z
    public double WettedM2;
    public bool Shielded;

    // The part `PartModel::to_flat` wrote; null where `from_flat` gives
    // None: numbers of the wrong count, any that is not finite, an id that
    // is not a whole number in uint's range, a flag that is not 0 or 1.
    public static PartModel FromFlat(double[] flat) {
      if (flat == null) return null;
      var r = new Reader { Flat = flat };
      if (!r.One(out double id)) return null;
      if (!(id >= 0.0 && id <= uint.MaxValue && id - Math.Truncate(id) == 0.0)) return null;
      var p = new PartModel { Id = (uint)id };
      if ((p.Body = r.Body()) == null || (p.Alone = r.Body()) == null) return null;
      if (!r.Flag(out bool wing)) return null;
      if (wing && (p.Wing = r.Wing()) == null) return null;
      if (!r.Flag(out bool canopy)) return null;
      if (canopy) {
        var c = new Canopy();
        if (!r.One(out c.AreaM2) || !r.One(out c.DragCoefficient) || !r.V3(out c.Point)) return null;
        p.Canopy = c;
      }
      for (int i = 0; i < 6; i++)
        if (!r.One(out p.ExposedFacesM2[i])) return null;
      if (!r.One(out p.WettedM2) || !r.Flag(out p.Shielded)) return null;
      if (r.At != flat.Length) return null;
      return p;
    }

    // Reads a flat form front to back.
    sealed class Reader {
      public double[] Flat;
      public int At;

      // The next number; false past the end or for one that is not finite.
      public bool One(out double x) {
        x = 0.0;
        if (At >= Flat.Length) return false;
        x = Flat[At++];
        return Vec3d.Finite(x);
      }

      public bool V3(out Vec3d v) {
        v = default(Vec3d);
        return One(out v.X) && One(out v.Y) && One(out v.Z);
      }

      public bool Curve(out MachCurve c) {
        c = null;
        var values = new double[MachCurve.Knots.Length];
        for (int i = 0; i < values.Length; i++)
          if (!One(out values[i])) return false;
        c = new MachCurve(values);
        return true;
      }

      // 0 or 1, and nothing else.
      public bool Flag(out bool b) {
        b = false;
        if (!One(out double x)) return false;
        if (x == 0.0) return true;
        if (x == 1.0) {
          b = true;
          return true;
        }
        return false;
      }

      public BodyCoeffs Body() {
        var b = new BodyCoeffs();
        bool ok = V3(out b.Axis) && V3(out b.FlatNormal) && One(out b.Flatness) && One(out b.ReferenceLengthM)
          && Curve(out b.SkinM2) && Curve(out b.AxialForwardM2) && Curve(out b.AxialBackwardM2) && Curve(out b.BaseM2)
          && V3(out b.AxialPoint)
          && One(out b.PotentialForwardM2) && V3(out b.PotentialForwardPoint)
          && One(out b.PotentialBackwardM2) && V3(out b.PotentialBackwardPoint)
          && One(out b.CrossflowM2) && V3(out b.CrossflowPoint) && One(out b.CrossflowDiameterM)
          && Curve(out b.MomentForwardM3) && Curve(out b.MomentBackwardM3) && One(out b.RollDampingM);
        return ok ? b : null;
      }

      public WingCoeffs Wing() {
        var w = new WingCoeffs();
        bool ok = V3(out w.Normal) && V3(out w.Chord) && V3(out w.Span)
          && One(out w.AreaM2) && One(out w.MacM) && One(out w.AspectRatio) && One(out w.DownwashFactor) && One(out w.Exposure)
          && Curve(out w.LiftSlopePerRad) && Curve(out w.StallAngleRad) && Curve(out w.WaveDrag)
          && Curve(out w.InducedFactor) && Curve(out w.KLe)
          && V3(out w.AcSubsonic) && V3(out w.AcSupersonic);
        return ok ? w : null;
      }
    }
  }

  // A part's motion through the air, in its own axes
  // (nova_aero::eval::PartFlow).
  public struct PartFlow {
    // The part origin's velocity through the air.
    public Vec3d Velocity;
    public Vec3d AngularVelocity;
    // The part's engine thrust fraction (AERO-7), 0 to 1.
    public double Exhaust;
    // The canopy's drag share, 0 to 1.
    public double Chute;
    // Fly on the part's `alone` coefficients.
    public bool Alone;
  }

  // A wing's stall, kept between evaluations.
  public sealed class WingState {
    public double Stall;
  }

  // A force (N) at a point, in the part's axes.
  public struct AppliedForce {
    public Vec3d Point, Force;
  }

  public static class AeroEval {
    // Below this speed through the air (m/s) a force point makes no force.
    public const double MinSpeedMS = 0.1;
    const double PitchDamping = 0.1;
    const double RollDampingMinSpeed2 = 0.001;
    public const double DiamondHalfAngleRad = 0.05;
    const double SupersonicLiftMinMach = 1.2;
    const double TransonicFrom = 0.8;
    const double TransonicTo = 1.4;
    const double ProfileSkinFactor = 2.2;
    const double StallRisePerRad = 10.0;
    const double StallRecoveryPerRad = 25.0;
    const double StallLiftLoss = 0.769;
    const double StallDragGain = 3.0;
    const double MinStall = 1e-5;
    const double ExpansionMaxMach = 250.0;
    const int InversePrandtlMeyerSteps = 40;
    const double CoupleArmM = 1.0;

    // FAR's crossflow drag coefficient against the crossflow Mach number.
    static readonly double[] CrossflowMachX = { 0.0, 0.3, 0.7, 0.85, 0.95, 1.0, 1.3, 2.0, 5.0, 10.0 };
    static readonly double[] CrossflowMachY = { 1.2, 1.2, 1.5, 1.41, 2.1, 2.0, 1.6, 1.4, 1.25, 1.2 };
    // FAR's drag-crisis factor against the crossflow Reynolds number.
    static readonly double[] CrossflowReynoldsX = { 1e4, 1e5, 1.8e5, 2.5e5, 3e5, 5e5, 1e6, 1e7 };
    static readonly double[] CrossflowReynoldsY = {
      1.0, 121.0 / 120.0, 121.0 / 120.0, 2.0 / 3.0, 0.25, 5.0 / 24.0, 1.0 / 3.0, 7.0 / 12.0,
    };

    // ---- flow.rs ----

    const double SutherlandMu0PaS = 1.716e-5;
    const double SutherlandT0K = 273.15;
    const double SutherlandSK = 110.4;
    const double TransitionReynolds = 5.0e5;
    const double RarefiedSkinFriction = 0.075;
    const double Roughness = 1.08;
    const double RecoveryFactor = 0.843;

    static double Clamp(double x, double lo, double hi) => x < lo ? lo : (x > hi ? hi : x);

    public static double ViscosityPaS(double temperatureK) {
      if (double.IsNaN(temperatureK) || temperatureK <= 0.0) return 0.0;
      double t = temperatureK;
      return SutherlandMu0PaS
        * Math.Pow(t / SutherlandT0K, 1.5)
        * ((SutherlandT0K + SutherlandSK) / (t + SutherlandSK));
    }

    static double Laminar(double re) => 1.328 / Math.Sqrt(re);
    static double Turbulent(double re) => 0.074 * Math.Pow(re, -0.2);

    public static double SkinFriction(double reynolds, double mach) {
      double re = reynolds >= 1.0 ? (reynolds < double.MaxValue ? reynolds : double.MaxValue) : 1.0;
      double cf;
      if (re < TransitionReynolds) {
        cf = Laminar(re);
      } else {
        cf = Turbulent(re)
          - (TransitionReynolds / re) * (Turbulent(TransitionReynolds) - Laminar(TransitionReynolds));
      }
      double rarefied = mach / re;
      if (rarefied > 0.01) {
        rarefied = rarefied < double.MaxValue ? rarefied : double.MaxValue;
        cf += (RarefiedSkinFriction - cf) * (rarefied - 0.01) / (0.99 + rarefied);
      }
      return cf * Roughness;
    }

    public static double ReferenceTemperatureK(double temperatureK, double mach, double adiabaticIndex) {
      double m2 = mach * mach;
      return temperatureK * (1.0 + 0.58 * RecoveryFactor * (adiabaticIndex - 1.0) / 2.0 * m2 + 0.032 * m2);
    }

    public static double Smoothstep(double x0, double x1, double x) {
      if (double.IsNaN(x0) || double.IsNaN(x1) || x1 <= x0) return x < x0 ? 0.0 : 1.0;
      double t = Clamp((x - x0) / (x1 - x0), 0.0, 1.0);
      return t * t * (3.0 - 2.0 * t);
    }

    // ---- eval.rs ----

    // `x` held to [0, 1]; 0 for a value that is not a number.
    static double Share(double x) {
      if (x > 1.0) return 1.0;
      if (x > 0.0) return x;
      return 0.0;
    }

    static double Table(double[] xs, double[] ys, double x) {
      if (double.IsNaN(x) || x <= xs[0]) return ys[0];
      for (int k = 1; k < xs.Length; k++) {
        double xa = xs[k - 1], ya = ys[k - 1], xb = xs[k], yb = ys[k];
        if (x <= xb) return ya + (yb - ya) * (x - xa) / (xb - xa);
      }
      return ys[ys.Length - 1];
    }

    static double CrossflowDrag(double crossflowMach, double crossflowReynolds) {
      double mach = Table(CrossflowMachX, CrossflowMachY, crossflowMach);
      if (crossflowMach > 0.5) return mach;
      double fade = crossflowMach > 0.4 ? 1.0 - (crossflowMach - 0.4) * 10.0 : 1.0;
      return ((Table(CrossflowReynoldsX, CrossflowReynoldsY, crossflowReynolds) - 1.0) * fade + 1.0) * mach;
    }

    static double FlatPlateSubsonic(double m) => 2.0 + 2.0 * (m - 0.5) * (m - 0.5);

    static double FlatPlateSupersonic(double m) {
      if (m > 1.2) return 0.4 / (m * m - 1.0) + 1.75;
      return 3.39 - 0.609091 * m;
    }

    static double FlatPlateDrag(double mach) {
      if (mach < 0.5) return 2.0;
      if (mach < 0.95) return FlatPlateSubsonic(mach);
      if (mach < 1.05) {
        double low = FlatPlateSubsonic(0.95), high = FlatPlateSupersonic(1.05);
        return low + (high - low) * (mach - 0.95) / 0.1;
      }
      return FlatPlateSupersonic(mach);
    }

    static bool Positive(double x) => x > 0.0 && Vec3d.Finite(x);

    static bool IsAir(Air air) {
      return Positive(air.DensityKgM3)
        && Positive(air.SpeedOfSoundMS)
        && Positive(air.TemperatureK)
        && air.AdiabaticIndex > 1.0
        && Vec3d.Finite(air.AdiabaticIndex);
    }

    // The flow at one force point.
    struct Local {
      public double Speed;
      public Vec3d Dir;
      public double Q;
      public double Mach;
      public double ReynoldsPerM;
    }

    // The flow at `point`: the part's velocity plus ω × point; false slower
    // than MinSpeedMS or not a number.
    static bool LocalAt(Air air, PartFlow flow, Vec3d point, out Local l) {
      l = default(Local);
      Vec3d velocity = Vec3d.Add(flow.Velocity, Vec3d.Cross(flow.AngularVelocity, point));
      double speed = Vec3d.Norm(velocity);
      if (!(speed >= MinSpeedMS && Vec3d.Finite(speed))) return false;
      double mach = speed / air.SpeedOfSoundMS;
      double reference = ReferenceTemperatureK(air.TemperatureK, mach, air.AdiabaticIndex);
      l.Speed = speed;
      l.Dir = Vec3d.Scale(velocity, 1.0 / speed);
      l.Q = 0.5 * air.DensityKgM3 * speed * speed;
      l.Mach = mach;
      l.ReynoldsPerM = air.DensityKgM3 * speed / ViscosityPaS(reference);
      return true;
    }

    // s = sin α and the lateral unit n̂ = −(v̂ − c·axis)/s; n̂ zero where s < 1e-9.
    static double Lateral(Vec3d dir, Vec3d axis, double c, out Vec3d n) {
      double s2 = 1.0 - c * c;
      double s = s2 > 0.0 ? Math.Sqrt(s2) : 0.0;
      if (s < 1e-9) {
        n = default(Vec3d);
        return s;
      }
      n = Vec3d.Scale(Vec3d.Sub(dir, Vec3d.Scale(axis, c)), -1.0 / s);
      return s;
    }

    static double NormalFactor(BodyCoeffs body, Vec3d n) {
      double k = Vec3d.Dot(n, body.FlatNormal);
      double k2 = k * k;
      return (1.0 - k2) / body.Flatness + k2 * body.Flatness;
    }

    static void Push(List<AppliedForce> into, Vec3d point, Vec3d force) {
      if (!force.IsZero) into.Add(new AppliedForce { Point = point, Force = force });
    }

    // A torque as a couple at `point`: ±f at point ± e·h, summing to nothing.
    static void PushCouple(List<AppliedForce> into, Vec3d point, Vec3d torque) {
      if (torque.IsZero) return;
      double tx = Math.Abs(torque.X), ty = Math.Abs(torque.Y), tz = Math.Abs(torque.Z);
      Vec3d across;
      if (tx <= ty && tx <= tz) across = new Vec3d(1.0, 0.0, 0.0);
      else if (ty <= tz) across = new Vec3d(0.0, 1.0, 0.0);
      else across = new Vec3d(0.0, 0.0, 1.0);
      Vec3d e = Vec3d.Unit(Vec3d.Cross(torque, across));
      Vec3d f = Vec3d.Scale(Vec3d.Cross(torque, e), 0.5 / CoupleArmM);
      Push(into, Vec3d.Add(point, Vec3d.Scale(e, CoupleArmM)), f);
      Push(into, Vec3d.Sub(point, Vec3d.Scale(e, CoupleArmM)), Vec3d.Scale(f, -1.0));
    }

    static void BodyForces(BodyCoeffs body, Air air, PartFlow flow, double length, List<AppliedForce> into) {
      Vec3d axis = body.Axis;
      if (LocalAt(air, flow, body.AxialPoint, out Local l)) {
        double m = l.Mach;
        double c = Vec3d.Dot(l.Dir, axis);
        double reynolds = l.ReynoldsPerM * length;
        double knudsen = m / (reynolds + m);
        double skin = SkinFriction(reynolds, m) * body.SkinM2.At(m);
        double friction = -l.Q * skin * c * Math.Abs(c);
        double pressure = c > 0.0 ? body.AxialForwardM2.At(m) : body.AxialBackwardM2.At(m);
        double axial = (1.0 - knudsen) * friction - l.Q * pressure * c * Math.Abs(c);
        if (c > 0.0) axial -= l.Q * body.BaseM2.At(m) * (1.0 - Share(flow.Exhaust)) * c * c;
        Vec3d force = Vec3d.Sub(Vec3d.Scale(axis, axial), Vec3d.Scale(l.Dir, Math.Abs(knudsen * friction)));
        Push(into, body.AxialPoint, force);

        double s = Lateral(l.Dir, axis, c, out Vec3d n);
        double moment = c > 0.0 ? body.MomentForwardM3.At(m) : body.MomentBackwardM3.At(m);
        double pitching = l.Q * c * s * moment / NormalFactor(body, n);
        Vec3d torque = Vec3d.Scale(Vec3d.Cross(axis, n), pitching);
        Vec3d w = flow.AngularVelocity;
        double wAxial = Vec3d.Dot(w, axis);
        Vec3d wAcross = Vec3d.Sub(w, Vec3d.Scale(axis, wAxial));
        double damping = l.Q * PitchDamping * Math.Abs(4.0 * c * s * moment);
        torque = Vec3d.Sub(torque, Vec3d.Scale(wAcross, damping));
        double speed2 = l.Speed * l.Speed;
        speed2 = speed2 > RollDampingMinSpeed2 ? speed2 : RollDampingMinSpeed2;
        double roll = l.Q * skin * body.RollDampingM * wAxial * Math.Abs(wAxial) / speed2;
        torque = Vec3d.Sub(torque, Vec3d.Scale(axis, roll));
        PushCouple(into, body.AxialPoint, torque);
      }

      Potential(body, air, flow, body.PotentialForwardM2, body.PotentialForwardPoint, 1.0, into);
      Potential(body, air, flow, body.PotentialBackwardM2, body.PotentialBackwardPoint, -1.0, into);

      if (LocalAt(air, flow, body.CrossflowPoint, out Local x)) {
        double c = Vec3d.Dot(x.Dir, axis);
        double s = Lateral(x.Dir, axis, c, out Vec3d n);
        double fN = NormalFactor(body, n);
        double reynolds = x.ReynoldsPerM * body.CrossflowDiameterM * s / fN;
        double cd = CrossflowDrag(x.Mach * s, reynolds);
        Push(into, body.CrossflowPoint, Vec3d.Scale(n, x.Q * body.CrossflowM2 * s * s * cd * fN));
      }
    }

    // One potential (slender-body) point, `way` 1 forward and −1 backward.
    static void Potential(BodyCoeffs body, Air air, PartFlow flow, double area, Vec3d point, double way,
        List<AppliedForce> into) {
      if (!LocalAt(air, flow, point, out Local l)) return;
      double c = Vec3d.Dot(l.Dir, body.Axis);
      double along = way * c;
      if (double.IsNaN(along) || along <= 0.0) return;
      double s = Lateral(l.Dir, body.Axis, c, out Vec3d n);
      double size = l.Q * area * 2.0 * s * along * Math.Sqrt(0.5 + 0.5 * along) * NormalFactor(body, n);
      Push(into, point, Vec3d.Scale(n, size));
    }

    static double StallWithHistory(double a, double stallAngle, double before) {
      double s;
      if (a > stallAngle) {
        double rise = Clamp((a - stallAngle) * StallRisePerRad, 0.0, 1.0);
        s = rise > before ? rise : before;
      } else if (a < stallAngle) {
        double fall = 1.0 - Clamp((stallAngle - a) * StallRecoveryPerRad, 0.0, 1.0);
        s = fall < before ? fall : before;
      } else {
        s = before;
      }
      s = Clamp(s, 0.0, 1.0);
      return s < MinStall ? 0.0 : s;
    }

    static double SteadyStall(double a, double stallAngle) {
      double s = a > stallAngle ? Clamp((a - stallAngle) * StallRisePerRad, 0.0, 1.0) : 0.0;
      return s < MinStall ? 0.0 : s;
    }

    static void WingForce(WingCoeffs wing, Air air, PartFlow flow, WingState state, bool steady,
        List<AppliedForce> into) {
      double before = Vec3d.Finite(state.Stall) ? Clamp(state.Stall, 0.0, 1.0) : 0.0;
      double originMach = Vec3d.Norm(flow.Velocity) / air.SpeedOfSoundMS;
      double centre = Smoothstep(TransonicFrom, TransonicTo, originMach);
      Vec3d point = Vec3d.Add(Vec3d.Scale(wing.AcSubsonic, 1.0 - centre), Vec3d.Scale(wing.AcSupersonic, centre));
      if (!LocalAt(air, flow, point, out Local l)) {
        // FAR resets the stall in still air.
        state.Stall = 0.0;
        return;
      }
      double m = l.Mach;
      double gamma = air.AdiabaticIndex;
      double across = Vec3d.Dot(l.Dir, wing.Normal);
      double alpha = Math.Asin(Clamp(-across, -1.0, 1.0));
      double a = Math.Abs(alpha);
      double stallAngle = wing.StallAngleRad.At(m);
      double stall = steady ? SteadyStall(a, stallAngle) : StallWithHistory(a, stallAngle, before);
      state.Stall = stall;

      double sinA = Math.Sin(alpha), cosA = Math.Cos(alpha);
      double blend = Smoothstep(TransonicFrom, TransonicTo, m);
      double subsonic = wing.LiftSlopePerRad.At(m) * sinA * cosA;
      double supersonic = 0.0;
      if (blend > 0.0) {
        double ms = m > SupersonicLiftMinMach ? m : SupersonicLiftMinMach;
        double sign = alpha < 0.0 ? -1.0 : 1.0;
        supersonic = cosA
          * sign
          * (2.0 / (gamma * ms * ms))
          * DiamondPressureDifference(ms, alpha, gamma)
          * wing.KLe.At(m);
      }
      double clean = ((1.0 - blend) * subsonic + blend * supersonic) * wing.DownwashFactor * wing.Exposure;
      double lift = clean * (1.0 - StallLiftLoss * stall);
      double profile = ProfileSkinFactor * SkinFriction(l.ReynoldsPerM * wing.MacM, m);
      double drag = (profile + wing.WaveDrag.At(m) + wing.InducedFactor.At(m) * clean * clean)
        * (1.0 + StallDragGain * stall);
      double floor = FlatPlateDrag(m) * sinA * sinA;
      drag = floor > drag ? floor : drag;

      Vec3d liftDir = Vec3d.Unit(Vec3d.Sub(wing.Normal, Vec3d.Scale(l.Dir, across)));
      double size = l.Q * wing.AreaM2;
      Vec3d force = Vec3d.Sub(Vec3d.Scale(liftDir, lift * size), Vec3d.Scale(l.Dir, drag * size));
      Push(into, point, force);
    }

    static void CanopyForce(Canopy canopy, Air air, PartFlow flow, List<AppliedForce> into) {
      if (!LocalAt(air, flow, canopy.Point, out Local l)) return;
      double size = l.Q * canopy.DragCoefficient * canopy.AreaM2 * Share(flow.Chute);
      Push(into, canopy.Point, Vec3d.Scale(l.Dir, -size));
    }

    // The forces on one part (N, part axes), into `into` (cleared first):
    // its body (or its `alone` body), its wing and its canopy. Air that is
    // not air (a vacuum, an unvalidated table's NaN) gives no force and
    // resets a wing's stall; a force that is not finite is left out.
    // `reynoldsLengthM`: the model's reference length for a part in its
    // vessel, `Alone.ReferenceLengthM` for a part flown alone.
    public static void EvaluatePart(PartModel part, Air air, PartFlow flow, double reynoldsLengthM,
        WingState state, bool steady, List<AppliedForce> into) {
      into.Clear();
      if (!IsAir(air)) {
        state.Stall = 0.0;
        return;
      }
      BodyForces(flow.Alone ? part.Alone : part.Body, air, flow, reynoldsLengthM, into);
      if (part.Wing != null) WingForce(part.Wing, air, flow, state, steady, into);
      if (part.Canopy != null) CanopyForce(part.Canopy, air, flow, into);
      // `retain` the finite, in order.
      int kept = 0;
      for (int i = 0; i < into.Count; i++) {
        AppliedForce f = into[i];
        if (f.Point.IsFinite && f.Force.IsFinite) into[kept++] = f;
      }
      if (kept < into.Count) into.RemoveRange(kept, into.Count - kept);
      if (!Vec3d.Finite(state.Stall)) state.Stall = 0.0;
    }

    // ---- the supersonic wing's shock-expansion (eval.rs) ----

    static double StagnationRatio(double inner, double outer, double gamma) {
      double k = 0.5 * (gamma - 1.0);
      return Math.Pow((1.0 + k * inner * inner) / (1.0 + k * outer * outer), gamma / (gamma - 1.0));
    }

    static double SinWeakShockAngle(double mach, double gamma, double deflection) {
      double m2 = mach * mach;
      double r = 1.0 / m2;
      double s = Math.Sin(deflection);
      double s2 = s * s;
      double b = -((m2 + 2.0) * r + gamma * s2);
      double c = ((gamma + 1.0) * (gamma + 1.0) * 0.25 + (gamma - 1.0) * r) * s2 + (2.0 * m2 + 1.0) * r * r;
      double d = (s2 - 1.0) * r * r;
      double q = c / 3.0 - b * b / 9.0;
      double rr = b * c / 6.0 - 0.5 * d - b * b * b / 27.0;
      double disc = q * q * q + rr * rr;
      if (disc > 0.001) return double.NaN;
      double root = disc < 0.0 ? Math.Sqrt(-disc) : 0.0;
      double phi = Math.Atan(root / rr);
      if (rr < 0.0) phi += Math.PI;
      phi /= 3.0;
      double minusQ = q < 0.0 ? Math.Sqrt(-q) : 0.0;
      double chi = -b / 3.0 - minusQ * (Math.Cos(phi) - Math.Sqrt(3.0) * Math.Sin(phi));
      if (chi > 0.0) return Math.Sqrt(chi);
      if (double.IsNaN(chi)) return double.NaN;
      return 0.0;
    }

    static double SinMaxShockAngle(double mach, double gamma) {
      double m2 = mach * mach;
      double h = (gamma + 1.0) * 0.5 * m2;
      double b = (2.0 - h) * m2;
      double a = gamma * m2 * m2;
      double c = -(h + 1.0);
      double t = b * b - 4.0 * a * c;
      double root = t > 0.0 ? Math.Sqrt(t) : 0.0;
      return Math.Sqrt((-b + root) / (2.0 * a));
    }

    // The static pressure ratio across an oblique shock; `machOut` behind it.
    static double Shock(double angle, double mach, double gamma, out double machOut) {
      double sinBeta = SinWeakShockAngle(mach, gamma, angle);
      if (!Vec3d.Finite(sinBeta)) sinBeta = SinMaxShockAngle(mach, gamma);
      double normal = sinBeta * mach;
      normal = normal > 1.0 ? normal : 1.0;
      double tangential = mach * Math.Sqrt(Clamp(1.0 - sinBeta * sinBeta, 0.0, 1.0));
      double n2 = normal * normal;
      double normalOut = Math.Sqrt(((gamma - 1.0) * n2 + 2.0) / (2.0 * gamma * n2 - (gamma - 1.0)));
      double pressure = (2.0 * gamma * n2 - (gamma - 1.0)) / (gamma + 1.0);
      machOut = Math.Sqrt(normalOut * normalOut + tangential * tangential);
      return pressure;
    }

    static double PrandtlMeyer(double beta, double gamma) {
      double g = Math.Sqrt((gamma + 1.0) / (gamma - 1.0));
      return g * Math.Atan(beta / g) - Math.Atan(beta);
    }

    static double InversePrandtlMeyer(double nu, double gamma) {
      double g2 = (gamma + 1.0) / (gamma - 1.0);
      double top = Math.Sqrt(ExpansionMaxMach * ExpansionMaxMach - 1.0);
      double most = PrandtlMeyer(top, gamma);
      double target = nu > most ? most : (nu > 0.0 ? nu : 0.0);
      double lo = 0.0, hi = top, x = 1.0;
      for (int i = 0; i < InversePrandtlMeyerSteps; i++) {
        double f = PrandtlMeyer(x, gamma) - target;
        if (f > 0.0) hi = x;
        else lo = x;
        double slope = 1.0 / (1.0 + x * x / g2) - 1.0 / (1.0 + x * x);
        double next = x - f / slope;
        x = next >= lo && next <= hi ? next : 0.5 * (lo + hi);
      }
      return Math.Sqrt(1.0 + x * x);
    }

    // The static pressure ratio across a Prandtl–Meyer expansion; `machOut` after it.
    static double Expansion(double angle, double mach, double gamma, out double machOut) {
      mach = mach > 1.0 ? mach : 1.0;
      double beta = Math.Sqrt(mach * mach - 1.0);
      machOut = InversePrandtlMeyer(PrandtlMeyer(beta, gamma) + angle, gamma);
      return StagnationRatio(mach, machOut, gamma);
    }

    // FAR's shock-expansion pressure difference across a symmetric diamond
    // aerofoil, over the free stream's static pressure.
    public static double DiamondPressureDifference(double mach, double alphaRad, double adiabaticIndex) {
      double gamma = adiabaticIndex;
      double h = DiamondHalfAngleRad;
      double a = Math.Abs(alphaRad);
      double upper = h - a;
      double p1, m1;
      if (upper >= 0.0) p1 = Shock(upper, mach, gamma, out m1);
      else p1 = Expansion(-upper, mach, gamma, out m1);
      double p2 = Expansion(2.0 * h, m1, gamma, out _) * p1;
      double p3 = Shock(h + a, mach, gamma, out double m3);
      double p4 = Expansion(2.0 * h, m3, gamma, out _) * p3;
      return (p3 + p4 - (p1 + p2)) * 0.5;
    }
  }
}
