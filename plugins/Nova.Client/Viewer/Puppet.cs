using System;
using System.Collections.Generic;
using System.Net;
using Nova.Client.Viewer;
using UnityEngine;
using P = Nova.Protocol.Control;
using R = Nova.Protocol.Realtime;

namespace Nova.Client {

  // Runs the viewer first in every frame (DefaultExecutionOrder −10000,
  // before stock's own Updates): the scene's structure brought up to date
  // from the control channel, then every puppet placed and KSP's UT set
  // from the real-time channel's playout, then the player's input sent.
  // Added to NovaClient's own object, which lives for the whole game.
  [DefaultExecutionOrder(-10000)]
  sealed class ViewerDriver : MonoBehaviour {
    void Update() {
      NovaClient nova = NovaClient.Instance;
      if (nova != null) nova.ViewerUpdate();
    }

    void LateUpdate() {
      NovaClient nova = NovaClient.Instance;
      if (nova != null) nova.ViewerLate();
    }
  }

  // KSP as a viewer (specs/architecture.md §5.11, D31; design 2026-12-17
  // server physics §5.7; the viewer notes, docs/research/2026-12-17-ksp-as-
  // networked-viewer.md): every materialised vessel is a puppet, held
  // packed with stock's own placement and orbit updates off, placed each
  // frame from the server's stream; the flown one predicted ahead of it
  // (Prediction); KSP's UT set to the playout's, so the bodies, the map
  // view and the navball follow the server's clock.
  //
  // The frame rule: a pose is in the server's inertial frame at its own UT.
  // It is turned to body-fixed at that UT, then back by the meridian KSP
  // draws the body at, and mapped into Unity's world by Frames (the axis
  // swap and Planetarium's inverse rotation), relative to body.position,
  // which is read fresh each frame: so floating-origin shifts and
  // Krakensbane cannot leave a puppet behind, and the ground under it is
  // where the server's is whatever the two clocks say.
  //
  // Pause and warp are the server's (SetPaused, SetWarp; Patches.cs 38-39):
  // stock's warp keys and buttons ask, and stock's warp display follows the
  // rate the snapshots carry. While KSP is paused nothing is sent or drawn;
  // when it resumes the clocks restart (Playout.Restart): the server's time
  // stood while the wall ran on.
  public sealed partial class NovaClient {
    Realtime realtime;
    readonly Playout playout = new Playout();

    // The newest snapshot's motion of vessel `id` on this timeline, or null
    // (for effects: Effects.Air).
    internal R.VesselMotion NewestMotion(uint id) {
      R.Snapshot s = playout.Newest;
      if (s == null || s.Epoch != epoch) return null;
      foreach (R.VesselMotion m in s.Vessels) if (m.Vessel == id) return m;
      return null;
    }
    Prediction prediction;
    readonly List<Arrival> arrivals = new List<Arrival>();
    readonly List<uint> drawnIds = new List<uint>();
    long restartsSeen;
    bool viewerPaused;
    // The wall this frame is drawn for.
    double viewerNow;
    // What becomes of stock's warp changes (Viewer/Warp.cs).
    readonly WarpRule warpRule = new WarpRule();
    // Who is calling stock's TimeWarp.setRate now (Patches.cs 39): the
    // viewer itself while it shows the server's rate, the player while a
    // warp key or button is handled, stock otherwise.
    internal WarpSource WarpCaller = WarpSource.Stock;

    // TEST HOOKS ONLY (op=input): the player's input to send instead of
    // stock's (pitch, yaw, roll, x, y, z in the wire's axes), until cleared.
    double[] inputOverride;

    // What each puppet was last placed at, for op=placement.
    sealed class Placed {
      public ulong Revision;
      public uint Body;
      public double Ut, Tau;
      public Vector3d Inertial, Velocity, Correction;
      public PoseMode Mode;
      public int Frame;
    }
    readonly Dictionary<uint, Placed> lastPlaced = new Dictionary<uint, Placed>();
    // Read back from stock in LateUpdate (op=placement).
    readonly Dictionary<uint, Dictionary<string, object>> readBack = new Dictionary<uint, Dictionary<string, object>>();

