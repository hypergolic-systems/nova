using System;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // A patch's mesh as a grid: its first vertices are the corners of its cells,
  // row by row, whatever else follows them (its skirt). No Unity here:
  // Nova.ViewerCases checks it.
  public static class PatchGrid {
    public const int Cells = 32;

    // How far from the planet's centre the drawn ground is in a direction the
    // patch covers, m; NaN where none is drawn, its triangles taken out for a
    // cave's opening. `corner` gives a vertex about the planet's centre.
    public static double Radius(PatchKey key, Vec3 dir, int[] triangles, Func<int, Vec3> corner) {
      Cube.FaceOf(dir, out double u, out double v);
      double cells = Cells * (double)(1u << (int)key.Level);
      double x = (u + 1.0) / 2.0 * cells - (double)Cells * key.X, y = (v + 1.0) / 2.0 * cells - (double)Cells * key.Y;
      int i = Math.Max(0, Math.Min(Cells - 1, (int)Math.Floor(x))), j = Math.Max(0, Math.Min(Cells - 1, (int)Math.Floor(y)));
      x -= i; y -= j;
      // The triangle met among the cell's: those with all their corners in it.
      int first = j * (Cells + 1) + i;
      bool In(int k, out double cx, out double cy) {
        int a = k - first, b = a > Cells ? 1 : 0;
        cx = a - b * (Cells + 1); cy = b;
        return a >= 0 && cx >= 0 && cx <= 1;
      }
      for (int t = 0; t + 2 < triangles.Length; t += 3) {
        int p = triangles[t], q = triangles[t + 1], r = triangles[t + 2];
        if (!In(p, out double px, out double py) || !In(q, out double qx, out double qy) || !In(r, out double rx, out double ry)) continue;
        double all = (qx - px) * (ry - py) - (rx - px) * (qy - py);
        if (all == 0.0) continue;
        double b = ((x - px) * (ry - py) - (rx - px) * (y - py)) / all, c = ((qx - px) * (y - py) - (x - px) * (qy - py)) / all;
        if (b < -1e-9 || c < -1e-9 || b + c > 1 + 1e-9) continue;
        return (corner(p) * (1 - b - c) + corner(q) * b + corner(r) * c).Dot(dir);
      }
      return double.NaN;
    }
  }
}
