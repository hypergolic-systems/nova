using System;

namespace Nova.Client.Planet {

  // The waves of Nova's sea: what they are made of, and their height at a
  // place, in doubles. Plain .NET, no Unity: Nova.ViewerCases checks it and
  // the shader's tests (tools/terrain-shaders) check the shader against it.
  //
  // Three square tiles of waves, each repeating. Sea.shader draws each into a
  // texture every frame; what the sea looks like, near the eye its shape too,
  // is read from those textures. A tile is laid on the planet as the ground's
  // textures are (NovaTerrain.cginc): on the three planes of the body's axes,
  // by which way is up, scaled and turned by whole complex numbers, so that
  // everything repeats with PatchTree.TexturePeriodM and a place's wrapped
  // offset serves it. The two coarser tiles are each laid twice, turned
  // apart: the sum of the two has no repeat the eye finds.
  public static class SeaWaves {
    const double Gravity = 9.81, Turn = 2.0 * Math.PI;

    // X and Y: how often it goes across its tile, along either side.
    public struct Wave { public int X, Y; public double Height, Omega, Phase; }

    public sealed class Tile {
      // The complex numbers it is laid with; the second (0, 0) if only once.
      // Both are nearly as long, so that waves keep their speed.
      public int AX, AY, BX, BY;
      // Of its texture; and how much crests are drawn together (a
      // trochoid's; 0: sines).
      public int Pixels;
      public double Chop;
      public Wave[] Waves;
      public double SizeM => PatchTree.TexturePeriodM / Math.Sqrt((double)AX * AX + (double)AY * AY);
      public bool Twice => BX != 0 || BY != 0;
    }

    // Swell, chop, ripples.
    public static readonly Tile[] Tiles = {
      Make(1, 31, -25, 38, 12, 128, 2.0, 16, 26, 105, 0.23, 1.0, 1.2),
      Make(2, 147, -222, 238, -119, 128, 1.6, 16, 4.6, 23, 0.055, 1.1, 1.7),
      Make(3, -1103, 1405, 0, 0, 256, 0.0, 24, 0.32, 3.4, 0.0135, 1.0, 2.8),
    };
    public const int MostWaves = 24;

    // Waves from `shortest` to `longest` metres, within `spread` radians of
    // the wind, `rms` metres in all; a longer one is higher by `rise`.
    static Tile Make(int seed, int ax, int ay, int bx, int by, int pixels, double chop, int count, double shortest, double longest, double rms, double rise, double spread) {
      var tile = new Tile { AX = ax, AY = ay, BX = bx, BY = by, Pixels = pixels, Chop = chop, Waves = new Wave[count] };
      uint state = (uint)seed * 2654435761u;
      double Next() { state ^= state << 13; state ^= state >> 17; state ^= state << 5; return state / 4294967296.0; }
      double size = tile.SizeM, turned = Math.Atan2(ay, ax), power = 0.0;
      for (int i = 0, tries = 0; i < count; tries++) {
        // Lengths spread evenly by ratio, the wind along the plane's own x.
        double length = longest * Math.Pow(shortest / longest, (i + Next()) / count);
        double sway = 2.0 * Next() - 1.0, way = 0.6 + turned + spread * sway * Math.Abs(sway);
        int x = (int)Math.Round(size / length * Math.Cos(way)), y = (int)Math.Round(size / length * Math.Sin(way));
        bool taken = x == 0 && y == 0;
        for (int k = 0; k < i; k++) taken |= tile.Waves[k].X == x && tile.Waves[k].Y == y;
        if (taken && tries < 1000) continue;
        double real = size / Math.Sqrt(x * x + y * y);
        double height = Math.Pow(real, rise);
        tile.Waves[i++] = new Wave { X = x, Y = y, Height = height, Omega = Math.Sqrt(Turn * Gravity / real), Phase = Turn * Next() };
        power += height * height / 2.0;
      }
      for (int i = 0; i < count; i++) tile.Waves[i].Height *= rms / Math.Sqrt(power);
      return tile;
    }

    // Where a wave stands at an instant, radians from 0 to a turn: small
    // however long the game has gone on, for single precision.
    public static double PhaseAt(Wave w, double seconds) {
      double turns = (w.Phase - w.Omega * seconds) / Turn;
      return (turns - Math.Floor(turns)) * Turn;
    }

    // The height at a place of a tile, `u` and `v` in tiles, and its slope
    // along the tile's sides. The shader's rule: the place on the sines whose
    // chop brings it to (u, v) is taken from (u, v)'s own.
    public static double Height(Tile tile, double u, double v, double seconds, out double slopeU, out double slopeV) {
      double size = tile.SizeM, du = 0, dv = 0, uu = 0, uv = 0, vv = 0;
      foreach (Wave w in tile.Waves) {
        double q = Math.Sqrt(w.X * w.X + w.Y * w.Y), x = w.X / q, y = w.Y / q, k = Turn * q / size;
        double a = Turn * (w.X * u + w.Y * v) + PhaseAt(w, seconds), s = tile.Chop * w.Height * Math.Sin(a), c = tile.Chop * w.Height * k * Math.Cos(a);
        du += s * x; dv += s * y;
        uu += c * x * x; uv += c * x * y; vv += c * y * y;
      }
      double h = 0, gu = 0, gv = 0;
      foreach (Wave w in tile.Waves) {
        double a = Turn * (w.X * (u + du / size) + w.Y * (v + dv / size)) + PhaseAt(w, seconds), s = Turn / size * w.Height * Math.Sin(a);
        h += w.Height * Math.Cos(a);
        gu -= s * w.X; gv -= s * w.Y;
      }
      slopeU = gu * (1.0 + uu) + gv * uv;
      slopeV = gu * uv + gv * (1.0 + vv);
      return h;
    }

