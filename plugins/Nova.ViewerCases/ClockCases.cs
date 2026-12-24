using System;
using System.Collections.Generic;
using Nova.Client.Viewer;
using Nova.Protocol.Realtime;

namespace Nova.ViewerCases {

  // A made-up server, network and client, frame by frame (architecture
  // §5.11): vessel 5 is flown at 300 m/s under thrust, vessel 7 flies
  // beside it, and a stage parts vessel 8 from vessel 5, 3 m behind its
  // root. The server ticks at 50 a second times the warp; messages and
  // snapshots take `OneWay` seconds, messages `TcpLate` more; the client
  // draws a frame every 1/60 s and does with a message what NovaClient
  // does. Times are the client's wall.
  sealed class World {
    public const double Dt = PlayoutSettings.Dt, Frame = 1.0 / 60, Thrust = 20, Behind = 3, Push = 0.6;
    public const uint Flown = 5, Beside = 7, Piece = 8;
    public readonly double OneWay;
    public double TcpLate;
    public readonly Playout Playout = new Playout();
    public readonly Prediction Prediction;
    public readonly SortedList<ulong, ControlSample> Sent = new SortedList<ulong, ControlSample>();
    public double Wall = 10;

    // ---- The server ----
    sealed class Body { public double X, V, A; public ulong Revision = 1; public bool Cut; }
    readonly SortedDictionary<uint, Body> bodies = new SortedDictionary<uint, Body> {
      { Flown, new Body { V = 300, A = Thrust } }, { Beside, new Body { V = 300, A = Thrust } },
    };
    public ulong Tick = 1000;
    double ut = 500;
    public uint Epoch = 1;
    public double Warp = 1;
    public bool ServerPaused, ClientPaused, Contact, Cut, Refuse, Mute, Dead;
    // Snapshots the network loses from the next split on.
    public int LoseAfterSplit;
    int losing;
    // How long the server stands at the next split, working out its pieces:
    // it answers when it is done, and its clock has not run.
    public double Stall;
    double busyUntil;
    // Pieces that press on each other after the split: a knock, m/s, in
    // every tick, each a cut of both motions.
    public double Knocks;
    // How much later than sent the client's packets are taken in, s: a
    // loaded machine's, which its lead then makes up for.
    public double InputLate;
    // After the split the air brakes the light flown piece harder than the
    // one behind it, until they touch, 0.1 m on: from then on they go as one.
    public bool Meets;
    // Of the flown piece and the one behind it: how far apart they are at
    // each UT since the split, and how far off that they were drawn at worst.
    readonly SortedList<double, double> apart = new SortedList<double, double>();
    public double WorstApart;
    double nextTick = 10;

    // ---- The wire ----
    readonly List<Arrival> wire = new List<Arrival>();
    readonly List<KeyValuePair<double, Action>> toServer = new List<KeyValuePair<double, Action>>();
    readonly List<KeyValuePair<double, Action>> toClient = new List<KeyValuePair<double, Action>>();

    // The client's process stands until this wall, since StandsFrom: its
    // receive thread stamps then what came meanwhile.
    double standsFrom, standsUntil, came;
    public void ClientStands(double seconds) { standsFrom = Wall; standsUntil = Wall + seconds; Step(seconds); }
    // How far what is drawn is behind the server's clock now.
    public double Lag => Tick * Dt - Playout.Tau;

    // How much later than OneWay the next snapshot is; none overtakes another.
    public Func<double> Late = () => 0;

    // ---- The client ----
    readonly SortedDictionary<uint, ulong> live = new SortedDictionary<uint, ulong> { { Flown, 1 }, { Beside, 1 } };
    public uint Active = Flown;
    readonly Dictionary<uint, Drawn> before = new Dictionary<uint, Drawn>();
    uint nextCommand = 1;
    double utBefore = double.NaN;
    ulong lastTag;

    // The worst seen since Watch: a step back in a vessel's or the scene's
    // drawn time; a drawn time's rate against the paced wall; a pose off the
    // path its last one set, at the drawn times, per 60th of a second in a
    // longer frame (what is eased away goes by the wall); the flown vessel's time
    // behind another's; the longest nothing moved; samples not sent.
    public double WorstBack, WorstRate, WorstJump, WorstBehind, Stood;
    public int Drawn, Untagged;
    double standing;
    // The first frame that placed both pieces.
    public bool Parted;
    public double PartedWrong, PartedUtApart;

    public World(double oneWay) {
      OneWay = oneWay;
      Prediction = new Prediction(Playout, Sent, b => 0);
    }

