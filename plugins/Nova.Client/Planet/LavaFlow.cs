using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // Lava as the library gives it, and the line of it drawn from far away.
  // Plain .NET, no Unity: Nova.ViewerCases checks it.

  // nova_terrain_ffi::NtLavaVertex.
  [StructLayout(LayoutKind.Sequential)]
  public struct NtLavaVertex {
    public float FlowX, FlowY, FlowZ, SpeedMS, AlongM, TravelS, AcrossM, EdgeM, Share, Crust, ParentsEdgeM, ParentsShare;
  }

  // nova_terrain_ffi::LavaView.
  [StructLayout(LayoutKind.Sequential)]
  public struct LavaView {
    public IntPtr Vertices, Indices;
    public uint VertexCount, IndexCount;
  }

  // nova_terrain_ffi::NtLavaNode; its direction has +Z north.
  [StructLayout(LayoutKind.Sequential)]
  public struct NtLavaNode {
    public double DirectionX, DirectionY, DirectionZ, LevelM;
    public float HalfWidthM, SpeedMS, Crust, AlongM, TravelS;
    public uint Stream, EntersSea, Marks;

    // About the planet's centre in the PQS's axes, m.
    public Vec3 Place(double radius) => new Vec3(DirectionX, DirectionZ, DirectionY) * (radius + LevelM);
  }

  // The streams of a planet as ribbons: two points at each node, one either
  // side of it, which LavaRibbon.shader moves apart. About the lava lake's
  // middle, m.
  public sealed class LavaRibbon {
    // NtLavaNode.Marks: of the lake; where an edit has taken the lava away,
    // though its width is still what it was.
    public const uint IsLake = 1, IsGone = 2;

    [StructLayout(LayoutKind.Sequential)]
    public struct Point {
      public float X, Y, Z;
      // To the right of the flow, level, as long as 1.
      public float RightX, RightY, RightZ;
      // -1 left, 1 right; how far past the ribbon's end, m (a round end);
      // half its width, m; crust.
      public float Side, Beyond, HalfM, Crust;
      public float AlongM, SpeedMS, LevelM, InLake;
      // The way of the flow, down with it.
      public float WayX, WayY, WayZ;
    }

    public Vec3 Middle, Up;
    public readonly List<Point> Points = new List<Point>();
    public readonly List<ushort> Triangles = new List<ushort>();
    // Where each stream that ends in the sea meets its level, about the
    // middle, and half its width there, m.
    public readonly List<KeyValuePair<Vec3, float>> Mouths = new List<KeyValuePair<Vec3, float>>();
    // The farthest of it from the middle, m.
    public double ReachM;
    // The lake's radius, m.
    public float LakeM;

    // What the edits left of the lake is asked for in so many places each way
    // (nt_lava_lake), over a square so many of its radii each way about its
    // middle (LavaFar.cginc has both).
    public const int CutSide = 65;
    public const double CutOver = 1.1;
    // How much of the lake is left, 0 to 1, of how far each place is from
    // where it is gone, m: less than 0 there.
    public static float Left(float[] off) {
      int all = 0, there = 0;
      for (int k = 0; k < off.Length; k++) {
        double x = (2.0 * (k % CutSide) / (CutSide - 1) - 1.0) * CutOver, y = (2.0 * (k / CutSide) / (CutSide - 1) - 1.0) * CutOver;
        if (x * x + y * y > 1.0) continue;
        all++;
        if (off[k] > 0f) there++;
      }
      return (float)there / all;
    }

    // Null if there is no lake for it to flow from.
    public static LavaRibbon Of(NtLavaNode[] nodes, double radius) {
      var r = new LavaRibbon();
      Vec3 sum = new Vec3(0, 0, 0);
      int n = 0;
      foreach (NtLavaNode o in nodes) if ((o.Marks & IsLake) != 0) { sum += o.Place(radius); n++; r.LakeM = Math.Max(r.LakeM, o.HalfWidthM); }
      if (n == 0) return null;
      r.Middle = sum * (1.0 / n);
      r.Up = r.Middle * (1.0 / r.Middle.Length);
      for (int from = 0, to; from < nodes.Length; from = to) {
        for (to = from; to < nodes.Length && nodes[to].Stream == nodes[from].Stream; ) to++;
        r.Add(nodes, from, to, radius, (nodes[from].Marks & IsLake) != 0);
      }
      return r;
    }

    void Add(NtLavaNode[] nodes, int from, int to, double radius, bool lake) {
      var line = new List<NtLavaNode>();
      var at = new List<Vec3>();
      for (int i = from; i < to; i++) {
        NtLavaNode o = nodes[i];
        Vec3 p = o.Place(radius) - Middle;
        ReachM = Math.Max(ReachM, p.Length + 3.0 * o.HalfWidthM);
        // The lake is wider than an edit at its middle: its shader cuts it.
        if ((o.Marks & IsGone) != 0 && !lake) o.HalfWidthM = 0f;
        // It ends at the sea's level.
        if (o.LevelM < 0.0 && line.Count > 0) {
          NtLavaNode b = line[line.Count - 1];
          double t = b.LevelM / (b.LevelM - o.LevelM);
          Vec3 mouth = at[at.Count - 1] + (p - at[at.Count - 1]) * t;
          b.HalfWidthM += (float)t * (o.HalfWidthM - b.HalfWidthM);
          b.AlongM += (float)t * (o.AlongM - b.AlongM);
          b.LevelM = 0.0;
          if (b.HalfWidthM > 0f && o.HalfWidthM > 0f) Mouths.Add(new KeyValuePair<Vec3, float>(mouth, b.HalfWidthM));
          line.Add(b);
          at.Add(mouth);
          break;
        }
        line.Add(o);
        at.Add(p);
      }
      if (line.Count < 2) return;
      int last = line.Count - 1, first = Points.Count;
      for (int i = 0; i <= last; i++) {
        Vec3 way = at[Math.Min(i + 1, last)] - at[Math.Max(i - 1, 0)], up = Middle + at[i];
        up *= 1.0 / up.Length;
        // Down with the flow, not level: from an eye hardly higher than the
        // flow is steep, which way it goes on the screen hangs on that.
        way *= 1.0 / way.Length;
        Vec3 right = up.Cross(way);
        right *= 1.0 / right.Length;
        if (lake && i == 0) Two(at[0], way, right, -1f, line[0], true);
        Two(at[i], way, right, 0f, line[i], lake);
        if (lake && i == last) Two(at[i], way, right, 1f, line[i], true);
      }
      for (int k = first; k + 3 < Points.Count; k += 2)
        foreach (int i in new[] { k, k + 2, k + 1, k + 1, k + 2, k + 3 }) Triangles.Add((ushort)i);
    }

    // The lava of the streams nearest to a place about the middle, m: a point
    // on it within the stream's width, with what it is like there. False if
    // none is within `reach`. Makes no garbage.
    public bool Nearest(double x, double y, double z, double reach, out Point nearest) {
      nearest = default(Point);
      double least = reach * reach;
      for (int k = 0; k < Triangles.Count; k += 6) {
        Point a = Points[Triangles[k]], b = Points[Triangles[k + 1]];
        if (a.InLake > 0f) continue;
        double wx = b.X - a.X, wy = b.Y - a.Y, wz = b.Z - a.Z, long2 = Math.Max(wx * wx + wy * wy + wz * wz, 1e-6);
        double t = Math.Max(0.0, Math.Min(1.0, ((x - a.X) * wx + (y - a.Y) * wy + (z - a.Z) * wz) / long2)), half = a.HalfM + t * (b.HalfM - a.HalfM);
        if (half <= 0.0) continue;
        double px = a.X + t * wx, py = a.Y + t * wy, pz = a.Z + t * wz;
        // Level toward the place, as far as the stream is wide.
        double dx = x - px, dy = y - py, dz = z - pz, high = dx * Up.X + dy * Up.Y + dz * Up.Z;
        dx -= high * Up.X; dy -= high * Up.Y; dz -= high * Up.Z;
        double part = Math.Min(1.0, half / Math.Max(Math.Sqrt(dx * dx + dy * dy + dz * dz), 1e-6));
        px += part * dx; py += part * dy; pz += part * dz;
        double d = (x - px) * (x - px) + (y - py) * (y - py) + (z - pz) * (z - pz);
        if (d >= least) continue;
        least = d;
        nearest = a;
        nearest.X = (float)px; nearest.Y = (float)py; nearest.Z = (float)pz;
        nearest.HalfM = (float)half;
        nearest.Crust = (float)(a.Crust + t * (b.Crust - a.Crust));
      }
      return least < reach * reach;
    }

    void Two(Vec3 at, Vec3 way, Vec3 right, float beyond, NtLavaNode o, bool lake) {
      for (int side = -1; side <= 1; side += 2)
        Points.Add(new Point {
          X = (float)at.X, Y = (float)at.Y, Z = (float)at.Z, RightX = (float)right.X, RightY = (float)right.Y, RightZ = (float)right.Z,
          Side = side, Beyond = beyond, HalfM = o.HalfWidthM, Crust = o.Crust, AlongM = o.AlongM, SpeedMS = o.SpeedMS, LevelM = (float)o.LevelM, InLake = lake ? 1f : 0f,
          WayX = (float)way.X, WayY = (float)way.Y, WayZ = (float)way.Z,
        });
    }
  }

  // The lava's motion. It goes by a SeaClock: a pause stops it, and time warp
  // hurries it only a little. What the shaders are given stays small however
  // long a game lasts, and repeats without a jump.
  public static class LavaTime {
    // The pattern is carried so long before it is taken up anew (another
    // half a period on covers for it), s; and after so many it is the first
    // again.
    public const double PeriodS = 5.0, Periods = 128.0;
    // The lake turns as a whole, a turn in this, s: 0.4 m/s at its rim.
    public const double LakeTurnS = 5200.0;
    // A plume's puffs rise for so long, s.
    public const double PuffS = 24.0;

    static double Turns(double seconds, double period, double of) {
      double t = seconds / period;
      return t - of * Math.Floor(t / of);
    }
    // Periods gone by, from 0 to Periods.
    public static double Flow(double seconds) => Turns(seconds, PeriodS, Periods);
    // Radians.
    public static double Lake(double seconds) => 2.0 * Math.PI * Turns(seconds, LakeTurnS, 1.0);
    // Puffs' lives gone by, from 0 to Periods.
    public static double Steam(double seconds) => Turns(seconds, PuffS, Periods);
  }
}
