using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using Nova.Client.Viewer;
using Nova.Protocol.Realtime;

namespace Nova.ViewerCases {

  // `dotnet run --project plugins/Nova.ViewerCases -- <stream.bin>`: the
  // client's playout and real-time channel (plugins/Nova.Client/Viewer)
  // checked against a stream recorded from a real nova-server through a
  // network of 200 ms round trip, 6 ms jitter and 1 % loss each way
  // (tools/scripted-client/tests/prediction.rs), and against made-up
  // streams. Every case runs, or with a second argument those with it in their
  // name; exit 1 if any fails.
  //
  // The design's numbers (2026-12-17 server physics, Global Constraints and
  // §5.4, §5.7; the viewer notes' measurements, docs/research/2026-12-17-
  // ksp-as-networked-viewer.md §1, §2): interpolation error under 1 mm,
  // pacing under 0.35 ms a frame at 60 frames a second.
  static class Program {
    static int failures;
    static string only = "";

    static int Main(string[] args) {
      if (args.Length == 2) only = args[1];
      if (args.Length != 1 && args.Length != 2) {
        Console.Error.WriteLine("usage: Nova.ViewerCases <stream.bin> [part of a case's name]");
        return 2;
      }
      Stream stream;
      try {
        stream = Stream.Read(args[0]);
      } catch (Exception e) {
        Console.Error.WriteLine(args[0] + ": " + e.Message);
        return 1;
      }
      Run("interpolation, each truth tick from its neighbours", () => Cases.LeaveOneOut(stream));
      Run("the recorded stream played out at 60 frames a second", () => Cases.Replay(stream));
      Run("samples tagged to arrive before their tick", () => Cases.Tags(stream));
      Run("the flown vessel predicted as the server later had it", () => Cases.Predicted(stream));
      Run("prediction gives way to the playout where its model does not hold", Cases.PredictionFallback);
      Run("the flown vessel drawn predicted, the others played out", Cases.PredictedFrame);
      Run("the flown vessel drawn where it was when the prediction's clock is behind the snapshots", Cases.PredictionClockBehind);
      Run("a frame says what correction is in the attitude it draws, and corrects no pose the snapshots have", Cases.CorrectionTold);
      Run("a pause restarts the clocks", Cases.Pause);
      Run("a game unpaused goes on from what was drawn", ClockCases.Unpause);
      Run("the stream silent for longer than is extrapolated", ClockCases.Silence);
      Run("the client's process standing makes nothing late afterwards, a late network does", ClockCases.ClientStood);
      Run("the receive thread knows when it stood", ClockCases.Watch);
      Run("staging: the drawing stands until the split has arrived, and both pieces go on from one instant", ClockCases.StageDecouple);
      Run("staging an engine, or refused: it stands until the answer", ClockCases.StageEngine);
      Run("staging, the channels in any order and snapshots lost", ClockCases.StageOrders);
      Run("staging, the pieces knocking on each other", ClockCases.StageKnocks);
      Run("staging, the server standing while it works out the pieces", ClockCases.StageStall);
      Run("staging, the pieces parted by the air and meeting again", ClockCases.StageMeets);
      Run("staging on a loaded machine", ClockCases.StageLoaded);
      Run("staging on a loaded machine, a piece pushed tick after tick", ClockCases.StagePushed);
      Run("a joint breaking in flight, nobody pressing anything", ClockCases.Break);
      Run("staging with no answer: it goes on after the limit", ClockCases.StageLimit);
      Run("staging pressed again and again", ClockCases.StageAgain);
      Run("staging while paused, and a pause in a stage's hold", ClockCases.StagePaused);
      Run("staging under warp", ClockCases.StageWarp);
      Run("a quickload or a switch of vessel in a stage's hold", ClockCases.StageOvertaken);
      Run("at physics warp the clock runs at the server's pace and poses match their UT", Cases.PhysicsWarp);
      Run("only the player's warp is asked of the server; stock's display follows it", Cases.Warp);
      Run("the camera looks where stock does while the craft is over the ground", LookCases.Flight);
      Run("the camera at a crash, until the craft is gone and after", LookCases.Dive);
      Run("the camera goes on with a craft whose centre moved while it was held", LookCases.CentreMoves);
      Run("the camera stays with a craft that slides, a little in the ground at times", LookCases.Slide);
      Run("the camera eases back to a craft that was deep in the ground and lives", LookCases.Bounce);
      Run("the camera does not follow a craft drawn through a ridge, and does one that is past it", LookCases.Ridge);
      Run("the camera does not follow a craft drawn through a cave's roof", LookCases.CaveRoof);
      Run("the camera stays with a craft sliding on a cave's floor", LookCases.CaveFloor);
      Run("the camera on another craft, held or easing", LookCases.Switch);
      Run("the camera after a gap in its frames", LookCases.Gap);
      Run("the camera at a quickload while it is held", LookCases.Quickload);
      Run("the camera held for a craft the server no longer has", LookCases.Unknown);
      Run("the camera's looks at the ground in one frame", LookCases.Cost);
      Run("no interpolation or correction across a cut", Cases.Cut);
      Run("a change of structure revision is a cut", Cases.Revision);
      Run("a knock between two snapshots held is no jump", Cases.Knock);
      Run("a new timeline within one frame holds nothing of the old", Cases.EpochInFrame);
      Run("an interpolated velocity is the interpolated position's rate", Cases.Velocity);
      Run("extrapolation capped at 0.5 s", Cases.ExtrapolationCap);
      Run("the clock slews at most 2 % and snaps past 250 ms", Cases.ClockSnap);
      Run("bad datagrams and snapshots are dropped", Cases.Malformed);
      Run("stale epochs, duplicates and out of order", Cases.Order);
      Run("the socket: arrivals stamped, strangers and garbage ignored, packets as specified", Cases.Socket);
      Run("the socket: what waited in it while the receive thread stood is not said to have come late", Cases.SocketStood);
      Run("the quad lattice: keys, places, the quad a direction is in, seams", TerrainCases.Lattice);
      Run("stock's triangulation of a quad", TerrainCases.Triangles);
      Run("a ray from the centre meets a quad where its triangles are", TerrainCases.Ray);
      Run("the globes: something for every planet first, then what is looked at, then what will be", GlobeCases.Order);
      Run("the globes: as fine as they are seen, and no finer unless they soon will be", GlobeCases.Enough);
      Run("the globes: a player who turns to another planet does not wait for the last", GlobeCases.Turning);
      Run("the globes: a planet arrived at does not stay coarse while its full one is made ready", GlobeCases.Arriving);
      Run("the globes: a later start makes none that is kept, and is as fine", GlobeCases.Later);
      Run("the globes: one that fails is tried again, and at last a coarser one does", GlobeCases.Failing);
      Run("the globes: failures now and then do not make a planet coarser for good", GlobeCases.Stumbling);
      Run("the globes: the haze does not go with the ground on the way up", GlobeCases.Haze);
      Run("the globes: lower than the ground while it is seen, and their own size once it is gone", GlobeCases.Lowered);
      Run("the globes: as large as the body, whatever the radius of stock's own", FitCases.Globes);
      Run("stock's models: over Nova's ground as they were over stock's, and left where that is nearly the same", FitCases.Models);
      Run("Nova's ground: a patch is split by its side and by what it leaves out", PatchCases.Reach);
      Run("Nova's ground: a patch in its parent's shape is the same by every other corner", PatchCases.Coarse);
      Run("Nova's ground: by fewer cells a patch's skirts hang as deep", PatchCases.Skirts);
      Run("Nova's ground: beside a cave's opening a patch keeps all its cells", PatchCases.Pinned);
      Run("Nova's ground: a patch goes to its parent's shape by the rule, without a jump", PatchCases.Shape);
      Run("Nova's ground: under a craft it is the finest, in its own shape", PatchCases.Stands);
      Run("Nova's ground: it comes to that little by little as a craft lands, moves and leaves", PatchCases.Lands);
      Run("Nova's ground: at most two levels between neighbours, building or not", PatchCases.Neighbours);
      Run("Nova's ground: all that can be seen is drawn, from built patches", PatchCases.Whole);
      Run("Nova's ground: an eye at rest gets its view and keeps it", PatchCases.Settles);
      Run("Nova's ground: so on a small moon", PatchCases.Small);
      Run("Nova's ground: a patch and its children have one shape where they are swapped", PatchCases.Unseen);
      Run("Nova's ground: textures meet across patches", PatchCases.Wrap);
      Run("Nova's ground: a patch wears no relief coarser than its own mesh", PatchCases.Worn);
      Run("Nova's ground: a patch drawn only until finer ground is there says so", PatchCases.Passing);
      Run("Nova's ground: a relief lies on the ground it was made of", ReliefCases.Lies);
      Run("Nova's ground: a patch with no triangle is built and is no mesh", PatchCases.Empty);
      Run("Nova's ground: a change is drawn at its tick, everywhere in one frame, with no hole", ChangeCases.Changes);
      Run("Nova's ground: a change of the tick alone is taken; what is undone goes at once", ChangeCases.Ticks);
      Run("Nova's ground: an edit too small to show has deep sea bed made again, and nothing else", ChangeCases.Deep);
      Run("Nova's ground: so has bed that is deep only since an edit not drawn yet", ChangeCases.DeepSoon);
      Run("Nova's ground: the lava from afar is made again with every change of the edits", ChangeCases.Renewed);
      Run("Nova's ground: what hides behind what is judged again when the ground changes under a still eye", ChangeCases.Judged);
      Run("Nova's ground: where triangles are cut away for a cave there is none over the eye", GridCases.Cut);
      Run("Nova's ground: a cave and its opening are drawn together or not at all", ChangeCases.Cave);
      Run("Nova's ground: a cave's mesh is made before one comes near", ChangeCases.CaveAhead);
      Run("Nova's ground: a change at the cave is drawn whenever the camera comes there", ChangeCases.Arrivals);
      Run("Nova's ground: no change at the cave waits for ever", ChangeCases.Jumps);
      Run("the sea: waves of the order of a metre, dying down toward the shore", SeaCases.Bounds);
      Run("the sea: no wave folds over, and slopes are the height's own", SeaCases.Slopes);
      Run("the sea: its tiles repeat with the period places are wrapped to", SeaCases.Repeats);
      Run("the sea: whole across the planet and through time", SeaCases.Whole);
      Run("the sea: on two planes at most, as high however they share it", SeaCases.Planes);
      Run("the sea: phases stay small and true in a long game", SeaCases.Wrap);
      Run("the sea: its clock stops in a pause and does not race in warp", SeaCases.Clock);
      Run("Nova's ground: KSP and a server of different terrain are refused, both settings named", SettingCases.Agree);
      Run("Nova's ground: a setting that is neither word is refused", SettingCases.Words);
      Run("Nova's ground: with files of it missing the player is told what to do", SettingCases.Missing);
      Run("shadows of craft: every craft whole in a map, whatever stands about", ShadowCases.Whole);
      Run("shadows of craft: a map stays as it is while a panel moves", ShadowCases.Steady);
      Run("shadows of craft: a map is left out only if no camera sees what it darkens", ShadowCases.Seen);
      Run("held camera: where it may stand KSP's two cameras leave no hole between them", HeldCases.Range);
      Run("lava: the client reads the library's structs where they are", LavaCases.Layouts);
      Run("lava: its ribbon is each stream's width, whole, and ends at the sea", LavaCases.Ribbon);
      Run("lava: an edit takes it away where it is and moves none", LavaCases.Edited);
      Run("lava: a craft is lit from the lava nearest to it", LavaCases.Nearest);
      Run("lava: its time wraps without a jump and stops in a pause", LavaCases.Time);
      Run("a command reaches the server promptly during an upload", ConnectionCases.KeyDuringUpload);
      Run("a Goodbye goes ahead of an upload and after the log", ConnectionCases.GoodbyeDuringUpload);
      Run("what is sent overtakes only what it may", ConnectionCases.Order);
      Run("a landing leg is drawn with its vessel", Cases.Legs);
      Run("a press of SAS or RCS asks for a state", ConnectionCases.SwitchPresses);
      if (failures > 0) {
        Console.Error.WriteLine(failures + " case(s) failed");
        return 1;
      }
      return 0;
    }

