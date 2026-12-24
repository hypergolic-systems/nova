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

    // The vertices along each side, as nova-terrain-ffi's skirts have them.
    static readonly Func<int, int>[] sides = MakeSides();
    static Func<int, int>[] MakeSides() {
      const int N = PatchGrid.Cells + 1;
      return new Func<int, int>[] { k => k * N, k => N * (N - 1) + k, k => (N - 1 - k) * N + N - 1, k => N - 1 - k };
    }
    static List<ushort> WholePatch() {
      const int C = PatchGrid.Cells, N = C + 1;
      var whole = new List<ushort>();
      for (int j = 0; j < C; j++)
        for (int i = 0; i < C; i++) { int v = j * N + i; foreach (int k in new[] { v, v + 1, v + N, v + 1, v + N + 1, v + N }) whole.Add((ushort)k); }
      for (int side = 0; side < 4; side++)
        for (int k = 0; k < C; k++) {
          int a = sides[side](k), b = sides[side](k + 1), c = N * N + side * N + k, d = c + 1;
          foreach (int x in new[] { a, b, c, b, d, c }) whole.Add((ushort)x);
        }
      return whole;
    }

    // How deep a list of indices has a side's skirt hang at a corner of the
    // patch, its feet `depth` m beneath the line it hangs from.
    static double Hangs(int[] indices, int side, double at, double[] depth) {
      const int N = PatchGrid.Cells + 1;
      double deep = double.NaN;
      int first = N * N + side * N;
      for (int t = 0; t < indices.Length; t += 3) {
        int[] feet = indices.Skip(t).Take(3).Where(k => k >= first && k < first + N).Select(k => k - first).OrderBy(k => k).ToArray();
        if (feet.Length != 2 || at < feet[0] || at > feet[1]) continue;
        double part = (at - feet[0]) / (feet[1] - feet[0]);
        double here = depth[feet[0]] * (1 - part) + depth[feet[1]] * part;
        deep = double.IsNaN(deep) ? here : Math.Min(deep, here);
      }
      return deep;
    }

    // In its parent's shape a side is straight between every other corner, and
    // each foot is under its own corner of it: however unlike two of them are
    // beside a cliff, the skirt must hang as deep by either list.
    public static string Skirts() {
      const int C = PatchGrid.Cells;
      List<ushort> whole = WholePatch();
      int[] all = whole.Select(k => (int)k).ToArray(), few = PatchGrid.Coarse(k => whole[k]).Select(k => (int)k).ToArray();
      var random = new Random(9);
      int looked = 0;
      for (int n = 0; n < 40; n++) for (int side = 0; side < 4; side++) {
        // A notch here and there.
        var depth = new double[C + 1];
        for (int k = 0; k <= C; k++) depth[k] = 1 + random.NextDouble() + (random.Next(6) == 0 ? 60 * random.NextDouble() : 0);
        for (double at = 0; at <= C; at += 0.25) {
          double full = Hangs(all, side, at, depth), here = Hangs(few, side, at, depth);
          Check(here >= full - 1e-9, "side " + side + " at " + at + " hangs " + here + " m and not " + full);
          looked++;
        }
      }
      return Say(looked + " places along sides");
    }

    // The library holds a vertex beside a cave's opening where it is, also in
    // a patch that has no hole itself: by fewer cells it would be another
    // surface there.
    public static string Pinned() {
      const int N = PatchGrid.Cells + 1;
      var random = new Random(13);
      int held = 0;
      for (int n = 0; n < 400; n++) {
        double cell = 0.5 + 300 * random.NextDouble();
        var own = new Vec3[N * N];
        var parents = new Vec3[N * N];
        for (int k = 0; k < N * N; k++) own[k] = new Vec3(k % N * cell, (random.NextDouble() - 0.5) * cell, k / N * cell);
        for (int j = 0; j < N; j++) for (int i = 0; i < N; i++) {
          int k = j * N + i, by = j % 2 == 0 ? (i % 2 == 0 ? 0 : 1) : i % 2 == 0 ? N : N - 1;
          parents[k] = (own[k - by] + own[k + by]) * 0.5;
        }
        Vec3 Single(Vec3 v) => new Vec3((float)v.X, (float)v.Y, (float)v.Z);
        Check(PatchGrid.HasCoarse(k => Single(parents[k])), "a patch like others has no coarse cells");
        // Some along one side, as beside an opening in the next patch.
        int from = random.Next(N - 1), many = 1 + random.Next(4), side = random.Next(4);
        double off = 0;
        for (int k = from; k < Math.Min(N, from + many); k++) { int v = sides[side](k); off = Math.Max(off, (parents[v] - own[v]).Length); parents[v] = own[v]; }
        if (off < cell * 0.01 || off < 0.05) continue;
        Check(!PatchGrid.HasCoarse(k => Single(parents[k])), "vertices held " + off + " m off, and coarse cells");
        held++;
      }
      Check(held > 200, "only " + held + " held");
      return Say(held + " patches with vertices held");
    }

    public static string Shape() {
      var random = new Random(17);
      for (int n = 0; n < 200000; n++) {
        double parents = 50 * Math.Pow(10, 4 * random.NextDouble()), reach = random.Next(4) == 0 ? 0 : parents * PatchTree.UnderParentAt * random.NextDouble();
        double d = parents * 1.2 * random.NextDouble();
        float shape = PatchTree.ShapeOf(d, reach, parents, PatchTree.ShapedWithinShare);
        Check(shape >= 0 && shape <= 1, "a share of " + shape);
        // It is split within its reach, and joined 9 % farther out.
        if (d <= reach * 1.09) Check(shape == 0, "split, or joined, with " + shape + " of its parent's shape");
        if (d >= parents * 0.8) Check(shape == 1, "still " + shape + " of its parent's shape as its relief leaves");
        double step = parents * 1e-3 * random.NextDouble();
        float next = PatchTree.ShapeOf(d + step, reach, parents, PatchTree.ShapedWithinShare);
        Check(next >= shape && next - shape <= step / (0.1 * PatchTree.ShapedWithinShare * parents) + 1e-5, "from " + shape + " to " + next + " within " + step + " m of " + parents);
        Check(!PatchTree.Few(shape) || shape == 1, "by fewer cells with " + (1 - shape) + " of its own shape");
      }
      // And in the tree, where the camera and a craft move by themselves.
      double most = 0;
      int looked = 0;
      foreach (double cliff in new[] { 0, 5, 60 }) {
        var ground = new Ground(0.2, 0, cliff);
        var was = new Dictionary<PatchNode, float>();
        for (int i = 0; i < 3000; i++) {
          // 0.5 m or so a frame, the craft along another way; some of it with
          // the camera where a craft begins to count.
          ground.Tree.Standing.Clear();
          ground.Tree.Standing.Add(Craft(Above(20 - i * 3e-5, 33.0 + i * 3e-5, 0), 5));
          ground.Frame(Above(20 + (cliff > 0 ? 0.13 : 0) + i * 5e-5, 33 + i * 2e-5, 700), new Vec3(0, 1, 0));
          foreach (PatchNode p in ground.Tree.Drawn) {
            if (p.Key.Level < 8 || !was.TryGetValue(p, out float last)) continue;
            looked++;
            most = Math.Max(most, Math.Abs(p.Morph - last));
          }
          was.Clear();
          foreach (PatchNode p in ground.Tree.Drawn) was[p] = p.Morph;
        }
      }
      // The craft moves 0.44 m a frame. The camera, 0.6 m a frame, counts for
      // the smallest patches, which take their parents' shape over 15 m.
      Check(most < 0.44 / PatchTree.StandStep + 0.6 / 15 + 0.005, "a jump of " + most + " from one frame to the next");
      return Say(looked + " patches kept from frame to frame, at most " + most.ToString("F3") + " in one");
    }

    // A relief takes the place of the normals of a patch's own mesh. Whatever
    // reliefs there are yet, on the way down and after a jump, what a patch
    // wears shows no less than that mesh does: of a coarser one, light and
    // shade would be of slopes that are not there.
    public static string Worn() {
      var random = new Random(31);
      int patches = 0, bare = 0;
      foreach (double share in new[] { 0.0, 0.05, 0.3, 1.0 }) {
        var ground = new Ground(0.05, 2);
        var there = new HashSet<PatchNode>(ground.Tree.Roots);
        var looked = new HashSet<PatchNode>(there);
        int i = 0;
        foreach (Vec3 eye in Trips()) {
          ground.Frame(eye, eye * -1);
          if (i++ % 10 != 0) continue;
          foreach (PatchNode n in ground.Tree.Drawn) {
            for (PatchNode up = n; up != null; up = up.Parent) if (looked.Add(up) && random.NextDouble() < share) there.Add(up);
            PatchNode own = ReliefChoice.Own(n, ground.Tree.MaxLevel), worn = ReliefChoice.Worn(n, ground.Tree.MaxLevel, there.Contains);
            patches++;
            // A texel of a patch as wide as this one's cell, or finer.
            double Texel(PatchNode r) => r.Side / (ReliefFrame.Texels - 2 * ReliefFrame.Border);
            double cell = n.Side / PatchGrid.Cells;
            Check(Texel(own) < 1.1 * cell, n.Key + "'s own relief is coarser than it");
            if (worn == null) { bare++; Check(!there.Contains(own), n.Key + " does not wear its own"); continue; }
            Check(there.Contains(own) ? worn == own : true, n.Key + " wears " + worn.Key + "'s though its own is there");
            Check(Texel(worn) < 1.1 * cell, n.Key + ", with cells " + cell.ToString("F0") + " m wide, wears " + worn.Key + "'s, with texels " + Texel(worn).ToString("F0") + " m wide");
          }
        }
      }
      return Say(patches + " looked at, " + bare + " with none");
    }

    // On arriving somewhere the ground comes level by level. A patch that is
    // only passing says so, and what is worked at for those that are not (their
    // reliefs) is for ground that stays.
    public static string Passing() {
      int stay = 0, looked = 0, passing = 0;
      for (int n = 0; n < 12; n++) {
        var ground = new Ground(0.05, 4);
        Vec3 eye = Above(-70 + 12 * n, 40 * n, n % 2 == 0 ? 30 : 8000);
        var said = new HashSet<PatchNode>();
        int frames = 0;
        do {
          ground.Frame(eye, eye * -1);
          foreach (PatchNode p in ground.Tree.Drawn) {
            if (!p.Passing) { said.Add(p); continue; }
            passing++;
            Check(!ground.Tree.Settled, p.Key + " is passing though nothing is wanted");
          }
          Check(++frames < 400, "never settles");
        } while (!ground.Tree.Settled);
        looked += said.Count;
        stay += said.Count(ground.Tree.Drawn.Contains);
      }
      Check(passing > 0, "none was passing");
      Check(stay > 0.9 * looked, "of " + looked + " patches said to stay only " + stay + " did");
      return Say("of " + looked + " patches said to stay " + stay + " did");
    }

    static PatchTree.Footprint Craft(Vec3 at, double radius, double off = 0) => new PatchTree.Footprint { Middle = at, Radius = radius, Off = off };

    static void Axes(Vec3 at, out Vec3 up, out Vec3 east, out Vec3 north) {
      up = at * (1 / at.Length);
      east = up.Cross(new Vec3(0, 1, 0)); east = east * (1 / east.Length);
      north = east.Cross(up);
    }

    // However far off the camera is, what each craft stands on is the server's
    // ground: the finest patches in their own shape, all over its footprint.
    // Only there: the rest is drawn as if no craft were.
    public static string Stands() {
      var random = new Random(23);
      int most = 0;
      for (int n = 0; n < 80; n++) {
        // Some over a cube's edge and corner.
        double lat = n % 5 == 0 ? 35.2 + 0.1 * random.NextDouble() : 140 * random.NextDouble() - 70, lon = n % 5 == 0 ? 45 + 0.001 * (random.NextDouble() - 0.5) : 360 * random.NextDouble();
        Vec3 first = Above(lat, lon, 0);
        Axes(first, out Vec3 up, out Vec3 east, out Vec3 north);
        double away = n % 3 == 0 ? 1950 : 30 + 1900 * random.NextDouble(), high = 0.05 + 0.9 * random.NextDouble(), round = 2 * Math.PI * random.NextDouble();
        Vec3 eye = first + (up * high + (east * Math.Cos(round) + north * Math.Sin(round)) * Math.Sqrt(1 - high * high)) * away;
        Vec3 On(Vec3 about, double within) {
          double a = 2 * Math.PI * random.NextDouble(), r = within * Math.Sqrt(random.NextDouble());
          Vec3 at = about + (east * Math.Cos(a) + north * Math.Sin(a)) * r;
          return at * (Radius / at.Length);
        }
        var crafts = new List<PatchTree.Footprint> { Craft(first, 3 + 20 * random.NextDouble()) };
        while (crafts.Count < 1 + n % 4) {
          Vec3 at = On(first, 400);
          if ((at - eye).Length < PatchTree.StandFrom) crafts.Add(Craft(at, 3 + 20 * random.NextDouble()));
        }
        void Settle(Ground g) {
          int frames = 0;
          do { g.Frame(eye, eye * -1); Check(g.Tree.Steps() <= 2, "more than two levels apart"); Check(++frames < 400, "never settles"); } while (!g.Tree.Settled);
        }
        var with = new Ground(0.2, 2);
        with.Tree.Standing.AddRange(crafts);
        Settle(with);
        var bare = new Ground(0.2, 2);
        Settle(bare);
        foreach (PatchTree.Footprint craft in crafts)
          for (int i = 0; i < 50; i++) {
            Vec3 at = On(craft.Middle, craft.Radius);
            PatchNode p = with.Tree.DrawnAt(at * (1 / at.Length));
            Check(p != null && p.Key.Level == with.Tree.MaxLevel && p.Morph == 0, "under a craft " + away + " m off: " + (p == null ? "nothing" : p.Key + " with " + p.Morph + " of its parent's shape"));
          }
        int more = with.Tree.Drawn.Count - bare.Tree.Drawn.Count;
        most = Math.Max(most, more / crafts.Count);
        // It touches at most four of the finest, and of each size above.
        Check(more <= crafts.Count * 3 * 4 * 8, more + " patches more for " + crafts.Count + " craft");
        // A finest patch no craft is near, in ground that is coarser without
        // the craft, is only its parent's shape.
        foreach (PatchNode p in with.Tree.Drawn) {
          if (p.Key.Level != with.Tree.MaxLevel || crafts.Any(c => (p.Middle - c.Middle).Length < p.Side + c.Radius + PatchTree.StandStep)) continue;
          PatchNode o = bare.Tree.DrawnAt(p.Middle * (1 / p.Middle.Length));
          if (o != null && o.Key.Level < p.Key.Level) Check(PatchTree.Few(p.Morph), p.Key + " is drawn in full for a craft that is not near it");
        }
      }
      return Say("at most " + most + " patches more for each craft");
    }

    // A craft that comes down, moves over the ground and takes off again, far
    // from the camera: the ground under it changes little by little, never by
    // a level at once. Beside it a patch may be split for its finer
    // neighbour's sake, which is one level.
    public static string Lands() {
      double most = 0, beside = 0;
      int finest = 0;
      foreach (double away in new[] { 200.0, 700.0, 1800.0 }) {
        var ground = new Ground(0.2, 0);
        Vec3 start = Above(20, 33, 0);
        Axes(start, out Vec3 up, out Vec3 east, out Vec3 north);
        Vec3 eye = start + (up + north * 2) * (away / Math.Sqrt(5));
        var was = new Dictionary<int, double>();
        for (int i = -100; i < 1500; i++) {
          double off = i < 0 ? 1000 : i < 500 ? 80 - 0.2 * i : i < 1000 ? 0 : 0.2 * (i - 1000);
          Vec3 at = start + east * (i < 500 ? 0 : i < 1000 ? 0.2 * (i - 500) : 100);
          ground.Tree.Standing.Clear();
          ground.Tree.Standing.Add(Craft(at, 6, Math.Max(0, off)));
          ground.Frame(eye, eye * -1);
          for (int k = 0; k < 90; k++) {
            Vec3 place = start + east * (3 * (k % 15) + 0.5) + north * (9 * (k / 15) - 25);
            PatchNode p = ground.Tree.DrawnAt(place * (1 / place.Length));
            // The level whose shape the ground has there.
            double shape = p.Key.Level - p.Morph;
            if (shape == ground.Tree.MaxLevel) finest++;
            if (i > 0 && was.TryGetValue(k, out double last)) {
              double change = Math.Abs(shape - last);
              if ((place - at).Length < 6 + PatchTree.StandStep) most = Math.Max(most, change);
              else beside = Math.Max(beside, change);
            }
            was[k] = shape;
          }
        }
      }
      Check(finest > 0, "never the finest");
      // 0.2 m a frame; new patches come a frame or two late.
      Check(most < 4 * 0.2 / PatchTree.StandStep, "a jump of " + most + " levels");
      Check(beside <= 1, "a jump of " + beside + " levels beside it");
      return Say("at most " + most.ToString("F3") + " of a level in one frame, beside it " + beside.ToString("F3"));
    }

    // By every other corner a patch is the same surface, once each corner left
    // out lies between those kept, as in its parent's shape; and its skirt
    // hangs from the same sides.
    public static string Coarse() {
      const int C = PatchGrid.Cells, N = C + 1;
      List<ushort> whole = WholePatch();
      Check(whole.Count == 3 * PatchGrid.Triangles, "not a whole patch");
      int[] few = PatchGrid.Coarse(k => whole[k]).Select(k => (int)k).ToArray();
      Check(few.Length == 3 * PatchGrid.CoarseTriangles, few.Length + " indices");
      int[] all = whole.Select(k => (int)k).ToArray();
      // Any heights at the corners kept, those left out between them.
      var random = new Random(3);
      var up = new double[N, N];
      for (int j = 0; j < N; j += 2) for (int i = 0; i < N; i += 2) up[i, j] = random.NextDouble() * 1000;
      for (int j = 0; j < N; j++)
        for (int i = 0; i < N; i++) {
          if (i % 2 == 0 && j % 2 == 0) continue;
          up[i, j] = i % 2 == 0 ? (up[i, j - 1] + up[i, j + 1]) / 2 : j % 2 == 0 ? (up[i - 1, j] + up[i + 1, j]) / 2 : (up[i + 1, j - 1] + up[i - 1, j + 1]) / 2;
        }
      var key = new PatchKey(2, 9, 200, 300);
      double cells = (double)C * (1 << 9);
      Vec3 dir(double x, double y) => Cube.Direction(key.Face, 2 * (C * key.X + x) / cells - 1, 2 * (C * key.Y + y) / cells - 1);
      Vec3 corner(int k) => dir(k % N, k / N) * (Radius + up[k % N, k / N]);
      double worst = 0;
      for (int n = 0; n < 2000; n++) {
        Vec3 at = dir(random.NextDouble() * C, random.NextDouble() * C);
        worst = Math.Max(worst, Math.Abs(PatchGrid.Radius(key, at, all, corner) - PatchGrid.Radius(key, at, few, corner)));
      }
      Check(worst < 0.5, "another surface: " + worst + " m off");
      for (int side = 0; side < 4; side++) {
        var top = new HashSet<int>(Enumerable.Range(0, N).Select(sides[side]));
        int first = 6 * (C / 2) * (C / 2) + side * 6 * C;
        int[] skirt = few.Skip(first).Take(6 * C).ToArray();
        for (int k = 0; k <= C; k++) Check(skirt.Contains(sides[side](k)) && skirt.Contains(N * N + side * N + k), "a skirt has a gap at " + k);
        Check(skirt.All(k => k >= N * N || top.Contains(k)), "a skirt hangs from elsewhere");
      }
      return Say("the same within " + (worst * 1000).ToString("F0") + " mm of 1000 m");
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