    Snapshot Snap() {
      var s = new Snapshot { Tick = Tick, ServerTime = Tick * Dt, Ut = ut, Epoch = Epoch, WarpRate = Warp };
      foreach (KeyValuePair<uint, Body> kv in bodies) {
        Body b = kv.Value;
        s.Vessels.Add(new VesselMotion {
          Vessel = kv.Key, StructureRevision = b.Revision, Body = 1,
          Position = new Vec3d { X = b.X, Y = 700000, Z = kv.Key == Beside ? 50 : 0 }, Velocity = new Vec3d { X = b.V },
          Acceleration = new Vec3f { X = b.Cut ? 0 : (float)b.A }, Rotation = new Quatd { W = 1 }, AngularVelocity = new Vec3f(), Cut = b.Cut || (Cut && kv.Key == Flown),
        });
        b.Cut = false;
      }
      Cut = false;
      if (Warp <= PlayoutSettings.MaxPhysicsWarp && bodies.TryGetValue(Active, out Body f))
        s.Response = new ResponseModel {
          Vessel = Active, Mass = 1000, Inertia = new Vec3f { X = 100, Y = 100, Z = 100 }, InertiaAxes = new Quatf { W = 1 },
          CentreOfMass = new Vec3f(), Force = new Vec3f { X = (float)(1000 * f.A) }, Torque = new Vec3f(),
          Controls = new ControlSample { Vessel = Active }, Contact = Contact,
        };
      s.EchoClientTime = Wall - OneWay - InputLate;
      s.EchoArrivedTick = Tick;
      return s;
    }

    void RunTick() {
      double step = Warp > PlayoutSettings.MaxPhysicsWarp ? Dt * Warp : Dt;
      Tick++;
      ut += step;
      foreach (Body b in bodies.Values) { b.X += b.V * step + 0.5 * b.A * step * step; b.V += b.A * step; }
      if (Knocks != 0 && bodies.TryGetValue(Piece, out Body piece)) {
        bodies[Flown].V -= Knocks; piece.V -= Knocks / 2;
        bodies[Flown].Cut = piece.Cut = true;
      }
      if (bodies.TryGetValue(Piece, out Body behind)) {
        Body f = bodies[Flown];
        if (apart.Count == 0) apart[ut - step] = Behind;
        if (Meets) { f.A = -140; behind.A = -50; }
        if (Meets && f.X - behind.X <= Behind - 0.1) {
          Contact = true;
          if (f.V != behind.V) f.Cut = behind.Cut = true;
          f.X = behind.X + Behind - 0.1;
          f.V = behind.V = (f.V + 3 * behind.V) / 4;
          f.A = behind.A = -72;
        }
        apart[ut] = f.X - behind.X;
      }
      Snapshot s = Snap();
      if (losing > 0) losing--;
      else if (!Dead) {
        came = Math.Max(Wall + OneWay + Late(), came);
        wire.Add(came > standsFrom && came < standsUntil ? new Arrival(s, standsUntil, standsFrom) : new Arrival(s, came));
      }
    }

    void Tell(Action act) { if (!Mute && !Dead) toClient.Add(new KeyValuePair<double, Action>(Math.Max(Wall, busyUntil) + OneWay + TcpLate, act)); }
    public void Command(Action act) => toServer.Add(new KeyValuePair<double, Action>(Wall + OneWay, act));

    // A joint breaks in flight: as a decoupler parts the vessel, but nobody
    // has pressed anything.
    public void Break() => Stage(true, false);

    // The player's stage: a decoupler, or an engine lit.
    public void Stage(bool decouple = true, bool pressed = true) {
      uint id = nextCommand++;
      if (pressed) Playout.Stage(id);
      Command(() => {
        if (Refuse) { Tell(() => Playout.Hold.Answered(id)); return; }
        Body f = bodies[Flown];
        if (decouple && !bodies.ContainsKey(Piece)) {
          ulong revision = f.Revision + 1;
          bodies[Piece] = new Body { X = f.X - Behind, V = f.V - Push / 2, A = -5, Revision = revision, Cut = true };
          f.V += Push / 2; f.A = 0; f.Revision = revision; f.Cut = true;
          losing = LoseAfterSplit;
          if (Stall > 0) busyUntil = Wall + Stall;
          Tell(() => {
            Playout.Hold.Restructured(Flown, revision);
            Playout.Hold.Restructured(Piece, revision);
            live[Flown] = live[Piece] = revision;
            Playout.Part(Flown, Piece);
          });
        } else if (!decouple) {
          f.A += 10;
        }
        Tell(() => Playout.Hold.Answered(id));
      });
    }