    static void Run(string name, Func<string> c) {
      if (!name.Contains(only)) return;
      string failure;
      try {
        failure = c();
      } catch (Exception e) {
        failure = "threw " + e;
      }
      if (failure == null) {
        Console.WriteLine("ok   " + name);
      } else {
        Console.Error.WriteLine("FAIL " + name + ": " + failure);
        failures++;
      }
    }

    public static string F(string format, params object[] a) => string.Format(CultureInfo.InvariantCulture, format, a);
  }

  // The recorded stream (tools/scripted-client/src/recording.rs): records
  // of a kind byte (1 received, 2 truth, 3 sent, 4 a body), an f64 time and
  // a u32 length, little-endian, then the protobuf (for a body, its index
  // as a u32 and its μ as an f64).
  sealed class Stream {
    public readonly List<Arrival> Received = new List<Arrival>();
    // Every snapshot the server sent, by tick.
    public readonly SortedDictionary<ulong, Snapshot> Truth = new SortedDictionary<ulong, Snapshot>();
    public readonly List<KeyValuePair<double, ClientPacket>> Sent = new List<KeyValuePair<double, ClientPacket>>();
    public uint Vessel;
    // Each body's μ the client knew, by index.
    public readonly Dictionary<uint, double> Mu = new Dictionary<uint, double>();

    public static Stream Read(string path) {
      byte[] b = File.ReadAllBytes(path);
      var s = new Stream();
      int i = 0;
      while (i < b.Length) {
        if (i + 13 > b.Length) throw new InvalidDataException("a record cut short at byte " + i);
        byte kind = b[i];
        double at = BitConverter.ToDouble(b, i + 1);
        int n = (int)BitConverter.ToUInt32(b, i + 9);
        if (n < 0 || i + 13 + n > b.Length) throw new InvalidDataException("a record cut short at byte " + i);
        var bytes = new byte[n];
        Array.Copy(b, i + 13, bytes, 0, n);
        i += 13 + n;
        switch (kind) {
          case 1: {
            Snapshot snap = Realtime.Decode(bytes, n) ?? throw new InvalidDataException("a received snapshot does not parse");
            s.Received.Add(new Arrival(snap, at));
            break;
          }
          case 2: {
            Snapshot snap = Realtime.Decode(bytes, n) ?? throw new InvalidDataException("a true snapshot does not parse");
            s.Truth[snap.Tick] = snap;
            break;
          }
          case 3: {
            using (var m = new MemoryStream(bytes)) s.Sent.Add(new KeyValuePair<double, ClientPacket>(at, ProtoBuf.Serializer.Deserialize<ClientPacket>(m)));
            break;
          }
          case 4: {
            if (n != 12) throw new InvalidDataException("a body record of " + n + " bytes");
            s.Mu[BitConverter.ToUInt32(bytes, 0)] = BitConverter.ToDouble(bytes, 4);
            break;
          }
          default: throw new InvalidDataException("a record of kind " + kind);
        }
      }
      s.Received.Sort((x, y) => x.At.CompareTo(y.At));
      foreach (Snapshot t in s.Truth.Values) {
        if (t.Response != null) { s.Vessel = t.Response.Vessel; break; }
      }
      if (s.Vessel == 0) throw new InvalidDataException("no flown vessel in the truth");
      if (s.Received.Count < 100 || s.Truth.Count < 100) throw new InvalidDataException("too short a stream: " + s.Received.Count + " received, " + s.Truth.Count + " true");
      return s;
    }

    public static VesselMotion Motion(Snapshot s, uint vessel) {
      foreach (VesselMotion m in s.Vessels) if (m.Vessel == vessel) return m;
      return null;
    }

    // The truth at server time τ, between the two true snapshots around it
    // (both in the server's stream, none lost): false where τ is outside
    // the truth or the motion is cut between them. The span is one tick,
    // so this is the reference the leave-one-out case bounds at a span of
    // two.
    public bool TruthAt(double tau, out Pose pose) {
      pose = default(Pose);
      ulong k = (ulong)Math.Floor(tau / PlayoutSettings.Dt + 1e-9);
      if (!Truth.TryGetValue(k, out Snapshot a) || !Truth.TryGetValue(k + 1, out Snapshot c)) return false;
      VesselMotion ma = Motion(a, Vessel), mc = Motion(c, Vessel);
      if (ma == null || mc == null || mc.Cut || ma.StructureRevision != mc.StructureRevision) return false;
      Pose pa = Playout.PoseOf(ma), pc = Playout.PoseOf(mc);
      double s = (tau - a.ServerTime) / (c.ServerTime - a.ServerTime), h = c.Ut - a.Ut;
      pose.Position = Interp.Hermite(pa.Position, pa.Velocity, pc.Position, pc.Velocity, h, s);
      pose.Rotation = Interp.HermiteRotation(pa.Rotation, pa.AngularVelocity, pc.Rotation, pc.AngularVelocity, h, s);
      return true;
    }
  }

  static class Cases {
    const double Dt = PlayoutSettings.Dt;
    const double Fps = 60;
    static string F(string format, params object[] a) => Program.F(format, a);

