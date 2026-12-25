using System;
using System.Collections.Generic;
using System.Linq;
using Nova.Client.Planet;

namespace Nova.ViewerCases {

  // Which planet's globe is made next (plugins/Nova.Client/Planet/
  // GlobePlan.cs), with made-up planets, discs, and times to make them.
  static class GlobeCases {
    static void Check(bool holds, string otherwise) {
      if (!holds) throw new Exception(otherwise);
    }

    // The two threads, and a planet's globe taking as long as it has pixels.
    sealed class Bench {
      public readonly List<GlobePlan.Body> Bodies = new List<GlobePlan.Body>();
      public readonly List<(bool ahead, int at, uint width)> Begun = new List<(bool, int, uint)>();
      readonly int[] at = { -1, -1 };
      readonly uint[] width = new uint[2];
      readonly double[] left = new double[2];
      readonly bool[] heavy = new bool[2];
      readonly uint[] worn;
      public int Read;
      public double Now;
      // Of a planet's globes of a width, whether Unity takes them.
      public Func<int, uint, bool> Takes = (i, w) => true;

      public Bench(Random random, int count) {
        for (int i = 0; i < count; i++) Bodies.Add(new GlobePlan.Body { Full = GlobePlan.Middle << random.Next(3) });
        worn = new uint[count];
      }
      static double Cost(uint width) => width / 1024.0 * (width / 1024.0);
      public uint Worn(int i) => worn[i];
      public bool Idle => at[0] < 0 && at[1] < 0;
      public void Step() {
        for (int k = 0; k < 2; k++) {
          if (at[k] >= 0 && k == 0 && GlobePlan.GiveUp(Bodies, at[0], width[0])) { Set(0, 0); at[0] = -1; heavy[0] = false; }
          if (at[k] >= 0) continue;
          uint w = 0;
          at[k] = k == 0 ? GlobePlan.Seen(Bodies, out w) : GlobePlan.Soon(Bodies);
          if (at[k] < 0) continue;
          GlobePlan.Body b = Bodies[at[k]];
          if (k == 1) w = b.Full;
          Check(w > b.Have && w <= b.Full, "a globe of " + w + " for a planet that has " + b.Have + " of " + b.Full);
          Check(w != (k == 0 ? b.Readying : b.Making), "both threads make the same");
          Set(k, w);
          width[k] = w;
          bool kept = (b.Kept & w) != 0;
          left[k] = kept ? 0.01 : Cost(w) * (k == 0 ? 1 : 2);
          heavy[k] = w == 8192 && !kept;
          Check(!(heavy[0] && heavy[1]), "two of 8192 made at once");
          if (kept) Read++;
          Begun.Add((k == 1, at[k], w));
        }
        double next = Enumerable.Range(0, 2).Where(k => at[k] >= 0).Select(k => left[k]).DefaultIfEmpty(0).Min();
        // The player may turn meanwhile.
        next = Math.Min(next, 0.2);
        Now += next;
        for (int k = 0; k < 2; k++) {
          if (at[k] < 0 || (left[k] -= next) > 1e-9) continue;
          GlobePlan.Body b = Bodies[at[k]];
          b.Have = Math.Max(b.Have, width[k]);
          if (width[k] >= GlobePlan.Coarse) b.Kept |= width[k];
          if (Takes(at[k], width[k])) { worn[at[k]] = Math.Max(worn[at[k]], width[k]); GlobePlan.Wear(b); }
          else GlobePlan.Fail(b, width[k], worn[at[k]]);
          Set(k, 0);
          heavy[k] = false;
          at[k] = -1;
        }
      }
      void Set(int k, uint w) { if (k == 0) Bodies[at[0]].Making = w; else Bodies[at[1]].Readying = w; }
      public void Finish() {
        while (true) {
          bool idle = Idle;
          int begun = Begun.Count;
          Step();
          // There was nothing to do, and nothing was found.
          if (idle && Begun.Count == begun) return;
          Check(Now < 1e5, "never done");
        }
      }
    }

