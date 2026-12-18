using System;

namespace Nova.Client.Viewer {

  // Vectors, rotations and the playout's interpolation, in doubles, for the
  // viewer (Realtime.cs, Playout.cs). Plain .NET: no UnityEngine, no KSP, so
  // the check console (plugins/Nova.ViewerCases, `just viewer-cases`)
  // compiles it as KSP does. Ported from the viewer spike's Core/Math.cs;
  // the Rust twin is tools/scripted-client/src/viewer.rs (`hermite`,
  // `hermite_rotation`, `log`, `exp`).
  //
  // Frame and convention as the real-time channel's (proto/
  // nova_realtime.proto): right-handed, a rotation takes the root part's
  // axes into the body's inertial frame. .NET Framework 4.8 has neither
  // Math.Clamp nor double.IsFinite: see Num.

  public struct Vec3 {
    public double X, Y, Z;
    public Vec3(double x, double y, double z) { X = x; Y = y; Z = z; }
    public static readonly Vec3 Zero = new Vec3(0, 0, 0);
    public static Vec3 operator +(Vec3 a, Vec3 b) => new Vec3(a.X + b.X, a.Y + b.Y, a.Z + b.Z);
    public static Vec3 operator -(Vec3 a, Vec3 b) => new Vec3(a.X - b.X, a.Y - b.Y, a.Z - b.Z);
    public static Vec3 operator -(Vec3 a) => new Vec3(-a.X, -a.Y, -a.Z);
    public static Vec3 operator *(Vec3 a, double s) => new Vec3(a.X * s, a.Y * s, a.Z * s);
    public double Dot(Vec3 b) => X * b.X + Y * b.Y + Z * b.Z;
    public Vec3 Cross(Vec3 b) => new Vec3(Y * b.Z - Z * b.Y, Z * b.X - X * b.Z, X * b.Y - Y * b.X);
    public double Length => Math.Sqrt(Dot(this));
    public bool IsFinite => Num.IsFinite(X) && Num.IsFinite(Y) && Num.IsFinite(Z);
    public override string ToString() => string.Format(System.Globalization.CultureInfo.InvariantCulture, "({0:G9}, {1:G9}, {2:G9})", X, Y, Z);
  }

  public struct Quat {
    public double X, Y, Z, W;
    public Quat(double x, double y, double z, double w) { X = x; Y = y; Z = z; W = w; }
    public static readonly Quat Identity = new Quat(0, 0, 0, 1);
    public Vec3 V => new Vec3(X, Y, Z);
    public Quat Conj => new Quat(-X, -Y, -Z, W);

    public static Quat operator *(Quat a, Quat b) => new Quat(
      a.W * b.X + a.X * b.W + a.Y * b.Z - a.Z * b.Y,
      a.W * b.Y - a.X * b.Z + a.Y * b.W + a.Z * b.X,
      a.W * b.Z + a.X * b.Y - a.Y * b.X + a.Z * b.W,
      a.W * b.W - a.X * b.X - a.Y * b.Y - a.Z * b.Z);

    // A unit quaternion; the identity for a zero or non-finite one.
    public Quat Normalized() {
      double n = Math.Sqrt(X * X + Y * Y + Z * Z + W * W);
      return n > 0 && Num.IsFinite(n) ? new Quat(X / n, Y / n, Z / n, W / n) : Identity;
    }

    public Vec3 Rotate(Vec3 v) {
      Vec3 u = V;
      Vec3 t = u.Cross(v) * 2.0;
      return v + t * W + u.Cross(t);
    }

    // The rotation by the rotation vector `r` (axis times angle).
    public static Quat Exp(Vec3 r) {
      double a = r.Length;
      if (a < 1e-12) return new Quat(r.X * 0.5, r.Y * 0.5, r.Z * 0.5, 1).Normalized();
      double s = Math.Sin(a * 0.5) / a;
      return new Quat(r.X * s, r.Y * s, r.Z * s, Math.Cos(a * 0.5));
    }

    // The rotation vector, the shorter way round.
    public Vec3 Log() {
      Quat q = W < 0 ? new Quat(-X, -Y, -Z, -W) : this;
      double s = q.V.Length;
      if (s < 1e-12) return q.V * 2.0;
      return q.V * (2.0 * Math.Atan2(s, q.W) / s);
    }

    // The angle between two attitudes, radians.
    public double AngleTo(Quat o) => (o * Conj).Log().Length;
  }

  public static class Interp {
    // Cubic Hermite from p0 (tangent v0) to p1 (tangent v1) over a span of
    // h, at the fraction s: exact for a constant acceleration.
    public static Vec3 Hermite(Vec3 p0, Vec3 v0, Vec3 p1, Vec3 v1, double h, double s) {
      double s2 = s * s, s3 = s2 * s;
      return p0 * (2 * s3 - 3 * s2 + 1) + v0 * (h * (s3 - 2 * s2 + s)) + p1 * (-2 * s3 + 3 * s2) + v1 * (h * (s3 - s2));
    }

    // The Hermite's rate of change with time (the span h a time): the
    // velocity that goes with Hermite's position.
    public static Vec3 HermiteVelocity(Vec3 p0, Vec3 v0, Vec3 p1, Vec3 v1, double h, double s) {
      double s2 = s * s;
      Vec3 dp = p0 * (6 * s2 - 6 * s) + v0 * (h * (3 * s2 - 4 * s + 1)) + p1 * (-6 * s2 + 6 * s) + v1 * (h * (3 * s2 - 2 * s));
      return h != 0 ? dp * (1.0 / h) : v0 * (1 - s) + v1 * s;
    }

    // Cubic Hermite on the inertial rotation vector relative to q0, the
    // inertial spins w0, w1 as tangents: exact for a constant spin.
    public static Quat HermiteRotation(Quat q0, Vec3 w0, Quat q1, Vec3 w1, double h, double s) {
      Vec3 r1 = (q1 * q0.Conj).Log();
      Vec3 r = Hermite(Vec3.Zero, w0, r1, w1, h, s);
      return (Quat.Exp(r) * q0).Normalized();
    }
  }

  public static class Num {
    public static bool IsFinite(double x) => !double.IsNaN(x) && !double.IsInfinity(x);
    public static double Clamp(double x, double lo, double hi) => x < lo ? lo : x > hi ? hi : x;
  }
}