    // Interpolation error. The truth is the server's every snapshot; there
    // is nothing truer between ticks. So every true snapshot k whose
    // neighbours k−1 and k+1 exist, with no cut or change of revision
    // between them, is left out: a playout holding only the other parity's
    // snapshots (spaced two ticks) is sampled at k's server time, and the
    // position it draws is compared with k's, the attitude likewise. The
    // span is twice the stream's, so the error at the real span (whose
    // cubic's error goes as the span's fourth power) is smaller still.
    // Bound: under 1 mm in position (design); attitude reported.
    public static string LeaveOneOut(Stream st) {
      double worstM = 0, worstDeg = 0;
      int n = 0;
      for (ulong parity = 0; parity < 2; parity++) {
        var p = new Playout(new PlayoutSettings { Keep = double.MaxValue });
        foreach (Snapshot s in st.Truth.Values) if (s.Tick % 2 == parity) p.Observe(s, s.ServerTime);
        foreach (Snapshot s in st.Truth.Values) {
          if (s.Tick % 2 == parity) continue;
          if (!st.Truth.TryGetValue(s.Tick - 1, out Snapshot a) || !st.Truth.TryGetValue(s.Tick + 1, out Snapshot c)) continue;
          VesselMotion ma = Stream.Motion(a, st.Vessel), mk = Stream.Motion(s, st.Vessel), mc = Stream.Motion(c, st.Vessel);
          if (ma == null || mk == null || mc == null || mk.Cut || mc.Cut) continue;
          if (ma.StructureRevision != mc.StructureRevision) continue;
          if (!p.Sample(st.Vessel, s.ServerTime, out Drawn d)) return "nothing drawn at tick " + s.Tick;
          if (d.Mode != PoseMode.Interpolated) return F("tick {0} drawn {1}, not interpolated", s.Tick, d.Mode);
          Pose truth = Playout.PoseOf(mk);
          worstM = Math.Max(worstM, (d.Pose.Position - truth.Position).Length);
          worstDeg = Math.Max(worstDeg, d.Pose.Rotation.AngleTo(truth.Rotation) * 180 / Math.PI);
          n++;
        }
      }
      Console.WriteLine(F("     {0} ticks from their neighbours 40 ms apart: worst {1:E2} m, {2:E2}°", n, worstM, worstDeg));
      if (n < st.Truth.Count / 2) return F("only {0} of {1} ticks compared", n, st.Truth.Count);
      return worstM < 1e-3 ? null : F("{0} m off", worstM);
    }

    // The recorded stream as KSP would play it out: the snapshots as they
    // arrived through the network (stamped then), a frame every 1/60 s of
    // the client's clock, the flown vessel drawn each frame.
    //
    // Pacing: how unevenly the playout clock advances, per frame: |Δτ −
    // Δwall| between consecutive frames, in ms (the viewer spike's
    // analyser's "pace"). Bound: under 0.35 ms, with no snap after the
    // first frame. At 60 fps the 2 % slew clamp alone allows 0.333 ms, so
    // this mainly checks that the clamp holds and the clock never snaps;
    // that the clock does converge is the drawn frames' being interpolated.
    //
    // Drawn error: each frame drawn by interpolation after the first second
    // (the statistics' warm-up), against the truth at its τ (Stream.TruthAt,
    // from the server's every snapshot; what the network lost the client
    // interpolates over two ticks). Bound: under 1 mm. Frames drawn by
    // extrapolation (late or lost data) are reported, not bounded: their
    // error is the network's.
    public static string Replay(Stream st) {
      var p = new Playout();
      var vessels = new[] { st.Vessel };
      double start = st.Received[0].At, end = st.Received[st.Received.Count - 1].At;
      int next = 0, frames = 0, interpolated = 0, extrapolated = 0;
      double lastTau = double.NaN, lastWall = double.NaN, worstPace = 0, worstInterp = 0, worstExtrap = 0;
      var got = new List<Arrival>();
      for (int f = 0; ; f++) {
        double wall = start + f / Fps;
        if (wall > end) break;
        got.Clear();
        while (next < st.Received.Count && st.Received[next].At <= wall) got.Add(st.Received[next++]);
        Dictionary<uint, Drawn> drawn = p.Frame(wall, got, vessels);
        if (!drawn.TryGetValue(st.Vessel, out Drawn d)) continue;
        frames++;
        if (!double.IsNaN(lastTau)) worstPace = Math.Max(worstPace, Math.Abs((d.Tau - lastTau) - (wall - lastWall)) * 1e3);
        lastTau = d.Tau;
        lastWall = wall;
        if (wall - start < 1.0 || !st.TruthAt(d.Tau, out Pose truth)) continue;
        double e = (d.Pose.Position - truth.Position).Length;
        if (d.Mode == PoseMode.Interpolated) { interpolated++; worstInterp = Math.Max(worstInterp, e); } else { extrapolated++; worstExtrap = Math.Max(worstExtrap, e); }
      }
      Console.WriteLine(F("     {0} frames over {1:F1} s: pacing worst {2:F3} ms; {3} interpolated, worst {4:E2} m; {5} extrapolated, worst {6:E2} m; delay {7:F1} ms, {8} snaps",
        frames, end - start, worstPace, interpolated, worstInterp, extrapolated, worstExtrap, p.Delay * 1e3, p.Snaps));
      if (frames < (end - start) * Fps * 0.9) return F("only {0} frames drew the vessel", frames);
      if (interpolated < frames / 2) return F("only {0} of {1} frames interpolated", interpolated, frames);
      if (p.Snaps != 0) return F("the clock snapped {0} times", p.Snaps);
      if (worstPace >= 0.35) return F("pacing {0} ms", worstPace);
      return worstInterp < 1e-3 ? null : F("drawn {0} m off the truth", worstInterp);
    }

    // The tag (architecture §5.11): a sample is tagged ceil((wall +
    // baseline + lead)/dt) + 1 so that it reaches the server before its
    // tick. The recorded client packets were sent at known times and the
    // snapshots echo, for the newest packet each took, the ticks the server
    // had run when it arrived; a sample for tick t is in time when it
    // arrived before tick t ran (`echo_arrived_tick` < t). Each echoed
    // packet's send time is tagged here, from the C# playout's statistics
    // of the snapshots that had arrived by then, and checked against its
    // arrival. The lead is a 99th percentile plus an input interval, so
    // nearly all are in time: at least 99 %. The recorded samples' own
    // tags (the Rust twin's, taken a moment before sending) are within a
    // tick of the C#'s.
    public static string Tags(Stream st) {
      // client_time → echo_arrived_tick, from every true snapshot.
      var arrived = new Dictionary<double, ulong>();
      foreach (Snapshot s in st.Truth.Values) if (s.EchoClientTime != 0) arrived[s.EchoClientTime] = s.EchoArrivedTick;
      var p = new Playout();
      int next = 0, checkedN = 0, late = 0, rustOff = 0;
      foreach (KeyValuePair<double, ClientPacket> e in st.Sent) {
        while (next < st.Received.Count && st.Received[next].At <= e.Key) { p.Observe(st.Received[next].Snapshot, st.Received[next].At); next++; }
        if (e.Value.Samples.Count == 0) continue;
        ulong? tag = Realtime.Tag(p, e.Value.ClientTime);
        if (tag == null) continue;
        ulong rust = e.Value.Samples[0].Tick;
        if ((tag.Value > rust ? tag.Value - rust : rust - tag.Value) > 1) rustOff++;
        if (!arrived.TryGetValue(e.Value.ClientTime, out ulong at)) continue;
        checkedN++;
        if (at >= tag.Value) late++;
      }
      Console.WriteLine(F("     {0} echoed packets: {1} would have been late; {2} tags more than a tick from the Rust's", checkedN, late, rustOff));
      if (checkedN < 50) return F("only {0} packets echoed", checkedN);
      if (late > checkedN / 100) return F("{0} of {1} late", late, checkedN);
      return rustOff == 0 ? null : F("{0} tags more than a tick from the Rust's", rustOff);
    }

    // Architecture §5.11, design §8 (prediction within 0.01°): the recorded
    // client predicted again, in C#. The stream's received snapshots and
    // sent packets are taken in the order they happened; after each packet
    // (a frame) the flown vessel is predicted to the tick boundary at or
    // before the prediction clock (wall + baseline + lead), from the newest
    // snapshot and the samples sent, as the Rust test did; every such
    // prediction is compared with the server's snapshot of that tick. Bound:
    // 0.01° and 5 cm. While the newest model is supply-limited (issue #222:
    // the wheel's store ran dry in the recording) nothing is predicted; the
    // recording passes through that and out again, and prediction comes
    // back.
    public static string Predicted(Stream st) {
      var p = new Playout();
      var sent = new SortedList<ulong, ControlSample>();
      var pr = new Prediction(p, sent, b => st.Mu.TryGetValue(b, out double m) ? m : -1);
      if (!st.Mu.ContainsKey(1)) return "the recording names no body";
      int next = 0, compared = 0, limited = 0, after = 0, contact = 0;
      double worstDeg = 0, worstM = 0;
      foreach (KeyValuePair<double, ClientPacket> e in st.Sent) {
        while (next < st.Received.Count && st.Received[next].At <= e.Key) { p.Observe(st.Received[next].Snapshot, st.Received[next].At); next++; }
        foreach (ControlSample c in e.Value.Samples) sent[c.Tick] = c;
        if (!p.HasBaseline || p.Newest == null) continue;
        ulong tick = (ulong)Math.Floor((e.Value.ClientTime + p.Baseline + p.Lead) / Dt);
        if (tick <= p.Newest.Tick) continue;
        bool ok = pr.PredictTick(st.Vessel, tick, out Pose pose);
        ResponseModel model = p.Newest.Response;
        if (model != null && model.SupplyLimited) {
          limited++;
          if (ok) return "predicted from a supply-limited model at tick " + tick;
        }
        if (model != null && model.Contact) contact++;
        if (!ok || !st.Truth.TryGetValue(tick, out Snapshot t)) continue;
        if (limited > 0) after++;
        Pose truth = Playout.PoseOf(Stream.Motion(t, st.Vessel));
        worstDeg = Math.Max(worstDeg, pose.Rotation.AngleTo(truth.Rotation) * 180 / Math.PI);
        worstM = Math.Max(worstM, (pose.Position - truth.Position).Length);
        compared++;
      }
      Console.WriteLine(F("     {0} predictions compared: worst {1:E2}°, {2:E2} m; {3} frames supply-limited, {4} predictions after", compared, worstDeg, worstM, limited, after));
      if (contact > 0) return "in orbit, the vessel touched something";
      if (compared < 100) return F("only {0} predictions compared", compared);
      if (limited == 0) return "the recording never ran a supply dry";
      if (after < 30) return F("prediction came back only {0} times after the supply ran dry", after);
      if (worstDeg > 0.01) return F("{0}° off", worstDeg);
      return worstM <= 0.05 ? null : F("{0} m off", worstM);
    }

