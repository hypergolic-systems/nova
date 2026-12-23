using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using Nova.Client.Planet;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // Kerbin's lava (plugins/Nova.Client/Planet/LavaFlow.cs).
  static class LavaCases {
    const double R = 600000.0;

    // Every field of the library's structs is where the client reads it: the
    // Rust source against the C# structs, field by field.
    public static string Layouts() {
      string rust = File.ReadAllText("server/nova-terrain-ffi/src/lava.rs");
      foreach (var (name, type) in new[] { ("NtLavaVertex", typeof(NtLavaVertex)), ("LavaView", typeof(LavaView)), ("NtLavaNode", typeof(NtLavaNode)) }) {
        Match body = Regex.Match(rust, @"#\[repr\(C\)\]\s*(#\[[^\]]*\]\s*)*pub struct " + name + @" \{(.*?)\n\}", RegexOptions.Singleline);
        if (!body.Success) return name + " is not found in the library's source";
        var want = new List<(string name, int size)>();
        foreach (Match f in Regex.Matches(body.Groups[2].Value, @"^\s*pub (\w+): (.+),$", RegexOptions.Multiline)) {
          Match many = Regex.Match(f.Groups[2].Value, @"^\[(\w+); (\d)\]$");
          string one = many.Success ? many.Groups[1].Value : f.Groups[2].Value;
          int size = one.StartsWith("*") || one == "f64" ? 8 : one == "f32" || one == "u32" ? 4 : 0;
          if (size == 0) return name + "." + f.Groups[1].Value + " is of a type this case does not know";
          if (!many.Success) want.Add((f.Groups[1].Value, size));
          else for (int i = 0; i < int.Parse(many.Groups[2].Value); i++) want.Add((f.Groups[1].Value + "_" + "xyz"[i], size));
        }
        var have = type.GetFields().Select(f => (name: Regex.Replace(f.Name, "(?<=[a-z])([A-Z])", "_$1").ToLowerInvariant().Replace("_m_s", "_ms").TrimStart('_'), at: (int)Marshal.OffsetOf(type, f.Name))).ToArray();
        if (have.Length != want.Count) return name + " has " + have.Length + " fields here and " + want.Count + " in the library";
        int at = 0;
        for (int i = 0; i < have.Length; i++) {
          at = (at + want[i].size - 1) / want[i].size * want[i].size;
          string wanted = want[i].name.Replace("_m_s", "_ms").TrimStart('_');
          if (have[i].at != at || have[i].name != wanted) return name + "." + have[i].name + " is at " + have[i].at + "; the library has " + wanted + " at " + at;
          at += want[i].size;
        }
        if (Marshal.SizeOf(type) != (at + 7) / 8 * 8) return name + " is of another size";
      }
      return null;
    }

    // A lake at 700 m, a stream out of it into the sea, and one that joins
    // it again, some way from the axes.
    static NtLavaNode[] Made() {
      var up = new Vec3(0.9, 0.3, -0.3) * (1 / new Vec3(0.9, 0.3, -0.3).Length);
      var east = new Vec3(0, 1, 1) * Math.Sqrt(0.5);
      Vec3 north = up.Cross(east);
      north *= 1 / north.Length;
      east = north.Cross(up);
      NtLavaNode N(double e, double n, double level, float half, uint stream, float along) {
        Vec3 d = up * R + east * e + north * n;
        d *= 1 / d.Length;
        return new NtLavaNode { DirectionX = d.X, DirectionY = d.Z, DirectionZ = d.Y, LevelM = level, HalfWidthM = half, Stream = stream, AlongM = along, Marks = stream == 1 ? LavaRibbon.IsLake : 0, Crust = 0.4f, SpeedMS = 3 };
      }
      var all = new List<NtLavaNode>();
      for (int i = 0; i <= 50; i++) all.Add(N(300 + 60 * i, 200 * Math.Sin(i * 0.2), 700 - 14.3 * i, 20 + 5 * (float)Math.Sin(i), 0, 330 + 63 * i));
      all.Add(N(0, 0, 700, 330, 1, 330));
      all.Add(N(60, 0, 700, 330, 1, 331));
      for (int i = 0; i <= 8; i++) all.Add(N(900 + 60 * i, 150 + 80 * Math.Sin(i * 0.39), 555 - 14 * i, 9, 2, 990 + 63 * i));
      all[57] = Gone(all[57]);
      return all.ToArray();
    }

    static NtLavaNode Gone(NtLavaNode n) { n.Marks |= LavaRibbon.IsGone; return n; }

    // An edit takes lava away where it is, and moves nothing: least of all
    // what the skin is laid about.
    public static string Edited() {
      NtLavaNode[] nodes = Made();
      LavaRibbon was = LavaRibbon.Of(nodes, R);
      foreach (int[] gone in new[] { new[] { 51, 52 }, new[] { 51 }, new[] { 20 } }) {
        NtLavaNode[] cut = Made();
        foreach (int i in gone) cut[i] = Gone(cut[i]);
        LavaRibbon now = LavaRibbon.Of(cut, R);
        if (now.Middle.X != was.Middle.X || now.Middle.Y != was.Middle.Y || now.Middle.Z != was.Middle.Z || now.Up.X != was.Up.X || now.LakeM != was.LakeM || now.ReachM != was.ReachM) return "the lake is elsewhere after an edit";
        if (now.Points.Count != was.Points.Count) return "points come or go with an edit";
        for (int i = 0; i < now.Points.Count; i++) {
          LavaRibbon.Point a = was.Points[i], b = now.Points[i];
          if (a.InLake != b.InLake || a.X != b.X || a.AlongM != b.AlongM) return "a place is another's after an edit";
          var at = now.Middle + new Vec3(b.X, b.Y, b.Z);
          bool there = !gone.Any(g => (nodes[g].Place(R) - at).Length < 0.01);
          // The lake is as wide as it was, for its shader to cut (LavaRibbon.Cut).
          if (b.HalfM != (there || b.InLake > 0 ? a.HalfM : 0f)) return Program.F("half the width is {0} m where it was {1} and an edit {2}", b.HalfM, a.HalfM, there ? "is not" : "is");
        }
      }
      return null;
    }

    // The ribbon is each stream's own width, level across, to the right of
    // the flow on its right side, whole from node to node, and never under
    // the sea.
    public static string Ribbon() {
      NtLavaNode[] nodes = Made();
      LavaRibbon r = LavaRibbon.Of(nodes, R);
      if (LavaRibbon.Of(new NtLavaNode[0], R) != null) return "a ribbon of nothing";
      if ((r.Middle - (nodes[51].Place(R) + nodes[52].Place(R)) * 0.5).Length > 1e-6) return "its middle is not the lake's";
      for (int i = 0; i < r.Points.Count; i += 2) {
        LavaRibbon.Point a = r.Points[i], b = r.Points[i + 1];
        if (a.X != b.X || a.Y != b.Y || a.Z != b.Z || a.Side != -1 || b.Side != 1 || a.HalfM != b.HalfM) return "a node's two sides differ";
        Vec3 at = r.Middle + new Vec3(a.X, a.Y, a.Z), right = new Vec3(a.RightX, a.RightY, a.RightZ), way = new Vec3(a.WayX, a.WayY, a.WayZ);
        if (Math.Abs(right.Length - 1) > 1e-6 || Math.Abs(right.Dot(at)) / at.Length > 1e-6 || Math.Abs(right.Dot(way)) > 1e-6) return "a ribbon is not level across";
        // In the PQS's axes, which are left-handed.
        if (right.Dot(at.Cross(way)) < 0) return "right is left";
        if (a.LevelM < 0 || at.Length < R - 0.01) return "lava is drawn under the sea";
        // It is one of the nodes, or the mouth.
        if (a.LevelM > 0 && !nodes.Any(n => (n.Place(R) - at).Length < 0.01 && ((n.Marks & LavaRibbon.IsGone) != 0 ? 0 : n.HalfWidthM) == a.HalfM)) return "a place that is no node's";
      }
      for (int i = 0; i < r.Triangles.Count; i += 3) {
        LavaRibbon.Point a = r.Points[r.Triangles[i]], b = r.Points[r.Triangles[i + 1]];
        if (Math.Abs(a.X - b.X) + Math.Abs(a.Y - b.Y) + Math.Abs(a.Z - b.Z) > 330) return "a triangle joins two streams";
      }
      if (r.Mouths.Count != 1 || Math.Abs((r.Middle + r.Mouths[0].Key).Length - R) > 0.05) return "the mouth is not at the sea's level";
      // Every node of a stream that is above the sea has its place.
      foreach (NtLavaNode n in nodes) if (n.LevelM > 0 && !r.Points.Any(p => (r.Middle + new Vec3(p.X, p.Y, p.Z) - n.Place(R)).Length < 0.01)) return "a node is left out";
      return null;
    }

    // What lights a craft is the lava nearest to it: no node of a stream is
    // nearer, it is within the stream, and right under what is over a
    // stream.
    public static string Nearest() {
      LavaRibbon r = LavaRibbon.Of(Made(), R);
      int over = 0;
      for (int i = 0; i + 2 < r.Points.Count; i += 2) {
        LavaRibbon.Point p = r.Points[i];
        if (p.InLake > 0 || p.HalfM <= 0) continue;
        var up = r.Middle + new Vec3(p.X, p.Y, p.Z);
        up *= 1 / up.Length;
        foreach (double aside in new[] { -90.0, -0.8 * p.HalfM, 0, 0.8 * p.HalfM, 90 }) foreach (double high in new[] { 1.0, 40 }) {
          var at = new Vec3(p.X, p.Y, p.Z) + new Vec3(p.RightX, p.RightY, p.RightZ) * aside + up * high;
          if (!r.Nearest(at.X, at.Y, at.Z, 130, out LavaRibbon.Point n)) return "no lava " + aside + " m beside a stream";
          double off = (new Vec3(n.X, n.Y, n.Z) - at).Length;
          if (off > Math.Sqrt(Math.Pow(Math.Max(Math.Abs(aside) - p.HalfM, 0), 2) + high * high) + 0.05) return Program.F("lava is found {0:F1} m off a place {1:F1} m aside and {2} m over a stream {3:F1} m to its edge", off, aside, high, p.HalfM);
          if (Math.Abs(aside) < p.HalfM && ++over > 0 && off > high + 0.05) return "over a stream the nearest is not under it";
        }
      }
      if (over == 0) return "nothing was checked";
      return r.Nearest(-9000, 0, 0, 130, out _) ? "lava is found 9 km away" : null;
    }

    // What the shaders are given is small, stops in a pause, and goes on
    // smoothly past where it wraps.
    public static string Time() {
      string look = File.ReadAllText("tools/terrain-shaders/unity/Assets/Nova/LavaLook.cginc");
      foreach (var (name, value) in new[] { ("PERIOD_S", LavaTime.PeriodS), ("PERIODS", LavaTime.Periods) }) {
        Match m = Regex.Match(look, @"#define " + name + @" ([\d.]+)");
        if (!m.Success || double.Parse(m.Groups[1].Value, System.Globalization.CultureInfo.InvariantCulture) != value) return "the shaders' " + name + " is not the client's " + value;
      }
      foreach (var (name, f, of, rate) in new (string, Func<double, double>, double, double)[] {
        ("the flow", LavaTime.Flow, LavaTime.Periods, 1 / LavaTime.PeriodS), ("the lake", LavaTime.Lake, 2 * Math.PI, 2 * Math.PI / LavaTime.LakeTurnS), ("the steam", LavaTime.Steam, LavaTime.Periods, 1 / LavaTime.PuffS) })
        for (double t = 0; t < 1e11; t = t * 1.37 + 0.123) {
          double a = f(t), b = f(t + 0.02);
          if (!(a >= 0 && a <= of)) return name + "'s time is " + a;
          if (f(t) != a) return name + " moves in a pause";
          double step = (b - a) / of;
          step -= Math.Floor(step + 0.5);
          if (Math.Abs(step * of - 0.02 * rate) > 1e-4) return Program.F("after {0:G3} s a frame moves {1} by {2:G3}, not {3:G3}", t, name, step * of, 0.02 * rate);
        }
      return null;
    }
  }
}
