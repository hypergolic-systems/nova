using System;
using System.Collections.Generic;
using Nova.Client.Viewer;

namespace Nova.ViewerCases {

  // Where the flight camera looks while its craft may be drawn in the ground
  // (plugins/Nova.Client/Viewer/GroundLook.cs), on made-up ground: a round
  // planet, with places as metres along its equator and above its radius. The
  // craft does not turn, and what stock does with the camera's place is
  // stock's own rule (FlightCamera.UpdateCameraTransform). Every case at 30,
  // 60 and 120 frames a second.
  static class LookCases {
    const double R = 600000.0;
    static readonly double[] Rates = { 30, 60, 120 };
    // From the camera, 20 m off, some 14 degrees: a craft farther than this
    // from where it looks is off the middle of the picture, m.
    const double OffCentre = 5.0;

    static Vec3 At(double along, double up) => new Vec3((R + up) * Math.Cos(along / R), (R + up) * Math.Sin(along / R), 0);
    static double Along(Vec3 p) => Math.Atan2(p.Y, p.X) * R;
    static double Up(Vec3 p) => p.Length - R;

    sealed class Ground : ICameraGround {
      public Func<double, double> Height = x => 0;
      public Func<double, double, bool> Cave = (x, y) => false;
      public int Asked;
      public double Surface(Vec3 at) { Asked++; return R + Height(Along(at)); }
      public bool InCave(Vec3 at) => Cave(Along(at), Up(at));
      public double OpenWay(Vec3 from, Vec3 to) {
        for (int i = 1; i <= 1000; i++) if (!InCave(from + (to - from) * (i / 1000.0))) return (i - 1) / 1000.0;
        return 1;
      }
    }

    // The craft at one moment, m.
    struct Craft {
      public uint Id;                // 0 when it is gone
      public double X, Y;            // its root as drawn
      public double Centre;          // its centre of mass over its root
      public double ServerX, ServerY;
      public bool Lost;              // the server has nothing of it
      public bool Skip;              // the camera is not drawn
    }

    sealed class Seen {
      public double T;
      public Craft Craft;
      public Vec3 Look, Centre;
      public bool Held, Stocks;
      public double Up, Off, Jump;   // over the ground; from the centre; more than the craft moved in the frame
    }

    static List<Seen> Fly(Ground ground, double rate, double seconds, Func<double, Craft> craft) {
      var rule = new GroundLook();
      var all = new List<Seen>();
      double dt = 1.0 / rate, own = craft(0).Centre;
      uint id = craft(0).Id;
      Vec3 look = Vec3.Zero;
      for (int i = 0; i < seconds * rate; i++) {
        Craft c = craft(i * dt);
        if (c.Skip) continue;
        if (c.Id != id && c.Id != 0) own = c.Centre;
        id = c.Id;
        Vec3 centre = At(c.X, c.Y + c.Centre);
        rule.Next(ground, new GroundLook.Frame {
          Number = i, Seconds = dt, Target = c.Id, Centre = centre, Stock = c.Id == 0 ? look : At(c.X, c.Y + own),
          Known = !c.Lost, Server = At(c.ServerX, c.ServerY + c.Centre),
        });
        own += (c.Centre - own) * 0.5 * dt;
        look = rule.Look;
        Seen last = all.Count > 0 ? all[all.Count - 1] : null;
        all.Add(new Seen {
          T = i * dt, Craft = c, Look = look, Centre = centre, Held = rule.Held, Stocks = rule.Stocks,
          Up = ground.InCave(look) ? 0 : Up(look) - ground.Height(Along(look)), Off = (look - centre).Length,
          Jump = last == null ? 0 : (look - last.Look).Length - (c.Id == 0 || last.Craft.Id == 0 ? 0 : (centre - last.Centre).Length),
        });
      }
      return all;
    }

    static string Each(Func<double, string> check) {
      foreach (double rate in Rates) {
        string wrong = check(rate);
        if (wrong != null) return rate + " frames a second: " + wrong;
      }
      return null;
    }

    static string OutOfTheGround(List<Seen> all) {
      foreach (Seen s in all) if (s.Up < -0.01) return Program.F("it looks {0:F2} m under the ground at {1:F2} s", -s.Up, s.T);
      return null;
    }

    // The place it looks at does not move from the first frame it is held in.
    static string Stands(List<Seen> all) {
      Seen first = all.Find(s => s.Held);
      if (first == null) return "it is never held";
      foreach (Seen s in all) if (s.T > first.T && (s.Look - first.Look).Length > 0.01) return Program.F("what it looks at moved {0:F1} m by {1:F2} s after the crash", (s.Look - first.Look).Length, s.T - first.T);
      return null;
    }

    static double TimeOff(List<Seen> all, double rate) => all.FindAll(s => s.Off > OffCentre).Count / rate;
    static double Largest(List<Seen> all, Func<Seen, double> of) { double m = 0; foreach (Seen s in all) m = Math.Max(m, of(s)); return m; }

    static Craft With(double x, double y, double centre, double sx, double sy) => new Craft { Id = 1, X = x, Y = y, Centre = centre, ServerX = sx, ServerY = sy };

