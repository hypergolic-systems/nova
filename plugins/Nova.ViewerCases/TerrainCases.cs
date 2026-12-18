using System;
using System.Collections.Generic;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // The quad lattice (plugins/Nova.Client/Viewer/QuadLattice.cs) the client
  // builds stock's quads on, against stock's rule on made-up faces: a key's
  // path and place on the cube, which quad a direction is in, quads meeting
  // at their seams, stock's triangulation, and a ray from the centre meeting
  // a quad. That KSP's quads are stock's own is checked in KSP
  // (TestHooks's terrain_quads).
  static class TerrainCases {
    // A face of a made-up lattice: its root rotation as columns (x, up, z).
    sealed class Face {
      public Vec3 X, Up, Z;
      public Vec3 Rotate(Vec3 v) => X * v.X + Up * v.Y + Z * v.Z;
    }

    static Face[] Faces() {
      var faces = new Face[6];
      for (int f = 0; f < 6; f++) {
        Vec3 up = QuadLattice.RootAxes[f];
        Vec3 x = Math.Abs(up.X) > 0.5 ? new Vec3(0, 0, up.X) : new Vec3(up.Y + up.Z, 0, 0);
        faces[f] = new Face { X = x, Up = up, Z = x.Cross(up) };
      }
      return faces;
    }

    const double Radius = 600e3;

    // Vertex k of a quad as stock places it on the cube: its plane position
    // plus its root's rotation of the cache vertex, scaled.
    static Vec3 OnCube(Face face, QuadKey key, int n, int k) {
      Vec3 place = QuadLattice.PlanePosition(face.Up, face.Rotate, key);
      QuadLattice.CacheVertex(n, k, out float x, out float z);
      return place + face.Rotate(new Vec3(x, 0, z) * QuadLattice.Scale(key.Level));
    }

    public static string Lattice() {
      Face[] faces = Faces();
      Vec3[] ax = new Vec3[6], az = new Vec3[6];
      for (int f = 0; f < 6; f++) { ax[f] = faces[f].X; az[f] = faces[f].Z; }
      var rng = new Random(7);
      const int level = 9, n = QuadLattice.StockSide;
      for (int c = 0; c < 200; c++) {
        var key = new QuadKey((uint)rng.Next(6), level, (uint)rng.Next(1 << level), (uint)rng.Next(1 << level));
        // The path takes x's and y's bits, most significant first.
        uint px = 0, py = 0;
        foreach (int i in QuadLattice.Path(key)) { px = px * 2 + (uint)(i % 2); py = py * 2 + (uint)(i / 2); }
        if (px != key.X || py != key.Y) return "the path of " + key + " is not its x and y";
        // Stock's sum from the root is the quad's centre on the cube.
        double side = 2.0 / (1 << level);
        Face face = faces[key.Face];
        Vec3 want = face.Up + face.X * (-1 + (key.X + 0.5) * side) + face.Z * (-1 + (key.Y + 0.5) * side);
        Vec3 place = QuadLattice.PlanePosition(face.Up, face.Rotate, key);
        if (!((place - want).Length < 1e-12)) return "the place of " + key + " is " + (place - want).Length + " off its centre";
        // Its centre, and each of its interior vertices, are in it.
        if (!QuadLattice.QuadOf(place * (1.0 / place.Length), ax, az, level, out QuadKey back) || !Same(back, key)) return "the centre of " + key + " is in " + back;
        for (int k = 0; k < n * n; k++) {
          int i = k % n, j = k / n;
          if (i == 0 || j == 0 || i == n - 1 || j == n - 1) continue;
          Vec3 v = OnCube(face, key, n, k);
          if (!QuadLattice.QuadOf(v * (1.0 / v.Length), ax, az, level, out back) || !Same(back, key)) return "vertex " + k + " of " + key + " is in " + back;
        }
        // Its neighbour along x shares its edge: vertex (0, j) here is
        // (n − 1, j) there (the cache runs against the face's axes), on
        // the sphere within a millimetre at Kerbin's radius (the cache is
        // single precision).
        if (key.X + 1 < (1u << level)) {
          var next = new QuadKey(key.Face, level, key.X + 1, key.Y);
          for (int j = 0; j < n; j++) {
            Vec3 a = OnCube(face, key, n, j * n), b = OnCube(face, next, n, j * n + n - 1);
            double apart = (a * (1.0 / a.Length) - b * (1.0 / b.Length)).Length * Radius;
            if (!(apart < 1e-3)) return Program.F("{0} and {1} are {2:G3} m apart at their seam", key, next, apart);
          }
        }
      }
      return null;
    }

    static bool Same(QuadKey a, QuadKey b) => a.Face == b.Face && a.Level == b.Level && a.X == b.X && a.Y == b.Y;

    // Stock's triangulation: two triangles a cell, all wound one way, each
    // inner edge shared by two triangles running it opposite ways and each
    // edge of the quad's rim by one.
    public static string Triangles() {
      int n = QuadLattice.StockSide;
      int[] t = QuadLattice.Triangles(n);
      if (t.Length != (n - 1) * (n - 1) * 6) return "not two triangles a cell";
      var edges = new Dictionary<(int, int), int>();
      double first = 0;
      for (int i = 0; i < t.Length; i += 3) {
        // In the cache's plane (x, z): every triangle wound the same way.
        double area = 0;
        for (int e = 0; e < 3; e++) {
          int a = t[i + e], b = t[i + (e + 1) % 3];
          QuadLattice.CacheVertex(n, a, out float ax, out float az);
          QuadLattice.CacheVertex(n, b, out float bx, out float bz);
          area += (double)ax * bz - (double)bx * az;
          edges[(a, b)] = edges.TryGetValue((a, b), out int c) ? c + 1 : 1;
        }
        if (i == 0) first = area;
        if (!(area * first > 0)) return "triangle " + i / 3 + " is wound the other way";
      }
      int rim = 0;
      foreach (var kv in edges) {
        if (kv.Value != 1) return "an edge run twice the same way";
        if (!edges.ContainsKey((kv.Key.Item2, kv.Key.Item1))) rim++;
      }
      if (rim != 4 * (n - 1)) return rim + " edges on the rim";
      return null;
    }

    // A ray from the centre meets a quad on a bumpy surface at each of its
    // vertices, at the plane of the triangle it passes through between
    // them, and nowhere outside it.
    public static string Ray() {
      Face face = Faces()[2];
      int n = QuadLattice.StockSide;
      var key = new QuadKey(2, 9, 300, 17);
      Func<Vec3, double> surface = d => Radius + 50 * Math.Sin(d.X * 4000) + 30 * Math.Cos(d.Z * 3000);
      var v = new Vec3[n * n];
      for (int k = 0; k < n * n; k++) { Vec3 c = OnCube(face, key, n, k); Vec3 d = c * (1.0 / c.Length); v[k] = d * surface(d); }
      int[] t = QuadLattice.Triangles(n);
      Vec3 centre = (v[0] + v[n * n - 1]) * 0.5;
      for (int k = 0; k < n * n; k++) {
        // A hair inside the quad from each vertex, toward its middle.
        Vec3 d = v[k] + (centre - v[k]) * 1e-9;
        double r = QuadLattice.RadiusAlong(d * (1.0 / d.Length), v, t);
        if (!(Math.Abs(r - d.Length) < 1e-3)) return Program.F("at vertex {0}: {1} against {2}", k, r, d.Length);
      }
      for (int i = 0; i + 2 < t.Length; i += 3) {
        Vec3 mid = (v[t[i]] + v[t[i + 1]] + v[t[i + 2]]) * (1.0 / 3.0);
        double r = QuadLattice.RadiusAlong(mid * (1.0 / mid.Length), v, t);
        if (!(Math.Abs(r - mid.Length) < 1e-3)) return Program.F("in triangle {0}: {1} against {2}", i / 3, r, mid.Length);
      }
      Vec3 outside = v[0] + (v[0] - centre) * 0.1;
      if (!double.IsNaN(QuadLattice.RadiusAlong(outside * (1.0 / outside.Length), v, t))) return "met outside the quad";
      return null;
    }
  }
}
