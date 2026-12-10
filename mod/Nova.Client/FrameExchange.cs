using System;
using System.Collections.Generic;
using System.Diagnostics;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The per-frame exchange (docs/architecture.md §5.1): one FrameInput per
  // physics frame, never waiting for an answer, and whatever FrameOutput
  // has arrived applied when it arrives.
  public sealed partial class NovaClient {
    // A server vessel and the KSP object standing for it.
    sealed class LiveVessel {
      public uint Id;
      public Vessel Vessel;
      public byte[] Hash;
      // Server order: root first, parents before children.
      public List<uint> Parts = new List<uint>();
      public Dictionary<uint, uint> Parent = new Dictionary<uint, uint>();
      public P.Situation Situation;
      public bool Packed;
      public bool Verified;
    }

    // The timeline the client is on: the epoch of the last Reconcile applied.
    uint epoch;
    ulong seq;
    ulong lastOutputSeq;
    bool pauseReported;
    float sceneRequestedAt;

    readonly Dictionary<uint, LiveVessel> live = new Dictionary<uint, LiveVessel>();
    // KSP vessels made by a separation the server has not answered yet.
    readonly List<Vessel> limbo = new List<Vessel>();

    // The last output the server sent for each part, by part id.
    static readonly Dictionary<uint, P.PartOutput> outputs = new Dictionary<uint, P.PartOutput>();

    public static P.PartOutput Output(uint part) => outputs.TryGetValue(part, out var o) ? o : null;

    struct PendingEvent {
      public P.Event Event;
      public Action<P.EventResult> Done;
    }
    readonly List<PendingEvent> pendingEvents = new List<PendingEvent>();
    // Events sent and not yet answered: frame sequence number and handlers.
    readonly Queue<KeyValuePair<ulong, List<Action<P.EventResult>>>> awaiting = new Queue<KeyValuePair<ulong, List<Action<P.EventResult>>>>();
    readonly List<uint> pendingSnapshots = new List<uint>();
    readonly List<P.Decouple> pendingDecouples = new List<P.Decouple>();

    void QueueEvent(P.Event e, Action<P.EventResult> done = null) => pendingEvents.Add(new PendingEvent { Event = e, Done = done });

    // A new timeline: nothing in flight on the old one means anything now.
    void ResetTimeline(uint newEpoch) {
      if (newEpoch == epoch) return;
      epoch = newEpoch;
      pendingEvents.Clear();
      awaiting.Clear();
      pendingSnapshots.Clear();
      pendingDecouples.Clear();
      limbo.Clear();
      outputs.Clear();
    }

    // ---- Sending ----------------------------------------------------------

    void SendFrame(bool paused) {
      if (!Active || epoch == 0 || !desiredApplied || sceneLoading) return;
      GameScenes scene = HighLogic.LoadedScene;
      bool flight = scene == GameScenes.FLIGHT;
      if (!flight && scene != GameScenes.SPACECENTER && scene != GameScenes.TRACKSTATION) return;
      if (flight && !FlightGlobals.ready) return;

      var frame = new P.FrameInput {
        Seq = ++seq,
        Epoch = epoch,
        Ut = Planetarium.GetUniversalTime(),
        WarpRate = Planetarium.fetch.timeScale * Time.timeScale,
        Paused = paused,
      };
      if (flight) {
        foreach (LiveVessel lv in live.Values) {
          if (lv.Vessel == null || lv.Vessel.state == Vessel.State.DEAD) continue;
          frame.Vessels.Add(new P.VesselInput {
            Vessel = lv.Id,
            Kinematics = Frames.Of(lv.Vessel, true),
            StaticPressureKpa = lv.Vessel.staticPressurekPa,
            Packed = lv.Vessel.packed,
          });
        }
        Vessel active = FlightGlobals.ActiveVessel;
        LiveVessel activeLive = active != null ? Find(active) : null;
        if (activeLive != null) {
          FlightCtrlState input = FlightInputHandler.state;
          frame.Controls = new P.Controls {
            Vessel = activeLive.Id,
            Throttle = input.mainThrottle,
            Pitch = input.pitch,
            Yaw = input.yaw,
            Roll = input.roll,
            RcsTranslation = new P.Vec3d { X = input.X, Y = input.Y, Z = input.Z },
          };
        }
        foreach (uint id in pendingSnapshots) frame.Snapshots.Add(Snapshot(id));
        pendingSnapshots.Clear();
      } else {
        // Outside flight there is nothing only KSP knows: an empty snapshot
        // answers the request.
        foreach (uint id in pendingSnapshots) frame.Snapshots.Add(new P.Snapshot { Id = id });
        pendingSnapshots.Clear();
      }
      if (pendingEvents.Count > 0) {
        var handlers = new List<Action<P.EventResult>>(pendingEvents.Count);
        foreach (PendingEvent e in pendingEvents) {
          frame.Events.Add(e.Event);
          handlers.Add(e.Done);
        }
        pendingEvents.Clear();
        awaiting.Enqueue(new KeyValuePair<ulong, List<Action<P.EventResult>>>(frame.Seq, handlers));
      }
      stats.AddLag(frame.Seq - 1 - lastOutputSeq);
      stats.Frames++;
      connection.Send(new P.ClientToServer { Frame = frame });
    }

    // The kinematic state only KSP has, for a save (architecture §8). The
    // vessels are restored rigid, so no per-part detail is sent.
    P.Snapshot Snapshot(uint id) {
      var snapshot = new P.Snapshot { Id = id };
      foreach (LiveVessel lv in live.Values) {
        if (lv.Vessel == null || lv.Vessel.state == Vessel.State.DEAD) continue;
        snapshot.Vessels.Add(new P.VesselSnapshot { Vessel = lv.Id, Kinematics = Frames.Of(lv.Vessel, true) });
      }
      return snapshot;
    }

    // ---- Receiving --------------------------------------------------------

    void OnFrameOutput(P.FrameOutput output) {
      if (output.Seq > lastOutputSeq) lastOutputSeq = output.Seq;
      // Handlers of events sent in frames before this one will never be
      // called: every frame is answered, in order.
      while (awaiting.Count > 0 && awaiting.Peek().Key < output.Seq) awaiting.Dequeue();
      List<Action<P.EventResult>> handlers = null;
      if (awaiting.Count > 0 && awaiting.Peek().Key == output.Seq) handlers = awaiting.Dequeue().Value;
      if (output.Stale || output.Epoch != epoch) {
        stats.StaleFrames++;
        return;
      }
      if (handlers != null) {
        if (handlers.Count != output.EventResults.Count)
          Log.Error("frame " + output.Seq + " carried " + handlers.Count + " events and got " + output.EventResults.Count + " results");
        for (int i = 0; i < handlers.Count && i < output.EventResults.Count; i++) {
          P.EventResult result = output.EventResults[i];
          if (result.Status != P.Status.StatusOk) {
            stats.EventFailures++;
            Log.Warn("the server did not accept an event: " + result.Status + " " + result.Message);
          }
          handlers[i]?.Invoke(result);
        }
      }
      foreach (P.VesselOutput vessel in output.Vessels) {
        if (vessel.Full && live.TryGetValue(vessel.Vessel, out LiveVessel lv))
          foreach (uint part in lv.Parts) outputs.Remove(part);
        foreach (P.PartOutput part in vessel.Parts) {
          outputs[part.Part] = part;
          stats.PartOutputs++;
        }
      }
    }

    void OnSetOrbit(P.SetOrbit set) {
      // UNVERIFIED: not reached by the slice's scenarios.
      if (set.Orbit == null || !live.TryGetValue(set.Vessel, out LiveVessel lv) || lv.Vessel == null) return;
      Vessel v = lv.Vessel;
      if (!v.packed || v.LandedOrSplashed) return;
      P.Orbit o = set.Orbit;
      v.orbit.SetOrbit(o.Inclination * 180.0 / Math.PI, o.Eccentricity, o.SemiMajorAxis, o.Lan * 180.0 / Math.PI,
        o.ArgumentOfPeriapsis * 180.0 / Math.PI, o.MeanAnomalyAtEpoch, o.Epoch, FlightGlobals.Bodies[(int)o.Body]);
    }

    // ---- Watching the flight scene -----------------------------------------

    LiveVessel Find(Vessel vessel) {
      foreach (LiveVessel lv in live.Values) if (lv.Vessel == vessel) return lv;
      return null;
    }

    // Everything that happened to the vessels since the last frame, as
    // events for the next one.
    void TrackFlight() {
      if (epoch == 0 || !desiredApplied || !FlightGlobals.ready) return;
      foreach (P.Decouple d in pendingDecouples) Decouple(d);
      pendingDecouples.Clear();
      TrackStructure();
      foreach (LiveVessel lv in live.Values) {
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD) continue;
        if (!lv.Verified && v.loaded) Verify(lv);
        P.Situation situation = Frames.Situation(v.situation);
        if (situation != lv.Situation) {
          lv.Situation = situation;
          QueueEvent(new P.Event { SituationChanged = new P.SituationChanged { Vessel = lv.Id, Situation = situation } });
        }
        if (v.packed != lv.Packed) {
          lv.Packed = v.packed;
          // A vessel standing on the ground is on rails without an orbit
          // worth the name; the server is told about the others.
          if (!v.LandedOrSplashed) {
            if (v.packed) QueueEvent(new P.Event { OnRails = new P.OnRails { Vessel = lv.Id, Kinematics = Frames.Of(v, true) } });
            else QueueEvent(new P.Event { OffRails = new P.OffRails { Vessel = lv.Id } });
          }
          if (!v.packed && firstUnpackAt == 0f) firstUnpackAt = Time.realtimeSinceStartup;
        }
      }
    }

    // The Decouple directive: break the joint above the part. What that does
    // to the vessels is found, like any other separation, by TrackStructure.
    void Decouple(P.Decouple directive) {
      if (!FlightGlobals.FindLoadedPart(directive.Part, out Part part) || part == null || part.parent == null) {
        Log.Warn("asked to decouple part " + directive.Part + ", which is not a loaded part with a parent");
        return;
      }
      Part above = part.parent;
      Vector3 away = (part.transform.position - above.transform.position).normalized;
      part.decouple(0f);
      // STAND-IN: stock's ejection force for one physics frame, half to
      // each side. Separation dynamics are KSP's.
      NovaPartModule nova = part.FindModuleImplementing<NovaPartModule>();
      float force = nova != null ? nova.ejectionForce * 0.5f : 0f;
      if (force > 0f && part.rb != null && above.rb != null) {
        part.rb.AddForce(away * force, ForceMode.Force);
        above.rb.AddForce(-away * force, ForceMode.Force);
      }
      stats.Decouples++;
    }

    static bool Alive(Part part) =>
      part != null && part.State != PartStates.DEAD && part.vessel != null && part.vessel.state != Vessel.State.DEAD;

    // Compare each server vessel's part set with where those parts are now
    // in KSP. Parts that are in another KSP vessel have separated
    // (VesselSplit); parts that are gone were destroyed (PartDestroyed).
    // This does not care why: a decoupler, a broken joint and a crash all
    // arrive the same way.
    //
    // While a separation is unanswered the new vessels have no server id,
    // so nothing more is reported until the answer is in.
    void TrackStructure() {
      if (awaiting.Count > 0) return;
      List<LiveVessel> gone = null;
      foreach (LiveVessel lv in live.Values) {
        if (lv.Vessel != null && lv.Vessel.state != Vessel.State.DEAD && !lv.Vessel.loaded) continue;
        // The usual case, without allocating: every part where it was.
        bool changed = false;
        for (int i = 0; i < lv.Parts.Count && !changed; i++) {
          FlightGlobals.FindLoadedPart(lv.Parts[i], out Part part);
          changed = !Alive(part) || part.vessel != lv.Vessel;
        }
        if (!changed) continue;
        List<uint> dead = null;
        Dictionary<Vessel, List<uint>> away = null;
        Part root = null;
        var where = new Dictionary<uint, Part>(lv.Parts.Count);
        foreach (uint id in lv.Parts) {
          FlightGlobals.FindLoadedPart(id, out Part part);
          if (!Alive(part)) {
            (dead ?? (dead = new List<uint>())).Add(id);
            continue;
          }
          where[id] = part;
          if (id == lv.Parts[0]) root = part;
        }
        // The vessel is wherever its root part is.
        if (root != null && root.vessel != lv.Vessel) lv.Vessel = root.vessel;
        foreach (KeyValuePair<uint, Part> kv in where) {
          if (kv.Value.vessel == lv.Vessel) continue;
          if (away == null) away = new Dictionary<Vessel, List<uint>>();
          if (!away.TryGetValue(kv.Value.vessel, out List<uint> set)) away[kv.Value.vessel] = set = new List<uint>();
          set.Add(kv.Key);
        }
        if (dead == null && away == null) continue;

        if (where.Count == 0) {
          QueueEvent(new P.Event { VesselDestroyed = new P.VesselDestroyed { Vessel = lv.Id } });
          foreach (uint id in lv.Parts) outputs.Remove(id);
          (gone ?? (gone = new List<LiveVessel>())).Add(lv);
          continue;
        }

        var staying = new List<uint>();
        if (dead != null) {
          // A destroyed part goes with whatever its nearest surviving
          // ancestor went with; the server is told of its end there.
          foreach (uint id in dead) {
            uint at = id;
            Part ancestor = null;
            while (lv.Parent.TryGetValue(at, out uint parent) && parent != 0) {
              at = parent;
              if (where.TryGetValue(at, out ancestor)) break;
            }
            if (ancestor != null && ancestor.vessel != lv.Vessel && away != null && away.TryGetValue(ancestor.vessel, out List<uint> set)) set.Add(id);
            else staying.Add(id);
          }
        }
        if (away != null) {
          var split = new P.VesselSplit { Vessel = lv.Id };
          var vessels = new List<Vessel>();
          foreach (KeyValuePair<Vessel, List<uint>> kv in away) {
            var set = new P.PartSet { Parts = kv.Value.ToArray(), Kinematics = Frames.Of(kv.Key, true) };
            split.NewVessels.Add(set);
            vessels.Add(kv.Key);
            limbo.Add(kv.Key);
          }
          LiveVessel original = lv;
          QueueEvent(new P.Event { VesselSplit = split }, result => OnSplitResult(original, vessels, result));
        }
        // Children before parents, so that no destroyed part has anything
        // hanging below it when the server removes it.
        for (int i = lv.Parts.Count - 1; i >= 0; i--) {
          uint id = lv.Parts[i];
          if (!staying.Contains(id)) continue;
          LiveVessel original = lv;
          outputs.Remove(id);
          QueueEvent(new P.Event { PartDestroyed = new P.PartDestroyed { Vessel = lv.Id, Part = id } },
            result => OnStructureResult(original, result));
        }
      }
      if (gone != null) foreach (LiveVessel lv in gone) live.Remove(lv.Id);
    }

    // The server's answer names every vessel that now exists in place of the
    // one the event named: the original with its new structure hash, and
    // the new ones with the ids it minted for them.
    void OnSplitResult(LiveVessel original, List<Vessel> vessels, P.EventResult result) {
      foreach (Vessel v in vessels) limbo.Remove(v);
      if (result.Status != P.Status.StatusOk) return;
      foreach (P.VesselIdentity identity in result.Vessels) {
        if (identity.Vessel == original.Id) {
          Update(original, identity);
          continue;
        }
        Vessel vessel = null;
        foreach (Vessel v in vessels) {
          if (v == null || v.rootPart == null) continue;
          if (v.rootPart.persistentId == identity.RootPart) vessel = v;
        }
        if (vessel == null) {
          // KSP rooted the piece differently from the server, or it is gone
          // already: find it by any of its parts.
          foreach (uint id in identity.Parts ?? new uint[0])
            if (FlightGlobals.FindLoadedPart(id, out Part part) && Alive(part)) { vessel = part.vessel; break; }
        }
        var lv = new LiveVessel { Id = identity.Vessel, Vessel = vessel, Verified = true };
        foreach (uint id in identity.Parts ?? new uint[0]) lv.Parent[id] = original.Parent.TryGetValue(id, out uint p) ? p : 0;
        Update(lv, identity);
        if (vessel != null) {
          AdoptId(vessel, identity.Vessel);
          lv.Situation = Frames.Situation(vessel.situation);
          lv.Packed = vessel.packed;
        }
        live[lv.Id] = lv;
        stats.Splits++;
      }
    }

    void OnStructureResult(LiveVessel original, P.EventResult result) {
      if (result.Status != P.Status.StatusOk) return;
      bool exists = false;
      foreach (P.VesselIdentity identity in result.Vessels) {
        if (identity.Vessel != original.Id) continue;
        Update(original, identity);
        exists = true;
      }
      if (!exists) live.Remove(original.Id);
    }

    static void Update(LiveVessel lv, P.VesselIdentity identity) {
      lv.Hash = identity.StructureHash ?? new byte[0];
      lv.Parts = new List<uint>(identity.Parts ?? new uint[0]);
      var parents = new Dictionary<uint, uint>();
      foreach (uint id in lv.Parts) {
        uint parent = lv.Parent.TryGetValue(id, out uint p) ? p : 0;
        parents[id] = parent != 0 && lv.Parts.Contains(parent) ? parent : 0;
      }
      lv.Parent = parents;
    }

    // Decision D18: KSP's vessel id is the server's. A vessel KSP made by
    // itself (a separation) has an id of KSP's choosing until the server
    // has minted one.
    static void AdoptId(Vessel vessel, uint id) {
      if (vessel.persistentId == id) return;
      FlightGlobals.PersistentVesselIds.Remove(vessel.persistentId);
      vessel.persistentId = id;
      FlightGlobals.PersistentVesselIds.Add(id, vessel);
      vessel.id = Materialiser.VesselGuid(id);
      if (vessel.protoVessel != null) {
        vessel.protoVessel.persistentId = id;
        vessel.protoVessel.vesselID = vessel.id;
      }
    }

    // ---- Measurements, for the test hooks -----------------------------------

    sealed class Stats {
      public long Frames;
      public long StaleFrames;
      public long PartOutputs;
      public long EventFailures;
      public int Splits;
      public int Decouples;
      public int Reconciles;
      public int Kept, Rebuilt, Materialised, TornDown;
      public int PartsReused, PartsBuilt;
      public double LastReconcileMs;
      public int LastKept, LastRebuilt, LastMaterialised, LastTornDown, LastPartsReused, LastPartsBuilt;
      long costTicks, costMax, costCount;
      long lagSum, lagMax, lagCount;

      public void AddFrameCost(long ticks) {
        costTicks += ticks;
        costCount++;
        if (ticks > costMax) costMax = ticks;
      }

      public void AddLag(ulong frames) {
        lagSum += (long)frames;
        lagCount++;
        if ((long)frames > lagMax) lagMax = (long)frames;
      }

      public void ResetMeasurements() {
        costTicks = costMax = costCount = 0;
        lagSum = lagMax = lagCount = 0;
      }

      public double CostMeanMicros => costCount == 0 ? 0 : costTicks * 1e6 / Stopwatch.Frequency / costCount;
      public double CostMaxMicros => costMax * 1e6 / Stopwatch.Frequency;
      public long CostCount => costCount;
      public double LagMean => lagCount == 0 ? 0 : (double)lagSum / lagCount;
      public long LagMax => lagMax;
    }

    readonly Stats stats = new Stats();
    float launchRequestedAt;
    float adoptedAt;
    float firstUnpackAt;
  }
}