    // The real-time channel for this Welcome: the same host as the control
    // connection, its port and key from the Welcome.
    void OpenRealtime(P.Welcome w) {
      if (w.RealtimePort == 0) {
        Log.Warn("the server gave no real-time channel: nothing will move");
        return;
      }
      if (realtime == null) {
        realtime = new Realtime(new IPEndPoint(connection.RemoteAddress, (int)w.RealtimePort), w.SessionKey, epoch);
        prediction = new Prediction(playout, realtime.Sent, MuOf);
      } else {
        realtime.NewSession(w.SessionKey, epoch);
      }
      Log.Info("real-time channel to " + connection.RemoteAddress + ":" + w.RealtimePort);
    }

    void CloseRealtime() {
      if (realtime != null) realtime.Dispose();
      realtime = null;
    }

    // The server's tick (Snapshot.tick) that vessels are drawn at in this
    // frame, all but one flown clear of the ground, which is drawn ahead of
    // it. Before any snapshot, past every tick.
    internal double ShownTick => double.IsNaN(playout.Tau) ? double.PositiveInfinity : playout.Tau / PlayoutSettings.Dt + 1e-6;

    // A body's μ by the snapshots' index (KSP's own, as the install
    // reported); negative for one KSP does not have.
    static double MuOf(uint body) =>
      FlightGlobals.Bodies != null && body < FlightGlobals.Bodies.Count ? FlightGlobals.Bodies[(int)body].gravParameter : -1;

    // A new timeline (ResetTimeline): the playout and the samples sent are
    // the old one's.
    void ViewerTimeline(uint e) {
      playout.SetEpoch(e);
      if (realtime != null) realtime.Epoch = e;
      lastPlaced.Clear();
    }

    // ---- Each frame ---------------------------------------------------------

    internal void ViewerUpdate() {
      // The control channel first: directives and PartUpdates that came
      // before the snapshots placed now.
      Drain();
      if (!Active) return;
      TerrainUpdate();
      if (realtime == null) return;
      bool flight = HighLogic.LoadedSceneIsFlight;
      if (flight) {
        RunDirectives();
        Converge();
        RunDirectives();
        FollowActive();
        MirrorControl();
      }
      double now = viewerNow = Clock.Now();
      arrivals.Clear();
      realtime.Drain(arrivals);
      bool paused = flight && FlightDriver.Pause;
      if (paused) {
        // Nothing is ticked, sent or drawn; what the server did before the
        // pause reached it is still taken in.
        foreach (Arrival a in arrivals) playout.Observe(a);
        viewerPaused = true;
        return;
      }
      if (viewerPaused) {
        viewerPaused = false;
        RestartClocks();
      }
      if (!HighLogic.LoadedSceneHasPlanetarium || sceneLoading || !desiredApplied) {
        foreach (Arrival a in arrivals) playout.Observe(a);
        realtime.Ping();
        return;
      }

      foreach (KeyValuePair<uint, P.VesselControlState> kv in controlStates) prediction.Sas[kv.Key] = kv.Value.Sas;
      drawnIds.Clear();
      if (flight) {
        foreach (LiveVessel lv in live.Values) {
          playout.Structure[lv.Id] = lv.Revision;
          if (lv.Vessel != null) drawnIds.Add(lv.Id);
        }
      }
      uint flown = flight ? serverActive : 0;
      Dictionary<uint, Drawn> drawn = playout.Frame(now, arrivals, drawnIds, prediction, flown);
      if (tracking) foreach (Arrival a in arrivals) if (a.Snapshot.Epoch == epoch && heard.Count < 20000) heard.Add(SnapshotRecord(a.Snapshot));
      if (playout.Restarts != restartsSeen) {
        restartsSeen = playout.Restarts;
        realtime.Forget();
      }

      // KSP's UT is the playout's, and stands while its drawing does.
      double ut = playout.Ut;
      if (Num.IsFinite(ut)) {
        Planetarium.SetUniversalTime(ut);
        // Outside flight stock does not turn the bodies; in flight they
        // are drawn at this UT.
        if (flight) Planetarium.fetch.UpdateCBs();
      }
      R.Snapshot newest = playout.Newest;
      if (newest != null) FollowWarp(newest.WarpRate);

      if (flight) {
        OrbitPhysicsManager.HoldVesselUnpack(2);
        foreach (LiveVessel lv in live.Values) {
          if (lv.Vessel == null || lv.Vessel.state == Vessel.State.DEAD) continue;
          HoldAsPuppet(lv.Vessel);
          if (drawn.TryGetValue(lv.Id, out Drawn d) && d.Revision == lv.Revision) Place(lv, d);
        }
      }
      SendInput(now, flown);
    }

