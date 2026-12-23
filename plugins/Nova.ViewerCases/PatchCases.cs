using System;
using System.Collections.Generic;
using System.Linq;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // Which patches of a planet Nova draws (plugins/Nova.Client/Planet/
  // PatchTree.cs), on made-up ground: smooth, with rough country here and
  // there, whose patches take a while to be built.
  static class PatchCases {
    // A planet's, or for `Small` a little moon's.
    static double Radius = 600e3, Relief = 11e3;
    static uint Finest = 14;

    static void Check(bool holds, string otherwise) {
      if (!holds) throw new Exception(otherwise);
    }
    static string Say(string found) {
      Console.WriteLine("     " + found);
      return null;
    }

    // What a patch leaves out: over broad belts `rough` times its side (as
    // broken ground does), and `cliff` m everywhere, whatever its
    // side (as one cliff does).
    static double Error(PatchKey k, double rough, double cliff) {
      Vec3 d = Cube.Direction(k);
      bool steep = Math.Sin(d.X * 9) * Math.Cos(d.Y * 11) + Math.Sin(d.Z * 40) * 0.4 > 0.3;
      return 2.0 / (1u << (int)k.Level) * Radius * (steep ? rough : 0.001) + cliff;
    }

    sealed class Ground {
      public readonly PatchTree Tree;
      readonly Dictionary<PatchNode, int> due = new Dictionary<PatchNode, int>();
      readonly Random random = new Random(7);
      readonly double rough, cliff;
      readonly int slowest;
      int frame;
      public Ground(double rough, int slowest, double cliff = 0, double finest = PatchTree.RoughAt) {
        this.rough = rough; this.cliff = cliff; this.slowest = slowest;
        Tree = new PatchTree(Radius, Relief, Finest, () => new PatchNode()) { Finest = finest, UnderParent = finest > PatchTree.RoughAt ? 0.9 : PatchTree.UnderParentAt };
        foreach (PatchNode n in Tree.Roots) Build(n);
      }
      void Build(PatchNode n) { n.Built = true; n.ErrorM = Error(n.Key, rough, cliff); }
      public void Frame(Vec3 eye, Vec3 forward) {
        Tree.Select(eye, forward, frame * 0.02f);
        frame++;
        foreach (var w in Tree.Wanted) if (!due.ContainsKey(w.Key)) due[w.Key] = frame + random.Next(slowest + 1);
        foreach (PatchNode n in due.Where(d => d.Value <= frame).Select(d => d.Key).ToList()) { due.Remove(n); Build(n); }
      }
    }

    static Vec3 Above(double lat, double lon, double height) {
      double a = lat * Math.PI / 180, o = lon * Math.PI / 180;
      return new Vec3(Math.Cos(a) * Math.Cos(o), Math.Sin(a), Math.Cos(a) * Math.Sin(o)) * (Radius + height);
    }

    // Trips: down, along the ground over a cube's corner, a jump across the
    // planet, away to orbit.
    static IEnumerable<Vec3> Trips() {
      for (int i = 0; i < 120; i++) yield return Above(20, 33, 30000 * Math.Pow(0.93, i) + 2);
      for (int i = 0; i < 200; i++) yield return Above(35.2 + 0.0004 * i, 44.9 + 0.001 * i, 400);
      for (int i = 0; i < 60; i++) yield return Above(-60, -120, 900);
      for (int i = 0; i < 120; i++) yield return Above(-60 + i * 0.05, -120, 900 * Math.Pow(1.05, i));
    }

    public static string Neighbours() {
      int frames = 0, most = 0, building = 0;
      // Split much farther off than we do, too: the limit is then met often.
      foreach (double finest in new[] { PatchTree.RoughOf(0), PatchTree.RoughOf(1), PatchTree.RoughAt, 40 }) foreach (int slowest in new[] { 0, 3, 40 }) {
        var ground = new Ground(0.2, slowest, 0, finest);
        foreach (Vec3 eye in Trips()) {
          ground.Frame(eye, eye * (-1 / eye.Length));
          int steps = ground.Tree.Steps();
          Check(steps <= 2, "frame " + frames + ": a patch beside one " + steps + " levels coarser");
          most = Math.Max(most, steps);
          frames++;
          if (!ground.Tree.Settled) building++;
        }
      }
      return Say(frames + " frames, " + building + " of them while patches were being built; at most " + most + " levels apart");
    }

    public static string Whole() {
      int looked = 0;
      var random = new Random(3);
      foreach (int slowest in new[] { 0, 40 }) {
        var ground = new Ground(0.2, slowest);
        foreach (Vec3 eye in Trips()) {
          ground.Frame(eye, eye * (-1 / eye.Length));
          Check(ground.Tree.Whole, "not whole");
          Check(ground.Tree.Drawn.All(n => n.Built), "a patch drawn that is not built");
          double d = eye.Length, sees = Math.Sqrt(d * d - Radius * Radius) / Radius;
          for (int i = 0; i < 40; i++) {
            // Somewhere nearer than the horizon.
            var off = new Vec3(random.NextDouble() - 0.5, random.NextDouble() - 0.5, random.NextDouble() - 0.5) * (sees * Math.Pow(random.NextDouble(), 3));
            Vec3 dir = eye * (1 / d) + off;
            dir = dir * (1 / dir.Length);
            if ((eye - dir * Radius).Length > sees * Radius) continue;
            PatchNode n = ground.Tree.DrawnAt(dir);
            Check(n != null && ground.Tree.Drawn.Contains(n), "nothing drawn at " + dir);
            looked++;
          }
        }
      }
      return Say(looked + " places within the horizon, each drawn");
    }

    // An eye at rest gets a view that is as fine as the rule says, and then
    // stays as it is.
    public static string Settles() {
      int drawn = 0;
      var eyes = new List<Vec3> { Above(20, 33, 2), Above(35.264, 45, 300), Above(-60, -120, 20000), Above(3, 100, 5000) };
      for (int i = 0; i < 30; i++) eyes.Add(Above(i * 5 - 75, i * 77, 20 + i * 100));
      foreach (double finest in new[] { PatchTree.RoughOf(0), PatchTree.RoughOf(1), PatchTree.RoughAt, 40 }) foreach (Vec3 eye in eyes) {
        var ground = new Ground(0.2, 2, 0, finest);
        int frames = 0;
        do { ground.Frame(eye, eye * -1); Check(++frames < 400, "never settles"); } while (!ground.Tree.Settled);
        List<PatchNode> was = ground.Tree.Drawn.ToList();
        for (int i = 0; i < 20; i++) {
          ground.Frame(eye, eye * -1);
          Check(ground.Tree.Settled && was.SequenceEqual(ground.Tree.Drawn), "the view changes with the eye at rest");
        }
        foreach (PatchNode n in was) {
          double d = (eye - n.Middle).Length;
          Check(n.Key.Level == Finest || d >= n.Side * PatchTree.SplitAt, n.Key + " is " + d / n.Side + " sides off and not split");
        }
        drawn = Math.Max(drawn, was.Count);
      }
      return Say("at most " + drawn + " patches");
    }

    // The same of a moon 13 km in radius, as high as half that, with levels to
    // match.
    public static string Small() {
      (double radius, double relief, uint finest) was = (Radius, Relief, Finest);
      (Radius, Relief, Finest) = (13e3, 6e3, 9);
      try {
        Neighbours();
        Whole();
        return Settles();
      } finally { (Radius, Relief, Finest) = was; }
    }

    // The rule itself: finer where more is left out, never coarser than the
    // sides alone would have it.
    public static string Reach() {
      for (uint level = 0; level <= 14; level++) {
        double side = 2.0 / (1u << (int)level) * Radius, last = 0;
        for (double share = 0; share < 1; share += 0.001) {
          double reach = PatchTree.ReachOf(side, level, PatchTree.CurvedOf(14), share * side, double.MaxValue, PatchTree.RoughAt);
          Check(reach >= side * PatchTree.SplitAt, "nearer than the least");
          Check(reach >= last, "rougher ground is split nearer");
          // Past its reach a patch leaves out little of the distance, or is
          // as far as any is split.
          if (level >= 7) Check(share * side <= PatchTree.Rough * reach * 1.000001 || reach >= side * PatchTree.RoughAt, "too much left out at level " + level);
          last = reach;
        }
      }
      return Say("all levels");
    }

    // Moving slowly over ground that is built at once: where a patch gives
    // way to its children they have its shape, and it had its own.
    public static string Unseen() {
      int swaps = 0;
      double worst = 0;
      foreach (double cliff in new[] { 0, 5, 20, 60 }) Unseen(new Ground(cliff > 0 ? 0 : 0.2, 0, cliff), ref swaps, ref worst);
      Check(swaps > 100, "only " + swaps + " swaps");
      Check(worst < 0.15, "a swap seen: " + worst.ToString("F2") + " of the way between shapes");
      return Say(swaps + " patches swapped, at most " + worst.ToString("F2") + " of the way between shapes");
    }
    static void Unseen(Ground ground, ref int swaps, ref double worst) {
      var was = new Dictionary<PatchNode, float>();
      for (int i = 0; i < 4000; i++) {
        ground.Frame(Above(20 + i * 2e-5, 33 + i * 2e-5, 1500), new Vec3(0, 1, 0));
        foreach (PatchNode n in ground.Tree.Drawn) {
          if (i > 50 && n.Parent != null) {
            bool split = was.TryGetValue(n.Parent, out float parent), joined = n.Children != null && !was.ContainsKey(n) && n.Children.Any(c => was.ContainsKey(c));
            if (split) { swaps++; worst = Math.Max(worst, Math.Max(1 - n.Morph, parent)); }
            if (joined) { swaps++; worst = Math.Max(worst, n.Children.Where(was.ContainsKey).Max(c => 1 - was[c])); worst = Math.Max(worst, n.Morph); }
          }
        }
        was.Clear();
        foreach (PatchNode n in ground.Tree.Drawn) was[n] = n.Morph;
      }
    }

    // A patch all of which is in a cave's opening has vertices and no
    // triangle: it is built, and no mesh of Unity's.
    public static string Empty() {
      Check(PatchTree.Handed(0, 0) == PatchMesh.Failed, "a patch that could not be built");
      Check(PatchTree.Handed(1221, 0) == PatchMesh.Empty, "a patch with no triangle");
      Check(PatchTree.Handed(1221, 3) == PatchMesh.Triangles, "a patch with one");
      return null;
    }

    // Two patches' textures meet though each wraps its own centre.
    public static string Wrap() {
      var random = new Random(5);
      double worst = 0;
      for (int i = 0; i < 100000; i++) {
        double x = (random.NextDouble() - 0.5) * 1.3e6, y = x + (random.NextDouble() - 0.5) * 2e4;
        float a = PatchTree.Wrap(x), b = PatchTree.Wrap(y);
        Check(a >= 0 && a < PatchTree.TexturePeriodM && b >= 0 && b < PatchTree.TexturePeriodM, "outside the period");
        double off = ((double)b - a - (y - x)) / PatchTree.TexturePeriodM;
        worst = Math.Max(worst, Math.Abs(off - Math.Round(off)) * PatchTree.TexturePeriodM);
      }
      foreach (double x in new[] { 0.0, -1e-9, 12500.0, -12500.0, 12500.0 - 1e-9, 600000.0 }) {
        float a = PatchTree.Wrap(x);
        Check(a >= 0 && a < PatchTree.TexturePeriodM, x + " wraps to " + a);
      }
      Check(worst < 0.002, "off by " + worst + " m");
      return Say("within " + (worst * 1000).ToString("F2") + " mm");
    }
  }
}
