using System;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // The grid a terrain patch is sampled on (plugins/Nova.Client/Viewer/
  // TerrainGrid.cs) against made-up surfaces: every sample, placed as the
  // protocol places it (origin + rotation · (ix·s, h, iz·s)), lies on the
  // surface; the rotation's columns are the grid's axes and right-handed.
  static class TerrainCases {
    // The worst distance of a sample, placed as the server places it, from
    // the surface along its own direction, m; heights from `height`.
    static double Worst(TerrainGrid g, Func<Vec3, double> surface, Func<int, double> height) {
      Quat r = g.Rotation;
      double worst = 0;
      for (int i = 0; i < g.Count; i++) {
        double h = height(i);
        Vec3 at = g.Origin + r.Rotate(new Vec3((i % g.N) * g.Spacing, h, (i / g.N) * g.Spacing));
        double off = Math.Abs(at.Length - surface(at * (1.0 / at.Length)));
        if (!(off <= worst)) worst = off;
      }
      return worst;
    }

    static string OnSurface(string name, Vec3 centre, double radius, double spacing, Func<Vec3, double> surface, bool wide = true) {
      TerrainGrid g = TerrainGrid.For(centre, radius, spacing);
      if (g == null) return name + ": no grid";
      // Seeded as Terrain.cs seeds it: the previous sample's height, the
      // first from the centre's.
      var heights = new double[g.Count];
      double seed = surface(centre * (1.0 / centre.Length)) - centre.Length;
      long calls = 0; Func<Vec3, double> counted = q => { calls++; return surface(q); };
      for (int i = 0; i < g.Count; i++) seed = heights[i] = g.Height(i, counted, seed);
      Console.WriteLine(Program.F("     {0}: {1:0.00} surface evaluations a sample", name, (double)calls / g.Count));
      double worst = Worst(g, surface, i => heights[i]);
      if (!(worst < 1e-3)) return Program.F("{0}: a sample {1:G4} m off the surface", name, worst);
      if (!wide) return null;
      // The same surface measured along the body's radius instead: on a wide
      // patch the case tells the two apart.
      double radial = Worst(g, surface, i => { Vec3 p = g.Foot(i); return surface(p * (1.0 / p.Length)) - p.Length; });
      if (!(radial > 0.1)) return Program.F("{0}: radial heights are only {1:G4} m off, the case cannot tell them apart", name, radial);
      return null;
    }

    public static string Grid() {
      // The axes: east, up, east × up as the rotation's columns, right-handed.
      foreach (Vec3 c in new[] { new Vec3(600e3, 0, 0), new Vec3(1, 2, 3) * (600e3 / Math.Sqrt(14)), new Vec3(0, 0, 600e3), new Vec3(-3e5, 4e5, -1e5) }) {
        TerrainGrid g = TerrainGrid.For(c, 300, 1);
        Quat r = g.Rotation;
        double err = (r.Rotate(new Vec3(1, 0, 0)) - g.East).Length + (r.Rotate(new Vec3(0, 1, 0)) - g.Up).Length + (r.Rotate(new Vec3(0, 0, 1)) - g.Back).Length;
        if (!(err < 1e-12)) return Program.F("the rotation is not the grid's axes at {0}: {1:G4}", c, err);
        if (!((g.Up - c * (1.0 / c.Length)).Length < 1e-12)) return "up is not out of the body at the centre";
        if (!(Math.Abs(g.East.Cross(g.Up).Dot(g.Back) - 1) < 1e-12)) return "the axes are not right-handed";
        // The disc is on the grid: its centre is the grid's middle.
        Vec3 middle = g.Foot(0) + (g.East + g.Back) * ((g.N - 1) * g.Spacing / 2);
        if (!((middle - c).Length < 1e-6)) return "the disc's centre is not the grid's middle";
      }
      if (TerrainGrid.For(Vec3.Zero, 10, 1) != null || TerrainGrid.For(new Vec3(1, 0, 0), double.NaN, 1) != null || TerrainGrid.For(new Vec3(1, 0, 0), 10, 0) != null)
        return "a request that is not a disc gave a grid";

      // A sphere above the body's radius, on a patch as wide as the server
      // asks for (257 a side, 1 km apart) on a small body: heights measured
      // along the grid's up, not the radius.
      const double R = 200e3;
      Vec3 at = new Vec3(0.3, -0.5, 0.8);
      at = at * (R / at.Length);
      string f = OnSurface("a sphere 5 km up", at, 128e3, 1000, q => R + 5000);
      if (f != null) return f;
      f = OnSurface("a sphere 5 km up, near a vessel", at, 150, 1, q => R + 5000, wide: false);
      if (f != null) return f;
      // A slope: the surface rises with latitude.
      f = OnSurface("a slope", at, 20e3, 200, q => R + 2000 + 3000 * q.Z);
      if (f != null) return f;
      // A bump 3 km high, 10 km across, off the patch's centre.
      Vec3 peak = (at * (1.0 / R) + new Vec3(0.02, 0.01, 0)) ;
      peak = peak * (1.0 / peak.Length);
      return OnSurface("a bump", at, 30e3, 250, q => {
        double a = Math.Acos(Num.Clamp(q.Dot(peak), -1, 1)) * R;
        return R + 1000 + 3000 * Math.Exp(-(a * a) / (5e3 * 5e3));
      });
    }
  }
}