    // A quickload: another timeline, everything 1000 m back.
    public void Quickload() => Command(() => {
      Epoch++;
      ut = 500;
      bodies.Remove(Piece);
      apart.Clear();
      foreach (Body b in bodies.Values) { b.X = -1000; b.V = 300; b.A = Thrust; b.Revision = 1; }
      uint epoch = Epoch;
      Tell(() => {
        Playout.SetEpoch(epoch);
        live.Clear();
        live[Flown] = live[Beside] = 1;
        before.Clear();
        utBefore = double.NaN;
      });
    });

    public void Stand(double seconds) => busyUntil = Wall + seconds;

    public void SwitchTo(uint vessel) => Command(() => Tell(() => Active = vessel));

    public void Pause() { ClientPaused = true; Command(() => ServerPaused = true); }

    // The client's unpause (Puppet.cs RestartClocks).
    public void Resume() {
      ClientPaused = false;
      Command(() => { ServerPaused = false; nextTick = Wall + Dt; });
      Playout.Restart();
      Prediction.Restart();
    }

    public void Watch() {
      WorstBack = WorstRate = WorstJump = WorstBehind = Stood = standing = 0;
      Drawn = Untagged = 0;
      Parted = false;
    }

    // How far `b` is from where it can have come from `a` in `dt`: between
    // where a's velocity carries it and where its own does.
    static double OffPath(Pose a, Pose b, double dt) {
      Vec3 from = a.Position + a.Velocity * dt, reach = (b.Velocity - a.Velocity) * dt, off = b.Position - from;
      double square = reach.Dot(reach), part = square > 1e-18 ? Math.Max(0, Math.Min(1, off.Dot(reach) / square)) : 0;
      return (off - reach * part).Length;
    }

    static void Deliver(List<KeyValuePair<double, Action>> due, double wall) {
      while (due.Count > 0 && due[0].Key <= wall) { Action act = due[0].Value; due.RemoveAt(0); act(); }
    }

    // A frame of `frame` seconds.
    public void Step(double frame = Frame) {
      double end = Wall + frame;
      while (Wall < end - 1e-12) {
        Wall = Math.Min(end, Wall + 0.0005);
        if (Wall >= busyUntil) Deliver(toServer, Wall);
        double period = Warp <= PlayoutSettings.MaxPhysicsWarp ? Dt / Warp : Dt;
        if (Wall < busyUntil) { nextTick = busyUntil + period; continue; }
        while (!ServerPaused && nextTick <= Wall) { nextTick += period; RunTick(); }
      }
      Deliver(toClient, Wall);
      var got = new List<Arrival>();
      while (wire.Count > 0 && wire[0].At <= Wall) { got.Add(wire[0]); wire.RemoveAt(0); }
      if (ClientPaused) {
        foreach (Arrival a in got) Playout.Observe(a);
        return;
      }
      foreach (KeyValuePair<uint, ulong> kv in live) Playout.Structure[kv.Key] = kv.Value;
      Dictionary<uint, Drawn> d = Playout.Frame(Wall, got, new List<uint>(live.Keys), Prediction, Active);
      double pace = Math.Max(1, Math.Min(Warp, PlayoutSettings.MaxPhysicsWarp));
      if (!double.IsNaN(utBefore)) {
        WorstBack = Math.Max(WorstBack, utBefore - Playout.Ut);
        WorstRate = Math.Max(WorstRate, (Playout.Ut - utBefore) / frame / pace);
        standing = Playout.Ut == utBefore ? standing + frame : 0;
        Stood = Math.Max(Stood, standing);
      }
      utBefore = Playout.Ut;
      foreach (KeyValuePair<uint, Drawn> kv in d) {
        if (kv.Value.Revision != live[kv.Key]) continue;
        if (before.TryGetValue(kv.Key, out Drawn b)) {
          double step = kv.Value.Ut - b.Ut;
          WorstBack = Math.Max(WorstBack, -step);
          WorstRate = Math.Max(WorstRate, step / frame / pace);
          WorstJump = Math.Max(WorstJump, OffPath(b.Pose, kv.Value.Pose, step) / Math.Max(1, frame / Frame));
        }
        before[kv.Key] = kv.Value;
        Drawn++;
      }
      if (d.TryGetValue(Flown, out Drawn f) && d.TryGetValue(Beside, out Drawn o) && Active == Flown) WorstBehind = Math.Max(WorstBehind, o.Ut - f.Ut);
      if (d.TryGetValue(Piece, out Drawn q) && q.Revision == live[Piece] && f.Revision == live[Flown] && apart.Count > 1) {
        int i = 1;
        while (i < apart.Count - 1 && apart.Keys[i] < f.Ut) i++;
        double t = (f.Ut - apart.Keys[i - 1]) / (apart.Keys[i] - apart.Keys[i - 1]);
        double has = apart.Values[i - 1] + (apart.Values[i] - apart.Values[i - 1]) * Math.Min(1, Math.Max(0, t));
        double wrong = Math.Abs(f.Pose.Position.X - q.Pose.Position.X - has);
        WorstApart = Math.Max(WorstApart, wrong);
        if (!Parted) PartedWrong = wrong;
      }
      if (!Parted && d.TryGetValue(Piece, out Drawn p) && p.Revision == live[Piece] && f.Revision == live[Flown]) {
        Parted = true;
        PartedUtApart = Math.Abs(f.Ut - p.Ut);
      }
      ulong? tag = Realtime.Tag(Playout, Wall);
      if (tag == null || tag < lastTag) Untagged++;
      lastTag = tag ?? lastTag;
    }