    // A flown vessel in orbit (Kerbin's μ, made up here) whose model turns
    // it 50 N m per unit of pitch, its stick at 1 in the model.
    static Snapshot Flown(bool contact, bool supplyLimited, float pitch) {
      Snapshot s = Snap(10, 1, new VesselMotion {
        Vessel = 5, StructureRevision = 1, Body = 1,
        Position = new Vec3d { X = 700000 }, Velocity = new Vec3d { Y = 2200 },
        Acceleration = new Vec3f(), Rotation = new Quatd { W = 1 }, AngularVelocity = new Vec3f(),
      });
      s.Response = new ResponseModel {
        Vessel = 5, Mass = 1000, Inertia = new Vec3f { X = 100, Y = 100, Z = 100 }, InertiaAxes = new Quatf { W = 1 },
        CentreOfMass = new Vec3f(), Force = new Vec3f(), Torque = new Vec3f(),
        Contact = contact, SupplyLimited = supplyLimited,
        Controls = new ControlSample { Pitch = pitch, Vessel = 5 },
      };
      s.Response.DTorqueDControls.Add(new Vec3f { X = 50 });
      return s;
    }

    const double KerbinMu = 3.5316e12;

    // Design §5.7, issue #222: the flown vessel is drawn from the playout
    // while its model says it touches something or an actuator's supply
    // limits it, and, with SAS on, while a sample crosses zero on a
    // rotation axis against the model's controls; otherwise it is
    // predicted, the samples sent for the ticks after the snapshot in
    // force.
    public static string PredictionFallback() {
      string Try(bool contact, bool limited, bool sas, float sample, out Pose pose) {
        var p = new Playout();
        p.Observe(Flown(contact, limited, 1), 0);
        var sent = new SortedList<ulong, ControlSample> { { 11, new ControlSample { Tick = 11, Pitch = sample, Vessel = 5 } } };
        var pr = new Prediction(p, sent, b => KerbinMu);
        pr.Sas[5] = sas;
        return pr.PredictTick(5, 12, out pose) ? null : pr.LastFallback ?? "no reason given";
      }
      if (Try(true, false, false, 1, out _) == null) return "predicted in contact";
      if (Try(false, true, false, 1, out _) == null) return "predicted while supply-limited";
      string sasReason = Try(false, false, true, -1, out _);
      if (sasReason == null) return "predicted with SAS on and the stick crossing zero";
      if (!sasReason.Contains("SAS")) return "the SAS fallback reported as: " + sasReason;
      if (Try(false, false, true, 0, out _) == null) return "predicted with SAS on and the stick let go";
      if (Try(false, false, true, 0.5f, out Pose same) != null) return "not predicted with SAS on and the stick on the same side";
      if (Try(false, false, false, -1, out Pose free) != null) return "not predicted with SAS off";
      if (!(free.AngularVelocity.X < 0)) return F("the sample sent did not turn it: {0}", free.AngularVelocity);
      // Two ticks of 50 N m · (−1 − 1) on 100 kg m², from rest: −0.04 rad/s.
      if (Math.Abs(free.AngularVelocity.X + 2 * Dt * 100 / 100) > 1e-9) return F("spun to {0}, not −0.04 rad/s", free.AngularVelocity.X);
      return null;
    }

    // Through frames: the flown vessel is drawn Predicted ahead of the
    // playout's clock (by the lead and the delay), the other vessel from
    // the playout; in contact the flown one is played out too.
    public static string PredictedFrame() {
      foreach (bool contact in new[] { false, true }) {
        var p = new Playout();
        var sent = new SortedList<ulong, ControlSample>();
        var pr = new Prediction(p, sent, b => KerbinMu);
        Dictionary<uint, Drawn> d = null;
        for (ulong tick = 1; tick <= 60; tick++) {
          Snapshot s = Flown(contact, false, 0);
          s.Tick = tick; s.ServerTime = tick * Dt; s.Ut = 1000 + tick * Dt;
          s.Vessels[0].Position = new Vec3d { X = 700000, Y = 2200 * tick * Dt };
          s.Vessels.Add(Moving(7, tick * Dt, 0));
          d = p.Frame(tick * Dt + 0.05, new[] { new Arrival(s, tick * Dt + 0.05) }, new uint[] { 5, 7 }, pr, 5);
        }
        PoseMode want = contact ? PoseMode.Extrapolated : PoseMode.Predicted;
        if (d[5].Mode != want && !(contact && d[5].Mode == PoseMode.Interpolated)) return F("flown vessel drawn {0} (contact {1})", d[5].Mode, contact);
        if (!contact && !(d[5].Tau > d[7].Tau)) return "the prediction is not ahead of the playout";
        if (d[7].Mode == PoseMode.Predicted) return "another vessel predicted";
      }
      return null;
    }

    // The prediction's clock is trimmed by at most 2 %, so after a change of
    // lead it can stand behind the newest snapshot for seconds. The vessel
    // is then drawn where the snapshots have it at that time, not where the
    // newest has it: the pose is of the UT it is given for.
    public static string PredictionClockBehind() {
      var p = new Playout();
      Pose At(double tick) => new Pose { Position = new Vec3(700000, 2200 * tick * Dt, 0), Rotation = Quat.Exp(new Vec3(0.2, 0, 0) * (tick * Dt)) };
      for (ulong tick = 10; tick <= 13; tick++) {
        Snapshot s = Flown(false, false, 0);
        s.Tick = tick; s.ServerTime = tick * Dt; s.Ut = 1000 + tick * Dt;
        Pose at = At(tick);
        s.Vessels[0].Position = new Vec3d { X = at.Position.X, Y = at.Position.Y };
        s.Vessels[0].Rotation = new Quatd { X = at.Rotation.X, Y = at.Rotation.Y, Z = at.Rotation.Z, W = at.Rotation.W };
        s.Vessels[0].AngularVelocity = new Vec3f { X = 0.2f };
        p.Observe(s, s.ServerTime);
      }
      var pr = new Prediction(p, new SortedList<ulong, ControlSample>(), b => KerbinMu);
      foreach (double tick in new[] { 11.3, 12.9, 13.0 }) {
        if (!pr.PredictAt(5, tick * Dt, out Drawn d)) return F("not drawn at tick {0}: {1}", tick, pr.LastFallback);
        Pose want = At((d.Ut - 1000) / Dt);
        if (Math.Abs(d.Ut - 1000 - tick * Dt) > 1e-9) return F("asked for tick {0}, drawn for UT {1}", tick, d.Ut);
        double off = (d.Pose.Position - want.Position).Length, turned = d.Pose.Rotation.AngleTo(want.Rotation);
        if (off > 1e-3 || turned > 1e-6) return F("at tick {0} drawn {1:F3} m and {2:E1} rad from where it was", tick, off, turned);
      }
      return null;
    }