    // The server's clock starts again after holding: what was measured of
    // it, and the samples sent for it, are of another clock.
    void RestartClocks() {
      playout.Restart();
      restartsSeen = playout.Restarts;
      if (realtime != null) realtime.Forget();
      if (prediction != null) prediction.Restart();
    }

    // Stock's own handling of a vessel kept off a puppet, every frame:
    // packed (on rails), its orbit and its placement on rails not stock's.
    static void HoldAsPuppet(Vessel v) {
      if (v.loaded && !v.packed) v.GoOnRails();
      if (v.precalc != null) {
        v.precalc.updateOrbit = false;
        v.precalc.railsSetPosRot = false;
      }
    }

    // The meridian KSP draws `body` at now, radians.
    internal static double DrawnMeridian(CelestialBody body) =>
      body.rotates && body.rotationPeriod != 0.0 ? body.rotationAngle * Math.PI / 180.0 : Frames.MeridianAngle(body, Planetarium.GetUniversalTime());

    // Put a puppet where the frame rule says `d` is.
    void Place(LiveVessel lv, Drawn d) {
      Vessel v = lv.Vessel;
      if (FlightGlobals.Bodies == null || d.Body >= FlightGlobals.Bodies.Count) return;
      CelestialBody body = FlightGlobals.Bodies[(int)d.Body];
      Vector3d inertial = new Vector3d(d.Pose.Position.X, d.Pose.Position.Y, d.Pose.Position.Z);
      Vector3d velocity = new Vector3d(d.Pose.Velocity.X, d.Pose.Velocity.Y, d.Pose.Velocity.Z);
      Quat q = d.Pose.Rotation;
      PlaceAt(v, body, inertial, velocity, new Frames.Quat(q.X, q.Y, q.Z, q.W), d.Ut);
      lastPlaced[lv.Id] = new Placed { Revision = d.Revision, Body = d.Body, Ut = d.Ut, Tau = d.Tau, Inertial = inertial, Velocity = velocity, Mode = d.Mode, Frame = Time.frameCount, Correction = new Vector3d(d.Correction.X, d.Correction.Y, d.Correction.Z) };
      stats.Placements++;
    }

    // How far a vessel is drawn from where the newest snapshot has it over the
    // ground, in the world's axes. False where there is none of it.
    internal static bool DrawnAhead(Vessel vessel, out Vector3d ahead) {
      ahead = Vector3d.zero;
      NovaClient nova = Instance;
      uint id = nova != null ? nova.ServerIdOf(vessel) : 0;
      R.VesselMotion m = id != 0 ? nova.NewestMotion(id) : null;
      if (m == null || !nova.lastPlaced.TryGetValue(id, out Placed p) || m.Body != p.Body) return false;
      CelestialBody body = FlightGlobals.Bodies[(int)p.Body];
      Vector3d newest = new Vector3d(m.Position.X, m.Position.Y, m.Position.Z);
      double drawn = DrawnMeridian(body);
      ahead = Frames.DirectionToWorld(Frames.RotateZ(p.Inertial, drawn - Frames.MeridianAngle(body, p.Ut)) - Frames.RotateZ(newest, drawn - Frames.MeridianAngle(body, nova.playout.Newest.Ut)));
      return true;
    }

