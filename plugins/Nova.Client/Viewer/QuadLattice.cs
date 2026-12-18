using System;

namespace Nova.Client.Viewer {

  // A body's ground as stock's PQS lays it out (specs/architecture.md
  // §5.10, D33; proto/nova_control.proto, "The ground"), in plain C#: the
  // quad lattice's keys, the path from a face's root quad down to a key,
  // where a quad's centre is on the lattice's cube, stock's cache vertices
  // and triangulation; which quad a direction is in, and where a ray from the centre
  // meets a quad. What only KSP has (its float matrices, its PQS mods) is
  // KSP's side (StockQuads.cs), which takes its steps from here.
  //
  // Stock's rule (PQS.CreateQuads, PQ.SetupQuad, PQ.Subdivide, PQS.BuildQuad,
  // PQS.CreateCache, PQS.CreateIndexCache):
  // - six root quads, subdivision 0, at the unit axes (+X, −X, +Y, −Y, +Z,
  //   −Z of the PQS's own frame), each turned by FromToRotation(up, axis)
  //   and spanning ±1 of its plane;
  // - a quad's child i (0 to 3) sits at parent + rot · ((i % 2 − ½)·s, 0,
  //   (i / 2 − ½)·s), s the parent's side over 2 (the root's is 1), at
  //   subdivision + 1; the lattice key's x and y take one bit of each child
  //   index, most significant first;
  // - a quad of subdivision L ≥ 1 is drawn from the matrix TRS(its plane
  //   position, the root's rotation, 1/2^(L−1)) applied to the cache's
  //   n × n vertices (n = 15), vertex j·n + i at (½ − i/(n−1), 0,
  //   ½ − j/(n−1)); each vertex lies along that point's direction, at the
  //   PQS's height there;
  // - two triangles a cell, (v, v+n, v+1) and (v+1, v+n, v+n+1).
  public struct QuadKey {
    public uint Face, Level, X, Y;
    public QuadKey(uint face, uint level, uint x, uint y) { Face = face; Level = level; X = x; Y = y; }
    public override string ToString() => "(" + Face + ", " + Level + ", " + X + ", " + Y + ")";
  }

  public static class QuadLattice {
    // Stock's quad of vertices a side (PQS.cacheSideVertCount).
    public const int StockSide = 15;

    // The unit axis of each root quad, in stock's order (PQS.QI: xPos,
    // xNeg, yPos, yNeg, zPos, zNeg), in the PQS's own frame.
    public static readonly Vec3[] RootAxes = {
      new Vec3(1, 0, 0), new Vec3(-1, 0, 0), new Vec3(0, 1, 0), new Vec3(0, -1, 0), new Vec3(0, 0, 1), new Vec3(0, 0, -1),
    };

    // Whether a key is a quad of a lattice `maxLevel` deep at its finest.
    public static bool IsFinest(QuadKey k, int maxLevel) =>
      k.Face < 6 && k.Level == maxLevel && maxLevel >= 1 && maxLevel <= 20 && k.X < (1u << maxLevel) && k.Y < (1u << maxLevel);

    // The child index taken at each subdivision from the root down to the
    // key (PQ.Subdivide's i: x's bit plus twice y's).
    public static int[] Path(QuadKey k) {
      var path = new int[k.Level];
      for (int s = 0; s < k.Level; s++) {
        int shift = (int)k.Level - 1 - s;
        path[s] = (int)((k.X >> shift) & 1) + 2 * (int)((k.Y >> shift) & 1);
      }
      return path;
    }

    // The quad's position on the lattice's cube, as PQ.Subdivide adds it
    // up from the root's: `rotate` is the root's rotation applied to a
    // vector (QuaternionD · Vector3d in KSP), so that the sum is stock's to
    // the bit when it is stock's.
    public static Vec3 PlanePosition(Vec3 root, Func<Vec3, Vec3> rotate, QuadKey k) {
      Vec3 at = root;
      double side = 1.0;
      foreach (int i in Path(k)) {
        int x = i % 2, z = i / 2;
        at = at + rotate(new Vec3((x - 0.5) * side, 0.0, (z - 0.5) * side));
        side *= 0.5;
      }
      return at;
    }