    // Two vessels turning ever faster, their snapshots stopping now and then:
    // Drawn.Correction taken out of the attitude drawn leaves what the
    // snapshots held have at that time, also in the frames after a pause's
    // stand. With the flown vessel's prediction clock behind the snapshots
    // it is drawn from them, and what came of being ahead is corrected once.
    public static string CorrectionTold() {
      foreach (double lead in new[] { 0.04, -0.12 }) {
        var p = new Playout();
        var pr = new Prediction(p, new SortedList<ulong, ControlSample>(), b => 0);
        Quat Turned(double t) => Quat.Exp(new Vec3(0.5 * t * t, 0, 0));
        double most = 0, wall = 0, last = double.NaN;
        ulong tick = 0;
        for (int frame = 0; frame < 900; frame++) {
          wall += 1.0 / 90;
          bool silent = frame % 100 > 80;
          var got = new List<Arrival>();
          while (!silent && (tick + 1) * Dt <= wall) {
            tick++;
            double t = tick * Dt;
            Snapshot s = Flown(false, false, 0);
            s.Tick = tick; s.ServerTime = t; s.Ut = 1000 + t;
            s.Vessels.Add(Moving(7, 0, 0));
            foreach (VesselMotion m in s.Vessels) {
              Quat q = Turned(t);
              m.Position = new Vec3d { X = 700000 }; m.Velocity = new Vec3d();
              m.Rotation = new Quatd { X = q.X, Y = q.Y, Z = q.Z, W = q.W };
              m.AngularVelocity = new Vec3f { X = (float)t };
            }
            s.EchoClientTime = t; s.EchoArrivedTick = (ulong)Math.Max(0, tick + Math.Round(lead / Dt));
            got.Add(new Arrival(s, t));
          }
          if (frame == 450) p.Restart();
          Dictionary<uint, Drawn> d = p.Frame(wall, got, new uint[] { 5, 7 }, pr, 5);
          if (frame < 400) continue;
          foreach (KeyValuePair<uint, Drawn> kv in d) {
            most = Math.Max(most, kv.Value.Correction.Length);
            if (kv.Value.Mode == PoseMode.Predicted || p.Hold.Holding || !p.HasBaseline || !p.Sample(kv.Key, kv.Value.Tau, out Drawn has)) continue;
            double off = (Quat.Exp(kv.Value.Correction).Conj * kv.Value.Pose.Rotation).AngleTo(has.Pose.Rotation);
            if (off > 1e-6) return F("lead {0}, frame {1}, vessel {2}: {3:E1} rad off what the snapshots have, the correction taken out", lead, frame, kv.Key, off);
          }
          if (d.TryGetValue(5, out Drawn f)) {
            if (f.Tau < last) return F("lead {0}, frame {1}: the flown vessel drawn back", lead, frame);
            last = f.Tau;
          }
        }
        if (most < 1e-3) return F("lead {0}: nothing was ever corrected", lead);
      }
      return null;
    }

    // Architecture §6: across a pause the server sends nothing and its time
    // stands. After it the tags are again a lead ahead of the server, not a
    // pause's length further: at once when the client resumed it (Restart),
    // after a second of arrivals when someone else did; a snapshot held up
    // on the way, a burst behind it, restarts nothing.
    public static string Pause() {
      var p = new Playout();
      for (ulong tick = 1; tick <= 100; tick++) p.Observe(Snap(tick, 1), tick * Dt + 0.03);
      double Ahead(double wall, ulong tick) => (double)Realtime.Tag(p, wall).Value - tick;
      double before = Ahead(100 * Dt + 0.03, 100);
      for (ulong tick = 101; tick <= 160; tick++) p.Observe(Snap(tick, 1), tick * Dt + 5.03);
      double after = Ahead(160 * Dt + 5.03, 160);
      if (p.Restarts != 1) return F("{0} restarts after someone else's pause", p.Restarts);
      if (Math.Abs(after - before) > 1) return F("tags {0} ticks ahead before the pause, {1} after", before, after);
      for (ulong tick = 161; tick <= 185; tick++) p.Observe(Snap(tick, 1), 185 * Dt + 5.53);
      for (ulong tick = 186; tick <= 300; tick++) p.Observe(Snap(tick, 1), tick * Dt + 5.03);
      if (p.Restarts != 1) return "a late burst restarted the clocks";
      p.Restart();
      if (p.HasBaseline) return "a restart kept the baseline";
      p.Observe(Snap(301, 1), 301 * Dt + 9.03);
      double resumed = Ahead(301 * Dt + 9.03, 301);
      return Math.Abs(resumed - before) <= 1 ? null : F("tags {0} ticks ahead before, {1} after a resume", before, resumed);
    }

    // Architecture §6, D30 (warp is the server's; Patches.cs 39): stock
    // re-asserting its rate every physics frame, its own drops and the
    // viewer's display asks nothing of the server; the player's change is
    // asked once, and again only after the server's rate has changed; a
    // rate the server holds below the player's (a WarpLimit) is never
    // echoed back as a request. Stock's display is set until stock takes
    // it, at most once a second while it refuses.
    public static string Warp() {
      var w = new WarpRule();
      w.ServerRate(1);
      if (w.Request(WarpSource.Player, 50) != 50) return "the player's 50x not asked";
      if (w.Request(WarpSource.Player, 50) != null) return "the same rate asked twice";
      // The server holds 5x (an event ahead): stock shows it and re-asserts
      // it every physics frame, and drops it for air.
      w.ServerRate(5);
      for (int i = 0; i < 500; i++) {
        if (w.Request(WarpSource.Stock, 5) != null) return "stock's re-assertion asked the server";
        if (w.Request(WarpSource.Follow, 5) != null) return "the display asked the server";
      }
      if (w.Request(WarpSource.Stock, 1) != null) return "stock's own drop asked the server";
      if (WarpRule.StockMayChange(WarpSource.Stock) || WarpRule.StockMayChange(WarpSource.Player)) return "stock's rate moved by something other than the display";
      if (!WarpRule.StockMayChange(WarpSource.Follow)) return "the display refused";
      if (w.Request(WarpSource.Player, 50) != 50) return "the player cannot ask again after the server's rate changed";
      if (w.Request(WarpSource.Player, double.NaN) != null || w.Request(WarpSource.Player, 0) != null) return "a rate that is none asked";
      // The display: refused, retried a second later; taken, not again.
      if (!w.ShouldShow(false, 10.0)) return "a rate not shown is not set";
      w.Shown(false, 10.0);
      if (w.ShouldShow(false, 10.5)) return "a refused display retried within the second";
      if (!w.ShouldShow(false, 11.0)) return "a refused display not retried";
      w.Shown(true, 11.0);
      if (w.ShouldShow(true, 11.1) || w.ShownRate != 5) return "a shown rate set again";
      // Which of stock's rates shows a rate.
      float[] physics = { 1, 2, 3, 4 }, rails = { 1, 5, 10, 50, 100, 1000 };
      WarpRule.Display(37, physics, rails, out bool p, out int i37);
      WarpRule.Display(2, physics, rails, out bool p2, out int i2);
      WarpRule.Display(1, physics, rails, out bool p1, out int i1);
      if (p || i37 != 2 || !p2 || i2 != 1 || p1 || i1 != 0) return F("display: 37x {0}/{1}, 2x {2}/{3}, 1x {4}/{5}", p, i37, p2, i2, p1, i1);
      return null;
    }

    // ---- Made-up streams ----------------------------------------------------

    static Snapshot Snap(ulong tick, uint epoch, params VesselMotion[] vessels) {
      var s = new Snapshot { Tick = tick, ServerTime = tick * Dt, Ut = 1000 + tick * Dt, Epoch = epoch, WarpRate = 1 };
      foreach (VesselMotion m in vessels) s.Vessels.Add(m);
      return s;
    }

    // A vessel at constant velocity and spin: x = x0 + 100 m/s · t.
    static VesselMotion Moving(uint id, double t, double x0, ulong revision = 1, bool cut = false) => new VesselMotion {
      Vessel = id,
      StructureRevision = revision,
      Body = 1,
      Position = new Vec3d { X = x0 + 100 * t, Y = 700000, Z = 0 },
      Velocity = new Vec3d { X = 100 },
      Acceleration = new Vec3f(),
      Rotation = new Quatd { W = 1 },
      AngularVelocity = new Vec3f(),
      Cut = cut,
    };

    // Feed snapshots at their server time (no network) and draw at τ.
    static Playout Fed(params Snapshot[] snaps) {
      var p = new Playout();
      foreach (Snapshot s in snaps) p.Observe(s, s.ServerTime);
      return p;
    }

    // VesselMotion.legs: a leg at the server time its vessel's pose is drawn
    // for, between what the snapshots around it say; still, and with nothing
    // on it, in one that says nothing; not across a cut; and not known at
    // all where neither says anything.
    public static string Legs() {
      VesselMotion With(ulong tick, bool cut, params LegMotion[] legs) {
        VesselMotion m = Moving(1, tick * Dt, 0, 1, cut);
        m.Legs.AddRange(legs);
        return m;
      }
      LegMotion Leg(uint part, float position, float pressed) => new LegMotion { Part = part, Position = position, Pressed = pressed };
      Playout p = Fed(
        Snap(10, 1, With(10, false, Leg(7, 0.5f, 0f))),
        Snap(11, 1, With(11, false, Leg(7, 0.6f, 0.1f))),
        Snap(12, 1, With(12, false)),
        Snap(13, 1, With(13, true, Leg(7, 0.2f, 0.3f), Leg(8, 1f, 0.2f))));
      string At(double ticks, uint part, double position, double pressed) {
        if (!p.Leg(1, ticks * Dt, part, out double x, out double y)) return F("leg {0} at tick {1} not known", part, ticks);
        return Math.Abs(x - position) < 1e-6 && Math.Abs(y - pressed) < 1e-6 ? null : F("leg {0} at tick {1}: {2}, pressed {3}; not {4}, {5}", part, ticks, x, y, position, pressed);
      }
      string wrong = At(10, 7, 0.5, 0) ?? At(10.5, 7, 0.55, 0.05) ?? At(11.5, 7, 0.6, 0.05) ?? At(13, 7, 0.2, 0.3) ?? At(20, 8, 1, 0.2);
      if (wrong != null) return wrong;
      if (p.Leg(1, 12.5 * Dt, 7, out _, out _)) return "a leg drawn from beyond a cut";
      if (p.Leg(1, 10.5 * Dt, 8, out _, out _) || p.Leg(2, 11 * Dt, 7, out _, out _)) return "a leg nothing was said of";
      return null;
    }