    // A landing leg as its vessel was last placed: how far out its motor has
    // it, 0..1, and how far the ground has its strut in, m. False before
    // the server has said anything of it.
    internal static bool LegDrawn(Part part, out float position, out float pressed) {
      position = pressed = 0f;
      NovaClient nova = Instance;
      if (nova == null || part.vessel == null) return false;
      uint id = nova.ServerIdOf(part.vessel);
      double ut = Planetarium.GetUniversalTime();
      if (id != 0 && nova.lastPlaced.TryGetValue(id, out Placed p)) {
        ut = p.Ut;
        if (nova.playout.Leg(id, p.Tau, part.persistentId, out double x, out double y)) {
          position = (float)x;
          pressed = (float)Math.Max(0.0, y);
          return true;
        }
      }
      P.PartOutput output = Output(part.persistentId);
      if (output == null || output.Deploy == null) return false;
      position = (float)(output.Deploy.Value + output.Deploy.Rate * Math.Max(0.0, ut - output.Deploy.Ut));
      return true;
    }

    // How a vessel moves through the air as it was last placed, in the
    // world's axes, m/s: the air turns with the body. False for a vessel
    // that has not been placed.
    internal static bool ThroughAir(Vessel vessel, out Vector3d motion) {
      motion = Vector3d.zero;
      NovaClient nova = Instance;
      CelestialBody body = vessel.mainBody;
      if (nova == null || body == null || !nova.lastPlaced.TryGetValue(nova.ServerIdOf(vessel), out Placed p)) return false;
      double spin = Frames.SpinRate(body);
      var through = new Vector3d(p.Velocity.x + spin * p.Inertial.y, p.Velocity.y - spin * p.Inertial.x, p.Velocity.z);
      motion = Frames.DirectionToWorld(Frames.RotateZ(through, DrawnMeridian(body) - Frames.MeridianAngle(body, p.Ut)));
      return true;
    }

    // Place `v` at an inertial position, velocity and attitude of the
    // server's frame at `ut`: body-fixed at `ut`, turned to the meridian
    // KSP draws, into the world from body.position. Its orbit is set from
    // the same state, so that the map view, the navball and stock's
    // situation follow; its surface coordinates likewise.
    static void PlaceAt(Vessel v, CelestialBody body, Vector3d inertial, Vector3d velocity, Frames.Quat rotation, double ut) {
      double turn = DrawnMeridian(body) - Frames.MeridianAngle(body, ut);
      Vector3d rel = Frames.DirectionToWorld(Frames.RotateZ(inertial, turn));
      Vector3d world = body.position + rel;
      Quaternion rot = Frames.RotationToWorld(Frames.Quat.AboutZ(turn) * rotation);
      v.SetRotation(rot, false);
      v.SetPosition(world, true);
      Vector3d vel = Frames.DirectionToWorld(Frames.RotateZ(velocity, turn));
      if (v.orbitDriver != null) {
        v.orbit.UpdateFromStateVectors(rel.xzy, vel.xzy, body, Planetarium.GetUniversalTime());
        v.orbitDriver.pos = rel;
        v.orbitDriver.vel = vel;
      }
      body.GetLatLonAlt(world, out double latitude, out double longitude, out double altitude);
      v.latitude = latitude;
      v.longitude = longitude;
      v.altitude = altitude;
      v.srfRelRotation = Quaternion.Inverse(body.bodyTransform.rotation) * rot;
    }

    // ---- Input ---------------------------------------------------------------

    // The player's controls for the flown vessel, tagged with the tick they
    // are for and sent with the three before them (architecture §5.1); a
    // packet with none where nothing is flown.
    void SendInput(double now, uint flown) {
      ulong? tick = Realtime.Tag(playout, now);
      if (flown == 0 || tick == null || !HighLogic.LoadedSceneIsFlight || !live.ContainsKey(flown)) {
        realtime.Ping();
        return;
      }
      realtime.Send(ReadInput(tick.Value, flown));
    }

