using System;

namespace Nova.Client.Aero {

  // The air, as the server has it (aero.md AERO-2; architecture D28): a
  // line-by-line port of nova_sim::atmosphere (server/nova-sim/src/
  // atmosphere.rs, the normative definition), checked against the cases
  // the Rust writes (server/nova-server/tests/atmosphere-cases.txt,
  // `just aero-cases`). The same operations in the same order, so the
  // figures are the server's to the bit. Plain .NET: no UnityEngine, no
  // protobuf, so the check console (plugins/Nova.AeroCases) compiles it.
  //
  // Notes kept from the Rust (server/nova-aero/src/eval.rs): Rust's
  // f64::max returns the other operand where one is NaN, so `x.max(0.0)` is
  // written `x > 0.0 ? x : 0.0`; .NET Framework 4.8 has neither Math.Clamp
  // nor double.IsFinite; no fused multiply-add.

  // A key of a curve against altitude, as KSP's FloatCurve keys.
  public struct CurveKey {
    public double AltitudeM;
    public double Value;
    public double InTangent;
    public double OutTangent;

    public CurveKey(double altitudeM, double value, double inTangent, double outTangent) {
      AltitudeM = altitudeM;
      Value = value;
      InTangent = inTangent;
      OutTangent = outTangent;
    }
  }

  public static class Curve {
    // FloatCurve::evaluate: the cubic Hermite between the two keys about
    // `x`, the first value below the first key (and for an `x` that is not
    // a number), the last above the last; 0 for no keys. Keys out of order
    // give a number, never a throw.
    public static double Evaluate(CurveKey[] keys, double x) {
      if (keys == null || keys.Length == 0) return 0.0;
      if (keys.Length == 1 || double.IsNaN(x) || x <= keys[0].AltitudeM) return keys[0].Value;
      CurveKey last = keys[keys.Length - 1];
      if (x >= last.AltitudeM) return last.Value;

      // `keys.partition_point(|k| k.time <= x).clamp(1, len - 1) - 1`.
      int p = PartitionPoint(keys, x);
      int i = (p < 1 ? 1 : (p > keys.Length - 1 ? keys.Length - 1 : p)) - 1;
      CurveKey k0 = keys[i];
      CurveKey k1 = keys[i + 1];
      double dt = k1.AltitudeM - k0.AltitudeM;
      if (dt == 0.0) return k0.Value;
      double t = (x - k0.AltitudeM) / dt;

      double h00 = (1.0 + 2.0 * t) * ((1.0 - t) * (1.0 - t));
      double h10 = t * ((1.0 - t) * (1.0 - t));
      double h01 = t * t * (3.0 - 2.0 * t);
      double h11 = t * t * (t - 1.0);

      return h00 * k0.Value
        + h10 * dt * k0.OutTangent
        + h01 * k1.Value
        + h11 * dt * k1.InTangent;
    }

    // Rust's `partition_point(|k| k.time <= x)` step for step (core's
    // binary_search_by: halve `size` from the base, no early exit, then one
    // last comparison), so that keys out of order give the same segment as
    // the server's.
    static int PartitionPoint(CurveKey[] keys, double x) {
      int size = keys.Length;
      if (size == 0) return 0;
      int b = 0;
      while (size > 1) {
        int half = size / 2;
        int mid = b + half;
        if (keys[mid].AltitudeM <= x) b = mid;
        size -= half;
      }
      return b + (keys[b].AltitudeM <= x ? 1 : 0);
    }
  }

  // The air a part flies through: the evaluator's input (nova_aero::eval::Air).
  public struct Air {
    public double DensityKgM3;
    public double SpeedOfSoundMS;
    public double TemperatureK;
    public double AdiabaticIndex;

    // No air: no force (aero.md, Decision 5).
    public static readonly Air None = new Air();
  }

  // A body's atmosphere, as nova_sim::Atmosphere.
  public sealed class Atmosphere {
    // The molar gas constant, J/(mol·K) (nova_sim::atmosphere::GAS_CONSTANT).
    public const double GasConstant = 8.31446261815324;

    public double DepthM;
    public CurveKey[] PressurePa = new CurveKey[0];
    public CurveKey[] TemperatureK = new CurveKey[0];
    public double MolarMassKgPerMol;
    public double AdiabaticIndex;

    static bool Finite(double x) => !double.IsNaN(x) && !double.IsInfinity(x);

    // Below the top (false for an altitude that is not a number).
    bool Inside(double altitudeM) => altitudeM < DepthM;

    // Pa: 0 at or above the top, at no altitude, and never below 0.
    public double PressureAt(double altitudeM) {
      if (!Inside(altitudeM)) return 0.0;
      double p = Curve.Evaluate(PressurePa, altitudeM);
      return p > 0.0 ? p : 0.0;
    }

    // K: 0 at or above the top and at no altitude.
    public double TemperatureAt(double altitudeM) {
      if (!Inside(altitudeM)) return 0.0;
      return Curve.Evaluate(TemperatureK, altitudeM);
    }

    // kg/m³: p·M/(R·T); 0 unless pressure, temperature and molar mass are
    // all above 0.
    public double DensityKgM3(double altitudeM) {
      double p = PressureAt(altitudeM);
      double t = TemperatureAt(altitudeM);
      double m = MolarMassKgPerMol;
      if (p > 0.0 && t > 0.0 && m > 0.0 && Finite(m) && Finite(t)) return p * m / (GasConstant * t);
      return 0.0;
    }

    // m/s: √(γ·R·T/M); 0 where the density is 0 or there is no adiabatic index.
    public double SpeedOfSoundMS(double altitudeM) {
      double g = AdiabaticIndex;
      if (DensityKgM3(altitudeM) > 0.0 && g > 0.0 && Finite(g))
        return Math.Sqrt(g * GasConstant * TemperatureAt(altitudeM) / MolarMassKgPerMol);
      return 0.0;
    }

    // The air at an altitude, as the server's aero::air.
    public Air At(double altitudeM) {
      return new Air {
        DensityKgM3 = DensityKgM3(altitudeM),
        SpeedOfSoundMS = SpeedOfSoundMS(altitudeM),
        TemperatureK = TemperatureAt(altitudeM),
        AdiabaticIndex = AdiabaticIndex,
      };
    }
  }
}
