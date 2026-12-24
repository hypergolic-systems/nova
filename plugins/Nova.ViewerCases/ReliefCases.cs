using System;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // Where a patch's relief lies (plugins/Nova.Client/Planet/ReliefFrame.cs).
  static class ReliefCases {
    const double Radius = 600e3;

    static void Check(bool holds, string otherwise) {
      if (!holds) throw new Exception(otherwise);
    }

    static Vec3 At(PatchKey k, double x, double y) {
      double n = 1u << (int)k.Level;
      Vec3 d = Cube.Centre[k.Face] + Cube.X[k.Face] * (2 * (k.X + x) / n - 1) + Cube.Y[k.Face] * (2 * (k.Y + y) / n - 1);
      return d * (1.0 / d.Length);
    }

    // Any place of the ground, of the patch itself or of one within it and
    // whatever its height, has the texel made for its direction.
    public static string Lies() {
      var random = new Random(3);
      double worst = 0;
      for (int i = 0; i < 4000; i++) {
        int level = random.Next(0, 13);
        uint n = 1u << level;
        var of = new PatchKey((uint)random.Next(6), (uint)level, (uint)random.Next((int)n), (uint)random.Next((int)n));
        PatchKey drawn = of;
        for (int deeper = random.Next(3); deeper > 0; deeper--)
          drawn = new PatchKey(drawn.Face, drawn.Level + 1, 2 * drawn.X + (uint)random.Next(2), 2 * drawn.Y + (uint)random.Next(2));
        Vec3 centre = Cube.Direction(drawn) * Radius;
        var f = new ReliefFrame(of, centre);
        double a = random.NextDouble(), b = random.NextDouble(), high = 9000 * random.NextDouble() - 1000;
        Vec3 p = At(drawn, a, b) * (Radius + high) - centre;
        double w = f.W.Dot(p) + 1, u = (f.U.Dot(p) + f.Uw) / w, v = (f.V.Dot(p) + f.Vw) / w;
        double parts = 1u << (int)(drawn.Level - of.Level);
        double x = (drawn.X + a) / parts - of.X, y = (drawn.Y + b) / parts - of.Y;
        double inner = ReliefFrame.Texels - 2 * ReliefFrame.Border;
        double off = Math.Max(Math.Abs(u * ReliefFrame.Texels - ReliefFrame.Border - x * inner), Math.Abs(v * ReliefFrame.Texels - ReliefFrame.Border - y * inner));
        worst = Math.Max(worst, off);
        Check(off < 1e-3, $"{off} texels off on {drawn.Face}/{drawn.Level}/{drawn.X}/{drawn.Y}");

        // Its axes are square to each other and to what is up at its middle.
        Vec3 up = Cube.Direction(of);
        Check(Math.Abs(f.X.Dot(f.Y)) + Math.Abs(f.X.Dot(up)) + Math.Abs(f.Y.Dot(up)) < 1e-9 && Math.Abs(f.X.Length - 1) + Math.Abs(f.Y.Length - 1) < 1e-9, "the axes are askew");
        // As the shader has up from them, and along the patch's own two.
        Check((f.X.Cross(f.Y) - up).Length < 1e-9, "up is down");
        Check(f.X.Dot(Cube.X[of.Face]) > 0 && f.Y.Dot(Cube.Y[of.Face]) > 0, "an axis is turned about");
      }
      Console.WriteLine($"     at most {worst:e1} texels off");
      return null;
    }
  }
}
