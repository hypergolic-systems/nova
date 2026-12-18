using System;
using System.Collections.Generic;
using System.Diagnostics;
using UnityEngine;
using P = Nova.Protocol.Control;
using S = Nova.Core.Persistence.Protos;

namespace Nova.Client {

  // Reconcile (specs/architecture.md §7): compare the server's desired world
  // with the live scene.
  //
  //   same id, same structure hash   keep the part tree (the stream places it)
  //   same id, different hash        tear down and materialise
  //   live, not desired              tear down
  //   desired, not live              materialise
  //
  // Quickload and revert arrive here as a Reconcile on a new epoch; nothing
  // about them is special.
  public sealed partial class NovaClient {
    static bool SameHash(byte[] a, byte[] b) {
      if (a == null || b == null || a.Length != b.Length || a.Length == 0) return false;
      for (int i = 0; i < a.Length; i++) if (a[i] != b[i]) return false;
      return true;
    }

    static LiveVessel Describe(P.DesiredVessel desired, Vessel vessel) {
      var lv = new LiveVessel {
        Id = desired.Vessel,
        Vessel = vessel,
        Hash = desired.StructureHash,
        Revision = desired.StructureRevision,
        Situation = desired.Kinematics != null ? desired.Kinematics.Situation : P.Situation.SituationFlying,
      };
      S.VesselStructure structure = desired.Definition != null ? desired.Definition.Structure : null;
      if (structure != null) {
        foreach (S.PartStructure part in structure.Parts) {
          lv.Parts.Add(part.Id);
          lv.Parent[part.Id] = part.ParentIndex >= 0 && part.ParentIndex < structure.Parts.Count ? structure.Parts[part.ParentIndex].Id : 0;
        }
      }
      return lv;
    }

    // The flight scene has just been loaded from this desired world: there
    // is nothing to compare, only the correspondence to record.
    void Adopt(P.Reconcile world) {
      ResetTimeline(world.Epoch);
      TakeOutputs(world);
      TakeAeroModels(world);
      live.Clear();
      foreach (P.DesiredVessel desired in world.Vessels) {
        if (!FlightGlobals.FindVessel(desired.Vessel, out Vessel vessel) || vessel == null) {
          Log.Error("vessel " + desired.Vessel + " was not materialised: KSP has no vessel with that id");
          continue;
        }
        HoldAsMaterialised(vessel);
        HoldAsPuppet(vessel);
        live[desired.Vessel] = Describe(desired, vessel);
      }
      AdoptGhosts(world);
      stats.Materialised += world.Vessels.Count;
      // Offer stock's revert buttons; they are routed to the server.
      FlightDriver.CanRevertToPostInit = true;
      FlightDriver.CanRevertToPrelaunch = false;
      adoptedAt = Time.realtimeSinceStartup;
      Log.Info("flight scene ready on epoch " + world.Epoch + ": " + live.Count + " vessel(s) materialised, " +
        (adoptedAt - sceneRequestedAt).ToString("F2") + " s after the scene was asked for");
    }

    // The outputs a Reconcile carries: mass and thrust as of its UT, held
    // until the frame exchange says otherwise.
    static void TakeOutputs(P.Reconcile world) {
      foreach (P.DesiredVessel desired in world.Vessels)
        foreach (P.PartOutput output in desired.Outputs) outputs[output.Part] = output;
    }

    // The aerodynamic models a Reconcile carries, taken as it is applied
    // (proto/nova_control.proto AeroModel): a model received on another
    // timeline is gone, each vessel's is adopted unless one of a higher
    // serial is held, and a vessel that is not materialised (torn down, or
    // a ghost) keeps none.
    static void TakeAeroModels(P.Reconcile world) {
      Aero.Models.Timeline(world.Epoch);
      var materialised = new HashSet<uint>();
      foreach (P.DesiredVessel desired in world.Vessels) {
        materialised.Add(desired.Vessel);
        Aero.Models.Adopt(desired.Aero, world.Epoch);
      }
      Aero.Models.Keep(materialised);
    }

