using System;
using System.Collections.Generic;
using Nova.Client.Viewer;
using Nova.Protocol.Realtime;

namespace Nova.ViewerCases {

  // A made-up server, network and client, frame by frame (architecture
  // §5.11, one drawn instant): vessel 5 is flown at 300 m/s under thrust,
  // vessel 7 flies beside it. The server ticks at 50 a second, each
  // snapshot and command taking `OneWay` seconds; the client draws a frame
  // every 1/60 s. Times are the client's wall.
  sealed class World {
    public const double Dt = PlayoutSettings.Dt, Frame = 1.0 / 60, Speed = 300, Thrust = 20;
    public const uint Flown = 5, Beside = 7;
    public readonly double OneWay;
    public readonly Playout Playout = new Playout();
    public readonly Prediction Prediction;
    public readonly SortedList<ulong, ControlSample> Sent = new SortedList<ulong, ControlSample>();
    public readonly List<uint> Ids = new List<uint> { Flown, Beside };
    public double Wall = 10;
    public ulong Tick = 1000;
    public bool ServerPaused, ClientPaused;
    // The response model says the flown vessel touches something; and its
    // next snapshot is marked cut.
    public bool Contact, Cut;
    double nextTick = 10;
    readonly Queue<Arrival> wire = new Queue<Arrival>();
    readonly List<KeyValuePair<double, Action>> commands = new List<KeyValuePair<double, Action>>();
    readonly Dictionary<uint, Drawn> before = new Dictionary<uint, Drawn>();
    // The worst seen since Watch: a step back in a vessel's drawn time, a
    // drawn time's rate against the wall, a pose off the path its last one
    // set (at the drawn times), and the flown vessel's time behind another's.
    public double WorstBack, WorstRate, WorstJump, WorstBehind;
    public int Drawn;

    public World(double oneWay) {
      OneWay = oneWay;
      Prediction = new Prediction(Playout, Sent, b => 0);
    }

    public static double At(double t) => Speed * t + 0.5 * Thrust * t * t;

    VesselMotion Motion(uint id, double t) => new VesselMotion {
      Vessel = id, StructureRevision = 1, Body = 1,
      Position = new Vec3d { X = At(t), Y = 700000, Z = id }, Velocity = new Vec3d { X = Speed + Thrust * t },
      Acceleration = new Vec3f { X = (float)Thrust }, Rotation = new Quatd { W = 1 }, AngularVelocity = new Vec3f(),
      Cut = id == Flown && Cut,
    };

    Snapshot Snap() {
      double t = (Tick - 1000) * Dt;
      var s = new Snapshot { Tick = Tick, ServerTime = Tick * Dt, Ut = 500 + t, Epoch = 1, WarpRate = 1 };
      foreach (uint id in new[] { Flown, Beside }) s.Vessels.Add(Motion(id, t));
      s.Response = new ResponseModel {
        Vessel = Flown, Mass = 1000, Inertia = new Vec3f { X = 100, Y = 100, Z = 100 }, InertiaAxes = new Quatf { W = 1 },
        CentreOfMass = new Vec3f(), Force = new Vec3f { X = (float)(1000 * Thrust) }, Torque = new Vec3f(),
        Controls = new ControlSample { Vessel = Flown }, Contact = Contact,
      };
      s.EchoClientTime = Wall - OneWay;
      s.EchoArrivedTick = Tick;
      Cut = false;
      return s;
    }

    // `act` done by the server when a command sent now reaches it.
    public void Command(Action act) => commands.Add(new KeyValuePair<double, Action>(Wall + OneWay, act));

    public void Pause() { ClientPaused = true; Command(() => ServerPaused = true); }

    // The client's unpause (Puppet.cs RestartClocks).
    public void Resume() {
      ClientPaused = false;
      Command(() => { ServerPaused = false; nextTick = Wall + Dt; });
      Playout.Restart();
      Prediction.Restart();
    }

    public void Watch() { WorstBack = WorstRate = WorstJump = WorstBehind = 0; Drawn = 0; }

    public void Step() {
      double end = Wall + Frame;
      while (Wall < end - 1e-12) {
        Wall = Math.Min(end, Wall + 0.0005);
        for (int i = 0; i < commands.Count; i++) if (commands[i].Key <= Wall) { Action act = commands[i].Value; commands.RemoveAt(i--); act(); }
        while (!ServerPaused && nextTick <= Wall) { Tick++; nextTick += Dt; wire.Enqueue(new Arrival(Snap(), Wall + OneWay)); }
      }
      var got = new List<Arrival>();
      while (wire.Count > 0 && wire.Peek().At <= Wall) got.Add(wire.Dequeue());
      if (ClientPaused) return;
      Dictionary<uint, Drawn> d = Playout.Frame(Wall, got, Ids, Prediction, Flown);
      foreach (KeyValuePair<uint, Drawn> kv in d) {
        if (before.TryGetValue(kv.Key, out Drawn b)) {
          double step = kv.Value.Ut - b.Ut;
          WorstBack = Math.Max(WorstBack, -step);
          WorstRate = Math.Max(WorstRate, step / Frame);
          WorstJump = Math.Max(WorstJump, (kv.Value.Pose.Position - (b.Pose.Position + b.Pose.Velocity * step)).Length);
        }
        before[kv.Key] = kv.Value;
        Drawn++;
      }
      if (d.TryGetValue(Flown, out Drawn f) && d.TryGetValue(Beside, out Drawn o)) WorstBehind = Math.Max(WorstBehind, o.Ut - f.Ut);
    }

    public void Run(double seconds) { for (int i = 0; i < (int)Math.Round(seconds / Frame); i++) Step(); }
  }

  static class ClockCases {
    static string F(string format, params object[] a) => Program.F(format, a);

    // Unpausing: the playout clock stood with the server's, however short
    // the pause, so nothing is drawn past where the stream is; everything
    // goes on from the instant it was drawn at, never back and never in a
    // leap, the prediction giving way (contact, at a cut) included. The
    // recording behind it: nova-stage, 2026-12-21, a pause of 0.2 s, the
    // other piece drawn 0.2 s ahead of the flown one and the flown one then
    // leaping 40 m to it.
    public static string Unpause() {
      string failure = null;
      foreach (double oneWay in new[] { 0.0005, 0.04 }) {
        foreach (double pause in new[] { 0.05, 0.1, 0.2, 0.24, 0.3, 2.0 }) {
          var w = new World(oneWay);
          w.Run(4);
          w.Watch();
          w.Pause();
          w.Run(pause);
          w.Resume();
          w.Run(0.15);
          w.Contact = w.Cut = true;
          w.Run(2);
          string at = F("{0} s of pause, {1} ms one way: ", pause, oneWay * 1e3);
          Console.WriteLine(F("     {0}back {1:E1} s, rate {2:F2}, jump {3:E1} m, flown behind {4:E1} s", at, w.WorstBack, w.WorstRate, w.WorstJump, w.WorstBehind));
          if (w.Drawn < 100) failure = failure ?? at + "hardly anything drawn";
          if (w.WorstBehind > 1e-6) failure = failure ?? at + F("the flown vessel drawn {0} s behind the one beside it", w.WorstBehind);
          if (w.WorstBack > 1e-9) failure = failure ?? at + F("drawn time went back {0} s", w.WorstBack);
          if (w.WorstRate > 1.55) failure = failure ?? at + F("drawn time leapt: {0} times the wall in a frame", w.WorstRate);
          if (w.WorstJump > 0.05) failure = failure ?? at + F("a pose {0} m off its path", w.WorstJump);
        }
      }
      return failure;
    }
  }
}