    // The player's input for the active vessel (specs/design/control.md
    // CTL-6): stock's raw input state, before fly-by-wire, less its trims
    // (Nova has no trim yet). Pitch, yaw and roll are stock's own. KSP's
    // translation state is turned into the control point's protocol axes
    // (proto/nova_realtime.proto ControlSample; the control point is the
    // vessel's reference transform, MirrorControl). Read from
    // FlightInputHandler and ModuleRCS: stock pushes the vessel the way
    // opposite to ReferenceTransform.rotation * (X, Z, Y), and the keys give
    //   TRANSLATE_RIGHT X = -1, toward the reference's Unity +x;
    //   TRANSLATE_UP    Y = +1, toward its Unity -z (KSP's dorsal side);
    //   TRANSLATE_FWD   Z = -1, toward its Unity +y (the nose).
    // The wire's x, y, z are along the reference's protocol +x, +y, +z,
    // which are Unity's +x, +z, +y: so x = -X, y = -Y, z = -Z. The
    // protocol's +y (Unity's +z) is KSP's ventral side: the up key is y < 0.
    R.ControlSample ReadInput(ulong tick, uint vessel) {
      FlightCtrlState input = FlightInputHandler.state;
      var s = new R.ControlSample { Tick = tick, Vessel = vessel, Throttle = input.mainThrottle };
      if (inputOverride != null) {
        s.Pitch = (float)inputOverride[0];
        s.Yaw = (float)inputOverride[1];
        s.Roll = (float)inputOverride[2];
        s.X = (float)inputOverride[3];
        s.Y = (float)inputOverride[4];
        s.Z = (float)inputOverride[5];
        return s;
      }
      s.Pitch = input.pitch - input.pitchTrim;
      s.Yaw = input.yaw - input.yawTrim;
      s.Roll = input.roll - input.rollTrim;
      s.X = -input.X;
      s.Y = -input.Y;
      s.Z = -input.Z;
      return s;
    }

    // ---- Pause and warp: the server's -------------------------------------------

    // The player paused or resumed (FlightDriver.SetPause, Patches.cs 38):
    // the server's clock is asked to stop or run.
    bool askedPaused;
    internal void AskPaused(bool paused) {
      askedPaused = paused;
      Send("set_paused", new P.Command { SetPaused = new P.SetPaused { Paused = paused } });
    }

    // A new scene: stock's warp starts at 1x, and a pause asked for in the
    // scene left (its menu's way out) is over.
    void ViewerSceneReady() {
      if (askedPaused && !FlightDriver.Pause) AskPaused(false);
    }

    // Stock's setRate was called for `rate` (Patches.cs 39): whether it may
    // go ahead. The player's own change is asked of the server (once per
    // rate until the server's changes); nothing of stock's own is.
    internal bool StockWarp(double rate) {
      WarpSource source = WarpCaller;
      double? ask = warpRule.Request(source, rate);
      if (ask.HasValue) setWarpsSent++;
      if (ask.HasValue)
        Send("set_warp", new P.Command { SetWarp = new P.SetWarp { Rate = ask.Value } },
          r => { if (r.Status != P.Status.StatusOk) Tell("Cannot warp: " + r.Message); });
      return WarpRule.StockMayChange(source);
    }

    static readonly System.Reflection.MethodInfo StockSetRate =
      HarmonyLib.AccessTools.Method(typeof(TimeWarp), "setRate", new[] { typeof(int), typeof(bool), typeof(bool), typeof(bool), typeof(bool) });

    // Stock's warp display set to the server's rate, until stock has
    // taken it (retried at most once a second while it refuses).
    void FollowWarp(double rate) {
      TimeWarp tw = TimeWarp.fetch;
      if (tw == null || !(rate > 0)) return;
      warpRule.ServerRate(rate);
      WarpRule.Display(rate, tw.physicsWarpRates, tw.warpRates, out bool physics, out int index);
      TimeWarp.Modes mode = physics ? TimeWarp.Modes.LOW : TimeWarp.Modes.HIGH;
      bool Shows() => tw.current_rate_index == index && (index == 0 || tw.Mode == mode);
      double now = Clock.Now();
      if (!warpRule.ShouldShow(Shows(), now)) return;
      WarpCaller = WarpSource.Follow;
      try {
        tw.Mode = mode;
        StockSetRate.Invoke(tw, new object[] { index, true, false, true, false });
      } catch (Exception e) {
        Log.Warn("could not show the server's warp of " + rate + "x: " + e.Message);
      } finally {
        WarpCaller = WarpSource.Stock;
      }
      warpRule.Shown(Shows(), now);
    }

    // ---- Read back (op=placement) ----------------------------------------------

