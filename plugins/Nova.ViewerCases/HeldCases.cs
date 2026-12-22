using System;
using Nova.Client.Planet;

namespace Nova.ViewerCases {

  // Where pictures may be taken (plugins/Nova.Client/Planet/HeldRange.cs).
  static class HeldCases {
    // KSP's two flight cameras as a graphics device works them out, in single
    // precision: how many of the places about where one ends and the other
    // begins are drawn by neither.
    static int Holes(double fromOrigin, Random random) {
      int holes = 0;
      for (int view = 0; view < 200; view++) {
        double[] D() { // a direction
          double z = 2 * random.NextDouble() - 1, a = 2 * Math.PI * random.NextDouble(), r = Math.Sqrt(1 - z * z);
          return new[] { r * Math.Cos(a), r * Math.Sin(a), z };
        }
        double[] Cross(double[] a, double[] b) => new[] { a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0] };
        double[] at = D(), ahead = D(), right = Cross(ahead, D());
        double l = Math.Sqrt(right[0] * right[0] + right[1] * right[1] + right[2] * right[2]);
        for (int i = 0; i < 3; i++) { right[i] /= l; at[i] *= fromOrigin; }
        // The row of a camera's matrix that gives how far in front a place is.
        var row = new float[4];
        for (int i = 0; i < 3; i++) { at[i] = (float)at[i]; row[i] = (float)ahead[i]; }
        row[3] = -((float)(row[0] * (float)at[0]) + (float)(row[1] * (float)at[1]) + (float)(row[2] * (float)at[2]));
        float Clip(float[] r, float[] p) => (float)((float)((float)(r[0] * p[0]) + (float)(r[1] * p[1])) + (float)(r[2] * p[2])) + r[3];
        float[] Depth(float near, float far) {
          float a = (far + near) / (far - near), b = -2 * far * near / (far - near);
          return new[] { a * row[0], a * row[1], a * row[2], a * row[3] + b };
        }
        float[] first = Depth(0.21f, 400f), second = Depth(397f, 750000f);
        for (int k = 0; k < 200; k++) {
          double z = 390 + 20 * random.NextDouble(), x = 300 * (2 * random.NextDouble() - 1);
          var p = new float[3];
          for (int i = 0; i < 3; i++) p[i] = (float)(at[i] + ahead[i] * z + right[i] * x);
          float w = Clip(row, p);
          if (Clip(first, p) > w && Clip(second, p) < -w) holes++;
        }
      }
      return holes;
    }

    public static string Range() {
      var random = new Random(5);
      // As far as the launch pad is from the volcano: the holes are there.
      if (Holes(577500, random) == 0) return "no hole is found where they were seen";
      if (!HeldRange.TooFar(577500, 300)) return "a picture is allowed where they were seen";
      for (double above = 2; above <= 400; above *= 1.7)
        for (double away = 100; !HeldRange.TooFar(away, above); away *= 1.3) {
          int n = Holes(away, random);
          if (n > 0) return Program.F("{0} places are drawn by neither camera {1:F0} m from the origin", n, away);
        }
      return HeldRange.TooFar(150000, 80000) ? "the volcano cannot be seen from orbit over it" : null;
    }
  }
}
