using System;
using System.Collections.Generic;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // The craft's own shadow maps (plugins/Nova.Client/Planet/ShadowFit.cs).
  static class ShadowCases {
    static ShadowFit.Map Craft(Random random, double within) {
      double reach = 0.3 * Math.Pow(300, random.NextDouble());
      Func<double> one = () => within * (2 * random.NextDouble() - 1);
      return new ShadowFit.Map(new Vec3(one(), one(), one()), ShadowFit.Width(reach, 0), reach);
    }

    // Unless there are too many, each craft is whole in some map, and what the
    // shaders look at of that map takes in all of it.
    public static string Whole() {
      var random = new Random(3);
      var maps = new List<ShadowFit.Map>();
      for (int k = 0; k < 5000; k++) {
        var craft = new List<ShadowFit.Map>();
        for (int n = random.Next(12); n >= 0; n--) craft.Add(Craft(random, 5 * Math.Pow(500, random.NextDouble())));
        if (!ShadowFit.Maps(craft, 3, maps)) {
          if (craft.Count <= 3) return craft.Count + " craft are said to be too many";
          if (craft.TrueForAll(c => maps.Exists(m => m.Holds(c)))) return "craft are said to be too many that are in the maps there are";
          if (maps.Count != 3 || !maps[0].At.Equals(craft[0].At)) return "the first of too many craft have no maps";
          foreach (ShadowFit.Map m in maps) foreach (ShadowFit.Map c in craft)
            if (m.Holds(c) && !maps.Exists(o => o.Holds(c) && (o.At - c.At).Length + c.Reach <= o.Reach + 1e-6)) return "of too many craft one that is in a map is not whole there";
          continue;
        }
        if (maps.Count > 3) return "there are " + maps.Count + " maps";
        if (!maps[0].At.Equals(craft[0].At)) return "the first craft's map is not about it";
        foreach (ShadowFit.Map c in craft)
          if (!maps.Exists(m => m.Holds(c) && (m.At - c.At).Length + c.Reach <= m.Reach + 1e-6)) return "a craft of " + craft.Count + " is in no map whole";
        foreach (ShadowFit.Map m in maps) if (m.Reach > m.Width) return "a map is narrower than what it is of";
        for (int i = 1; i < maps.Count; i++) {
          ShadowFit.Map own = craft.Find(c => c.At.Equals(maps[i].At));
          for (int j = 0; j < i; j++) if (maps[j].Holds(own)) return "a craft has a map of its own and is whole in another";
        }
      }
      return null;
    }

    // What moves on a craft changes its map only when it must, and a map is
    // never much wider than its craft needs.
    public static string Steady() {
      double held = 0;
      int changes = 0;
      for (int k = 0; k <= 1000; k++) { // a panel that unfolds and folds, 8 m to 10
        double reach = 9 - Math.Cos(k * Math.PI / 50), w = ShadowFit.Width(reach, held);
        // Between two measurings a panel goes on by a few percent.
        if (w < reach * 1.05) return "a map has no room for what moves";
        if (w != held) changes++;
        held = w;
      }
      if (changes > 2) return "the map of a craft with a moving panel changed " + changes + " times";
      for (double reach = 90; reach > 0.1; reach *= 0.97) {
        held = ShadowFit.Width(reach, held);
        if (held > Math.Max(ShadowFit.Least, 1.05 * reach) * 1.7) return Program.F("a craft that reaches {0:F1} m has a map {1:F1} m wide", reach, held);
      }
      return null;
    }

    // A camera's sides, looking `ahead`: 60 degrees high, 16 by 9.
    static ShadowFit.Side[] Sides(Vec3 eye, Vec3 ahead, Vec3 up, double near, double end) {
      Vec3 right = Unit(up.Cross(ahead));
      up = ahead.Cross(right);
      double h = Math.Tan(Math.PI / 6), w = h * 16 / 9;
      Func<Vec3, Vec3, ShadowFit.Side> side = (into, at) => new ShadowFit.Side(Unit(into), -Unit(into).Dot(at));
      return new[] {
        side(right + ahead * w, eye), side(ahead * w - right, eye), side(up + ahead * h, eye), side(ahead * h - up, eye),
        side(ahead, eye + ahead * near), side(-ahead, eye + ahead * end) };
    }
    static Vec3 Unit(Vec3 v) => v * (1 / v.Length);

    // Whatever a camera sees that the shaders may darken by a map, the map is
    // drawn for: the shaders look at a map within its reach of its middle ray,
    // from its near end on.
    public static string Seen() {
      var random = new Random(11);
      Func<double> one = () => 2 * random.NextDouble() - 1;
      Func<Vec3> way = () => { Vec3 v; do v = new Vec3(one(), one(), one()); while (v.Length > 1 || v.Length < 0.1); return Unit(v); };
      for (int k = 0; k < 200000; k++) {
        Vec3 eye = way() * 3000, ahead = way(), along = way();
        double near = k % 2 == 0 ? 0.2 : 397, end = k % 2 == 0 ? 400 : 750000, far = 10000;
        ShadowFit.Side[] sides = Sides(eye, ahead, way(), near, end);
        // A place it sees.
        Vec3 place = eye + (ahead + way() * (0.7 * random.NextDouble())) * Math.Exp(random.NextDouble() * Math.Log(far));
        if ((place - eye).Length > far || !Array.TrueForAll(sides, s => s.In.Dot(place) + s.Distance >= 0)) continue;
        // A map that has it at its edge, or within, anywhere down its ray.
        double reach = 0.3 * Math.Pow(300, random.NextDouble()), width = ShadowFit.Width(reach, 0);
        Vec3 out_ = Unit(along.Cross(way())) * (reach * ShadowFit.Room * (1 - 1e-9) * (k % 3 == 0 ? random.NextDouble() : 1));
        double down = k % 5 == 0 ? -width : -width + Math.Pow(random.NextDouble(), 4) * 20000;
        var map = new ShadowFit.Map(place - out_ - along * down, width, reach);
        if (!ShadowFit.Seen(map, along, eye, far, sides)) return Program.F("a camera sees what is {0:F1} m down a map's ray and {1:F1} m of it, and the map is not drawn", down, out_.Length);
      }
      // A craft 30 m behind the camera, over level ground.
      Vec3 up = new Vec3(0, 1, 0), forward = new Vec3(0, 0, 1);
      ShadowFit.Side[] level = Sides(Vec3.Zero, forward, up, 0.2, 400);
      var behind = new ShadowFit.Map(forward * -30, ShadowFit.Width(4, 0), 4);
      if (ShadowFit.Seen(behind, -up, Vec3.Zero, 10000, level)) return "a map is drawn of a craft behind the camera, the Sun overhead";
      if (ShadowFit.Seen(behind, Unit(-up - forward), Vec3.Zero, 10000, level)) return "a map is drawn of a craft behind the camera, the Sun ahead";
      if (!ShadowFit.Seen(behind, Unit(forward * 4 - up), Vec3.Zero, 10000, level)) return "no map is drawn of a craft behind the camera, the Sun low behind it";
      return null;
    }
  }
}