    // Architecture §6: at physics warp the server runs more ticks a second
    // (each one step of UT), so its time passes at the rate times the
    // wall. A second of real time (50 ticks a second), then 4x physics
    // warp (200 a second), drawn at 60 frames a second: the clock follows
    // the new pace after one restart, not by snapping again and again; the
    // drawn pose is where the vessel is at the UT it is drawn for (it
    // moves 100 m per UT second, so a pose off its UT by a frame is metres
    // off); and UT passes at four times the wall.
    public static string PhysicsWarp() {
      var p = new Playout();
      var v = new uint[] { 1 };
      double w0 = 10.0, wall = w0, frame = 1.0 / 60;
      ulong tick = 0;
      double tickWall = w0;
      Snapshot Make(ulong k, double rate) {
        Snapshot sn = Snap(k, 1, Moving(1, k * Dt, 0));
        sn.WarpRate = rate;
        return sn;
      }
      double worst = 0, utStart = double.NaN, wallStart = 0;
      long snapsAtWarp = -1;
      int drawn = 0, interpolated = 0;
      for (int f = 0; f < 6 * 60; f++) {
        wall += frame;
        bool warp = wall >= w0 + 1.0;
        double rate = warp ? 4 : 1;
        var got = new List<Arrival>();
        while (tickWall + Dt / rate <= wall) {
          tickWall += Dt / rate;
          tick++;
          got.Add(new Arrival(Make(tick, rate), tickWall + 0.003));
        }
        Dictionary<uint, Drawn> d = p.Frame(wall, got, v);
        if (!warp || wall < w0 + 2.0 || !d.TryGetValue(1, out Drawn x)) continue;
        if (snapsAtWarp < 0) { snapsAtWarp = p.Snaps; utStart = p.UtAt(p.Tau); wallStart = wall; }
        drawn++;
        if (x.Mode == PoseMode.Interpolated) interpolated++;
        worst = Math.Max(worst, Math.Abs(x.Pose.Position.X - 100 * (x.Ut - 1000)));
      }
      double utRate = (p.UtAt(p.Tau) - utStart) / (wall - wallStart);
      Console.WriteLine(F("     {0} frames at 4x: {1} interpolated, pose off its UT by {2:E2} m at worst; UT at {3:F3}x the wall; {4} pace change(s), {5} snaps",
        drawn, interpolated, worst, utRate, p.PaceChanges, p.Snaps));
      if (p.PaceChanges != 1) return F("{0} changes of pace", p.PaceChanges);
      if (p.Snaps != snapsAtWarp) return F("the clock snapped {0} times at warp", p.Snaps - snapsAtWarp);
      if (interpolated < drawn * 9 / 10) return F("only {0} of {1} frames interpolated", interpolated, drawn);
      if (worst > 1e-6) return F("a pose {0} m off where the vessel is at its UT", worst);
      if (Math.Abs(utRate - 4) > 0.05) return F("UT at {0}x the wall", utRate);
      // Past the newest snapshot a pose is carried a UT second per server
      // second at physics warp.
      Snapshot last = Make(tick, 4);
      Playout q = Fed(Make(tick - 1, 4), last);
      if (!q.Sample(1, last.ServerTime + 0.01, out Drawn e) || Math.Abs(e.Ut - (last.Ut + 0.01)) > 1e-9 || Math.Abs(e.Pose.Position.X - 100 * (e.Ut - 1000)) > 1e-6)
        return F("extrapolated to UT {0}, x = {1}", e.Ut, e.Pose.Position.X);
      return null;
    }

    // Design §5.4 (the `cut` flag), Review Focus 4. Vessel 1 moves at
    // 100 m/s and at tick 3 is cut 10 m back (a split); between ticks 2 and
    // 3 it is drawn on its motion before the cut (no blend toward the
    // jump), and from tick 3 on its new one. Vessel 2, the other piece,
    // first appears at tick 3 and is drawn from its own snapshots, nothing
    // of vessel 1's in it. Then through frames: vessel 1 extrapolated past
    // tick 2, the cut snapshot arriving late: the jump is drawn as a jump,
    // not carried as a decaying correction.
    public static string Cut() {
      Snapshot s1 = Snap(1, 1, Moving(1, 1 * Dt, 0)), s2 = Snap(2, 1, Moving(1, 2 * Dt, 0));
      Snapshot s3 = Snap(3, 1, Moving(1, 3 * Dt, -10, cut: true), Moving(2, 3 * Dt, 500));
      Snapshot s4 = Snap(4, 1, Moving(1, 4 * Dt, -10), Moving(2, 4 * Dt, 500));
      Playout p = Fed(s1, s2, s3, s4);
      double tau = 2.5 * Dt;
      if (!p.Sample(1, tau, out Drawn d)) return "vessel 1 not drawn";
      double carried = 100 * tau;
      if (Math.Abs(d.Pose.Position.X - carried) > 1e-9) return F("between the snapshots around the cut drawn at x = {0}, not the motion before it, {1}", d.Pose.Position.X, carried);
      if (!p.Sample(1, 3.5 * Dt, out d) || d.Mode != PoseMode.Interpolated || Math.Abs(d.Pose.Position.X - (-10 + 100 * 3.5 * Dt)) > 1e-9) return "after the cut not interpolated on the new motion";
      if (!p.Sample(2, 3.5 * Dt, out d) || Math.Abs(d.Pose.Position.X - (500 + 100 * 3.5 * Dt)) > 1e-9) return "the other piece not on its own motion";

      // Frames: snapshots 1 and 2 arrive in time, 3 and 4 late.
      var q = new Playout();
      var both = new uint[] { 1 };
      double w0 = 10.0;
      // Baseline: server time − arrival = −w0 for on-time snapshots.
      q.Frame(w0 + s1.ServerTime, new[] { new Arrival(s1, w0 + s1.ServerTime) }, both);
      q.Frame(w0 + s2.ServerTime, new[] { new Arrival(s2, w0 + s2.ServerTime) }, both);
      // The clock runs behind by the delay; walk the wall until τ is past
      // tick 3, drawing vessel 1 by extrapolation from tick 2.
      double wall = w0 + s2.ServerTime;
      Drawn last = default(Drawn);
      for (int i = 0; i < 200 && (double.IsNaN(q.Tau) || q.Tau < 3.2 * Dt); i++) {
        wall += 0.004;
        last = q.Frame(wall, null, both)[1];
      }
      if (last.Mode == PoseMode.Interpolated) return "expected to be extrapolating past tick 2";
      wall += 0.004;
      Dictionary<uint, Drawn> after = q.Frame(wall, new[] { new Arrival(s3, wall), new Arrival(s4, wall) }, both);
      if (!q.Sample(1, q.Tau, out Drawn raw)) return "nothing to compare";
      double offset = (after[1].Pose.Position - raw.Pose.Position).Length;
      if (offset > 1e-9) return F("a correction of {0} m carried across the cut", offset);
      if (Math.Abs(after[1].Pose.Position.X - (-10 + 100 * q.Tau)) > 1e-6) return F("after the cut drawn at x = {0}", after[1].Pose.Position.X);
      return null;
    }

    // Architecture §5.11: a cut that changes a vessel's motion and not its
    // place is seen as no jump, though both snapshots around it are held
    // before the picture gets there and nothing new corrects it. A piece the
    // air brakes at 138 m/s² is knocked 4.1 m/s forward by the stage behind
    // it, and turned by 0.5 rad/s, within one tick, whose way it goes at the
    // speed it has after (flight/stage-hold). Drawn at 120 frames a second
    // from every phase of the tick: each frame is where the velocities of the
    // two around it take the last.
    public static string Knock() {
      const double brake = -138, knock = 4.1, spin = 0.5;
      const int at = 40;
      for (int phase = 0; phase < 10; phase++) {
        var p = new Playout();
        double x = 0, v = 340, turn = 0, w0 = 10 + phase * 0.0008;
        ulong tick = 0;
        double worst = 0, worstTurn = 0;
        Drawn last = default(Drawn);
        bool any = false;
        for (int frame = 0; frame < 150; frame++) {
          double wall = 10 + frame / 120.0;
          var got = new List<Arrival>();
          while (w0 + (tick + 1) * Dt <= wall) {
            tick++;
            bool hit = tick == at;
            double was = v;
            v += brake * Dt + (hit ? knock + -brake * Dt : 0);
            x += hit ? v * Dt : 0.5 * (was + v) * Dt;
            double w = tick >= at ? spin : 0;
            turn += w * Dt;
            got.Add(new Arrival(Snap(tick, 1, new VesselMotion {
              Vessel = 1, StructureRevision = 1, Body = 1, Cut = hit,
              Position = new Vec3d { X = x, Y = 700000 }, Velocity = new Vec3d { X = v }, Acceleration = new Vec3f { X = hit ? 0 : (float)brake },
              Rotation = new Quatd { Z = Math.Sin(turn / 2), W = Math.Cos(turn / 2) }, AngularVelocity = new Vec3f { Z = (float)w },
            }), w0 + tick * Dt));
          }
          if (!p.Frame(wall, got, new uint[] { 1 }).TryGetValue(1, out Drawn d)) continue;
          if (any && frame > 20) {
            double dt = d.Ut - last.Ut, step = d.Pose.Position.X - last.Pose.Position.X;
            double low = Math.Min(last.Pose.Velocity.X, d.Pose.Velocity.X) * dt, high = Math.Max(last.Pose.Velocity.X, d.Pose.Velocity.X) * dt;
            worst = Math.Max(worst, Math.Max(low - step, step - high));
            double turned = (d.Pose.Rotation * last.Pose.Rotation.Conj).Log().Z;
            worstTurn = Math.Max(worstTurn, Math.Max(-turned, turned - spin * dt));
          }
          last = d;
          any = true;
        }
        if (worst > 0.005 || worstTurn > 5e-4) return F("phase {0}: a frame {1:F4} m and {2:F5} rad off the path of the one before", phase, worst, worstTurn);
      }
      return null;
    }

