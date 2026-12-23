using System;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // The waves of Nova's sea (plugins/Nova.Client/Planet/SeaWaves.cs).
  static class SeaCases {
    const double R = 600000.0;
    static Vec3 Place(Random rng) {
      Vec3 v;
      do v = new Vec3(rng.NextDouble() * 2 - 1, rng.NextDouble() * 2 - 1, rng.NextDouble() * 2 - 1); while (v.Length < 0.1 || v.Length > 1);
      return v * (R / v.Length);
    }

    // Vessels stand on the flat level: the waves stay near it, and die down
    // toward the shore.
    public static string Bounds() {
      var rng = new Random(3);
      double square = 0, highest = 0;
      const int n = 20000;
      for (int i = 0; i < n; i++) {
        Vec3 p = Place(rng);
        double t = rng.NextDouble() * 1e6, deep = SeaWaves.At(p.X, p.Y, p.Z, 5000, t), shore = SeaWaves.At(p.X, p.Y, p.Z, 0, t);
        square += deep * deep;
        highest = Math.Max(highest, Math.Abs(deep));
        if (Math.Abs(shore) > 0.35) return Program.F("{0:F2} m at the water's edge", shore);
      }
      double significant = 4 * Math.Sqrt(square / n);
      if (highest > 1.6) return Program.F("a wave stands {0:F2} m from the level", highest);
      if (significant < 0.5 || significant > 1.5) return Program.F("the open sea's waves are {0:F2} m, not of the order of a metre", significant);
      for (int i = 0; i < SeaWaves.Tiles.Length; i++) {
        double before = 0;
        for (double d = 0; d < 1000; d += 0.1) {
          double s = SeaWaves.Share(i, d);
          if (s < before) return "waves are higher in shallower water";
          if (s - before > 0.03 && d > 0) return "the waves' height jumps with depth";
          before = s;
        }
        if (SeaWaves.Share(i, -5) != SeaWaves.Share(i, 0)) return "there are other waves over land than at the shore";
      }
      return null;
    }

    // No wave folds over itself, and the slope is the height's own.
    public static string Slopes() {
      var rng = new Random(4);
      foreach (SeaWaves.Tile tile in SeaWaves.Tiles) {
        double folds = 0;
        foreach (SeaWaves.Wave w in tile.Waves) folds += tile.Chop * w.Height * 2 * Math.PI * Math.Sqrt(w.X * w.X + w.Y * w.Y) / tile.SizeM;
        if (folds >= 1) return Program.F("the waves of a tile of {0:F0} m can fold over: {1:F2}", tile.SizeM, folds);
        for (int i = 0; i < 500; i++) {
          double u = rng.NextDouble(), v = rng.NextDouble(), t = rng.NextDouble() * 100, e = 1e-6;
          SeaWaves.Height(tile, u, v, t, out double su, out double sv);
          double nu = (SeaWaves.Height(tile, u + e, v, t, out _, out _) - SeaWaves.Height(tile, u - e, v, t, out _, out _)) / (2 * e * tile.SizeM);
          double nv = (SeaWaves.Height(tile, u, v + e, t, out _, out _) - SeaWaves.Height(tile, u, v - e, t, out _, out _)) / (2 * e * tile.SizeM);
          if (Math.Abs(su - nu) + Math.Abs(sv - nv) > 1e-5) return Program.F("the slope is ({0:F5}, {1:F5}), the height's ({2:F5}, {3:F5})", su, sv, nu, nv);
        }
      }
      return null;
    }

    // The sea repeats with the period the client wraps places to: where a
    // wrapped place starts again nothing shows. And a tile's texture has room
    // for its shortest wave.
    public static string Repeats() {
      var rng = new Random(5);
      const double P = PatchTree.TexturePeriodM;
      foreach (SeaWaves.Tile tile in SeaWaves.Tiles) {
        foreach (SeaWaves.Wave w in tile.Waves)
          if (Math.Max(Math.Abs(w.X), Math.Abs(w.Y)) * 4 > tile.Pixels) return Program.F("a wave of a tile of {0:F0} m has under four pixels", tile.SizeM);
        if (tile.Twice && Math.Abs(Math.Sqrt((double)tile.BX * tile.BX + (double)tile.BY * tile.BY) / Math.Sqrt((double)tile.AX * tile.AX + (double)tile.AY * tile.AY) - 1) > 0.02) return "a tile laid twice is of two sizes: its waves have the wrong speed";
      }
      // Near a pole and near the equator, so that one plane has it all and
      // which way is up does not count: a period on, there is the same sea.
      for (int i = 0; i < 300; i++) {
        double a = rng.NextDouble() * 1000, b = rng.NextDouble() * 1000, t = rng.NextDouble() * 100;
        for (int up = 0; up < 3; up++) for (int along = 0; along < 2; along++) {
          double a1 = a + (along == 0 ? P : 0), b1 = b - (along == 1 ? P : 0);
          double here = up == 0 ? SeaWaves.At(R, a, b, 100, t) : up == 1 ? SeaWaves.At(b, R, a, 100, t) : SeaWaves.At(a, b, R, 100, t);
          double there = up == 0 ? SeaWaves.At(R, a1, b1, 100, t) : up == 1 ? SeaWaves.At(b1, R, a1, 100, t) : SeaWaves.At(a1, b1, R, 100, t);
          if (!(Math.Abs(here - there) < 1e-6)) return Program.F("where a wrapped place starts again the sea steps {0:F3} m", there - here);
        }
      }
      return null;
    }

    // Everywhere on the planet, and through time, the surface is whole: a
    // step of a centimetre or a millisecond moves it by next to nothing,
    // across the planes' borders too.
    public static string Whole() {
      var rng = new Random(6);
      for (int i = 0; i < 5000; i++) {
        Vec3 p = Place(rng);
        // Half of them where two planes exchange places.
        if (i % 4 == 1) p = new Vec3(p.X, p.X, p.Z) * (R / new Vec3(p.X, p.X, p.Z).Length);
        if (i % 4 == 3) p = new Vec3(p.X, p.Z, p.X) * (R / new Vec3(p.X, p.Z, p.X).Length);
        Vec3 q = p + new Vec3(rng.NextDouble() - 0.5, rng.NextDouble() - 0.5, rng.NextDouble() - 0.5) * 0.02;
        double t = 1e9 * rng.NextDouble(), h = SeaWaves.At(p.X, p.Y, p.Z, 200, t);
        if (Math.Abs(h - SeaWaves.At(q.X, q.Y, q.Z, 200, t)) > 0.02) return "the sea has a step at " + p;
        if (Math.Abs(h - SeaWaves.At(p.X, p.Y, p.Z, 200, t + 1e-3)) > 0.01) return "the sea jumps in a millisecond at " + p;
      }
      return null;
    }

    // Waves are laid on two planes at most, as high however they are shared;
    // where two planes exchange places nothing of either has jumped.
    public static string Planes() {
      var rng = new Random(7);
      for (int i = 0; i < 20000; i++) {
        Vec3 p = Place(rng);
        // Every other one on such a border: two of the three the same.
        if (i % 2 == 1) p = new Vec3(p.X, p.X, p.Z);
        if (i % 4 == 3) p = new Vec3(p.X, p.Z, p.X);
        double r = p.Length;
        SeaWaves.Planes(p.X / r, p.Y / r, p.Z / r, out double x, out double y, out double z);
        if (!(Math.Abs(x * x + y * y + z * z - 1) < 1e-9)) return "the planes' shares are not one sea at " + p;
        if (x > 0 && y > 0 && z > 0) return "waves on three planes at " + p;
        double[] first = new double[3], second = new double[3];
        SeaWaves.Lays(new[] { x, y, z }, first, second);
        double square = 0;
        int lays = 0;
        for (int k = 0; k < 3; k++) {
          square += first[k] * first[k] + second[k] * second[k];
          lays += (first[k] > 0 ? 1 : 0) + (second[k] > 0 ? 1 : 0);
        }
        if (!(Math.Abs(square - 1) < 1e-4)) return "the lays' shares are not one sea at " + p;
        if (lays > 3) return "a tile laid " + lays + " times at " + p;
      }
      double c = Math.Sqrt(1.0 / 3.0);
      SeaWaves.Planes(c, c, c, out double a, out double b, out double d);
      return Math.Abs(a * a + b * b + d * d - 1) < 1e-9 ? null : "no sea where all three planes are the same";
    }

    // Phases stay small and true however long a game lasts.
    public static string Wrap() {
      foreach (SeaWaves.Tile tile in SeaWaves.Tiles) foreach (SeaWaves.Wave w in tile.Waves)
        foreach (double t in new[] { 0.0, 1.0, 1e5, 1e9, 1e11 }) {
          double a = SeaWaves.PhaseAt(w, t), b = SeaWaves.PhaseAt(w, t + 0.02);
          if (!(a >= 0 && a <= 2 * Math.PI)) return "a phase of " + a;
          double step = (a - b) / (2 * Math.PI);
          step -= Math.Round(step);
          // 0.02 s on, to a thousandth of a turn.
          if (Math.Abs(step * 2 * Math.PI - w.Omega * 0.02) > 6e-3 && Math.Abs(w.Omega * 0.02) < 3) return Program.F("after {0:G3} s a frame moves a wave {1:F4} rad, not {2:F4}", t, step * 2 * Math.PI, w.Omega * 0.02);
        }
      return null;
    }

    public static string Clock() {
      var c = new SeaClock();
      c.Step(5000, 0.02);
      if (c.Seconds != 0) return "the first frame is a jump";
      for (int i = 1; i <= 50; i++) c.Step(5000 + i * 0.02, 0.02);
      if (Math.Abs(c.Seconds - 1) > 1e-6) return "a second of play is " + c.Seconds;
      c.Step(5001, 0.02);
      if (Math.Abs(c.Seconds - 1) > 1e-6) return "a pause does not stop the sea";
      double before = c.Seconds;
      c.Step(5001 + 2000, 0.02);
      if (c.Seconds - before > SeaClock.Fastest * 0.02 + 1e-9) return "time warp makes the waves flicker";
      before = c.Seconds;
      c.Step(100, 0.02);
      if (c.Seconds != before) return "a quickload moves the sea";
      c.Step(100.02, 0.02);
      if (Math.Abs(c.Seconds - before - 0.02) > 1e-9) return "the sea does not go on after a quickload";
      return null;
    }
  }
}
