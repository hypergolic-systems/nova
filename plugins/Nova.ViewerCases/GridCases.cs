using System;
using System.Collections.Generic;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // The drawn ground asked for its height (plugins/Nova.Client/Planet/PatchGrid.cs).
  static class GridCases {
    const int N = PatchGrid.Cells;

    // On patches of every face, with some of the triangles taken out at
    // random and a skirt after them: there is ground in a direction where one
    // of the triangles left is met and at that place, and none elsewhere.
    public static string Cut() {
      var random = new Random(7);
      int met = 0, open = 0;
      for (uint face = 0; face < 6; face++)
        foreach (uint level in new uint[] { 3, 13 }) {
          uint side = 1u << (int)level;
          var key = new PatchKey(face, level, (uint)random.Next((int)side), (uint)random.Next((int)side));
          var corners = new List<Vec3>();
          Vec3 At(double x, double y, double r) => Cube.Direction(face, 2 * (key.X + x / N) / side - 1, 2 * (key.Y + y / N) / side - 1) * r;
          for (int j = 0; j <= N; j++) for (int i = 0; i <= N; i++) corners.Add(At(i, j, 200000 + 40 * random.NextDouble()));
          for (int i = 0; i <= N; i++) corners.Add(corners[i] * 0.99);
          var triangles = new List<int>();
          var left = new bool[N, N, 2];
          for (int j = 0; j < N; j++)
            for (int i = 0; i < N; i++) {
              int a = j * (N + 1) + i;
              if (left[i, j, 0] = random.Next(3) > 0) triangles.AddRange(new[] { a, a + 1, a + N + 2 });
              if (left[i, j, 1] = random.Next(3) > 0) triangles.AddRange(new[] { a, a + N + 2, a + N + 1 });
            }
          for (int i = 0; i < N; i++) triangles.AddRange(new[] { i, i + 1, i + N * (N + 2) + 1 });
          int[] all = triangles.ToArray();
          for (int n = 0; n < 2000; n++) {
            int i = random.Next(N), j = random.Next(N);
            double x = random.NextDouble(), y = random.NextDouble();
            if (Math.Abs(x - y) < 0.01) continue;
            double r = PatchGrid.Radius(key, At(i + x, j + y, 1), all, k => corners[k]);
            bool there = left[i, j, x > y ? 0 : 1];
            if (double.IsNaN(r) == there) return "face " + face + " level " + level + ", cell " + i + " " + j + " at " + x + " " + y + ": " + r + " where the ground is " + (there ? "drawn" : "cut away");
            if (!there) { open++; continue; }
            met++;
            double Of(int a, int b) => corners[(j + b) * (N + 1) + i + a].Length;
            double on = x > y ? Of(0, 0) * (1 - x) + Of(1, 0) * (x - y) + Of(1, 1) * y : Of(0, 0) * (1 - y) + Of(0, 1) * (y - x) + Of(1, 1) * x;
            // Flat between its corners, the planet is not.
            double bulge = level == 3 ? 40 : 0.01;
            if (Math.Abs(r - on) > bulge) return "it is " + (r - on) + " m off the triangle";
          }
        }
      return met > 0 && open > 0 ? null : "nothing was cut";
    }
  }
}