    // Design §5.4: a vessel whose structure revision differs between two
    // snapshots is not interpolated between them, as for a cut.
    public static string Revision() {
      Playout p = Fed(Snap(1, 1, Moving(1, Dt, 0, revision: 1)), Snap(2, 1, Moving(1, 2 * Dt, 50, revision: 2)));
      if (!p.Sample(1, 1.5 * Dt, out Drawn d)) return "not drawn";
      return Math.Abs(d.Pose.Position.X - 100 * 1.5 * Dt) < 1e-9 ? null : F("blended across a new structure: x = {0}", d.Pose.Position.X);
    }

    // Review Focus 3 (a quickload's new timeline): one frame drains a
    // snapshot of epoch 5 and then one of epoch 6; only the new epoch's is
    // held, so nothing is interpolated across the quickload.
    public static string EpochInFrame() {
      var p = new Playout();
      var v = new uint[] { 1 };
      p.Frame(0.5, new[] { new Arrival(Snap(10, 5, Moving(1, 10 * Dt, 0)), 0.5) }, v);
      Snapshot old = Snap(11, 5, Moving(1, 11 * Dt, 0)), now = Snap(12, 6, Moving(1, 12 * Dt, 777));
      p.Frame(0.52, new[] { new Arrival(old, 0.52), new Arrival(now, 0.52) }, v);
      if (p.Epoch != 6) return "not on the new epoch";
      if (p.Count != 1 || p.Newest.Epoch != 6) return F("{0} snapshots held, the newest of epoch {1}", p.Count, p.Newest.Epoch);
      if (!p.Sample(1, 11.5 * Dt, out Drawn d) || d.Mode != PoseMode.Held || Math.Abs(d.Pose.Position.X - (777 + 100 * 12 * Dt)) > 1e-9) return "drawn from the old timeline";
      return null;
    }

    // An interpolated pose's velocity is the derivative of its position
    // (prediction is seeded from it): for a constant acceleration, exactly
    // the true velocity at every fraction of the span.
    public static string Velocity() {
      VesselMotion At(double t) => new VesselMotion {
        Vessel = 1, StructureRevision = 1,
        Position = new Vec3d { X = 3 * t * t, Y = 700000 }, Velocity = new Vec3d { X = 6 * t },
        Acceleration = new Vec3f { X = 6 }, Rotation = new Quatd { W = 1 }, AngularVelocity = new Vec3f(),
      };
      Playout p = Fed(Snap(1, 1, At(Dt)), Snap(2, 1, At(2 * Dt)));
      for (double f = 0; f < 1; f += 0.25) {
        double t = (1 + f) * Dt;
        if (!p.Sample(1, t, out Drawn d) || d.Mode != PoseMode.Interpolated) return "not interpolated";
        if (Math.Abs(d.Pose.Velocity.X - 6 * t) > 1e-9) return F("velocity {0} at t = {1}, not {2}", d.Pose.Velocity.X, t, 6 * t);
      }
      return null;
    }

    // Global Constraints: extrapolation capped at 0.5 s past the newest
    // snapshot.
    public static string ExtrapolationCap() {
      Playout p = Fed(Snap(1, 1, Moving(1, Dt, 0)), Snap(2, 1, Moving(1, 2 * Dt, 0)));
      if (!p.Sample(1, 2 * Dt + 0.3, out Drawn d) || d.Mode != PoseMode.Extrapolated || Math.Abs(d.Pose.Position.X - 100 * (2 * Dt + 0.3)) > 1e-9) return "not extrapolated within the cap";
      if (!p.Sample(1, 2 * Dt + 5, out d) || d.Mode != PoseMode.Capped) return "not capped";
      if (Math.Abs(d.Pose.Position.X - 100 * (2 * Dt + 0.5)) > 1e-9) return F("capped at x = {0}", d.Pose.Position.X);
      // The motion before a cut carried on is capped alike: a cut 3 s after
      // the snapshot before it.
      Playout q = Fed(Snap(1, 1, Moving(1, Dt, 0)), Snap(151, 1, Moving(1, 151 * Dt, 0, cut: true)));
      if (!q.Sample(1, 120 * Dt, out d) || d.Mode != PoseMode.Capped) return "the pre-cut carry not capped";
      return Math.Abs(d.Pose.Position.X - 100 * (Dt + 0.5)) < 1e-9 ? null : F("the pre-cut carry capped at x = {0}", d.Pose.Position.X);
    }

    // Global Constraints: the playout clock is pulled toward its target at
    // no more than 2 % of real time, and snaps only when more than 250 ms
    // off. Snapshots arrive on time for 3 s, then the path gets 100 ms
    // slower (the target moves 100 ms: slewed, never faster than 2 %);
    // at 8 s the client's clock is set back a second, every arrival a
    // second earlier on it: once the old arrivals have left the 3 s window
    // the target is a second off, and the clock snaps, once.
    public static string ClockSnap() {
      var p = new Playout();
      var v = new uint[] { 1 };
      ulong tick = 0;
      double lastTau = double.NaN, lastWall = 0, worst = 0;
      long snapsBefore = -1;
      for (int f = 1; f <= 60 * 13; f++) {
        double wall = f / Fps;
        double skew = wall < 3 ? 0 : wall < 8 ? 0.1 : -0.9;
        if (wall >= 8 && snapsBefore < 0) snapsBefore = p.Snaps;
        var got = new List<Arrival>();
        while ((tick + 1) * Dt + Math.Max(skew, 0) <= wall) { tick++; got.Add(new Arrival(Snap(tick, 1, Moving(1, tick * Dt, 0)), tick * Dt + skew)); }
        p.Frame(wall, got, v);
        if (wall < 8 && !double.IsNaN(lastTau)) worst = Math.Max(worst, Math.Abs((p.Tau - lastTau) - (wall - lastWall)) / (wall - lastWall));
        lastTau = p.Tau;
        lastWall = wall;
      }
      Console.WriteLine(F("     slewed at most {0:P3} of real time; {1} snaps before the clock was set back, {2} after", worst, snapsBefore, p.Snaps - snapsBefore));
      if (snapsBefore != 0) return "snapped on a 100 ms change";
      if (worst > 0.02 + 1e-9) return F("the clock ran {0:P2} off real time", worst);
      return p.Snaps == 1 ? null : F("{0} snaps on a 1 s change", p.Snaps);
    }

    // Review Focus 3: malformed bytes never throw; they are not snapshots.
    // A snapshot that parses but carries a non-finite figure is not taken.
    public static string Malformed() {
      var rng = new Random(7);
      byte[] good;
      using (var m = new MemoryStream()) { ProtoBuf.Serializer.Serialize(m, Snap(5, 1, Moving(1, 0.1, 0))); good = m.ToArray(); }
      int parsed = 0;
      for (int i = 0; i < 2000; i++) {
        byte[] b = new byte[rng.Next(0, 300)];
        rng.NextBytes(b);
        if (i % 2 == 0 && good.Length > 1) {
          // A real snapshot cut short or with a byte flipped.
          b = (byte[])good.Clone();
          if (i % 4 == 0) Array.Resize(ref b, rng.Next(1, good.Length));
          else b[rng.Next(b.Length)] ^= (byte)rng.Next(1, 256);
        }
        Snapshot s = Realtime.Decode(b, b.Length);
        if (s != null) { parsed++; new Playout().Observe(s, 1.0); }
      }
      if (Realtime.Decode(good, good.Length) == null) return "a good snapshot did not parse";
      if (Realtime.Decode(good, good.Length + 5) != null || Realtime.Decode(null, 3) != null || Realtime.Decode(good, 0) != null) return "a bad length gave a snapshot";
      Snapshot nan = Snap(6, 1, Moving(1, 0.12, 0));
      nan.Vessels[0].Position.X = double.NaN;
      var p = new Playout();
      if (p.Observe(nan, 1.0)) return "a NaN position taken";
      Snapshot inf = Snap(7, 1);
      inf.ServerTime = double.PositiveInfinity;
      if (p.Observe(inf, 1.0)) return "an infinite server time taken";
      if (p.Observe(Snap(8, 1, Moving(1, 0.16, 0)), double.NaN)) return "a NaN arrival taken";
      Console.WriteLine(F("     2000 random and damaged datagrams: none threw, {0} happened to parse", parsed));
      return p.Count == 0 && !p.HasBaseline ? null : "something bad reached the buffer or the clock";
    }