    public static string Order() {
      var random = new Random(5);
      for (int round = 0; round < 200; round++) {
        var bench = new Bench(random, 1 + random.Next(16));
        foreach (GlobePlan.Body b in bench.Bodies) { b.Disc = random.NextDouble() < 0.5 ? 0 : 1500 * random.NextDouble(); b.Soon = random.Next(4) == 0; }
        bench.Finish();
        int n = bench.Bodies.Count;
        var begun = bench.Begun;
        Check(begun.Take(n).All(b => b.width == GlobePlan.First) && begun.Take(n).Select(b => b.at).Distinct().Count() == n, "a second globe before every planet has one");
        for (int i = 1; i < n; i++) Check(bench.Bodies[begun[i].at].Disc <= bench.Bodies[begun[i - 1].at].Disc, "a planet seen smaller had its first globe sooner");
        int ahead = begun.FindIndex(b => b.ahead);
        if (ahead >= 0) foreach (int at in Enumerable.Range(0, n)) Check(begun.Take(ahead).Any(b => b.at == at && b.width >= GlobePlan.Coarse), "one made ahead while a planet has not its coarse one");
      }
      return null;
    }

    public static string Enough() {
      var random = new Random(6);
      for (int round = 0; round < 200; round++) {
        var bench = new Bench(random, 1 + random.Next(16));
        foreach (GlobePlan.Body b in bench.Bodies) { b.Disc = random.NextDouble() < 0.5 ? 0 : 3000 * random.NextDouble(); b.Soon = random.Next(4) == 0; }
        bench.Finish();
        foreach (GlobePlan.Body b in bench.Bodies) {
          Check(b.Have >= GlobePlan.Coarse, "a planet without its coarse globe");
          Check(b.Have == b.Full || b.Have >= b.Disc * Math.PI, "a disc of " + b.Disc + " pixels has a globe of " + b.Have);
          Check(!b.Soon || b.Have == b.Full, "one needed soon is not full");
          Check(b.Soon || b.Have <= GlobePlan.Coarse || b.Have < 2 * b.Disc * Math.PI, "a globe of " + b.Have + " for a disc of " + b.Disc);
        }
      }
      return null;
    }

    public static string Turning() {
      var random = new Random(7);
      for (int round = 0; round < 100; round++) {
        var bench = new Bench(random, 16);
        bench.Bodies[0].Soon = true;
        bench.Finish();
        for (int turn = 0; turn < 12; turn++) {
          int to = random.Next(16);
          foreach (GlobePlan.Body b in bench.Bodies) b.Disc = 5;
          bench.Bodies[to].Disc = 1080;
          double from = bench.Now;
          for (int k = random.Next(60); k > 0; k--) bench.Step();
          if (bench.Now - from < 5) continue;
          // The middle one's time, and that of noticing.
          Check(bench.Bodies[to].Have >= GlobePlan.Middle, "still coarse after " + (bench.Now - from));
        }
      }
      return null;
    }

    // A planet arrived at is flown at, and seen large a moment later: its full
    // globe is begun by then.
    public static string Arriving() {
      var random = new Random(8);
      for (int round = 0; round < 100; round++) {
        var bench = new Bench(random, 2 + random.Next(14));
        bench.Finish();
        GlobePlan.Body to = bench.Bodies[random.Next(bench.Bodies.Count)];
        to.Soon = true;
        bench.Step();
        to.Disc = 700 + 800 * random.NextDouble();
        double from = bench.Now;
        while (to.Have < GlobePlan.Middle) {
          bench.Step();
          // The middle one's time on the slower thread, whose it is where it
          // is the full one, and that of noticing.
          Check(bench.Now - from < 9, "still coarse while its full one is made ready");
        }
        bench.Finish();
        Check(to.Have == to.Full, "not full in the end");
      }
      return null;
    }

    // A later start, with the same looked at: all of it is on disk.
    public static string Later() {
      var random = new Random(9);
      for (int round = 0; round < 300; round++) {
        var bench = new Bench(random, 1 + random.Next(16));
        foreach (GlobePlan.Body b in bench.Bodies) { b.Disc = random.NextDouble() < 0.5 ? 0 : 3000 * random.NextDouble(); b.Soon = random.Next(4) == 0; }
        bench.Finish();
        var later = new Bench(random, bench.Bodies.Count);
        for (int i = 0; i < later.Bodies.Count; i++) {
          GlobePlan.Body was = bench.Bodies[i], b = later.Bodies[i];
          b.Full = was.Full; b.Disc = was.Disc; b.Soon = was.Soon; b.Kept = was.Kept;
        }
        later.Finish();
        Check(later.Read == later.Begun.Count, "one made that was kept, or that a finer one kept does for");
        for (int i = 0; i < later.Bodies.Count; i++) Check(later.Bodies[i].Have >= bench.Bodies[i].Have, "coarser than the last time: " + later.Bodies[i].Have + " and " + bench.Bodies[i].Have);
      }
      return null;
    }