    // A quad's scale on its matrix (PQ.SetupQuad's quadScaleFactor).
    public static double Scale(uint level) => level == 0 ? 2.0 : 1.0 / Math.Pow(2.0, level - 1);

    // The cache's vertex k of a quad n vertices a side, single precision as
    // stock makes it (PQS.CreateCache, cacheMeshSize 1).
    public static void CacheVertex(int n, int k, out float x, out float z) {
      float step = 1f / (float)(n - 1);
      int i = k % n, j = k / n;
      x = 0.5f - (float)i * step;
      z = 0.5f - (float)j * step;
    }

    // Stock's triangles of a quad n vertices a side, three indices each.
    public static int[] Triangles(int n) {
      var t = new int[(n - 1) * (n - 1) * 6];
      int at = 0;
      for (int row = 0; row < n - 1; row++) {
        for (int col = 0; col < n - 1; col++) {
          int v = row * n + col;
          t[at++] = v; t[at++] = v + n; t[at++] = v + 1;
          t[at++] = v + 1; t[at++] = v + n; t[at++] = v + n + 1;
        }
      }
      return t;
    }

    // The quad of a lattice `maxLevel` deep a direction (the PQS's frame)
    // is in: the face it points at most, then where it meets that face's
    // plane along the face's x and z (`axisX`, `axisZ`: each root's
    // rotation applied to +X and +Z). False for a direction that is not one.
    public static bool QuadOf(Vec3 dir, Vec3[] axisX, Vec3[] axisZ, int maxLevel, out QuadKey key) {
      key = default(QuadKey);
      int face = -1;
      double along = 0.0;
      for (int f = 0; f < 6; f++) {
        double d = dir.Dot(RootAxes[f]);
        if (d > along) { along = d; face = f; }
      }
      if (face < 0 || maxLevel < 1 || maxLevel > 20) return false;
      Vec3 on = dir * (1.0 / along);
      double cells = 1u << maxLevel;
      Func<double, uint> cell = c => {
        double x = Math.Floor((c + 1.0) / 2.0 * cells);
        return (uint)Math.Max(0.0, Math.Min(cells - 1.0, x));
      };
      double u = on.Dot(axisX[face]), v = on.Dot(axisZ[face]);
      if (double.IsNaN(u) || double.IsNaN(v)) return false;
      key = new QuadKey((uint)face, (uint)maxLevel, cell(u), cell(v));
      return true;
    }

    // How far from the centre a ray from it along `dir` meets a quad's
    // triangles (`vertices` and `triangles` as Build and Triangles give
    // them), or NaN where it meets none.
    public static double RadiusAlong(Vec3 dir, Vec3[] vertices, int[] triangles) {
      for (int t = 0; t + 2 < triangles.Length; t += 3) {
        Vec3 a = vertices[triangles[t]], b = vertices[triangles[t + 1]], c = vertices[triangles[t + 2]];
        Vec3 n = (b - a).Cross(c - a);
        double den = n.Dot(dir);
        if (den == 0.0) continue;
        double r = n.Dot(a) / den;
        if (!(r > 0.0)) continue;
        Vec3 p = dir * r;
        // Inside: on the same side of each edge as the triangle's normal.
        if ((b - a).Cross(p - a).Dot(n) >= 0.0 && (c - b).Cross(p - b).Dot(n) >= 0.0 && (a - c).Cross(p - c).Dot(n) >= 0.0) return r;
      }
      return double.NaN;
    }

    public static bool Finite(Vec3 v) =>
      !double.IsNaN(v.X) && !double.IsInfinity(v.X) && !double.IsNaN(v.Y) && !double.IsInfinity(v.Y) && !double.IsNaN(v.Z) && !double.IsInfinity(v.Z);
  }
}
