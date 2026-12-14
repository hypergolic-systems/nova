using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // Ghost vessels (specs/architecture.md §7, decision D12): the vessels of
  // the server's world that are not materialised, each a stock Vessel that
  // is never loaded. The server says which they are (Reconcile.ghosts) and
  // where each one's orbit is (SetOrbit, at every sphere-of-influence
  // change its propagation makes). Stock shows them: the map view's icons
  // and orbit lines, the tracking station's list, targets.
  //
  // What stock would do to such a vessel by itself is switched off, vessel
  // by vessel where it can be: it is never loaded however near it comes
  // (its load range is zero; the server materialises it instead), and the
  // two patches in Patches.cs keep stock from moving it to another body or
  // destroying it in an atmosphere, both of which are the server's to do.
  public sealed partial class NovaClient {
    readonly Dictionary<uint, Vessel> ghosts = new Dictionary<uint, Vessel>();
    // The desired world the ghosts in the scene are those of.
    P.Reconcile ghostsFrom;

    public bool IsGhost(Vessel vessel) => vessel != null && ghosts.TryGetValue(vessel.persistentId, out Vessel g) && g == vessel;

    // Any vessel of the server's in the scene, materialised or ghost.
    public bool Knows(Vessel vessel) => vessel != null && (IsGhost(vessel) || Find(vessel) != null);

    // A vessel that stock must never load or unload by itself.
    static readonly VesselRanges.Situation NeverLoad = new VesselRanges.Situation(0f, float.MaxValue, float.MaxValue, 0f);

    static void HoldAsGhost(Vessel vessel) {
      var ranges = new VesselRanges();
      ranges.escaping = ranges.flying = ranges.landed = ranges.orbit = ranges.prelaunch = ranges.splashed = ranges.subOrbital = NeverLoad;
      vessel.vesselRanges = ranges;
    }

    // A materialised vessel is torn down by the server's say, not when
    // stock finds it far away; packing and unpacking stay stock's.
    static void HoldAsMaterialised(Vessel vessel) {
      var ranges = new VesselRanges(vessel.vesselRanges);
      foreach (VesselRanges.Situation s in new[] { ranges.escaping, ranges.flying, ranges.landed, ranges.orbit, ranges.prelaunch, ranges.splashed, ranges.subOrbital }) {
        s.load = 0f;
        s.unload = float.MaxValue;
      }
      vessel.vesselRanges = ranges;
    }

    // The scene has just been loaded from `world`: its ghosts are in it.
    void AdoptGhosts(P.Reconcile world) {
      ghosts.Clear();
      ghostsFrom = world;
      foreach (P.GhostVessel ghost in world.Ghosts) {
        if (!FlightGlobals.FindVessel(ghost.Vessel, out Vessel vessel) || vessel == null) {
          Log.Error("ghost vessel " + ghost.Vessel + " (" + ghost.Name + ") is not in the scene: KSP has no vessel with that id");
          continue;
        }
        HoldAsGhost(vessel);
        ghosts[ghost.Vessel] = vessel;
      }
      stats.GhostsMade += ghosts.Count;
      Log.Info(HighLogic.LoadedScene + " holds " + ghosts.Count + " ghost vessel(s) of the server's world");
    }

    // Bring the scene's ghosts in line with `world`'s: make the ones that
    // are missing, remove the ones that are not in it. A ghost that stays
    // is not touched on the same timeline (its orbit changes by SetOrbit);
    // on a new one every ghost is made again.
    void ReconcileGhosts(P.Reconcile world, bool newTimeline) {
      if (ghostsFrom == world) return;
      ghostsFrom = world;
      var wanted = new Dictionary<uint, P.GhostVessel>();
      foreach (P.GhostVessel ghost in world.Ghosts) wanted[ghost.Vessel] = ghost;
      uint target = TargetId();
      int removed = 0, made = 0;
      foreach (KeyValuePair<uint, Vessel> kv in new List<KeyValuePair<uint, Vessel>>(ghosts)) {
        bool present = kv.Value != null && kv.Value.state != Vessel.State.DEAD;
        if (present && !newTimeline && wanted.ContainsKey(kv.Key)) continue;
        ghosts.Remove(kv.Key);
        if (present) {
          RemoveGhost(kv.Value);
          removed++;
        }
      }
      foreach (P.GhostVessel ghost in world.Ghosts) {
        if (ghosts.ContainsKey(ghost.Vessel)) continue;
        try {
          Vessel vessel = Materialiser.SpawnGhost(ghost, world.Ut);
          HoldAsGhost(vessel);
          ghosts[ghost.Vessel] = vessel;
          made++;
        } catch (Exception e) {
          Log.Error("could not make ghost vessel " + ghost.Vessel + ": " + e);
        }
      }
      stats.GhostsMade += made;
      stats.GhostsRemoved += removed;
      // A target that changed between ghost and materialised is another
      // KSP object now: the player's target is the server's vessel.
      if (target != 0 && TargetId() == 0) Retarget(target);
      if (made + removed > 0)
        Log.Info("ghost vessels: " + made + " made, " + removed + " removed, " + ghosts.Count + " in the scene");
    }

    static void RemoveGhost(Vessel vessel) {
      FlightGlobals.RemoveVessel(vessel);
      vessel.persistentId = 0;
      vessel.Die();
    }

    static uint TargetId() {
      if (!HighLogic.LoadedSceneIsFlight || FlightGlobals.fetch == null) return 0;
      Vessel target = FlightGlobals.fetch.VesselTarget != null ? FlightGlobals.fetch.VesselTarget.GetVessel() : null;
      return target != null && target.state != Vessel.State.DEAD ? target.persistentId : 0;
    }

    void Retarget(uint id) {
      Vessel vessel = null;
      if (ghosts.TryGetValue(id, out Vessel ghost)) vessel = ghost;
      else if (live.TryGetValue(id, out LiveVessel lv)) vessel = lv.Vessel;
      if (vessel == null || vessel == FlightGlobals.ActiveVessel) return;
      FlightGlobals.fetch.SetVesselTarget(vessel, true);
    }

    // The server's orbit for a vessel the scene holds, replacing KSP's own.
    void OnSetOrbit(P.SetOrbit set) {
      stats.SetOrbits++;
      if (set.Orbit == null) return;
      Vessel v = null;
      if (ghosts.TryGetValue(set.Vessel, out Vessel ghost)) v = ghost;
      else if (live.TryGetValue(set.Vessel, out LiveVessel lv)) v = lv.Vessel;
      if (v == null || v.state == Vessel.State.DEAD || v.orbitDriver == null) return;
      // A vessel physics holds, or one standing on the ground, has no orbit
      // to set: by the time this arrived it had come off rails again.
      if (!v.packed || v.LandedOrSplashed) return;
      P.Orbit o = set.Orbit;
      CelestialBody before = v.orbitDriver.referenceBody;
      CelestialBody body = FlightGlobals.Bodies[(int)o.Body];
      v.orbitDriver.orbit.SetOrbit(o.Inclination * 180.0 / Math.PI, o.Eccentricity, o.SemiMajorAxis, o.Lan * 180.0 / Math.PI,
        o.ArgumentOfPeriapsis * 180.0 / Math.PI, o.MeanAnomalyAtEpoch, o.Epoch, body);
      v.orbitDriver.updateFromParameters();
      if (before != body) {
        // What stock does when it changes a vessel's body itself.
        GameEvents.onVesselSOIChanged.Fire(new GameEvents.HostedFromToAction<Vessel, CelestialBody>(v, before, body));
        Log.Info("vessel " + set.Vessel + " (" + v.vesselName + ") is in the sphere of influence of " + body.bodyName + " now, by the server's orbit");
      }
    }

    // ---- What the server tells the player, and holds time warp to ---------

    readonly List<object> notices = new List<object>();
    P.WarpLimit warpLimit;
    int warpLowered;

    void OnNotice(P.Notice notice) {
      Log.Info("notice: " + notice.Text);
      notices.Add(new Dictionary<string, object> { ["text"] = notice.Text, ["ut"] = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : 0.0, ["scene"] = HighLogic.LoadedScene.ToString() });
      if (HighLogic.LoadedSceneIsGame) ScreenMessages.PostScreenMessage(notice.Text, 8f, ScreenMessageStyle.UPPER_CENTER);
    }

    // The greatest warp rate at which an event of a materialised vessel is
    // passed (proto/nova_control.proto, WarpLimit).
    const double EventRate = 50.0;

    // Hold stock's time warp to the server's limit. An event is approached
    // as stock's own warp-to approaches a time: the rate allowed is the one
    // that would reach it in a second, so it steps down as the
    // event nears and passes it at no more than EventRate.
    void EnforceWarpLimit() {
      if (warpLimit == null || TimeWarp.fetch == null || !HighLogic.LoadedSceneHasPlanetarium) return;
      if (TimeWarp.WarpMode != TimeWarp.Modes.HIGH || TimeWarp.CurrentRateIndex <= 0) return;
      float[] rates = TimeWarp.fetch.warpRates;
      double rate = rates[TimeWarp.CurrentRateIndex];
      double allowed = double.PositiveInfinity;
      if (warpLimit.MaxRate > 0) allowed = warpLimit.MaxRate;
      double remaining = warpLimit.Ut - Planetarium.GetUniversalTime();
      if (warpLimit.Ut > 0 && remaining > 0) allowed = Math.Min(allowed, Math.Max(EventRate, remaining));
      if (rate <= allowed) return;
      int index = TimeWarp.CurrentRateIndex;
      while (index > 0 && rates[index] > allowed) index--;
      TimeWarp.SetRate(index, true, false);
      warpLowered++;
      Log.Info("time warp lowered from " + rate + "x to " + rates[index] + "x: " + warpLimit.Reason);
    }
  }
}