    public void Run(double seconds) { for (int i = 0; i < (int)Math.Round(seconds / Frame); i++) Step(); }

    // What must hold through anything on one timeline.
    public string Smooth(double jump = 0.05) {
      if (Drawn < 60) return "hardly anything drawn";
      if (WorstBehind > 1e-6) return Program.F("the flown vessel drawn {0} s behind the one beside it", WorstBehind);
      if (WorstBack > 1e-9) return Program.F("drawn time went back {0} s", WorstBack);
      if (WorstRate > 1.6) return Program.F("drawn time leapt: {0} times the wall in a frame", WorstRate);
      if (WorstJump > jump) return Program.F("a pose {0} m off its path", WorstJump);
      return null;
    }

    public string Report() => Program.F("stood {0:F0} ms; back {1:E1} s, rate {2:F2}, off its path {3:E1} m", Stood * 1e3, WorstBack, WorstRate, WorstJump);
  }

  static class ClockCases {
    static string F(string format, params object[] a) => Program.F(format, a);

    // Unpausing: the playout clock stood with the server's, however short
    // the pause, so nothing is drawn past where the stream is; everything
    // goes on from the instant it was drawn at, never back and never in a
    // leap, the prediction giving way (contact, at a cut) included. The
    // recording behind it: flight/stage, 2026-12-21, a pause of 0.2 s, the
    // other piece drawn 0.2 s ahead of the flown one and the flown one then
    // leaping 40 m to it.
    public static string Unpause() {
      foreach (double oneWay in new[] { 0.0005, 0.04 }) {
        foreach (double pause in new[] { 0.05, 0.1, 0.2, 0.24, 0.3, 2.0 }) {
          var w = Flying(oneWay);
          w.Pause();
          w.Run(pause);
          w.Resume();
          w.Run(0.15);
          w.Contact = w.Cut = true;
          w.Run(2);
          string failure = w.Smooth();
          if (failure != null || pause == 0.2) Say(oneWay, w, null);
          if (failure != null) return F("{0} s of pause, {1} ms one way: ", pause, oneWay * 1e3) + failure;
        }
      }
      return null;
    }

    // Architecture §5.11, staging: from the press the drawing stands until
    // what the stage did has arrived: a round trip and a tick, and the frame
    // it is found in; next to nothing with the server on the same machine.
    // Both pieces go on from one instant and from where they were in the
    // whole, and stay at one instant, contact between them included.
    const double Tick = PlayoutSettings.Dt;

    static World Flying(double oneWay, double warp = 1) {
      var w = new World(oneWay) { Warp = warp };
      w.Run(4);
      w.Watch();
      return w;
    }

    static string Both(World w, double apart = 0.05) {
      if (!w.Parted) return "the pieces were never drawn";
      if (w.PartedUtApart > 1e-9) return F("the pieces begin {0} s apart", w.PartedUtApart);
      return w.PartedWrong < apart ? null : F("the pieces begin {0} m off how far apart they are", w.PartedWrong);
    }

    // Each of `cases` run at the server's own machine and at 80 ms.
    static string Each(Func<double, string> run) {
      foreach (double oneWay in new[] { 0.0005, 0.04 }) {
        string failure = run(oneWay);
        if (failure != null) return F("{0} ms one way: ", oneWay * 1e3) + failure;
      }
      return null;
    }

    static string Say(double oneWay, World w, string failure) {
      Console.WriteLine(F("     {0} ms one way: ", oneWay * 1e3) + w.Report());
      return failure;
    }