    // D18, checked: the parts stock built carry the server's ids.
    void Verify(LiveVessel lv) {
      lv.Verified = true;
      Vessel v = lv.Vessel;
      if (v.persistentId != lv.Id) Log.Error("vessel " + lv.Id + " has KSP id " + v.persistentId);
      if (v.parts.Count != lv.Parts.Count) Log.Error("vessel " + lv.Id + " has " + v.parts.Count + " parts in KSP and " + lv.Parts.Count + " on the server");
      foreach (Part part in v.parts)
        if (!lv.Parent.ContainsKey(part.persistentId)) Log.Error("vessel " + lv.Id + ": KSP part " + part.partInfo.name + " has id " + part.persistentId + ", which the server does not know");
    }

    void ReconcileLive(P.Reconcile world) {
      long start = Stopwatch.GetTimestamp();
      int kept = 0, rebuilt = 0, materialised = 0, tornDown = 0, partsReused = 0, partsBuilt = 0;
      bool newTimeline = world.Epoch != epoch;
      if (newTimeline) {
        // A new timeline starts at the server's UT. The bodies are moved to
        // it at once, so that the vessels are placed in this UT's frames;
        // the playout carries the clock on from the new timeline's first
        // snapshot.
        Planetarium.SetUniversalTime(world.Ut);
        Planetarium.fetch.UpdateCBs();
        ResetTimeline(world.Epoch);
      }
      TakeOutputs(world);
      TakeAeroModels(world);

      var wanted = new Dictionary<uint, P.DesiredVessel>();
      foreach (P.DesiredVessel desired in world.Vessels) wanted[desired.Vessel] = desired;

      // The active vessel cannot be destroyed while it is active, so when it
      // must go, its replacement is made active first.
      var doomed = new List<Vessel>();
      foreach (LiveVessel lv in new List<LiveVessel>(live.Values)) {
        bool present = lv.Vessel != null && lv.Vessel.state != Vessel.State.DEAD;
        if (wanted.TryGetValue(lv.Id, out P.DesiredVessel desired) && present && SameHash(lv.Hash, desired.StructureHash)) continue;
        if (wanted.ContainsKey(lv.Id)) rebuilt++; else tornDown++;
        if (present) doomed.Add(lv.Vessel);
        live.Remove(lv.Id);
      }
      if (newTimeline) {
        // Anything else in the scene belongs to the timeline that is gone:
        // pieces of a separation the server never got to answer.
        foreach (Vessel v in FlightGlobals.Vessels)
          if (v != null && v.state != Vessel.State.DEAD && Find(v) == null && !IsGhost(v) && !doomed.Contains(v)) doomed.Add(v);
      }
      foreach (Vessel v in doomed) Release(v);
      // A ghost that is to be materialised gives up its id first.
      foreach (P.DesiredVessel desired in world.Vessels) {
        if (!ghosts.TryGetValue(desired.Vessel, out Vessel ghost)) continue;
        ghosts.Remove(desired.Vessel);
        if (ghost != null && ghost.state != Vessel.State.DEAD) RemoveGhost(ghost);
        stats.GhostsRemoved++;
      }

      foreach (P.DesiredVessel desired in world.Vessels) {
        if (live.TryGetValue(desired.Vessel, out LiveVessel lv)) {
          // On the same timeline the stream goes on placing a kept vessel.
          // A new timeline places it here until its first snapshot.
          lv.Revision = desired.StructureRevision;
          if (newTimeline) Place(lv, desired);
          kept++;
          partsReused += lv.Parts.Count;
          continue;
        }
        try {
          Vessel vessel = Materialiser.Spawn(desired, world.Ut, world.Crews);
          HoldAsMaterialised(vessel);
          HoldAsPuppet(vessel);
          lv = Describe(desired, vessel);
          live[lv.Id] = lv;
          partsBuilt += lv.Parts.Count;
          materialised++;
        } catch (Exception e) {
          Log.Error("could not materialise vessel " + desired.Vessel + ": " + e);
        }
      }
      materialised -= rebuilt;

      if (live.TryGetValue(world.ActiveVessel, out LiveVessel active) && active.Vessel != null) {
        if (FlightGlobals.ActiveVessel != active.Vessel) {
          SwitchingByNova = true;
          try { FlightGlobals.ForceSetActiveVessel(active.Vessel); } finally { SwitchingByNova = false; }
        }
        if (wanted.TryGetValue(world.ActiveVessel, out P.DesiredVessel d)) {
          FlightInputHandler.state.mainThrottle = (float)d.Throttle;
          if (active.Vessel.ctrlState != null) active.Vessel.ctrlState.mainThrottle = (float)d.Throttle;
        }
      } else if (world.Vessels.Count > 0) {
        Log.Warn("the desired world's active vessel " + world.ActiveVessel + " is not in it");
      }
      foreach (Vessel v in doomed) Destroy(v);
      // After the tear-downs: a vessel that is a ghost from here on is made
      // one once its materialised self has given up its id.
      ReconcileGhosts(world, newTimeline);
      placed.Clear();
      foreach (LiveVessel lv in live.Values)
        if (lv.Vessel != null) placed.Add(Sample(lv.Id, lv.Vessel));

      stats.Kept += kept; stats.Rebuilt += rebuilt; stats.Materialised += materialised; stats.TornDown += tornDown;
      stats.PartsReused += partsReused; stats.PartsBuilt += partsBuilt;
      stats.LastKept = kept; stats.LastRebuilt = rebuilt; stats.LastMaterialised = materialised; stats.LastTornDown = tornDown;
      stats.LastPartsReused = partsReused; stats.LastPartsBuilt = partsBuilt;
      stats.LastReconcileMs = (Stopwatch.GetTimestamp() - start) * 1000.0 / Stopwatch.Frequency;
      Log.Info("reconciled on epoch " + world.Epoch + " at UT " + world.Ut.ToString("F2") + ": " + kept + " kept (" + partsReused +
        " parts reused), " + rebuilt + " rebuilt, " + materialised + " materialised (" + partsBuilt + " parts built), " + tornDown +
        " torn down, in " + stats.LastReconcileMs.ToString("F2") + " ms");
    }