    // Globes Unity does not take: now and then, or never those of a width.
    public static string Failing() {
      var random = new Random(10);
      for (int round = 0; round < 200; round++) {
        var bench = new Bench(random, 1 + random.Next(16));
        foreach (GlobePlan.Body b in bench.Bodies) { b.Disc = 3000 * random.NextDouble(); b.Soon = random.Next(4) == 0; }
        uint least = GlobePlan.First << random.Next(6);
        var full = bench.Bodies.Select(b => b.Full).ToList();
        int never = random.Next(bench.Bodies.Count), once = 0;
        bench.Takes = (i, w) => i == never ? w < least : i != 0 || once++ > 0;
        bench.Finish();
        for (int i = 0; i < bench.Bodies.Count; i++) {
          GlobePlan.Body b = bench.Bodies[i];
          uint best = i == never ? Math.Min(full[i], least / 2) : full[i];
          if (best < GlobePlan.First) best = 0;
          Check(bench.Worn(i) >= Math.Min(best, b.Disc * Math.PI), "a planet wears one of " + bench.Worn(i) + " that could have one of " + best);
        }
        Check(bench.Begun.Count(b => b.at == never) < 40, "tried for ever");
      }
      return null;
    }

    // Every width of every planet fails, but never as often as it is tried.
    public static string Stumbling() {
      var random = new Random(11);
      for (int round = 0; round < 200; round++) {
        var bench = new Bench(random, 1 + random.Next(16));
        foreach (GlobePlan.Body b in bench.Bodies) { b.Disc = 3000 * random.NextDouble(); b.Soon = random.Next(4) == 0; }
        var full = bench.Bodies.Select(b => b.Full).ToList();
        var failed = new HashSet<(int, uint)>();
        bench.Takes = (i, w) => !failed.Add((i, w));
        bench.Finish();
        for (int i = 0; i < full.Count; i++) {
          GlobePlan.Body b = bench.Bodies[i];
          Check(b.Full == full[i], "a planet of " + full[i] + " has to do with " + b.Full + " after one failure of each width");
          Check(bench.Worn(i) >= Math.Min(full[i], b.Disc * Math.PI), "a planet wears one of " + bench.Worn(i));
        }
      }
      return null;
    }

    // The haze over a planet as it is seen: the ground's own, and what of the
    // globe's shows past the ground.
    public static string Haze() {
      var random = new Random(12);
      for (int round = 0; round < 500; round++) {
        double radius = 2e5 + 5e5 * random.NextDouble(), from = radius * (0.03 + 0.2 * random.NextDouble()), to = from + radius * (0.03 + 0.3 * random.NextDouble());
        double step = radius / 100, last = 1;
        for (double h = 0; h < 2 * radius; h += step) {
          double ground = GlobeFade.Ground(h, from, to), air = GlobeFade.Air(h, to, radius), seen = ground + (1 - ground) * air;
          Check(ground <= 0 || Math.Abs(seen - 1) < 1e-9, "at " + h + " m, with " + ground + " of the ground, " + seen + " of the haze");
          Check(seen <= last && last - seen <= 0.03, "the haze goes from " + last + " to " + seen + " in a hundredth of the radius");
          last = seen;
        }
        Check(last == 0, "from afar the globe is not the map's");
      }
      return null;
    }

    public static string Lowered() {
      foreach (bool air in new[] { false, true }) {
        double least = GlobeFade.Size(1, air), last = least;
        Check(least < 1, "behind the ground the globe is as large as the ground");
        Check(GlobeFade.Size(0, air) == 1, "with the ground gone the globe is not its own size");
        for (double ground = 1; ground >= 0; ground -= 0.001) {
          double size = GlobeFade.Size(ground, air);
          Check(size <= 1 && (ground < GlobeFade.LoweredTo || size == least), "behind " + ground + " of the ground it is " + size);
          // A few metres at most.
          Check(size >= last && size - last < 1e-5, "it jumps from " + last + " to " + size);
          last = size;
        }
      }
      return null;
    }
  }
}