    // After everything else ran this frame (stock's vessel code, the
    // camera, the floating origin): where stock has each puppet's root
    // part, as latitude, longitude and altitude, against where the pose it
    // was placed from is at its UT (Frames.Surface): the frame rule
    // checked end to end (Task 16's viewer/placement).
    internal void ViewerLate() {
      if (!Active || !HighLogic.LoadedSceneIsFlight || !FlightGlobals.ready) return;
      Observe();
      if (tracking && frames.Count < 20000)
        frames.Add(new Dictionary<string, object> { ["frame"] = Time.frameCount, ["stands"] = viewerPaused || playout.Hold.Holding });
      foreach (LiveVessel lv in live.Values) {
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD || v.rootPart == null || !lastPlaced.TryGetValue(lv.Id, out Placed p)) continue;
        if (tracking && p.Frame == Time.frameCount && tracked.Count < 20000)
          tracked.Add(new Dictionary<string, object> {
            ["frame"] = Time.frameCount, ["real"] = viewerNow, ["velocity"] = Triple(p.Velocity.x, p.Velocity.y, p.Velocity.z), ["scene_ut"] = Planetarium.GetUniversalTime(),
            ["newest_ut"] = playout.Newest != null ? playout.Newest.Ut : p.Ut,
            ["vessel"] = lv.Id, ["ut"] = p.Ut, ["body"] = p.Body, ["mode"] = p.Mode.ToString(),
            ["position"] = Triple(p.Inertial.x, p.Inertial.y, p.Inertial.z),
            ["rotation"] = DrawnRotation(v, p),
            // As Unity has it, of the part the vessel is controlled from.
            ["reference"] = Four(v.ReferenceTransform.rotation),
            ["correction"] = Triple(p.Correction.x, p.Correction.y, p.Correction.z),
          });
        if (FlightGlobals.Bodies == null || p.Body >= FlightGlobals.Bodies.Count) continue;
        CelestialBody body = FlightGlobals.Bodies[(int)p.Body];
        Vector3d at = v.rootPart.transform.position;
        double lat = body.GetLatitude(at), lon = body.GetLongitude(at), alt = body.GetAltitude(at);
        Frames.Surface(body, p.Inertial, p.Ut, out double tLat, out double tLon, out double tAlt);
        // The distance between the two on the body, metres.
        Vector3d a = body.GetRelSurfacePosition(lat, lon, alt), b = body.GetRelSurfacePosition(tLat, tLon, tAlt);
        readBack[lv.Id] = new Dictionary<string, object> {
          ["vessel"] = lv.Id,
          ["ut"] = p.Ut,
          ["scene_ut"] = Planetarium.GetUniversalTime(),
          ["mode"] = p.Mode.ToString(),
          ["latitude"] = lat, ["longitude"] = lon, ["altitude"] = alt,
          ["server_latitude"] = tLat, ["server_longitude"] = tLon, ["server_altitude"] = tAlt,
          ["error_m"] = (a - b).magnitude,
          ["packed"] = v.packed,
          ["frame"] = Time.frameCount,
        };
      }
    }

    // TEST HOOKS ONLY (op=track, op=tracked, op=heard, op=frames): every pose a puppet
    // was placed at, frame by frame, in the server's inertial frame at its
    // UT, with the attitude its root part's transform has and the correction
    // still in it (Drawn.Correction); every snapshot that arrived
    // meanwhile; and every frame KSP drew, puppets or none, with whether the
    // picture stood in it (paused, or held from a stage), when a puppet
    // left alone is where it belongs.
    bool tracking;
    readonly List<object> tracked = new List<object>();
    readonly List<object> heard = new List<object>();
    readonly List<object> frames = new List<object>();

    // The attitude KSP draws `v` at, read off its root part's transform and
    // taken back to the server's inertial frame at the UT it was placed for
    // (PlaceAt, the other way).
    static List<object> DrawnRotation(Vessel v, Placed p) {
      if (FlightGlobals.Bodies == null || p.Body >= FlightGlobals.Bodies.Count) return null;
      CelestialBody body = FlightGlobals.Bodies[(int)p.Body];
      double turn = DrawnMeridian(body) - Frames.MeridianAngle(body, p.Ut);
      Frames.Quat q = Frames.Quat.AboutZ(-turn) * Frames.RotationToInertial(v.rootPart.transform.rotation);
      return new List<object> { q.X, q.Y, q.Z, q.W };
    }