    // Tear down, first half: take the vessel's ids out of KSP's registers,
    // so that a replacement carrying the same ids can be built beside it.
    static void Release(Vessel vessel) {
      FlightGlobals.RemoveVessel(vessel);
      vessel.persistentId = 0;
      if (vessel.loaded) foreach (Part part in vessel.parts) part.persistentId = 0;
    }

    // Tear down, second half: destroy the KSP objects.
    static void Destroy(Vessel vessel) {
      if (vessel == null) return;
      if (FlightGlobals.ActiveVessel == vessel) {
        Log.Error("cannot tear down " + vessel.vesselName + ": it is still the active vessel");
        return;
      }
      vessel.Die();
    }

    // Keep, on a new timeline: the part tree stays, and the puppet is put
    // where the desired world says it is at its UT, until the stream
    // places it.
    void Place(LiveVessel lv, P.DesiredVessel desired) {
      Vessel v = lv.Vessel;
      P.Kinematics k = desired.Kinematics;
      if (k == null || FlightGlobals.Bodies == null || k.Body >= FlightGlobals.Bodies.Count) return;
      CelestialBody body = FlightGlobals.Bodies[(int)k.Body];
      Vessel.Situations situation = Frames.Situation(k.Situation);
      lv.Situation = k.Situation;
      v.situation = situation;
      v.Landed = situation == Vessel.Situations.LANDED || situation == Vessel.Situations.PRELAUNCH;
      v.Splashed = situation == Vessel.Situations.SPLASHED;
      HoldAsPuppet(v);
      PlaceAt(v, body, Frames.Vec(k.Position), Frames.Vec(k.Velocity), Frames.FromProto(k.Rotation), Planetarium.GetUniversalTime());
    }
  }
}