    public static string Flight() => Each(rate => {
      foreach (Seen s in Fly(new Ground(), rate, 5, t => With(200 * t, 50 - 9 * t, 2, 190 * t, 50 - 9 * t)))
        if (!s.Stocks || s.Held) return Program.F("it does not look where stock does at {0:F2} s", s.T);
      return null;
    });

    // The owner's: 130 m/s along and 120 down, drawn 0.35 s past the ground.
    public static string Dive() => Each(rate => {
      var all = Fly(new Ground(), rate, 2.5, t => t > 1.35 ? new Craft() : With(130 * t, 120 * (1 - t), 0, 130 * Math.Min(t, 1), 120 * (1 - Math.Min(t, 1))));
      string wrong = OutOfTheGround(all) ?? Stands(all);
      double from = Math.Abs(Along(all[all.Count - 1].Look) - 130);
      return wrong ?? (from > 10 ? Program.F("it looks {0:F0} m from the crash", from) : null);
    });

    // The lower stage goes in the crash, and the root slides off standing on
    // what is left: where the whole craft's centre was in it is in the ground
    // from then on.
    public static string CentreMoves() => Each(rate => {
      var all = Fly(new Ground(), rate, 3, t =>
        t < 0.5 ? With(30 * t, 8 - 20 * t, 0, 30 * t, 8 - 20 * t)
        : t < 0.7 ? With(30 * t, -2 - 10 * (t - 0.5), 0, 30 * t, 0)
        : With(30 * t, -3, 3.4, 30 * t, -3));
      string wrong = OutOfTheGround(all);
      if (wrong != null) return wrong;
      if (!all.Exists(s => s.Held)) return "it was never held";
      foreach (Seen s in all) if (s.T > 1.1 && s.Off > OffCentre) return Program.F("the craft is {0:F0} m off at {1:F2} s, out of the ground for {2:F2} s", s.Off, s.T, s.T - 0.7);
      return null;
    });

    // As the flown root of `camera/nova`'s survivor: its centre from 1.4 m
    // under the ground to 1.4 over it.
    public static string Slide() => Each(rate => {
      var all = Fly(new Ground(), rate, 5, t => { double x = 80 * t - 8 * t * t; return With(x, 1.4 * Math.Sin(9 * t), 0, x - 10, 0.3); });
      string wrong = OutOfTheGround(all);
      double jump = Largest(all, s => s.Jump), off = TimeOff(all, rate);
      if (wrong != null) return wrong;
      if (jump > 0.5 || off > 0) return Program.F("it jumps {0:F1} m in a frame, and the craft is off the middle for {1:F2} s", jump, off);
      return all.Exists(s => s.Held) ? "it was held" : null;
    });

    // 4 m in, put back 12 m short of where it was drawn, and out of the ground
    // a moment later.
    public static string Bounce() => Each(rate => {
      var all = Fly(new Ground(), rate, 2, t =>
        t < 0.5 ? With(80 * t, 10 - 20 * t, 0, 80 * t - 8, 10 - 20 * t)
        : t < 0.9 ? With(80 * t, -4 * Math.Sin((t - 0.5) / 0.4 * Math.PI / 2), 0, 40, 0.3)
        : With(60 + 30 * (t - 0.9), t < 1 ? -2.5 : 0.3, 0, 60 + 30 * (t - 0.9), 0.3));
      string wrong = OutOfTheGround(all);
      if (wrong != null) return wrong;
      int back = all.FindIndex(s => s.Held);
      if (back < 0) return "it was never held";
      while (back < all.Count && all[back].Held) back++;
      if (back == all.Count) return "it stays held";
      // It was where the crash was: some of the way to go.
      double gap = (all[back - 1].Look - all[back].Centre).Length, share = 1 - Math.Pow(2, -1 / rate / GroundLook.HalfLife);
      double jump = Largest(all.GetRange(back, all.Count - back), s => s.Jump);
      if (gap < 1) return Program.F("the case is no case: {0:F1} m to go", gap);
      if (jump > share * gap + 0.3) return Program.F("it jumps {0:F1} m in a frame of {1:F1} m to go", jump, gap);
      double late = Largest(all.FindAll(s => s.T > all[back].T + 0.4), s => s.Off);
      return late > 1 ? Program.F("the craft is still {0:F1} m off 0.4 s later", late) : null;
    });

    public static string Ridge() => Each(rate => {
      // 60 m of it, 30 high.
      var ground = new Ground { Height = x => x > 200 && x < 260 ? 30 * Math.Sin((x - 200) / 60 * Math.PI) : 0 };
      // The server has the craft at the near side while it is drawn past the
      // far one; then it is gone.
      var all = Fly(ground, rate, 3, t => t > 2 ? new Craft() : With(200 * t, 6, 0, Math.Min(200 * t, 203), 6));
      string wrong = OutOfTheGround(all) ?? Stands(all);
      if (wrong != null) return wrong;
      // It went through after all (a tunnel, a gap): the server has it there.
      all = Fly(ground, rate, 3, t => With(200 * t, 6, 0, t < 1.5 ? Math.Min(200 * t, 203) : 200 * t, 6));
      Seen last = all[all.Count - 1];
      return !all.Exists(s => s.Held) ? "it is never held" : last.Held || last.Off > 1 ? Program.F("a craft that is past the ridge is {0:F0} m off", last.Off) : null;
    });