    // Review Focus 3: snapshots of an older timeline are dropped; a newer
    // one drops everything held; duplicates and late arrivals are held
    // once, in tick order.
    public static string Order() {
      var p = new Playout();
      p.SetEpoch(2);
      if (p.Observe(Snap(1, 1, Moving(1, Dt, 0)), 0)) return "a snapshot of an older epoch taken";
      p.Observe(Snap(3, 2, Moving(1, 3 * Dt, 0)), 0.1);
      p.Observe(Snap(1, 2, Moving(1, Dt, 0)), 0.2);
      p.Observe(Snap(2, 2, Moving(1, 2 * Dt, 0)), 0.3);
      p.Observe(Snap(2, 2, Moving(1, 2 * Dt, 999)), 0.3);
      if (p.Count != 3 || p.Duplicates != 1 || p.OutOfOrder != 2) return F("{0} held, {1} duplicates, {2} out of order", p.Count, p.Duplicates, p.OutOfOrder);
      if (!p.Sample(1, 1.5 * Dt, out Drawn d) || d.Mode != PoseMode.Interpolated || Math.Abs(d.Pose.Position.X - 100 * 1.5 * Dt) > 1e-9) return "not interpolated in tick order, or the duplicate replaced the first";
      if (p.Newest.Tick != 3) return "the newest is not the highest tick";
      if (!p.Observe(Snap(1, 3, Moving(1, Dt, 0)), 0.4) || p.Count != 1 || p.Epoch != 3) return "a new epoch did not replace the old timeline";
      if (p.Observe(Snap(9, 2, Moving(1, 9 * Dt, 0)), 0.5)) return "the old epoch came back";
      return p.Stale == 2 ? null : F("{0} stale", p.Stale);
    }

    // The receive thread, on a real socket, stands for a moment in the clock
    // it reads. Each snapshot sent meanwhile is handed on with an earliest
    // arrival no later than its sending; once the socket has been empty
    // again, one that comes is at its reading.
    public static string SocketStood() {
      using (var server = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp))
      using (var stands = new ManualResetEventSlim())
      using (var goOn = new ManualResetEventSlim()) {
        server.Bind(new IPEndPoint(IPAddress.Loopback, 0));
        server.ReceiveTimeout = 2000;
        int stand = 0;
        Func<double> clock = () => {
          if (Interlocked.Exchange(ref stand, 0) == 1) { stands.Set(); goOn.Wait(5000); }
          return Clock.Now();
        };
        using (var rt = new Realtime((IPEndPoint)server.LocalEndPoint, 1, 4, clock)) {
          EndPoint from = new IPEndPoint(IPAddress.Any, 0);
          server.ReceiveFrom(new byte[2048], ref from);
          ulong tick = 0;
          Func<double> send = () => {
            tick++;
            using (var m = new MemoryStream()) {
              ProtoBuf.Serializer.Serialize(m, Snap(tick, 4, Moving(1, tick * Dt, 0)));
              double at = Clock.Now();
              server.SendTo(m.ToArray(), from);
              return at;
            }
          };
          var got = new List<Arrival>();
          Func<int, bool> have = count => {
            for (int i = 0; i < 400 && got.Count < count; i++) { rt.Drain(got); Thread.Sleep(5); }
            return got.Count == count;
          };
          // One through first: the thread has begun, and looks at the socket.
          send();
          if (!have(1)) return "a snapshot not received";
          got.Clear();
          Interlocked.Exchange(ref stand, 1);
          if (!stands.Wait(5000)) return "the receive thread never read its clock";
          var sent = new List<double>();
          for (int i = 0; i < 5; i++) { sent.Add(send()); Thread.Sleep(20); }
          goOn.Set();
          if (!have(5)) return F("{0} snapshots handed on, not 5", got.Count);
          for (int i = 0; i < 5; i++)
            if (got[i].Since > sent[i] || got[i].At < sent[i])
              return F("sent {0} s before it was read, the thread standing, it is said to have come at most {1} s before", got[i].At - sent[i], got[i].At - got[i].Since);
          // A loaded machine may make the thread stand on its own: not every time.
          for (int i = 0; i < 20; i++) {
            Thread.Sleep(50);
            got.Clear();
            send();
            if (!have(1)) return "a snapshot not received";
            if (got[0].Since == got[0].At) return null;
          }
          return "the thread stood once, and nothing is ever on time again";
        }
      }
    }

    // The socket, on the loopback: a stand-in server's socket sends
    // snapshots, garbage, and (from another address) a stranger's
    // snapshot; the receive thread hands on the snapshots alone, stamped
    // between the sending and the draining, and counts the garbage.
    // Packets carry the key and epoch, the newest sample first with at
    // most the three before it; samples the server has passed are let go,
    // and a new epoch forgets them all.
    public static string Socket() {
      using (var server = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp))
      using (var stranger = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp)) {
        server.Bind(new IPEndPoint(IPAddress.Loopback, 0));
        stranger.Bind(new IPEndPoint(IPAddress.Loopback, 0));
        server.ReceiveTimeout = 2000;
        const ulong key = 0xDEADBEEF12345678UL;
        using (var rt = new Realtime((IPEndPoint)server.LocalEndPoint, key, 4)) {
          var buf = new byte[2048];
          EndPoint from = new IPEndPoint(IPAddress.Any, 0);
          int n = server.ReceiveFrom(buf, ref from);
          ClientPacket hello;
          using (var m = new MemoryStream(buf, 0, n)) hello = ProtoBuf.Serializer.Deserialize<ClientPacket>(m);
          if (hello.SessionKey != key || hello.Epoch != 4 || hello.Samples.Count != 0) return "the first packet is not an empty one with the key and epoch";

          double before = Clock.Now();
          byte[] snap;
          using (var m = new MemoryStream()) { ProtoBuf.Serializer.Serialize(m, Snap(10, 4, Moving(1, 0.2, 0))); snap = m.ToArray(); }
          stranger.SendTo(snap, from);
          server.SendTo(new byte[] { 0xff, 0xff, 0xff }, from);
          server.SendTo(snap, from);
          server.SendTo(new byte[0], from);
          var got = new List<Arrival>();
          for (int i = 0; i < 200 && (got.Count < 1 || rt.Malformed < 1); i++) { Thread.Sleep(5); rt.Drain(got); }
          Thread.Sleep(50);
          rt.Drain(got);
          double after = Clock.Now();
          if (got.Count != 1) return F("{0} snapshots handed on, not 1", got.Count);
          if (got[0].At < before || got[0].At > after) return "the arrival stamp is not between sending and draining";
          if (rt.Malformed < 1) return "the garbage was not counted";

          for (ulong t = 100; t < 106; t++) rt.Send(new ControlSample { Tick = t, Pitch = t, Vessel = 1 });
          ClientPacket last = null;
          // One packet a sample sent, the last carrying the newest.
          for (int i = 0; i < 6; i++) {
            n = server.ReceiveFrom(buf, ref from);
            using (var m = new MemoryStream(buf, 0, n)) last = ProtoBuf.Serializer.Deserialize<ClientPacket>(m);
          }
          if (last.SessionKey != key || last.Epoch != 4) return "a packet without the key or epoch";
          if (last.Samples.Count != Realtime.Repeat + 1) return F("{0} samples in a packet", last.Samples.Count);
          for (int i = 0; i < last.Samples.Count; i++) if (last.Samples[i].Tick != 105 - (ulong)i) return "samples not newest first, one a tick";
          // Samples the server has applied are let go, a few kept; while it
          // applies none, those 1000 ticks behind it.
          Func<ulong, ulong, string> forget = (tick, applied) => {
            Snapshot a = Snap(tick, 4, Moving(1, tick * Dt, 0));
            a.LastInputTick = applied;
            byte[] bytes;
            using (var m = new MemoryStream()) { ProtoBuf.Serializer.Serialize(m, a); bytes = m.ToArray(); }
            server.SendTo(bytes, from);
            var drained = new List<Arrival>();
            for (int i = 0; i < 200 && drained.Count == 0; i++) { Thread.Sleep(5); rt.Drain(drained); }
            return drained.Count == 1 ? null : "a snapshot not received";
          };
          string f1 = forget(106, 104);
          if (f1 != null) return f1;
          if (rt.Sent.Count != 6) return F("{0} samples kept after the server applied tick 104", rt.Sent.Count);
          string f2 = forget(1200, 0);
          if (f2 != null) return f2;
          if (rt.Sent.Count != 0) return F("{0} samples kept 1000 ticks on", rt.Sent.Count);
          rt.Send(new ControlSample { Tick = 1300, Vessel = 1 });
          rt.Epoch = 5;
          if (rt.Sent.Count != 0) return "a new epoch kept the old samples";
        }
      }
      return null;
    }
  }
}
