using System;
using System.Collections.Generic;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // Which shadow maps a set of craft get, and how large (CraftShadow.cs). No
  // Unity here: Nova.ViewerCases checks it.
  public static class ShadowFit {
    // A map: its middle, its half width, and how far from its middle what it
    // is of reaches, m.
    public struct Map {
      public Vec3 At;
      public double Width, Reach;
      public Map(Vec3 at, double width, double reach) { At = at; Width = width; Reach = reach; }
      public bool Holds(Map b) => (At - b.At).Length + b.Reach <= Width;
    }

    // A map's half width is one of these, each this much more than the last,
    // so that its texels keep their size while a panel turns or a leg folds.
    const double Step = 1.18920711500272; // 2^(1/4)
    // No finer than the shadow's edge is to be soft, m.
    public const double Least = 10.0;
    // Room for what moves before it is measured again.
    public const double Room = 1.05;

    // The half width for what reaches `radius`, m, where it was `held` (0: none
    // yet): held while it is enough and not far too much.
    public static double Width(double radius, double held) {
      double needed = Math.Max(Least, radius * Room);
      if (held >= needed && held < needed * Step * Step * Step) return held;
      double w = Least * Math.Pow(Step, Math.Ceiling(Math.Log(needed / Least) / Math.Log(Step) - 1e-9));
      return Math.Max(w, needed);
    }

    // The maps, at most `most`, that hold every craft whole, each of which has
    // one of its own in `craft`: the first has the first, and each after it
    // its own unless one there holds it already. False if they are too many: those
    // that came first then have theirs.
    // Where the camera is does not matter: no shadow changes because it moves.
    public static bool Maps(List<Map> craft, int most, List<Map> maps) {
      maps.Clear();
      bool all = true;
      foreach (Map c in craft) {
        int within = 0;
        while (within < maps.Count && !maps[within].Holds(c)) within++;
        if (within < maps.Count) {
          Map m = maps[within];
          maps[within] = new Map(m.At, m.Width, Math.Max(m.Reach, (m.At - c.At).Length + c.Reach));
        } else if (maps.Count < most) maps.Add(c);
        else all = false;
      }
      return all;
    }

    // One side of what a camera sees: the way in, unit, and how far in the
    // world's middle is, m.
    public struct Side {
      public Vec3 In;
      public double Distance;
      public Side(Vec3 into, double distance) { In = into; Distance = distance; }
    }

    // Whether a camera at `eye` may see anything a map darkens, the light
    // going `along`: all that is within the map's reach of its middle ray, from
    // the map's near end on (CraftShadow.cginc), and no farther than `far` from
    // the camera. False only if that is outside one of the sides whole.
    public static bool Seen(Map m, Vec3 along, Vec3 eye, double far, Side[] sides) {
      double reach = m.Reach * Room, length = m.Width + (m.At - eye).Length + far;
      Vec3 from = m.At - along * m.Width;
      foreach (Side s in sides) {
        double near = s.In.Dot(from) + s.Distance;
        if (near < -reach && near + length * s.In.Dot(along) < -reach) return false;
      }
      return true;
    }
  }
}