    // The mean square of a tile's slopes; and of all that is finer than the
    // finest tile, on a day with some wind (Cox and Munk 1954).
    public static double MeanSquareSlope(Tile tile) {
      double sum = 0;
      foreach (Wave w in tile.Waves) { double k = Turn * Math.Sqrt(w.X * w.X + w.Y * w.Y) / tile.SizeM; sum += w.Height * w.Height * k * k / 2.0; }
      return sum;
    }
    public const float FinerThanAll = 0.006f;

    // ---- On the planet. These are Sea.cginc's rules too.

    // The share of a tile's waves left over water so deep, m.
    public static double Share(int tile, double depth) {
      depth = Math.Max(0.0, depth);
      switch (tile) {
        case 0: return (0.12 + 0.88 * Math.Min(1.0, depth / 18.0)) * (0.75 + 0.5 * Math.Min(1.0, depth / 300.0));
        case 1: return 0.30 + 0.70 * Math.Min(1.0, depth / 5.0);
        default: return 0.55 + 0.45 * Math.Min(1.0, depth / 2.0);
      }
    }

    // How much each plane has, by which way is up: their squares sum to 1,
    // so that the waves are as high wherever two of them meet. Never more
    // than two, for what each costs: all have the third's share taken off, so
    // that where another becomes the third nothing jumps.
    public static void Planes(double x, double y, double z, out double px, out double py, out double pz) {
      px = Math.Max(Math.Abs(x) - 0.5, 0.0); py = Math.Max(Math.Abs(y) - 0.5, 0.0); pz = Math.Max(Math.Abs(z) - 0.5, 0.0);
      double third = Math.Min(px, Math.Min(py, pz));
      px -= third; py -= third; pz -= third;
      px *= px; py *= py; pz *= pz;
      double n = Math.Sqrt(px * px + py * py + pz * pz);
      if (n == 0.0) { px = 1.0; return; }
      px /= n; py /= n; pz /= n;
    }

    // A tile laid twice has its second lay on the heavier plane alone, and the
    // less the nearer the two planes are, whose waves are two lays anyway:
    // where they exchange places it is nothing. How much each lay has, of
    // planes `p`; the squares of all still sum to 1.
    public static void Lays(double[] p, double[] first, double[] second) {
      double most = Math.Max(p[0], Math.Max(p[1], p[2]));
      for (int i = 0; i < 3; i++) {
        bool heaviest = p[i] == most;
        first[i] = heaviest ? Math.Sqrt(0.5) : p[i];
        second[i] = heaviest ? Math.Sqrt(Math.Max(most * most - 0.50001, 0.0)) : 0.0;
      }
    }

    // The sea's height above its level where it is as finely drawn as it can
    // be: at a place about the planet's centre (the PQS's axes), m.
    public static double At(double x, double y, double z, double depth, double seconds) {
      double r = Math.Sqrt(x * x + y * y + z * z), sum = 0;
      double[] planes = new double[3], first = new double[3], second = new double[3];
      Planes(x / r, y / r, z / r, out planes[0], out planes[1], out planes[2]);
      Lays(planes, first, second);
      for (int i = 0; i < 2; i++) {
        Tile t = Tiles[i];
        double h = 0;
        for (int k = 0; k < 3; k++) {
          double a = k == 0 ? y : k == 1 ? z : x, b = k == 0 ? z : k == 1 ? x : y;
          if (first[k] > 0) h += first[k] * Laid(t, t.AX, t.AY, a, b, seconds);
          if (second[k] > 0) h += second[k] * Laid(t, t.BX, t.BY, a, b, seconds);
        }
        sum += Share(i, depth) * h;
      }
      return sum;
    }
    static double Laid(Tile t, int lx, int ly, double x, double y, double seconds) {
      const double P = PatchTree.TexturePeriodM;
      return Height(t, (lx * x - ly * y) / P, (lx * y + ly * x) / P, seconds, out _, out _);
    }
  }

  // The sea's own time, s. It goes as the game's does, so that a pause stops
  // it, but never faster than `Fastest` times life: at more the waves would
  // flicker, so under time warp they hurry a little and no more. It never
  // goes back and never jumps: a quickload or a change of scene finds the
  // sea going on from where it was.
  public sealed class SeaClock {
    public const double Fastest = 4.0;
    public double Seconds { get; private set; }
    double last = double.NaN;
    public void Step(double ut, double realSeconds) {
      double gone = ut - last;
      last = ut;
      if (gone > 0.0 && realSeconds > 0.0) Seconds += Math.Min(gone, Fastest * realSeconds);
    }
  }
}
