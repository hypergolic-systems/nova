using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // nova_terrain's PatchKey (sphere.rs), as the C library takes it.
  [StructLayout(LayoutKind.Sequential)]
  public struct PatchKey : IEquatable<PatchKey> {
    public uint Face, Level, X, Y;
    public PatchKey(uint face, uint level, uint x, uint y) { Face = face; Level = level; X = x; Y = y; }
    public PatchKey Parent => new PatchKey(Face, Level - 1, X / 2, Y / 2);
    public bool Equals(PatchKey o) => Face == o.Face && Level == o.Level && X == o.X && Y == o.Y;
    public override bool Equals(object o) => o is PatchKey k && Equals(k);
    public override int GetHashCode() => (int)(((X * 73856093u) ^ (Y * 19349663u) ^ (Level * 83492791u)) * 6u + Face);
    public override string ToString() => Face + "/" + Level + "/" + X + "/" + Y;
  }

  // nova_terrain's cube-sphere (sphere.rs, FACES), y and z swapped: the
  // PQS's axes, +Y north.
  public static class Cube {
    public static readonly Vec3[] Centre = { new Vec3(1, 0, 0), new Vec3(-1, 0, 0), new Vec3(0, 1, 0), new Vec3(0, -1, 0), new Vec3(0, 0, 1), new Vec3(0, 0, -1) };
    public static readonly Vec3[] X = { new Vec3(0, 0, 1), new Vec3(0, 0, -1), new Vec3(1, 0, 0), new Vec3(-1, 0, 0), new Vec3(0, 1, 0), new Vec3(0, -1, 0) };
    public static readonly Vec3[] Y = { new Vec3(0, -1, 0), new Vec3(0, -1, 0), new Vec3(0, 0, -1), new Vec3(0, 0, -1), new Vec3(-1, 0, 0), new Vec3(-1, 0, 0) };

    // `u` and `v` from -1 to 1 across a face; a little beyond is on the next.
    public static Vec3 Direction(uint face, double u, double v) {
      Vec3 d = Centre[face] + X[face] * u + Y[face] * v;
      return d * (1.0 / d.Length);
    }

    public static Vec3 Direction(PatchKey k) {
      double n = 1u << (int)k.Level;
      return Direction(k.Face, (2.0 * k.X + 1.0) / n - 1.0, (2.0 * k.Y + 1.0) / n - 1.0);
    }

    public static uint FaceOf(Vec3 dir, out double u, out double v) {
      uint face = 0;
      double most = double.MinValue;
      for (uint f = 0; f < 6; f++) {
        double d = dir.Dot(Centre[f]);
        if (d > most) { most = d; face = f; }
      }
      u = dir.Dot(X[face]) / most;
      v = dir.Dot(Y[face]) / most;
      return face;
    }

    public static PatchKey Containing(Vec3 dir, uint level) {
      uint face = FaceOf(dir, out double u, out double v);
      uint n = 1u << (int)level;
      return new PatchKey(face, level, Cell(u, n), Cell(v, n));
    }
    static uint Cell(double u, uint n) => (uint)Math.Max(0.0, Math.Min(n - 1.0, Math.Floor((u + 1.0) / 2.0 * n)));

    // The patch of the same level over a side: 0 and 1 along x, up and
    // down, 2 and 3 along y.
    public static PatchKey Across(PatchKey k, int side) {
      uint n = 1u << (int)k.Level;
      switch (side) {
        case 0: if (k.X + 1 < n) return new PatchKey(k.Face, k.Level, k.X + 1, k.Y); break;
        case 1: if (k.X > 0) return new PatchKey(k.Face, k.Level, k.X - 1, k.Y); break;
        case 2: if (k.Y + 1 < n) return new PatchKey(k.Face, k.Level, k.X, k.Y + 1); break;
        default: if (k.Y > 0) return new PatchKey(k.Face, k.Level, k.X, k.Y - 1); break;
      }
      double half = 1.0 / n, over = half * 1.001;
      double u = (2.0 * k.X + 1.0) * half - 1.0, v = (2.0 * k.Y + 1.0) * half - 1.0;
      return Containing(Direction(k.Face, u + (side == 0 ? over : side == 1 ? -over : 0.0), v + (side == 2 ? over : side == 3 ? -over : 0.0)), k.Level);
    }
  }

  // What the library handed over for a patch: nothing, as it could not be
  // built; the ground without a triangle, as all of it is in a cave's opening;
  // or something to draw. Only the last may become a mesh of Unity's: one
  // with no indices is drawn from a buffer that is not there.
  public enum PatchMesh { Failed, Empty, Triangles }

  // A place of the tree, whether built or not.
  public class PatchNode {
    public PatchKey Key;
    public PatchNode Parent;
    public PatchNode[] Children;
    // Its middle at the radius until it is built, then on the ground, about
    // the planet's centre, m.
    public Vec3 Middle;
    public double Side;
    // The most the finest ground differs from the patch, m; once built.
    public double ErrorM;
    // That is said to be nothing, as deep water hides it all.
    public bool Deep;
    public bool Built, Failed, Asked;
    // How many meshes it has had: with another it is other ground.
    public int Meshes { get; private set; }
    // It has a mesh, its first or another. The one way it gets one.
    public void Take(Vec3 middle, double errorM, bool deep) {
      Middle = middle;
      ErrorM = errorM;
      Deep = deep;
      Built = true;
      Meshes++;
    }
    // The change to the ground it waits for, or null, and whether its mesh of
    // the changed ground is there (GroundChanges). Until then it is drawn as
    // it was, or, if it had no mesh before, not.
    public GroundChange Change;
    public bool Fresh;
    public float WantedAt = float.MinValue;
    // The share of its parent's shape it is drawn with, and how near it is to
    // giving way to its parent, 0 to 1: its relief is its parent's by then,
    // and its own shape is gone before.
    public float Morph, Leaving;
    // Drawn only until its children are there.
    public bool Passing;
    // The distance it is split within, m.
    internal double Reach;
    // And from the nearest craft's footprint, m.
    internal double Under;
    internal int ReachedIn = -2, HiddenIn = -2, SplitIn = -2, ForcedIn = -2, AskedIn = -2, BesideIn = -2;
    internal bool Beside;
  }

  // Which patches of a planet are drawn, from an eye: a quadtree, fine near
  // the eye and where the ground is rough. No Unity here: Nova.ViewerCases
  // checks it.
  //
  // - What is drawn covers all of the planet that is not beyond the horizon,
  //   once the six roots are built: a patch gives way only to four children
  //   that are built (or hidden).
  // - A patch is never more than two levels finer than one it shares a side
  //   with, also while patches are being built: skirts cover no more
  //   (nova-terrain-ffi's tests). A patch that would be waits, and what is
  //   too coarse beside it is split for its sake.
  // - The finest patches round a cave's opening have a hole, where coarser
  //   ones have a pit. Near the cave all of them are drawn, and the cave with
  //   them, or none is: in one frame it is a pit, in the next a cave.
  public sealed class PatchTree {
    // A patch is split when nearer than this many of its sides whatever its
    // ground is like,
    public const double SplitAt = 1.7;
    // and up to this many while what it leaves out, m, is more than this
    // share of the distance (at 60 degrees over 1080 lines about 11 pixels:
    // it is a bound, and the ground seldom near it).
    public const double RoughAt = 3.0, Rough = 0.012;
    // RoughAt for each of KSP's terrain details, low to high: the ground's
    // shape is lost with it, first far off.
    static readonly double[] RoughFor = { SplitAt, 2.3, RoughAt };
    public static double RoughOf(int detail) => RoughFor[Math.Max(0, Math.Min(RoughFor.Length - 1, detail))];
    // The first levels have sides that are not small beside the planet: their
    // middles are farther than their nearest ground.
    // A small body has fewer levels, and its ground is as rough: its last six
    // are split for that as a large one's are.
    public static uint CurvedOf(uint maxLevel) => maxLevel <= 7 ? 1 : Math.Min(7, maxLevel - 6);
    readonly uint curved;
    // Joined again a little farther off than it was split.
    const double JoinMore = 1.09;
    // From this share of its reach outward a patch's children take its shape.
    const double MorphFrom = 0.8;
    // Ground needs its own shape less far off than its own relief and
    // textures: beyond this share of the distance it appears at, a patch has
    // its parent's shape, and is drawn by a quarter of its cells
    // (PatchGrid.Coarse). It takes that shape over the last tenth of the way.
    public const double ShapedWithinShare = 0.6;
    const double ShapeFrom = 0.9;
    // A patch's reach is no more than this share of its parent's: it is then
    // drawn in its own shape before it is split, and the swap is unseen.
    public const double UnderParentAt = 0.6;
    // Under a craft the ground is to be the server's, which is the finest
    // patches in their own shape, however far off the camera is. That goes for
    // the patches its footprint is on and no others. As a craft comes near,
    // it is a level finer for every StandStep m: a patch comes to its own
    // shape on the way, and only then gives way to its children, which begin
    // in that shape. With the camera beyond StandFrom the craft counts as
    // farther off, StandLess m for each m more: by 3.4 km it no longer
    // counts. It is a few pixels there, and what is under it less.
    public const double StandStep = 5.0, StandFrom = 2000.0;
    const double StandLess = 0.05;
    // Ground that leaves out no more than this, m, need not be finer there.
    const double StandWithin = 0.01;
    // A cave is one, and not a pit, within this distance of its opening, m;
    // of a wide one within so many times its width: 2 degrees.
    public const double CaveAt = 2000.0, CaveAtWidths = 29.0;
    public static double CaveWithin(double openingM) => Math.Max(CaveAt, CaveAtWidths * openingM);
    // Its mesh, which takes seconds, is asked for from so many times farther.
    public const double CaveAhead = 4.0;
    // The textures repeat this often, m (Terrain.shader).
    public const double TexturePeriodM = 12500.0;

    public static double ReachOf(double side, uint level, uint curved, double errorM, double mostM, double roughAt) {
      double least = side * (SplitAt + (level < curved ? 0.5 : 0.0));
      if (level < curved) return least;
      return Math.Max(least, Math.Min(Math.Min(side * roughAt, errorM / Rough), mostM));
    }
    // The share of its parent's shape a patch has at a distance, m, whose own
    // children take over within `reach` m, and which took over from its
    // parent within `parents` m. It is in its own shape before it is split.
    public static float ShapeOf(double distance, double reach, double parents, double share) =>
      (float)Math.Max(0.0, Math.Min(1.0, (distance / Math.Max(reach * JoinMore / ShapeFrom, parents * share) - ShapeFrom) / (1.0 - ShapeFrom)));
    // Whether a patch in this share of its parent's shape is drawn by
    // PatchGrid.Coarse: only once there is nothing left of its own.
    public static bool Few(float morph) => morph >= 1f;
    public static float MorphOf(double distance, double reach) => (float)Math.Max(0.0, Math.Min(1.0, (distance / reach - MorphFrom) / (1.0 - MorphFrom)));
    // Where a coordinate is on the repeating textures: in [0, period).
    public static float Wrap(double x) {
      float w = (float)(x - TexturePeriodM * Math.Floor(x / TexturePeriodM));
      return w >= (float)TexturePeriodM ? 0f : w;
    }

    public readonly double Radius, MaxRelief;
    public readonly uint MaxLevel;
    public readonly PatchNode[] Roots = new PatchNode[6];
    public static PatchMesh Handed(uint vertices, uint indices) => vertices == 0 ? PatchMesh.Failed : indices == 0 ? PatchMesh.Empty : PatchMesh.Triangles;

    // Those of them that its tests set.
    public double Finest = RoughAt, UnderParent = UnderParentAt, ShapedWithin = ShapedWithinShare;
    readonly Func<PatchNode> make;
    readonly Dictionary<PatchKey, PatchNode> all = new Dictionary<PatchKey, PatchNode>();

    // What craft stand on or are near: a circle on the ground, its middle
    // about the planet's centre, m, and how much farther than that the craft
    // still is. Set before a Select.
    public struct Footprint {
      public Vec3 Middle;
      public double Radius, Off;
    }
    public readonly List<Footprint> Standing = new List<Footprint>();
    readonly List<Footprint> stands = new List<Footprint>();

    // Told of each place added to the tree and taken out of it.
    public Action<PatchNode> Added, Removed;

    // The planet's cave, if it has one: no place of the tree, but built and
    // wanted as they are; where its opening is, about the planet's centre;
    // and whether the last Select has it drawn.
    public PatchNode Cave;
    public Vec3 Mouth;
    public double MouthM;
    public bool Opened;
    bool near;
    // Those above the opening's patches, which are split near the cave: of
    // the ground drawn, and of the changed ground that is being made ready.
    readonly HashSet<PatchKey> way = new HashSet<PatchKey>(), holed = new HashSet<PatchKey>(), nextHoled = new HashSet<PatchKey>();
    readonly List<PatchNode> mouths = new List<PatchNode>();

    // The finest patches that may have a hole, and those of the changed ground
    // that is to be drawn next (null: none is).
    public void SetOpenings(IEnumerable<PatchKey> openings, IEnumerable<PatchKey> next) {
      way.Clear(); holed.Clear(); nextHoled.Clear();
      void Way(IEnumerable<PatchKey> finest, HashSet<PatchKey> parents) {
        foreach (PatchKey k in finest) {
          parents.Add(k.Parent);
          for (PatchKey up = k; up.Level > 0; ) { up = up.Parent; way.Add(up); }
        }
      }
      Way(openings, holed);
      if (next != null) Way(next, nextHoled);
    }

    // Whether, once `change` is drawn, the cave and its opening can be too:
    // else a cave that is drawn would be a pit again for a while. One that is
    // not drawn has nothing to lose. It must not wait for a mesh nobody makes:
    // Select has them all made (Approach).
    internal bool OpeningReady(GroundChange change) {
      if (!near || !Opened) return true;
      foreach (PatchKey k in nextHoled) {
        if (!all.TryGetValue(k, out PatchNode n) || n.Children == null) return false;
        foreach (PatchNode c in n.Children) if (!c.Failed && !(c.Fresh || (c.Built && c.Change != change))) return false;
      }
      return true;
    }

    // What the last Select chose, and what it would rather have drawn, with
    // how urgent each is.
    public readonly List<PatchNode> Drawn = new List<PatchNode>();
    public readonly List<KeyValuePair<PatchNode, float>> Wanted = new List<KeyValuePair<PatchNode, float>>();
    // Nothing that can be seen is missing; nothing is coarser than it should
    // be.
    public bool Whole, Settled;
    // All the ground nearer than this to the point under the eye, radians at
    // the planet's centre, is in Drawn: what is beyond the horizon is not.
    public double Known;

    List<PatchNode> level = new List<PatchNode>(), next = new List<PatchNode>();
    Vec3 eye, forward;
    double horizon;
    int frame;
    float now;

    public PatchTree(double radius, double maxRelief, uint maxLevel, Func<PatchNode> make) {
      Radius = radius; MaxRelief = maxRelief; MaxLevel = maxLevel;
      curved = CurvedOf(maxLevel);
      this.make = make;
      for (uint f = 0; f < 6; f++) Roots[f] = Add(null, new PatchKey(f, 0, 0, 0));
    }

    PatchNode Add(PatchNode parent, PatchKey key) {
      PatchNode n = make();
      n.Key = key;
      n.Parent = parent;
      n.Middle = Cube.Direction(key) * Radius;
      n.Side = 2.0 / (1u << (int)key.Level) * Radius;
      n.WantedAt = now;
      all[key] = n;
      Added?.Invoke(n);
      return n;
    }

    // Forgets what is under a node.
    public void Cut(PatchNode n) {
      if (n.Children == null) return;
      foreach (PatchNode c in n.Children) { Cut(c); all.Remove(c.Key); Removed?.Invoke(c); }
      n.Children = null;
    }

    public void Select(Vec3 eye, Vec3 forward, float now) {
      this.eye = eye; this.forward = forward; this.now = now;
      frame++;
      Drawn.Clear();
      Wanted.Clear();
      Whole = Settled = true;
      Known = Math.PI;
      stands.Clear();
      foreach (Footprint f in Standing) {
        double off = f.Off + StandLess * Math.Max(0.0, (eye - f.Middle).Length - StandFrom);
        if (off < StandStep * MaxLevel) stands.Add(new Footprint { Middle = f.Middle, Radius = f.Radius, Off = off });
      }
      double d = eye.Length, lowest = Radius - MaxRelief, highest = Radius + MaxRelief;
      horizon = Math.Sqrt(Math.Max(0.0, d * d - lowest * lowest)) + Math.Sqrt(highest * highest - lowest * lowest);
      next.Clear();
      foreach (PatchNode n in Roots) {
        n.WantedAt = now;
        n.ReachedIn = frame;
        n.Under = Under(n);
        if (Hidden(n)) Leave(n);
        else if (n.Built) { n.Morph = n.Leaving = 0f; next.Add(n); }
        else { Whole = Settled = false; if (!n.Failed && !n.Fresh) Want(n, 1e9f); }
      }
      Opened = false;
      near = Cave != null && holed.Count > 0 && !Cave.Failed && (eye - Mouth).Length < CaveWithin(MouthM) * (near ? JoinMore : 1.0);
      if (near && !Cave.Built) {
        Settled = false;
        if (!Cave.Fresh) Want(Cave, 1e6f);
      } else if (Cave != null && !Cave.Built && !Cave.Fresh && !Cave.Failed && (eye - Mouth).Length < CaveWithin(MouthM) * CaveAhead) {
        // After all that is to be seen now: nothing waits for it.
        Want(Cave, 0f);
      }
      // Level by level, so that what is reached of the coarser ones is known.
      while (next.Count > 0) {
        List<PatchNode> t = level; level = next; next = t;
        next.Clear();
        mouths.Clear();
        foreach (PatchNode n in level) Visit(n);
        if (mouths.Count > 0) Open();
      }
      if (near) foreach (PatchKey k in nextHoled) Approach(k);
    }

    // Has the four finest patches under `k` made, and all above them, though
    // they are not to be drawn yet. Those new to the tree that a change
    // touches come only with it, so what is above them is not split and what
    // is drawn would never ask for them.
    void Approach(PatchKey k) {
      PatchNode n = Roots[k.Face];
      while (true) {
        Divide(n);
        foreach (PatchNode c in n.Children) {
          c.WantedAt = now;
          if (c.Built || c.Fresh || c.Failed) continue;
          Settled = false;
          if (c.AskedIn != frame) Want(c, Urgency(c));
        }
        if (n.Key.Level >= k.Level) return;
        int up = (int)(k.Level - n.Key.Level) - 1;
        n = n.Children[(k.X >> up & 1) + 2 * (k.Y >> up & 1)];
      }
    }

    // The patches the opening is in, all of them split or none.
    void Open() {
      bool all = near && Cave.Built && mouths.Count == holed.Count;
      if (near) foreach (PatchNode n in mouths) all &= Prepared(n) & Besides(n);
      foreach (PatchNode n in mouths) if (all) Split(n, (eye - n.Middle).Length); else Drawn.Add(n);
      Opened = all;
    }

    // Whether all of a patch is beyond the horizon.
    bool Hidden(PatchNode n) {
      double reach = n.Side * 0.75 + (n.Built ? 0.0 : MaxRelief) + (n.Key.Level < 8 ? 2000.0 : n.Side * 0.5);
      return (eye - n.Middle).Length - reach > horizon;
    }

    void Leave(PatchNode n) {
      n.HiddenIn = frame;
      double cosine = eye.Dot(n.Middle) / (eye.Length * n.Middle.Length);
      Known = Math.Min(Known, Math.Acos(Math.Max(-1.0, Math.Min(1.0, cosine))) - n.Side * 0.75 / Radius);
    }

    void Want(PatchNode n, float urgency) {
      n.AskedIn = frame;
      Wanted.Add(new KeyValuePair<PatchNode, float>(n, urgency));
    }

    // Whether `n` was wanted by the last Select.
    public bool IsWanted(PatchNode n) => n.AskedIn == frame;

    // A patch this near a footprint is split, m.
    double Within(PatchNode n) => StandStep * (MaxLevel - n.Key.Level);

    // How far a patch is from the nearest craft's footprint, m; 0 where one is
    // on it.
    double Under(PatchNode n) {
      double least = double.MaxValue, half = 1.0 / (1u << (int)n.Key.Level), x = (2.0 * n.Key.X + 1.0) * half - 1.0, y = (2.0 * n.Key.Y + 1.0) * half - 1.0;
      foreach (Footprint f in stands) {
        double from = f.Middle.Length, ahead = f.Middle.Dot(Cube.Centre[n.Key.Face]);
        // Such a face is far from it, and its plane does not show it.
        if (ahead < 0.3 * from) continue;
        double u = f.Middle.Dot(Cube.X[n.Key.Face]) / ahead, v = f.Middle.Dot(Cube.Y[n.Key.Face]) / ahead;
        // From it to the patch in u and v, whose axes lean on each other
        // toward a cube's corner.
        double du = Math.Max(x - half, Math.Min(x + half, u)) - u, dv = Math.Max(y - half, Math.Min(y + half, v)) - v;
        if (du != 0.0 || dv != 0.0) {
          double E = 1.0 + v * v, F = -u * v, G = 1.0 + u * u;
          double su = Math.Max(x - half - u, Math.Min(x + half - u, -F * dv / E)), sv = Math.Max(y - half - v, Math.Min(y + half - v, -F * du / G));
          double Square(double p, double q) => E * p * p + 2.0 * F * p * q + G * q * q;
          if (dv == 0.0 || (du != 0.0 && Square(du, sv) < Square(su, dv))) dv = sv; else du = su;
        }
        Vec3 nearest = Cube.Direction(n.Key.Face, u + du, v + dv);
        least = Math.Min(least, Math.Max(0.0, (nearest * from - f.Middle).Length - f.Radius) + f.Off);
      }
      return least;
    }

    double ReachOf(PatchNode n, PatchNode parent) => ReachOf(n.Side, n.Key.Level, curved, n.ErrorM, parent != null ? parent.Reach * UnderParent : double.MaxValue, Finest);

    void Visit(PatchNode n) {
      double d = (eye - n.Middle).Length;
      n.WantedAt = now;
      n.Reach = ReachOf(n, n.Parent);
      n.Passing = false;
      if (n.Key.Level + 1 == MaxLevel && holed.Contains(n.Key)) { mouths.Add(n); return; }
      bool split = n.Key.Level < MaxLevel
        && (n.Key.Level < 2 || (near && way.Contains(n.Key)) || n.ForcedIn >= frame - 1 || (n.Under < Within(n) && n.ErrorM > StandWithin) || d < n.Reach * (n.SplitIn >= frame - 1 ? JoinMore : 1.0));
      n.Passing = split && !Prepared(n) | !Besides(n);
      if (!split || n.Passing) Drawn.Add(n);
      else Split(n, d);
    }

    void Split(PatchNode n, double d) {
      n.SplitIn = frame;
      // The first levels' middles are farther than their nearest ground.
      float morph = n.Key.Level < curved ? MorphOf(d / n.Side - 0.5, SplitAt) : MorphOf(d, n.Reach);
      foreach (PatchNode c in n.Children) {
        c.ReachedIn = frame;
        if (c.HiddenIn == frame) { Leave(c); continue; }
        c.Morph = c.Leaving = morph;
        if (n.Key.Level >= curved && morph < 1f) {
          double own = c.Key.Level < MaxLevel ? ReachOf(c, n) : 0.0;
          c.Morph = Math.Max(morph, ShapeOf((eye - c.Middle).Length, own, n.Reach, ShapedWithin));
        }
        // What a craft is on is on its parent too.
        c.Under = n.Under < Within(n) ? Under(c) : double.MaxValue;
        if (c.Under < Within(n)) {
          float share = (float)Math.Max(0.0, (c.Under - Within(c)) / StandStep);
          c.Morph = Math.Min(c.Morph, share);
          c.Leaving = Math.Min(c.Leaving, share);
        }
        next.Add(c);
      }
    }

    void Divide(PatchNode n) {
      if (n.Children != null) return;
      uint x = n.Key.X * 2, y = n.Key.Y * 2, l = n.Key.Level + 1, f = n.Key.Face;
      n.Children = new[] { Add(n, new PatchKey(f, l, x, y)), Add(n, new PatchKey(f, l, x + 1, y)), Add(n, new PatchKey(f, l, x, y + 1)), Add(n, new PatchKey(f, l, x + 1, y + 1)) };
    }

    // The largest on the screen first, those behind the camera last.
    public float Urgency(PatchNode n) {
      Vec3 v = n.Middle - eye;
      double away = v.Length;
      float p = (float)(n.Side / Math.Max(away, n.Side * 0.1));
      return forward.Dot(v) < 0.3 * away - n.Side ? p * 0.25f : p;
    }

    // Whether all four children can be drawn; those that cannot are wanted.
    bool Prepared(PatchNode n) {
      Divide(n);
      bool all = true;
      foreach (PatchNode c in n.Children) {
        c.WantedAt = now;
        if (Hidden(c)) { c.HiddenIn = frame; continue; }
        if (c.Built) continue;
        all = Settled = false;
        // Fresh: it comes with its change.
        if (!c.Failed && !c.Fresh) Want(c, Urgency(c));
      }
      return all;
    }

    // Whether the ground over every side of `n` is at most a level coarser
    // than `n`, so that its children can be drawn. The patches of `n`'s
    // parent's size are what is asked for: two of its sides are the parent's
    // own, the others look over the parent's.
    bool Besides(PatchNode n) {
      PatchNode p = n.Parent;
      if (p == null) return true;
      if (p.BesideIn == frame) return p.Beside;
      p.BesideIn = frame;
      p.Beside = true;
      for (int side = 0; side < 4; side++) {
        PatchKey k = Cube.Across(p.Key, side);
        // Kept split also when it is: else it would join again next frame.
        PatchNode at = null;
        for (PatchKey up = k; ; up = up.Parent) {
          if (all.TryGetValue(up, out PatchNode o) && o.ReachedIn == frame) { at = o; break; }
          if (up.Level == 0) break;
        }
        if (at == null || at.HiddenIn == frame) continue;
        if (at.Key.Level == k.Level) { if (at.Parent != null) at.Parent.ForcedIn = frame; continue; }
        at.ForcedIn = frame;
        p.Beside = Settled = false;
      }
      return p.Beside;
    }

    // The patch drawn in a direction, or null.
    public PatchNode DrawnAt(Vec3 dir) {
      PatchNode n = Roots[Cube.FaceOf(dir, out double u, out double v)];
      while (n != null && n.ReachedIn == frame && n.HiddenIn != frame) {
        if (n.SplitIn != frame) return n.Built ? n : null;
        double cells = 2u << (int)n.Key.Level;
        int x = (int)Math.Floor((u + 1.0) / 2.0 * cells) - 2 * (int)n.Key.X, y = (int)Math.Floor((v + 1.0) / 2.0 * cells) - 2 * (int)n.Key.Y;
        n = n.Children[Math.Max(0, Math.Min(1, x)) + 2 * Math.Max(0, Math.Min(1, y))];
      }
      return null;
    }

    // The most levels a drawn patch is finer than one over its side.
    public int Steps() {
      int most = 0;
      foreach (PatchNode n in Drawn)
        for (int side = 0; side < 4; side++) {
          double half = 1.0 / (1u << (int)n.Key.Level), over = half * 1.001;
          double u = (2.0 * n.Key.X + 1.0) * half - 1.0, v = (2.0 * n.Key.Y + 1.0) * half - 1.0;
          PatchNode o = DrawnAt(Cube.Direction(n.Key.Face, u + (side == 0 ? over : side == 1 ? -over : 0.0), v + (side == 2 ? over : side == 3 ? -over : 0.0)));
          if (o != null) most = Math.Max(most, (int)n.Key.Level - (int)o.Key.Level);
        }
      return most;
    }
  }
}