    public static string StageDecouple() => Each(oneWay => {
      // The press at every phase against the server's ticks.
      World worst = null;
      for (int phase = 0; phase < 12; phase++) {
        var w = new World(oneWay);
        w.Run(4 + phase * World.Frame);
        w.Watch();
        w.Stage();
        w.Run(0.3);
        w.Contact = phase % 2 == 1;
        w.Run(2);
        string failure = w.Smooth() ?? Both(w);
        if (failure == null && w.Playout.Hold.Holds != 1) failure = "not held once";
        if (failure == null && w.Playout.Hold.TimedOut != 0) failure = "the limit ended it";
        if (failure == null && w.Stood > 2 * oneWay + Tick + 2 * World.Frame) failure = F("stood {0} s", w.Stood);
        if (failure == null && w.Untagged != 0) failure = F("{0} frames with no input to send", w.Untagged);
        if (failure != null) return F("phase {0}: ", phase) + failure;
        if (worst == null || w.Stood > worst.Stood) worst = w;
      }
      return Say(oneWay, worst, null);
    });

    // A stage that only lights an engine ends on its answer, no snapshot
    // waited for; a refused one likewise.
    public static string StageEngine() => Each(oneWay => {
      foreach (bool refused in new[] { false, true }) {
        World w = Flying(oneWay);
        w.Refuse = refused;
        w.Stage(decouple: false);
        w.Run(2);
        string failure = w.Smooth();
        if (failure == null && w.Playout.Hold.Holding) failure = "still held";
        if (failure == null && w.Stood > 2 * oneWay + 2 * World.Frame) failure = F("stood {0} s", w.Stood);
        if (failure != null) return Say(oneWay, w, (refused ? "refused: " : "engine: ") + failure);
        if (refused) Say(oneWay, w, null);
      }
      return null;
    });

    // The two channels in any order, and snapshots lost: the snapshots of
    // the new structure first, or the answer first.
    public static string StageOrders() => Each(oneWay => {
      foreach (double late in new[] { 0, 0.1 }) {
        foreach (int lost in new[] { 0, 1, 4 }) {
          World w = Flying(oneWay);
          w.TcpLate = late;
          w.LoseAfterSplit = lost;
          w.Stage();
          w.Run(2);
          // With four lost, 80 ms of the split are unknown: the thrust it
          // ended (20 m/s²) is drawn on for them, 6 cm and more.
          string failure = w.Smooth(lost > 1 ? 0.15 : 0.05) ?? Both(w, lost > 1 ? 0.15 : 0.05);
          if (failure == null && w.Playout.Hold.TimedOut != 0) failure = "the limit ended it";
          if (failure != null) return Say(oneWay, w, F("{0} s late on the control channel, {1} snapshots lost: ", late, lost) + failure);
        }
      }
      return null;
    });

    // The stage left behind presses on the piece the air brakes: every tick
    // is a cut of both, which changes how fast they go, not where they are.
    // What the drawing has ahead of the stream wrong is eased away, over
    // several frames, not dropped on the first.
    public static string StageKnocks() => Each(oneWay => {
      World w = Flying(oneWay);
      w.Knocks = 2.8;
      w.Contact = true;
      w.Stage();
      w.Run(1);
      return Say(oneWay, w, w.Smooth(0.1) ?? (w.Parted ? null : "the pieces were never drawn"));
    });

    // The server stands while it works out the pieces (their aerodynamics),
    // a tenth of a second or, on a loaded machine, more than one: nothing
    // comes from it and its clock is that much behind when it goes on. The
    // drawing stands with it and goes on with it.
    public static string StageStall() => Each(oneWay => {
      foreach (double stall in new[] { 0.03, 0.1, 0.24, 0.6, 1.3 }) {
        World w = Flying(oneWay);
        w.Stall = stall;
        w.Stage();
        w.Run(4);
        string failure = w.Smooth() ?? Both(w);
        if (failure == null && w.Playout.Hold.TimedOut != 0) failure = "the limit ended it";
        if (failure == null && w.Stood > stall + 2 * oneWay + Tick + 3 * World.Frame) failure = F("stood {0} s", w.Stood);
        if (failure != null || stall == 0.6) Say(oneWay, w, null);
        if (failure != null) return F("the server stands {0} s: ", stall) + failure;
      }
      return null;
    });

    // No stage, and the server, or the machine, stands for a while: past
    // what can be extrapolated the drawing stands, and what comes then is
    // no reason to leap: the pose the old data had was for an earlier time.
    public static string Silence() => Each(oneWay => {
      foreach (double silence in new[] { 0.2, 0.45, 0.5, 0.55, 0.7, 1.2 }) {
        World w = Flying(oneWay);
        w.Stand(silence);
        w.Run(4);
        string failure = w.Smooth();
        if (failure != null) return Say(oneWay, w, F("{0} s of silence: ", silence) + failure);
      }
      return null;
    });

