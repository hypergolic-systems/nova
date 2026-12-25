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
  }
}
