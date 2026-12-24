using System;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // A patch's mesh as a grid: its first vertices are the corners of its cells,
  // row by row, whatever else follows them (its skirt). No Unity here:
  // Nova.ViewerCases checks it.
  public static class PatchGrid {
    public const int Cells = 32;

    // What a whole patch's mesh has: its cells' triangles, row by row, then
    // its four skirts', cell by cell (nova-terrain-ffi's mesh.rs).
    public const int Triangles = 2 * Cells * Cells + 4 * 2 * Cells;
    public const int CoarseTriangles = 2 * (Cells / 2) * (Cells / 2) + 4 * 2 * Cells;

    // The indices of the same patch by every other vertex, a quarter of its
    // cells: once it is drawn wholly in its parent's shape, whose cells these
    // are, no corner left out was anywhere but on the lines between those kept.
    // Its skirts keep all their cells: how deep one hangs is each corner's own,
    // and beside a cliff those left out would be the deep ones.
    public static ushort[] Coarse(Func<int, ushort> whole) {
      const int N = Cells + 1;
      var coarse = new ushort[3 * CoarseTriangles];
      int n = 0;
      for (int j = 0; j < Cells; j += 2)
        for (int i = 0; i < Cells; i += 2) {
          int first = j * N + i, cell = 6 * (j * Cells + i);
          for (int k = 0; k < 6; k++) {
            int off = whole(cell + k) - first;
            coarse[n++] = (ushort)(first + 2 * (off / N) * N + 2 * (off % N));
          }
        }
      for (int at = 6 * Cells * Cells; at < 3 * Triangles; at++) coarse[n++] = whole(at);
      return coarse;
    }

    // Whether, in its parent's shape, each corner Coarse leaves out is between
    // those it keeps. It is, but for those the library holds where they are
    // round a cave's opening, which may be in the patch beside. `parents`
    // gives a vertex in the parent's shape.
    public static bool HasCoarse(Func<int, Vec3> parents) {
      const int N = Cells + 1;
      // More than the rounding of the vertices, less than can be seen.
      double most = Math.Max(0.02, (parents(2) - parents(0)).Length * 5e-4);
      for (int j = 0; j < N; j++)
        for (int i = 1 - j % 2; i < N; i += 1 + (j + 1) % 2) {
          int k = j * N + i, by = j % 2 == 0 ? 1 : i % 2 == 0 ? N : N - 1;
          if ((parents(k) - (parents(k - by) + parents(k + by)) * 0.5).Length > most) return false;
        }
      return true;
    }

    // How far from the planet's centre the drawn ground is in a direction the
    // patch covers, m; NaN where none is drawn, its triangles taken out for a
    // cave's opening. `corner` gives a vertex about the planet's centre.
    public static double Radius(PatchKey key, Vec3 dir, int[] triangles, Func<int, Vec3> corner) {
      Cube.FaceOf(dir, out double u, out double v);
      double cells = Cells * (double)(1u << (int)key.Level);
      double x = (u + 1.0) / 2.0 * cells - (double)Cells * key.X, y = (v + 1.0) / 2.0 * cells - (double)Cells * key.Y;
      double at = Radius(x, y, 1, dir, triangles, corner);
      // Or of its coarser cells, if it is drawn by them.
      return double.IsNaN(at) ? Radius(x, y, 2, dir, triangles, corner) : at;
    }

    static double Radius(double x, double y, int step, Vec3 dir, int[] triangles, Func<int, Vec3> corner) {
      int i = Math.Max(0, Math.Min(Cells / step - 1, (int)Math.Floor(x / step))) * step, j = Math.Max(0, Math.Min(Cells / step - 1, (int)Math.Floor(y / step))) * step;
      x = (x - i) / step; y = (y - j) / step;
      // The triangle met among the cell's: those with all their corners in it.
      int first = j * (Cells + 1) + i;
      bool In(int k, out double cx, out double cy) {
        int a = k - first, b = a / (Cells + 1);
        cx = (a - b * (Cells + 1)) / (double)step; cy = b / (double)step;
        return a >= 0 && (cx == 0 || cx == 1) && (cy == 0 || cy == 1);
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