    // The client's process stands (a scene load, a garbage collection), the
    // server and the network do not: what is drawn afterwards is as far
    // behind the server as before. Snapshots the network brings as late do
    // put it behind, by as much.
    public static string ClientStood() => Each(oneWay => {
      foreach (double stood in new[] { 0.05, 0.15, 0.24, 0.3, 0.6, 1.1 }) {
        foreach (bool network in new[] { false, true }) {
          World w = Flying(oneWay);
          double before = w.Lag, worst = 0, delay = 0;
          w.Watch();
          for (int i = 0; i < 4; i++) {
            if (network) {
              double until = w.Wall + stood;
              w.Late = () => Math.Max(0, until - w.Wall - oneWay);
              w.Run(stood);
            } else {
              w.ClientStands(stood);
            }
            for (double end = w.Wall + 0.7; w.Wall < end;) { w.Step(); worst = Math.Max(worst, w.Lag); delay = Math.Max(delay, w.Playout.Delay); }
          }
          string failure = null;
          if (!network && worst > before + 0.03) failure = F("drawn {0:F3} s behind the server, {1:F3} s before", worst, before);
          if (network && delay < stood - oneWay - 0.03) failure = F("the delay is {0:F3} s", delay);
          if (failure != null) return Say(oneWay, w, F("{0} {1} s, four times: ", network ? "the network late by" : "the client stood", stood) + failure);
        }
      }
      return null;
    });

    // The receive thread's account of when what it reads can have arrived.
    public static string Watch() {
      // One look after another, the socket empty: a datagram found at once.
      var w = new ReceiveWatch(10);
      double t = 10;
      for (int i = 0; i < 5; i++) { w.Empty(); t += ReceiveWatch.Look; w.Runs(t); }
      if (w.Since(t) != t) return "nothing stood, and an arrival is not when it was read";
      // Late by the network: the thread was looking all the while.
      for (int i = 0; i < 50; i++) { w.Empty(); t += ReceiveWatch.Look; w.Runs(t); }
      if (w.Since(t) != t) return "a datagram that came after a silence is excused";
      // It stands 0.5 s, and finds several: any of them came since.
      double ran = t;
      w.Empty(); t += 0.5; w.Runs(t);
      for (int i = 0; i < 25; i++) {
        if (w.Since(t) != ran) return F("found {0} after it stood, a datagram came at {1}, not since {2}", i, w.Since(t), ran);
        t += 0.0001; w.Runs(t);
      }
      // Standing again before it has read them all: still since the first.
      t += 0.3; w.Runs(t);
      if (w.Since(t) != ran) return "standing twice, the first is forgotten";
      // The socket empty: what comes from here on is on time.
      w.Empty(); t += 0.004; w.Runs(t);
      return w.Since(t) == t ? null : "the socket was empty since it stood, and what came then is excused";
    }

    // A loaded machine: frames of any length up to 0.3 s, a server that
    // stands for up to a second, snapshots late and in bunches, staged in
    // flight or paused, the pieces knocking on each other in the air.
    public static string StageLoaded() => Each(oneWay => {
      World worst = null;
      for (int seed = 0; seed < 400; seed++) {
        var random = new Random(seed);
        var w = new World(oneWay);
        double frame() => random.NextDouble() < 0.06 ? 0.05 + 0.25 * random.NextDouble() : 0.006 + 0.006 * random.NextDouble();
        void run(double seconds) { for (double end = w.Wall + seconds; w.Wall < end;) w.Step(frame()); }
        w.Late = () => random.NextDouble() < 0.05 ? 0.15 * random.NextDouble() : 0.002 * random.NextDouble();
        w.Run(4);
        w.Watch();
        w.Stall = random.NextDouble() < 0.7 ? 0.05 + random.NextDouble() : 0;
        bool paused = seed % 2 == 0;
        if (paused) { w.Pause(); run(0.3 + random.NextDouble()); }
        w.Knocks = 2.8 * random.NextDouble();
        w.Contact = true;
        w.Stage();
        if (paused) { run(2 * random.NextDouble()); w.Resume(); }
        run(1);
        if (random.NextDouble() < 0.5) w.Stand(random.NextDouble());
        run(2);
        string failure = w.Smooth(Unforeseen);
        if (failure != null) return Say(oneWay, w, F("seed {0}: ", seed) + failure);
        if (worst == null || w.WorstJump > worst.WorstJump) worst = w;
      }
      return Say(oneWay, worst, null);
    });

