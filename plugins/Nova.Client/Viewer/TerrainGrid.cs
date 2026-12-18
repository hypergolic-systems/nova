using System;

namespace Nova.Client.Viewer {

  // The grid a TerrainPatch is sampled on (proto/nova_control.proto,
  // TerrainWanted and TerrainPatch), in the body's fixed axes, metres.
  // Plain .NET: no UnityEngine, no KSP, so the check console
  // (plugins/Nova.ViewerCases) runs the code KSP runs.
  //
  // The grid is the plane tangent to the body at the disc's centre: +X
  // east, +Y up (out of the body at the centre), +Z east × up. Sample
  // (ix, iz) is at (ix·s, h, iz·s) in it, so its height h is measured
  // along the grid's up, not along the body's radius through the sample:
  // the ground there is where that vertical line meets the surface. The
  // surface is a radius for each direction from the body's centre (the
  // PQS function, in KSP).
  public sealed class TerrainGrid {
    public readonly Vec3 Origin, East, Up, Back;
    public readonly int N;
    public readonly double Spacing;

    // How many times a sample's height is refined at most, and how close to
    // the surface is close enough, m.
    public const int MaxSteps = 30;
    public const double Settled = 1e-4;

    TerrainGrid(Vec3 origin, Vec3 east, Vec3 up, Vec3 back, int n, double spacing) {
      Origin = origin; East = east; Up = up; Back = back; N = n; Spacing = spacing;
    }

    // The grid for a disc of `radius` about the point `centre` (body-fixed,
    // on the body's radius) at `spacing`, wide enough to hold the disc and
    // at most 1025 samples a side; null for a request that is not a disc.
    public static TerrainGrid For(Vec3 centre, double radius, double spacing) {
      double c = centre.Length;
      if (!(c > 0.0) || !Num.IsFinite(c) || !(spacing > 0.0) || !(radius > 0.0) || !Num.IsFinite(radius) || !Num.IsFinite(spacing)) return null;
      Vec3 up = centre * (1.0 / c);
      Vec3 east = new Vec3(0, 0, 1).Cross(up);
      east = east.Length > 1e-9 ? east * (1.0 / east.Length) : new Vec3(0, 1, 0);
      Vec3 back = east.Cross(up);
      double sides = Math.Ceiling(2.0 * radius / spacing) + 1.0;
      int n = (int)Math.Max(2.0, Math.Min(1025.0, sides));
      double half = (n - 1) * spacing / 2.0;
      return new TerrainGrid(centre - east * half - back * half, east, up, back, n, spacing);
    }

    public int Count => N * N;

    // Sample i's foot on the grid's plane (height 0), body-fixed.
    public Vec3 Foot(int i) => Origin + East * ((i % N) * Spacing) + Back * ((i / N) * Spacing);

    // Sample i at height h, body-fixed.
    public Vec3 At(int i, double h) => Foot(i) + Up * h;

    // The height of sample i: where the grid's vertical through its foot
    // meets the surface. `surface` gives the surface's distance from the
    // body's centre along a unit direction. The height h is the root of
    // f(h) = |foot + h·up| − surface(direction of foot + h·up), found by
    // the secant method from `seed` (a neighbour's height, or the centre's)
    // and one step of the projection h ← R(q)·(q·up) − foot·up (the
    // surface's point along the current direction, put on the vertical);
    // a secant step that does not shrink |f| is replaced by a projection
    // step. Stops when the point is within Settled of the surface or a
    // step moves h by less than that: about two evaluations a sample on a
    // patch a few hundred metres wide, four or five on one 250 km wide.
    public double Height(int i, Func<Vec3, double> surface, double seed) {
      Vec3 foot = Foot(i);
      double h0 = Num.IsFinite(seed) ? seed : 0.0;
      double f0 = Miss(foot, h0, surface, out double p0);
      if (!Num.IsFinite(f0) || Math.Abs(f0) < Settled) return h0;
      double h1 = p0, f1 = Miss(foot, h1, surface, out double p1);
      for (int k = 0; k < MaxSteps && Num.IsFinite(f1); k++) {
        if (Math.Abs(f1) < Settled || Math.Abs(h1 - h0) < Settled) break;
        double next = f1 != f0 ? h1 - f1 * (h1 - h0) / (f1 - f0) : p1;
        double fn = Miss(foot, next, surface, out double pn);
        if (!Num.IsFinite(fn) || Math.Abs(fn) > Math.Abs(f1)) {
          next = p1;
          fn = Miss(foot, next, surface, out pn);
          if (!Num.IsFinite(fn)) break;
        }
        h0 = h1; f0 = f1;
        h1 = next; f1 = fn; p1 = pn;
      }
      return h1;
    }

    // f(h) for sample `foot`, and the projection step from h.
    double Miss(Vec3 foot, double h, Func<Vec3, double> surface, out double projected) {
      Vec3 x = foot + Up * h;
      double len = x.Length;
      projected = double.NaN;
      if (!(len > 0.0)) return double.NaN;
      Vec3 q = x * (1.0 / len);
      double r = surface(q);
      projected = r * q.Dot(Up) - foot.Dot(Up);
      return len - r;
    }

    // The rotation from the grid's axes to the body's: its columns are
    // east, up and the third axis.
    public Quat Rotation => FromAxes(East, Up, Back);

    public static Quat FromAxes(Vec3 x, Vec3 y, Vec3 z) {
      double m00 = x.X, m01 = y.X, m02 = z.X;
      double m10 = x.Y, m11 = y.Y, m12 = z.Y;
      double m20 = x.Z, m21 = y.Z, m22 = z.Z;
      double trace = m00 + m11 + m22;
      Quat q;
      if (trace > 0) {
        double s = Math.Sqrt(trace + 1.0) * 2;
        q = new Quat((m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s);
      } else if (m00 > m11 && m00 > m22) {
        double s = Math.Sqrt(1.0 + m00 - m11 - m22) * 2;
        q = new Quat(0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s);
      } else if (m11 > m22) {
        double s = Math.Sqrt(1.0 + m11 - m00 - m22) * 2;
        q = new Quat((m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s);
      } else {
        double s = Math.Sqrt(1.0 + m22 - m00 - m11) * 2;
        q = new Quat((m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s);
      }
      return q.Normalized();
    }
  }
}