    object HookTrack(Dictionary<string, object> args) {
      tracking = Text(args, "on", "true").ToLowerInvariant() == "true";
      if (tracking) {
        tracked.Clear();
        heard.Clear();
        frames.Clear();
      }
      return tracking;
    }

    object HookFrames() {
      var list = new List<object>(frames);
      frames.Clear();
      return list;
    }

    object HookHeard() {
      var list = new List<object>(heard);
      heard.Clear();
      return list;
    }

    object HookTracked() {
      var list = new List<object>(tracked);
      tracked.Clear();
      return list;
    }

    // TEST HOOKS ONLY: SetWarp commands sent (op=status `set_warps_sent`).
    long setWarpsSent;

    // TEST HOOKS ONLY: whether `lv` was last placed from the stream of this
    // timeline at the structure KSP holds for it.
    bool PlacedNow(LiveVessel lv) =>
      lastPlaced.TryGetValue(lv.Id, out Placed p) && p.Revision == lv.Revision;

    // TEST HOOKS ONLY: whether the server's newest snapshot of this
    // timeline says its physics holds the flown vessel `id`: the response
    // model, which it carries only for a vessel in its physics and not held
    // for its ground.
    bool ServerPhysicsHolds(uint id) {
      R.Snapshot s = playout.Newest;
      return id != 0 && s != null && s.Epoch == epoch && s.Response != null && s.Response.Vessel == id;
    }

    // TEST HOOKS ONLY: the driver's flight_ready for a viewer
    // (plugins/Nova.TestDriver, Commands.Ready). The flight is ready to act
    // in when the vessel KSP flies is the server's active vessel, has been
    // placed from the server's stream at the structure KSP holds, and the
    // server's physics holds it.
    internal bool ViewerFlightReady() {
      if (!Active || !HighLogic.LoadedSceneIsFlight || sceneLoading || !desiredApplied || serverActive == 0) return false;
      if (!live.TryGetValue(serverActive, out LiveVessel lv) || lv.Vessel == null || lv.Vessel != FlightGlobals.ActiveVessel) return false;
      return PlacedNow(lv) && ServerPhysicsHolds(serverActive);
    }

    static List<object> Four(Quaternion q) => new List<object> { q.x, q.y, q.z, q.w };
    static List<object> Triple(double x, double y, double z) => new List<object> { x, y, z };

    // What a pilot outside KSP flies on (TestHooks, `fly`).
    object HookPilotView() {
      R.Snapshot s = playout.Newest;
      int sent = realtime != null ? realtime.Sent.Count : 0;
      return new Dictionary<string, object> {
        ["snapshot"] = s != null ? Encoded(s) : null,
        ["tag"] = sent > 0 ? realtime.Sent.Keys[sent - 1] : 0ul,
      };
    }

    object HookSnapshot() => playout.Newest != null ? SnapshotRecord(playout.Newest) : null;