    // The air parts the pieces and presses them together again within a few
    // ticks. However far ahead of the stream the picture stood when the
    // stage was pressed, they are drawn as far apart as they are, never one
    // through the other.
    public static string StageMeets() => Each(oneWay => {
      World worst = null;
      foreach (double late in new[] { 0, 0.05, 0.1, 0.2, 0.3 }) {
        for (int phase = 0; phase < 12; phase++) {
          var w = new World(oneWay) { InputLate = late, Meets = true };
          w.Run(4);
          for (int i = 0; i < phase; i++) w.Step(0.005);
          w.Watch();
          w.Stage();
          w.Run(2);
          // The picture stood past the split by the lead, and the flown
          // piece's 160 m/s² less was not foreseen: a sixth of what that
          // makes is eased away in a 60th of a second.
          double past = 2 * oneWay + late + 0.05;
          string failure = w.Smooth(0.05 + 0.175 * 0.5 * 160 * past * past);
          // Up to 40 ms past the stream, at 90 m/s² between them, is 0.07 m
          // nobody can know of, and what is eased away is the two's alike.
          if (failure == null && w.WorstApart > 0.15) failure = F("the pieces drawn {0:F2} m off how far apart they are", w.WorstApart);
          if (failure == null && w.Playout.Hold.TimedOut > 0) failure = "the hold ran out";
          if (failure == null && w.Stood > 2 * oneWay + late + 0.12) failure = F("stood {0:F3} s", w.Stood);
          if (failure != null) return Say(oneWay, w, F("samples {0} s late, phase {1}: ", late, phase) + failure);
          if (worst == null || w.WorstApart > worst.WorstApart) worst = w;
        }
      }
      Console.WriteLine(F("     at worst {0:F3} m off how far apart they are", worst.WorstApart));
      return Say(oneWay, worst, null);
    });

    // A joint breaks and the pieces press on each other: the prediction, a
    // lead ahead of the stream, gives way, comes back when they part for a
    // tick and gives way again. The flown vessel goes on forward from where
    // it was drawn, and only what could not be foreseen is eased away.
    public static string Break() => Each(oneWay => {
      World worst = null;
      for (int seed = 0; seed < 200; seed++) {
        var random = new Random(seed);
        var w = new World(oneWay);
        double frame() => random.NextDouble() < 0.03 ? 0.05 + 0.1 * random.NextDouble() : 0.006 + 0.006 * random.NextDouble();
        w.Late = () => random.NextDouble() < 0.05 ? 0.1 * random.NextDouble() : 0.002 * random.NextDouble();
        w.Run(4);
        w.Watch();
        w.Stall = seed % 2 == 0 ? 0.3 * random.NextDouble() : 0;
        w.Knocks = 1.5 * random.NextDouble();
        w.Break();
        for (double end = w.Wall + 2; w.Wall < end;) { w.Contact = random.NextDouble() < 0.9; w.Step(frame()); }
        string failure = w.Smooth(Unforeseen);
        if (failure != null) return Say(oneWay, w, F("seed {0}: ", seed) + failure);
        if (worst == null || w.WorstJump > worst.WorstJump) worst = w;
      }
      return Say(oneWay, worst, null);
    });

    // What a frame may ease away of a push that began while the stream was
    // silent, m per 60th of a second: 2.8 m/s a tick is 140 m/s², 0.3 s of
    // it unseen puts the piece 6 m off, and a 60th of a second eases a
    // sixth of that.
    const double Unforeseen = 1.0;

    // The same machine once the push is known: a cut in every snapshot, the
    // same each time. However far past the newest one it is drawn, there is
    // next to nothing to correct: a knock at a tick's end is not quite the
    // steady push it is drawn as (half a tick's worth: 0.56 m in 0.4 s at
    // 140 m/s², a sixth of it eased in a 60th of a second).
    public static string StagePushed() => Each(oneWay => {
      World worst = null;
      for (int seed = 0; seed < 100; seed++) {
        var random = new Random(seed);
        var w = new World(oneWay);
        w.Run(4);
        w.Knocks = 2.8 * random.NextDouble();
        w.Contact = true;
        w.Stage();
        w.Run(1.5);
        w.Watch();
        w.Late = () => random.NextDouble() < 0.05 ? 0.3 * random.NextDouble() : 0.002 * random.NextDouble();
        for (double end = w.Wall + 2; w.Wall < end;) w.Step(random.NextDouble() < 0.06 ? 0.05 + 0.25 * random.NextDouble() : World.Frame);
        string failure = w.Smooth(0.1);
        if (failure != null) return Say(oneWay, w, F("seed {0}: ", seed) + failure);
        if (worst == null || w.WorstJump > worst.WorstJump) worst = w;
      }
      return Say(oneWay, worst, null);
    });