    // Air from 20 to 60 m under a plain.
    static readonly Ground Hollow = new Ground { Cave = (x, y) => y < -20 && y > -60 };

    public static string CaveRoof() => Each(rate => {
      var all = Fly(Hollow, rate, 1.5, t => t > 0.9 ? new Craft() : With(0, 150 - 300 * t, 0, 0, Math.Max(150 - 300 * t, 1)));
      return OutOfTheGround(all) ?? Stands(all);
    });

    public static string CaveFloor() => Each(rate => {
      var all = Fly(Hollow, rate, 3, t => With(20 * t, -59.5 + 1.2 * Math.Sin(9 * t), 0, 20 * t - 2, -59.5));
      double jump = Largest(all, s => s.Jump), off = TimeOff(all, rate);
      return OutOfTheGround(all) ?? (all.Exists(s => s.Held) ? "it was held" : jump > 0.5 || off > 0 ? Program.F("it jumps {0:F1} m in a frame, and the craft is off the middle for {1:F2} s", jump, off) : null);
    });

    public static string Switch() => Each(rate => {
      foreach (double at in new[] { 0.7, 0.95 }) { // held; easing
        var all = Fly(new Ground(), rate, 1.5, t =>
          t >= at ? new Craft { Id = 2, X = 90, Y = 3, ServerX = 90, ServerY = 3 }
          : t < 0.9 ? With(100 * t, 20 - 40 * t, 0, 50, 0) : With(50, 0.3, 0, 50, 0.3));
        foreach (Seen s in all) if (s.Craft.Id == 2 && (s.Off > 0.01 || s.Held)) return Program.F("the other craft is {0:F1} m off at {1:F2} s", s.Off, s.T);
        if (!all.Exists(s => s.Held)) return "it was never held";
      }
      return null;
    });

    public static string Gap() => Each(rate => {
      // The map is open for two seconds, the craft 2 km on: in the ground
      // there, or over it.
      foreach (double up in new[] { -30.0, 40.0 }) {
        var all = Fly(new Ground(), rate, 4, t => t < 1 ? With(0, 20, 0, 0, 20) : new Craft { Id = 1, Skip = t < 3, X = 2000, Y = up, ServerX = 1990, ServerY = 5 });
        Seen last = all.Find(s => s.T >= 3);
        string wrong = OutOfTheGround(all);
        if (wrong != null) return wrong;
        if (Math.Abs(Along(last.Look) - 2000) > OffCentre) return Program.F("it looks {0:F0} m from the craft", Math.Abs(Along(last.Look) - 2000));
        if (last.Held != up < 0) return "held: " + last.Held + " with the craft at " + up + " m";
      }
      return null;
    });

    // Held in the ground, then the craft where the save has it: no word of it
    // on the new timeline for a moment, then its place there.
    public static string Quickload() => Each(rate => {
      var all = Fly(new Ground(), rate, 2, t =>
        t < 0.8 ? With(100 * t, 20 - 40 * t, 0, 50, 0)
        : new Craft { Id = 1, X = 3000, Y = 2, ServerX = 3000, ServerY = 2, Lost = t < 0.9 });
      if (!all.Exists(s => s.Held)) return "it was never held";
      foreach (Seen s in all) {
        if (s.T >= 0.92 && s.Off > 0.01) return Program.F("the craft is {0:F0} m off {1:F2} s after the server had it there", s.Off, s.T - 0.9);
        if (s.T >= 0.8 && Math.Min(s.Off, Math.Abs(Along(s.Look) - 50)) > 10) return Program.F("it looks at a place between, at {0:F2} s", s.T);
      }
      return null;
    });

    // Drawn out of the ground's far side after the server ended it.
    public static string Unknown() => Each(rate => {
      var ground = new Ground { Height = x => x > 0 ? 30 : 0 };
      var all = Fly(ground, rate, 1.2, t => { Craft c = With(-100 + 200 * t, 10 + (t > 0.8 ? 30 : 0), 0, -1, 10); c.Lost = t > 0.7; return c; });
      return OutOfTheGround(all) ?? Stands(all);
    });

    // A look on stock's ground is a ray cast at it.
    public static string Cost() {
      const int Most = 20;
      var ground = new Ground { Height = x => x > 1000 && x < 1100 ? 30 : 0 };
      var rule = new GroundLook();
      int most = 0, held = 0;
      for (int i = 0; i < 300; i++) {
        Vec3 at = At(950 + 5 * i, 3);
        ground.Asked = 0;
        rule.Next(ground, new GroundLook.Frame { Number = i, Seconds = 1 / 60.0, Target = 1, Centre = at, Stock = at, Known = true, Server = At(998, 3) });
        most = Math.Max(most, ground.Asked);
        if (rule.Held) held++;
      }
      return held < 200 ? "it is held for " + held + " frames of 300" : most > Most ? most + " looks in one frame" : null;
    }
  }
}