    Dictionary<string, object> SnapshotRecord(R.Snapshot s) {
      var vessels = new List<object>();
      foreach (R.VesselMotion m in s.Vessels) {
        vessels.Add(new Dictionary<string, object> {
          ["vessel"] = m.Vessel,
          ["revision"] = m.StructureRevision,
          ["body"] = m.Body,
          ["position"] = m.Position != null ? Triple(m.Position.X, m.Position.Y, m.Position.Z) : null,
          ["velocity"] = m.Velocity != null ? Triple(m.Velocity.X, m.Velocity.Y, m.Velocity.Z) : null,
          ["rotation"] = m.Rotation != null ? new List<object> { m.Rotation.X, m.Rotation.Y, m.Rotation.Z, m.Rotation.W } : null,
          ["angular_velocity"] = m.AngularVelocity != null ? Triple(m.AngularVelocity.X, m.AngularVelocity.Y, m.AngularVelocity.Z) : null,
          ["acceleration"] = m.Acceleration != null ? Triple(m.Acceleration.X, m.Acceleration.Y, m.Acceleration.Z) : Triple(0, 0, 0),
          ["cut"] = m.Cut,
        });
      }
      R.ResponseModel r = s.Response;
      return new Dictionary<string, object> {
        ["tick"] = s.Tick,
        ["ut"] = s.Ut,
        ["epoch"] = s.Epoch,
        ["current_epoch"] = epoch,
        ["warp_rate"] = s.WarpRate,
        ["vessels"] = vessels,
        ["response"] = r == null ? null : new Dictionary<string, object> {
          ["vessel"] = r.Vessel,
          ["mass"] = r.Mass,
          // The force on it, inertial frame, N, gravity aside, for the
          // tick after the snapshot with the controls it last applied.
          ["force"] = r.Force != null ? Triple(r.Force.X, r.Force.Y, r.Force.Z) : Triple(0, 0, 0),
          // Its centre of mass in its root's frame, m.
          ["centre_of_mass"] = r.CentreOfMass != null ? Triple(r.CentreOfMass.X, r.CentreOfMass.Y, r.CentreOfMass.Z) : Triple(0, 0, 0),
          ["contact"] = r.Contact,
          ["supply_limited"] = r.SupplyLimited,
          // Its principal moments of inertia, kg m², and the rotation
          // taking their axes into the root's frame.
          ["inertia"] = r.Inertia != null ? Triple(r.Inertia.X, r.Inertia.Y, r.Inertia.Z) : null,
          ["inertia_axes"] = r.InertiaAxes != null ? new List<object> { r.InertiaAxes.X, r.InertiaAxes.Y, r.InertiaAxes.Z, r.InertiaAxes.W } : null,
          // The player's input the server applied last: pitch, yaw, roll, x, y, z.
          ["controls"] = r.Controls != null ? new List<object> { r.Controls.Pitch, r.Controls.Yaw, r.Controls.Roll, r.Controls.X, r.Controls.Y, r.Controls.Z } : null,
        },
      };
    }

    // The player's warp: with `button`, stock's warp button for `index`
    // (rails rates, as the player clicks it); otherwise stock's setRate for
    // `index` in `mode` (LOW: physics warp, HIGH: rails) marked the
    // player's, as stock's warp keys call it from TimeWarp.Update.
    object HookPlayerWarp(Dictionary<string, object> args) {
      TimeWarp tw = TimeWarp.fetch;
      if (tw == null) throw new InvalidOperationException("no TimeWarp in " + HighLogic.LoadedScene);
      int index = (int)Number(args, "index", 0);
      long before = setWarpsSent;
      if (Text(args, "button", "false").ToLowerInvariant() == "true") {
        var buttons = UnityEngine.Object.FindObjectOfType<KSP.UI.UITimeWarpController>();
        if (buttons == null) throw new InvalidOperationException("no warp buttons in " + HighLogic.LoadedScene);
        HarmonyLib.AccessTools.Method(typeof(KSP.UI.UITimeWarpController), "ClickTimewarp" + index).Invoke(buttons, null);
      } else {
        string mode = Text(args, "mode", "HIGH").ToUpperInvariant();
        WarpCaller = Viewer.WarpSource.Player;
        try {
          tw.Mode = mode == "LOW" ? TimeWarp.Modes.LOW : TimeWarp.Modes.HIGH;
          StockSetRate.Invoke(tw, new object[] { index, true, false, true, false });
        } finally {
          WarpCaller = Viewer.WarpSource.Stock;
        }
      }
      return new Dictionary<string, object> { ["asked"] = setWarpsSent - before, ["set_warps_sent"] = setWarpsSent };
    }

    object HookPlacement() {
      var list = new List<object>();
      foreach (Dictionary<string, object> r in readBack.Values) list.Add(r);
      return new Dictionary<string, object> {
        ["vessels"] = list,
        ["placements"] = stats.Placements,
        ["delay_ms"] = playout.Delay * 1e3,
        ["lead_ms"] = playout.Lead * 1e3,
        ["restarts"] = playout.Restarts,
        ["holds"] = playout.Hold.Holds,
        ["holds_timed_out"] = playout.Hold.TimedOut,
        ["last_hold_ms"] = playout.Hold.LastLength * 1e3,
        ["received"] = playout.Received,
        ["malformed"] = realtime != null ? realtime.Malformed : 0,
        ["flown_fallback"] = prediction != null && serverActive != 0 ? prediction.LastFallback : null,
      };
    }
  }
}