    // Nothing comes back: the drawing goes on after the limit, on its path,
    // and the split, when it comes at last, is a split like any other.
    public static string StageLimit() => Each(oneWay => {
      World w = Flying(oneWay);
      w.TcpLate = 0.7;
      w.Stage();
      w.Run(0.65);
      if (w.Playout.Hold.Holding) return "still held past the limit";
      if (w.Playout.Hold.TimedOut != 1) return "the limit did not end it";
      if (w.Stood < StageHold.Limit - 2 * World.Frame || w.Stood > StageHold.Limit + 2 * World.Frame) return F("stood {0} s", w.Stood);
      w.Run(2);
      string failure = w.WorstBack > 1e-9 ? F("drawn time went back {0} s", w.WorstBack) : w.Parted ? null : "the pieces were never drawn";
      World mute = Flying(oneWay);
      mute.Mute = true;
      mute.Stage(decouple: false);
      mute.Run(3);
      failure = failure ?? mute.Smooth();
      // The connection gone, stream and all: the game is not stopped by it.
      World dead = Flying(oneWay);
      dead.Stage();
      dead.Step();
      dead.Dead = true;
      dead.Run(StageHold.Longest - 0.1);
      if (failure == null && !dead.Playout.Hold.Holding) failure = "let go while nothing was heard";
      dead.Run(0.2);
      if (failure == null && dead.Playout.Hold.Holding) failure = "held for good by a dead connection";
      dead.Run(1);
      if (failure == null && dead.WorstBack > 1e-9) failure = F("drawn time went back {0} s", dead.WorstBack);
      return Say(oneWay, w, failure);
    });

    // The key pressed again and again: one hold, waiting for every answer,
    // and never longer than the limit of the first press.
    public static string StageAgain() => Each(oneWay => {
      World w = Flying(oneWay);
      w.Stage();
      w.Step();
      w.Stage(decouple: false);
      w.Run(2);
      string failure = w.Smooth() ?? Both(w);
      if (failure == null && w.Stood > 2 * oneWay + Tick + 3 * World.Frame) failure = F("stood {0} s for two presses", w.Stood);
      if (failure != null) return Say(oneWay, w, failure);
      World held = Flying(oneWay);
      for (int i = 0; i < 90; i++) { held.Stage(decouple: false); held.Step(); }
      if (held.Stood > StageHold.Limit + 2 * World.Frame) return F("the key held down stopped the game for {0} s", held.Stood);
      return Say(oneWay, w, null);
    });

    // Staged while paused, unpaused after a while or at once; and paused
    // while a stage is under way.
    public static string StagePaused() => Each(oneWay => {
      foreach (double after in new[] { 0.02, 0.2, 1.0 }) {
        World w = Flying(oneWay);
        w.Pause();
        w.Run(0.2);
        w.Stage();
        w.Run(after);
        w.Resume();
        w.Run(2);
        string failure = w.Smooth() ?? Both(w);
        if (failure != null) return Say(oneWay, w, F("unpaused {0} s after the stage: ", after) + failure);
        World m = Flying(oneWay);
        m.Stage();
        m.Step();
        m.Pause();
        m.Run(after);
        m.Resume();
        m.Run(2);
        failure = m.Smooth() ?? Both(m);
        if (failure != null) return Say(oneWay, m, F("paused for {0} s in the hold: ", after) + failure);
      }
      return null;
    });

    // Physics warp: held and caught up as at real time. On rails nothing is
    // predicted, and nothing is held.
    public static string StageWarp() => Each(oneWay => {
      World w = Flying(oneWay, 4);
      w.Stage();
      w.Run(2);
      string failure = w.Smooth(0.2);
      if (failure == null && w.PartedUtApart > 1e-9) failure = "the pieces begin apart in time";
      if (failure == null && w.Playout.Hold.Holds != 1) failure = "not held";
      World r = Flying(oneWay, 50);
      r.Stage();
      r.Run(2);
      if (failure == null && (r.Playout.Hold.Holds != 0 || r.Stood > World.Frame)) failure = "held on rails";
      return Say(oneWay, w, failure);
    });

    // A quickload (or a revert) while held: the new timeline is drawn as
    // soon as it is there, whatever became of the stage's answer. Another
    // vessel flown while held: it is drawn on from where it was.
    public static string StageOvertaken() => Each(oneWay => {
      World w = Flying(oneWay);
      w.TcpLate = 0.2;
      w.Stage();
      w.Step();
      w.TcpLate = 0;
      w.Quickload();
      w.Run(2 * oneWay + 0.1);
      if (w.Playout.Hold.Holding) return "still held on the new timeline";
      if (w.Playout.Epoch != 2 || !(w.Playout.Ut >= 500 && w.Playout.Ut < 501)) return F("the new timeline drawn at {0}", w.Playout.Ut);
      World s = Flying(oneWay);
      s.Stage();
      s.Step();
      s.SwitchTo(World.Piece);
      s.Run(2);
      return Say(oneWay, s, s.Smooth() ?? Both(s));
    });
  }
}
