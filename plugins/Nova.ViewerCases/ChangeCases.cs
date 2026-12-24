using System;
using System.Collections.Generic;
using System.Linq;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // Changes to the ground while it is drawn (GroundChanges.cs) and the cave
  // (PatchTree.cs), on a made-up planet whose meshes take a while to be built.
  static class ChangeCases {
    const double Radius = 200e3;
    const uint Finest = 13;

    static void Check(bool holds, string otherwise) {
      if (!holds) throw new Exception(otherwise);
    }

    // A patch so deep under the sea that what it leaves out does not matter
    // is made again for an edit too small to show on it: that may rise out of
    // the water, and is only found by going finer. Other patches are not.
    public static string Deep() {
      var tree = new PatchTree(Radius, 7e3, Finest, () => new Node());
      var changes = new GroundChanges(tree, (e, k) => k.Face < 2 ? 1u : 0);
      foreach (PatchNode n in tree.Roots) { n.Built = true; n.Deep = n.Key.Face != 1; }
      var outdated = new List<PatchNode>();
      changes.Set(new[] { new KeyValuePair<byte[], ulong>(new byte[] { 1 }, 5) }, outdated);
      Check(outdated.Count == 1 && outdated[0].Key.Face == 0, outdated.Count + " patches made again");
      outdated.Clear();
      changes.Swap(9, outdated);
      Check(outdated.Count == 0 && changes.Waiting == 1, "drawn before it was made");
      tree.Roots[0].Fresh = true;
      changes.Swap(4, outdated);
      Check(outdated.Count == 0, "drawn before its tick");
      changes.Swap(5, outdated);
      Check(outdated.Count == 1 && changes.Waiting == 0, "not drawn when it was ready and due");
      return null;
    }

    // The same of a patch that is deep only since an edit whose mesh waits to
    // be drawn: a second edit, that raises an island out of the new water, has
    // it made once more.
    public static string DeepSoon() {
      var tree = new PatchTree(Radius, 7e3, Finest, () => new Node());
      // The first edit shows on the patch, the second is too small to.
      var changes = new GroundChanges(tree, (e, k) => k.Face != 0 ? 0u : e[0] == 1 ? 2u : 1);
      foreach (PatchNode n in tree.Roots) n.Built = true;
      KeyValuePair<byte[], ulong> Edit(byte id, ulong tick) => new KeyValuePair<byte[], ulong>(new[] { id }, tick);
      var nodes = new List<PatchNode>();
      changes.Set(new[] { Edit(1, 9) }, nodes);
      Check(nodes.Count == 1 && GroundChanges.Arrived(tree.Roots[0], true), "the first edit's mesh is not awaited");
      changes.Set(new[] { Edit(1, 9), Edit(2, 12) }, nodes);
      Check(nodes.Count == 1 && nodes[0] == tree.Roots[0], "the island is missed");
      changes.Swap(12, nodes);
      Check(nodes.Count == 0, "drawn without the island");
      GroundChanges.Arrived(tree.Roots[0], false);
      changes.Swap(12, nodes);
      Check(nodes.Count == 1 && changes.Waiting == 0, "not drawn when it was ready and due");
      return null;
    }

    // What is drawn of the whole list at once, the lava from afar, is made
    // again for every list that has other edits, once the library's ground has
    // them, in the frame the ground beside it changes: for an edit made, one
    // undone (a load, a revert) and none that is new.
    public static string Renewed() {
      bool made = true;
      var tree = new PatchTree(Radius, 7e3, Finest, () => new Node());
      // The third is nowhere a patch is drawn finely enough to show it.
      var changes = new GroundChanges(tree, (e, k) => k.Face == 0 && e[0] != 3 ? 2u : 0, () => made);
      foreach (PatchNode n in tree.Roots) n.Built = true;
      var nodes = new List<PatchNode>();
      void List(ulong tick, params byte[] ids) { made = false; changes.Set(ids.Select(i => new KeyValuePair<byte[], ulong>(new[] { i }, tick)), nodes); }
      Check(!changes.Renews(true), "renewed for no list");
      foreach (byte[] ids in new[] { new byte[] { 1 }, new byte[] { 1, 2 }, new byte[] { 2 }, new byte[] { 2, 3 }, new byte[0] }) {
        string of = "a list of " + ids.Length + " edits: ";
        List(9, ids);
        changes.Swap(8, nodes);
        made = true;
        Check(!changes.Renews(true), of + "renewed before its tick");
        foreach (PatchNode n in tree.Roots) if (n.Change != null) GroundChanges.Arrived(n, false);
        changes.Swap(9, nodes);
        made = false;
        Check(!changes.Renews(true), of + "renewed of the ground as it was");
        made = true;
        Check(changes.Renews(true), of + "not renewed when the ground beside it changed");
        Check(!changes.Renews(true), of + "renewed twice");
        List(20, ids);
        made = true;
        changes.Swap(20, nodes);
        Check(!changes.Renews(true) && !changes.Renews(false), of + "renewed for another tick alone");
      }
      // In the map no ground is drawn, and nothing swapped.
      List(9, 1);
      Check(!changes.Renews(false), "in the map: renewed of the ground as it was");
      made = true;
      Check(changes.Renews(false), "in the map: not renewed");
      return null;
    }

    // An edit: a disc of ground.
    sealed class Disc {
      public byte[] Bytes;
      public Vec3 Dir;
      public double Reach;
      public ulong Tick;
      public string Name => Convert.ToBase64String(Bytes);
    }

    // A mesh: the edits it was made with, of those that show in it.
    sealed class Mesh { public HashSet<string> Edits; }
    sealed class Node : PatchNode { public Mesh Held, Next; }

    // The library and the view (PlanetView.cs), without the drawing.
    sealed class Ground {
      public readonly PatchTree Tree;
      public readonly GroundChanges Changes;
      public List<Disc> List = new List<Disc>();
      public readonly Dictionary<string, Disc> Ever = new Dictionary<string, Disc>();
      readonly Dictionary<Node, int> due = new Dictionary<Node, int>();
      readonly List<PatchNode> nodes = new List<PatchNode>();
      readonly Random random = new Random(11);
      public int Frames, Slowest, CaveTakes = 60;
      public ulong Tick;
      // Of the ground now, with a cave: which finest patches are open.
      public Func<List<Disc>, List<PatchKey>> Openings;
      List<PatchKey> open, nextOpen;
      public HashSet<PatchKey> Open => new HashSet<PatchKey>(open);

      public Ground(int slowest, Vec3? mouth = null, Func<List<Disc>, List<PatchKey>> openings = null) {
        Slowest = slowest;
        Openings = openings;
        Tree = new PatchTree(Radius, 7e3, Finest, () => new Node());
        if (mouth.HasValue) {
          Tree.Cave = new Node { Key = new PatchKey(6, 0, 0, 0) };
          Tree.Mouth = mouth.Value * Radius;
          Tree.SetOpenings(open = openings(List), null);
        }
        Changes = new GroundChanges(Tree, (e, k) => Touches(Ever[Convert.ToBase64String(e)], k));
        foreach (Node n in Tree.Roots) { n.Held = Make(n); Meshed(n); }
      }

      public uint Touches(Disc e, PatchKey k) {
        if (k.Face == 6) return (e.Dir * Radius - Tree.Mouth).Length < e.Reach + 200 ? 2u : 0;
        // The corners' middle is nowhere farther than this from the patch.
        double side = 2.0 / (1u << (int)k.Level) * Radius, far = (Cube.Direction(k) - e.Dir).Length * Radius;
        if (far > side * 0.75 + e.Reach) return 0;
        return side / 32 < e.Reach ? 2u : 1;
      }

      public void Set(IEnumerable<Disc> edits) {
        List = edits.ToList();
        foreach (Disc e in List) Ever[e.Name] = e;
        Changes.Set(List.Select(e => new KeyValuePair<byte[], ulong>(e.Bytes, e.Tick)), nodes);
        foreach (Node n in nodes) {
          n.Next = null;
          if (n.Built || n == Tree.Cave) due[n] = Frames + Takes(n);
          // Asked for and on its way: made again.
          else if (due.ContainsKey(n)) due[n] = Frames + Takes(n);
        }
      }
      int Takes(Node n) => n == Tree.Cave ? CaveTakes : 1 + random.Next(Slowest + 1);
      static void Meshed(Node n) => n.Take(n.Middle, n.ErrorM, false);
      Mesh Make(Node n) => new Mesh { Edits = new HashSet<string>(List.Where(e => Touches(e, n.Key) == 2).Select(e => e.Name)) };

      public void Frame(Vec3 eye) {
        foreach (Node n in due.Where(d => d.Value <= Frames).Select(d => d.Key).ToList()) {
          due.Remove(n);
          if (n.Change != null) {
            n.Next = Make(n);
            GroundChanges.Arrived(n, false);
            if (n == Tree.Cave) Tree.SetOpenings(open, nextOpen = Openings(List));
          } else {
            n.Held = Make(n);
            Meshed(n);
          }
        }
        Changes.Swap(Tick, nodes);
        foreach (Node n in nodes) {
          n.Held = n.Next; n.Next = null; Meshed(n);
          if (n == Tree.Cave) { Tree.SetOpenings(open = nextOpen, null); nextOpen = null; }
        }
        Tree.Select(eye, eye * (-1 / eye.Length), Frames * 0.02f);
        Frames++;
        foreach (var w in Tree.Wanted) if (!due.ContainsKey((Node)w.Key)) due[(Node)w.Key] = Frames + Takes((Node)w.Key);
        // Let go of what nobody wants, as the view does.
        if (Frames % 30 == 0) foreach (PatchNode n in Tree.Roots) Sweep(n);
      }
      void Sweep(PatchNode n) {
        if (n.Children == null) return;
        foreach (PatchNode c in n.Children) Sweep(c);
        if (n.Key.Level < 2 || n.Children.Any(c => Frames * 0.02f - c.WantedAt < 0.5f)) return;
        void Forget(PatchNode m) { due.Remove((Node)m); if (m.Children != null) foreach (PatchNode c in m.Children) Forget(c); }
        foreach (PatchNode c in n.Children) Forget(c);
        Tree.Cut(n);
      }

      // What must hold of every frame.
      public void Judge() {
        string at = "frame " + Frames + ": ";
        Check(Tree.Whole, at + "not whole");
        Check(Tree.Drawn.All(n => n.Built && ((Node)n).Held != null), at + "a patch drawn that is not built");
        Check(Tree.Steps() <= 2, at + "neighbours " + Tree.Steps() + " levels apart");
        foreach (Disc e in Ever.Values) {
          int with = 0, without = 0;
          foreach (Node n in Tree.Drawn) if (Touches(e, n.Key) == 2) { if (n.Held.Edits.Contains(e.Name)) with++; else without++; }
          if (Tree.Opened && Touches(e, Tree.Cave.Key) == 2) { if (((Node)Tree.Cave).Held.Edits.Contains(e.Name)) with++; else without++; }
          Check(with == 0 || without == 0, at + "an edit is in " + with + " of the patches drawn and not in " + without);
          Disc now = List.FirstOrDefault(l => l.Name == e.Name);
          if (with > 0 && now != null) Check(now.Tick <= Tick, at + "drawn at tick " + Tick + ", and its tick is " + now.Tick);
        }
        if (Tree.Cave == null) return;
        Check(!Tree.Opened || Tree.Cave.Built, at + "a hole and the cave is not made yet");
        int finest = 0, rest = 0;
        foreach (PatchKey k in open) {
          PatchNode n = Tree.DrawnAt(Cube.Direction(k));
          if (n != null && n.Key.Level == Finest) finest++; else rest++;
        }
        Check(finest == 0 || rest == 0, at + finest + " patches of the opening have the hole and " + rest + " a pit");
        Check(Tree.Opened == (finest > 0), at + (finest > 0 ? "a hole with no cave" : "a cave with no hole"));
      }
      // Whether all that is drawn is of the newest list.
      public bool Current => Tree.Drawn.All(n => ((Node)n).Held.Edits.SetEquals(Make((Node)n).Edits)) && Changes.Waiting == 0;
    }

    static Vec3 Above(double east, double north, double height) {
      double a = (5 + north / Radius * 180 / Math.PI) * Math.PI / 180, o = (31 + east / Radius * 180 / Math.PI) * Math.PI / 180;
      return new Vec3(Math.Cos(a) * Math.Cos(o), Math.Sin(a), Math.Cos(a) * Math.Sin(o)) * (Radius + height);
    }
    static Vec3 Direction(double east, double north) { Vec3 v = Above(east, north, 0); return v * (1 / v.Length); }

    // What is hidden behind what (PlanetView.Judge) is judged of the very
    // meshes drawn: an edit that comes, goes or is replaced under an eye that
    // stands still, at the cave too, has it judged again, in the frame it is
    // drawn in. Of ground that stays as it is it is judged once.
    public static string Judged() {
      Vec3 mouth = Direction(0, 0);
      int judged = 0;
      foreach (bool cave in new[] { false, true }) {
        var ground = cave ? new Ground(4, mouth, l => new List<PatchKey> { Cube.Containing(mouth, Finest) }) { CaveTakes = 9 } : new Ground(4);
        var judgement = new Judgement();
        var of = new List<Mesh>();
        Vec3 eye = Above(0, -300, 40);
        void Frame(string when) {
          ground.Tick++;
          ground.Frame(eye);
          var now = ground.Tree.Drawn.Select(n => ((Node)n).Held).ToList();
          if (judgement.Holds(eye, 0.1, ground.Tree.Drawn)) Check(now.SequenceEqual(of), when + ": other ground is drawn than what was judged");
          else { judgement.Make(eye, ground.Tree.Drawn); of = now; judged++; }
        }
        for (int i = 0; i < 400; i++) Frame("before any edit");
        Check(ground.Tree.Opened == cave, "the cave is not as it should be");
        Disc ridge = Make(0, 200, 60, 0), hole = Make(20, 10, 30, 0);
        foreach (Disc[] list in new[] { new[] { ridge }, new[] { ridge, hole }, new[] { hole }, new Disc[0] }) {
          int before = judged;
          ground.Set(list);
          for (int i = 0; i < 60; i++) Frame("with " + list.Length + " edits");
          Check(ground.Current, "the edits are not drawn");
          Check(judged > before, "ground that changed is not judged again");
          before = judged;
          for (int i = 0; i < 60; i++) Frame("after an edit");
          Check(judged == before, "judged again with nothing changed");
        }
        Check(!judgement.Holds(eye + mouth * 0.2, 0.1, ground.Tree.Drawn), "it holds for an eye elsewhere");
        Check(judgement.Holds(eye + mouth * 0.05, 0.1, ground.Tree.Drawn), "it does not hold for an eye that trembles");
      }
      return null;
    }

    static uint made;
    static Disc Make(double east, double north, double reach, ulong tick) {
      var bytes = new byte[49];
      BitConverter.GetBytes(++made).CopyTo(bytes, 0);
      return new Disc { Bytes = bytes, Dir = Direction(east, north), Reach = reach, Tick = tick };
    }

    // Edits come, overlap, are undone and brought forward at any moment while
    // the eye moves about over them, and the meshes take their time.
    public static string Changes() {
      int frames = 0, drawn = 0, late = 0;
      foreach (int slowest in new[] { 0, 4, 40 }) for (int seed = 0; seed < 2; seed++) {
        var random = new Random(seed);
        var ground = new Ground(slowest);
        for (int i = 0; i < 700; i++) {
          double t = i * 0.01;
          Vec3 eye = Above(900 * Math.Sin(t * 1.3) + 40 * t, 700 * Math.Cos(t), 30 + 3000 * Math.Pow(Math.Sin(t * 0.9), 4));
          if (i > 60 && i < 560 && random.Next(12) == 0) {
            var list = ground.List.ToList();
            // One more, one fewer, all of them undone, or all in at once.
            switch (random.Next(7)) {
              case 0: if (list.Count > 0) list.RemoveAt(random.Next(list.Count)); break;
              case 1: list.Clear(); break;
              case 2: foreach (Disc e in list) if (e.Tick > ground.Tick) e.Tick = ground.Tick + 1; break;
              default: list.Add(Make(1600 * (random.NextDouble() - 0.5), 1600 * (random.NextDouble() - 0.5), 8 * Math.Pow(60, random.NextDouble()), ground.Tick + (ulong)random.Next(60))); break;
            }
            ground.Set(list);
          }
          ground.Tick++;
          ground.Frame(eye);
          // The six roots are there from the first frame.
          ground.Judge();
          frames++;
          drawn += ground.Tree.Drawn.Count(n => ((Node)n).Held.Edits.Count > 0) > 0 ? 1 : 0;
          if (ground.Changes.Waiting > 0) late++;
        }
        Check(ground.Current, "not of the newest list " + (700 - 560) + " frames after the last change");
      }
      Check(drawn > frames / 4 && late > frames / 20, "the case tests little: " + drawn + " and " + late + " of " + frames);
      return Say(frames + " frames, " + drawn + " of them with changed ground, " + late + " with changes on their way");
    }

    public static string Ticks() {
      var ground = new Ground(3);
      Vec3 eye = Above(0, 0, 200);
      void Run(int frames) { for (int i = 0; i < frames; i++) { ground.Tick++; ground.Frame(eye); ground.Judge(); } }
      bool Shows(Disc e) => ground.Tree.Drawn.Any(n => ((Node)n).Held.Edits.Contains(e.Name));
      Run(300);
      Disc far = Make(20, 10, 30, ground.Tick + 100);
      ground.Set(new[] { far });
      Run(90);
      Check(!Shows(far), "drawn before its tick");
      Run(11);
      Check(Shows(far), "not drawn at its tick though it was ready");
      // Brought forward by a save.
      Disc soon = Make(-20, 10, 30, ground.Tick + 400);
      ground.Set(new[] { far, soon });
      Run(50);
      soon.Tick = ground.Tick + 1;
      ground.Set(new[] { far, soon });
      Run(1);
      Check(Shows(soon), "not drawn at the earlier tick");
      // Undone by a load, one that is drawn and one on its way.
      Disc never = Make(0, 40, 30, ground.Tick + 400);
      ground.Set(new[] { far, soon, never });
      Run(20);
      ground.Set(new[] { far });
      Run(10);
      Check(ground.Current && !Shows(soon) && !Shows(never), "undone and still drawn");
      // Somewhere nobody looks: nothing waits for ever.
      ground.Set(new[] { far, Make(300e3, 0, 30, ground.Tick + 5) });
      Run(40);
      Check(ground.Current, "a change out of sight never ends");
      return Say("ticks brought forward, changes undone");
    }

    public static string Cave() {
      int opened = 0, frames = 0;
      Vec3 mouth = Direction(0, 0);
      List<PatchKey> Openings(List<Disc> edits) {
        var open = new List<PatchKey>();
        double reach = 40 + edits.Where(e => (e.Dir - mouth).Length * Radius < 200).Sum(e => e.Reach);
        for (int i = -40; i <= 40; i++) for (int j = -40; j <= 40; j++) {
          double x = i * 10, y = j * 10;
          if (x * x + y * y > reach * reach) continue;
          PatchKey k = Cube.Containing(Direction(x, y), Finest);
          if (!open.Contains(k)) open.Add(k);
        }
        return open;
      }
      // Its patches before the cave, and the cave before them.
      foreach ((int slowest, int cave) in new[] { (2, 300), (40, 60) }) {
        var ground = new Ground(slowest, mouth, Openings) { CaveTakes = cave };
        bool ever = false;
        for (int i = 0; i < 1500; i++) {
          // Down to the opening, into the cave, out and away.
          double height = i < 400 ? 4000 * Math.Pow(0.985, i) : i < 700 ? -50 : i < 1200 ? 60 : 60 * Math.Pow(1.03, i - 1200);
          ground.Tick++;
          if (i == 450 || i == 800) ground.Set(ground.List.Append(Make(30, i / 40, 60, ground.Tick + 62)).ToList());
          if (i == 1000) ground.Set(new Disc[0]);
          ground.Frame(Above(i < 700 ? 0 : 50, 0, height));
          ground.Judge();
          frames++;
          if (ground.Tree.Opened) opened++;
          // Once open it stays so while the eye is near, whatever changes.
          ever |= ground.Tree.Opened;
          if ((ever || i > 1000) && i < 1150) Check(ground.Tree.Opened, "frame " + i + ": the cave is a pit again");
          if (i == 1499) Check(!ground.Tree.Opened, "a cave drawn from afar");
        }
        Check(ground.Current, "not of the newest list");
      }
      return Say(opened + " of " + frames + " frames with the cave open");
    }

    // An eye that comes down on a cave at 150 m/s, 50 frames a second, whose
    // mesh takes 3 s: it is there as soon as the eye is near enough to see
    // the cave, and until then nothing is taken to be missing for it.
    public static string CaveAhead() {
      Vec3 mouth = Direction(0, 0);
      foreach (double wide in new[] { 40.0, 95.0, 300.0 }) {
        var ground = new Ground(2, mouth, l => new List<PatchKey> { Cube.Containing(mouth, Finest) }) { CaveTakes = 150 };
        ground.Tree.MouthM = wide;
        double near = PatchTree.CaveWithin(wide), height = near * PatchTree.CaveAhead + 2000;
        Check(near >= 2000 && near >= 25 * wide, "a cave " + wide + " m wide becomes a pit " + near + " m off");
        for (int i = 0; i < 200; i++) ground.Frame(Above(0, 0, height));
        Check(ground.Tree.Settled && !ground.Tree.Cave.Built, "from " + height + " m the cave is made already, or waited for");
        for (; height > 100; height -= 3) {
          ground.Frame(Above(0, 0, height));
          ground.Judge();
          if (height < near - 3) Check(ground.Tree.Cave.Built, height + " m over a cave " + wide + " m wide, and it is not made");
        }
        Check(ground.Tree.Opened, "the cave is a pit from near");
      }
      return Say("ready before it is near");
    }

    // The finest patches a tunnel under the plain is open within: its
    // skylight, and wherever it was dug into.
    static List<PatchKey> Dug(List<Disc> edits) {
      var open = new HashSet<PatchKey>();
      void Hole(Vec3 at, double reach) {
        Vec3 up = at * (1 / at.Length), x = new Vec3(-up.Z, 0, up.X) * (1 / Math.Sqrt(up.X * up.X + up.Z * up.Z)), y = new Vec3(0, 1, 0) + up * -up.Y;
        y *= 1 / y.Length;
        for (double a = -reach; a <= reach; a += 10) for (double b = -reach; b <= reach; b += 10)
          if (a * a + b * b <= reach * reach) open.Add(Cube.Containing(up + x * (a / Radius) + y * (b / Radius), Finest));
      }
      Hole(Direction(0, 0), 40);
      foreach (Disc e in edits) if ((e.Dir - Direction(0, 0)).Length * Radius < e.Reach + 200) Hole(e.Dir, e.Reach * 0.7);
      return open.ToList();
    }

    // How many frames a change may take from when its tick is shown and
    // nothing new is asked for: every level under the roots, one after the
    // other, and the cave.
    static int Enough(Ground g) => (int)Finest * (g.Slowest + 3) + g.CaveTakes + 10;

    // The camera comes to the cave while a change there is on its way: it is
    // drawn all the same, and the cave with it. So for one that digs a second
    // opening while the first is drawn.
    public static string Arrivals() {
      int cases = 0;
      foreach ((int slowest, int cave) in new[] { (2, 300), (40, 60) })
        foreach (double off in new[] { 1500.0, 2500, 40000 }) foreach (int after in new[] { 1, 380 }) foreach ((double east, double reach) in new[] { (30.0, 30.0), (180.0, 40.0), (-60.0, 150.0) }) {
          var ground = new Ground(slowest, Direction(0, 0), Dug) { CaveTakes = cave };
          void Frame(Vec3 eye) { ground.Tick++; ground.Frame(eye); ground.Judge(); }
          void Run(int frames, Vec3 eye) { for (int i = 0; i < frames; i++) Frame(eye); }
          string what = off + " m off, there " + after + " frames after, a change " + east + " m along, " + reach + " m wide";
          for (int i = 0; i < Enough(ground) && !(i > 0 && ground.Tree.Settled); i++) Frame(Above(off, 0, 60));
          Check(ground.Tree.Opened == off < 2000, what + ": the cave at first");
          ground.Set(new[] { Make(east, 0, reach, ground.Tick + 400) });
          Run(after, Above(off, 0, 60));
          Run(400 - after, Above(20, 0, 60));
          for (int i = 0; i < Enough(ground) && !(ground.Current && ground.Tree.Opened); i++) Frame(Above(20, 0, 60));
          Check(ground.Current, what + ": not drawn, " + ground.Changes.Waiting + " waiting and " + ground.Changes.Missing + " meshes missing");
          Check(ground.Tree.Opened, what + ": the cave is a pit");
          cases++;
        }
      return Say(cases + " arrivals");
    }

    // Changes, undone ones, loads and a camera that jumps about, at a cave.
    public static string Jumps() {
      int frames = 0, opened = 0;
      for (int seed = 0; seed < 24; seed++) {
        var random = new Random(seed);
        var ground = new Ground(new[] { 0, 4, 20 }[seed % 3], Direction(0, 0), Dug) { CaveTakes = new[] { 10, 60, 200 }[seed / 3 % 3] };
        Vec3 eye = Above(20, 0, 60);
        for (int i = 0; i < 900 + Enough(ground) && !(i > 900 && ground.Current && ground.Tree.Opened); i++) {
          if (i < 900) {
            if (random.Next(80) == 0) eye = random.Next(5) switch {
              0 => Above(0, 0, -50), 1 => Above(20, 0, 60), 2 => Above(2500, 0, 60), 3 => Above(40000, 0, 200), _ => Above(1500 * random.NextDouble(), 900 * random.NextDouble(), 700 * random.NextDouble()) };
            if (random.Next(50) == 0) {
              List<Disc> list = ground.List.ToList();
              switch (random.Next(6)) {
                case 0: list.Clear(); break;
                case 1: if (list.Count > 0) list.RemoveAt(random.Next(list.Count)); break;
                case 2: foreach (Disc e in list) if (e.Tick > ground.Tick) e.Tick = 0; break;
                default: list.Add(Make(500 * (random.NextDouble() - 0.5), 500 * (random.NextDouble() - 0.5), 10 * Math.Pow(15, random.NextDouble()), ground.Tick + (ulong)random.Next(400))); break;
              }
              ground.Set(list);
            }
          } else if (i == 900) {
            eye = seed % 2 == 0 ? Above(20, 0, 60) : Above(300, 200, 100);
            foreach (Disc e in ground.List) e.Tick = Math.Min(e.Tick, ground.Tick);
            ground.Set(ground.List.ToList());
          }
          ground.Tick++;
          ground.Frame(eye);
          ground.Judge();
          frames++;
          if (ground.Tree.Opened) opened++;
        }
        Check(ground.Current, "seed " + seed + ": not drawn, " + ground.Changes.Waiting + " waiting and " + ground.Changes.Missing + " meshes missing");
        Check(ground.Tree.Opened, "seed " + seed + ": the cave is a pit");
      }
      Check(opened > frames / 4, "the case tests little: " + opened + " of " + frames);
      return Say(frames + " frames, " + opened + " with the cave open");
    }

    static string Say(string found) {
      Console.WriteLine("     " + found);
      return null;
    }
  }
}
