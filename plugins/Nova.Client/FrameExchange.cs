using System;
using System.Collections.Generic;
using System.Diagnostics;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The per-frame exchange (specs/architecture.md §5.1): one FrameInput per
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
    // The newest FrameOutput taken before this physics step's forces were
    // applied (FixedEarly): what NovaPartModule applies in the step, which
    // the frame that ends it reports as FrameInput.applied.
    ulong appliedSeq;
    bool pauseReported;
    float sceneRequestedAt;

    readonly Dictionary<uint, LiveVessel> live = new Dictionary<uint, LiveVessel>();
    // KSP vessels made by a breakage the server has not answered yet.
    readonly List<Vessel> limbo = new List<Vessel>();

    // The last output the server sent for each part, by part id.
    static readonly Dictionary<uint, P.PartOutput> outputs = new Dictionary<uint, P.PartOutput>();

    public static P.PartOutput Output(uint part) => outputs.TryGetValue(part, out var o) ? o : null;

    // The last SAS and RCS switches and control point the server sent for
    // each vessel (VesselOutput.control), mirrored into KSP by MirrorControl.
    readonly Dictionary<uint, P.VesselControlState> controlStates = new Dictionary<uint, P.VesselControlState>();

    // TEST HOOKS ONLY (op=input): the player's input to send instead of
    // stock's, in the wire's axes, until cleared.
    P.Controls inputOverride;

    struct PendingEvent {
      public P.Event Event;
      public Action<P.EventResult> Done;
    }
    readonly List<PendingEvent> pendingEvents = new List<PendingEvent>();
    // Events sent and not yet answered: frame sequence number and handlers.
    readonly Queue<KeyValuePair<ulong, List<Action<P.EventResult>>>> awaiting = new Queue<KeyValuePair<ulong, List<Action<P.EventResult>>>>();
    readonly List<uint> pendingSnapshots = new List<uint>();

    // Separate directives received and not yet carried out, in the order
    // the server sent them, each with the timeline it was sent on.
    struct PendingSeparation {
      public P.Separate Directive;
      public uint Epoch;
    }
    readonly List<PendingSeparation> pendingSeparations = new List<PendingSeparation>();
    // The epoch of the last Reconcile received (applied or not): directives
    // that follow it belong to that timeline.
    uint receivedEpoch;
    // The id of the last Separate directive carried out.
    uint separationsApplied;
    readonly List<P.SeparationNote> separationNotes = new List<P.SeparationNote>();

    void QueueEvent(P.Event e, Action<P.EventResult> done = null) => pendingEvents.Add(new PendingEvent { Event = e, Done = done });

    // A new timeline: nothing in flight on the old one means anything now.
    void ResetTimeline(uint newEpoch) {
      if (newEpoch == epoch) return;
      epoch = newEpoch;
      pendingEvents.Clear();
      awaiting.Clear();
      pendingSnapshots.Clear();
      pendingSeparations.RemoveAll(p => p.Epoch != newEpoch);
      separationNotes.Clear();
      limbo.Clear();
      outputs.Clear();
      controlStates.Clear();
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
        SeparationsApplied = separationsApplied,
        Applied = appliedSeq,
      };
      frame.SeparationNotes.AddRange(separationNotes);
      separationNotes.Clear();
      if (flight) {
        foreach (LiveVessel lv in live.Values) {
          if (lv.Vessel == null || lv.Vessel.state == Vessel.State.DEAD) continue;
          var vi = new P.VesselInput {
            Vessel = lv.Id,
            Kinematics = Frames.Of(lv.Vessel, true),
            Packed = lv.Vessel.packed,
          };
          Poses(lv, vi);
          frame.Vessels.Add(vi);
        }
        Vessel active = FlightGlobals.ActiveVessel;
        LiveVessel activeLive = active != null ? Find(active) : null;
        if (activeLive != null) frame.Controls = Controls(activeLive.Id);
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

    // The player's input for the active vessel (specs/design/control.md
    // CTL-6): stock's raw input state, before fly-by-wire, less its trims
    // (Nova has no trim yet). Pitch, yaw and roll are stock's own. KSP's
    // translation state is turned into the control point's protocol axes
    // (proto/nova_control.proto Controls; the control point is the vessel's
    // reference transform, MirrorControl). Read from FlightInputHandler and
    // ModuleRCS: stock pushes the vessel the way opposite to
    // ReferenceTransform.rotation * (X, Z, Y), and the keys give
    //   TRANSLATE_RIGHT X = -1, toward the reference's Unity +x;
    //   TRANSLATE_UP    Y = +1, toward its Unity -z (KSP's dorsal side);
    //   TRANSLATE_FWD   Z = -1, toward its Unity +y (the nose).
    // The wire's x, y, z are along the reference's protocol +x, +y, +z,
    // which are Unity's +x, +z, +y: so x = -X, y = -Y, z = -Z. The
    // protocol's +y (Unity's +z) is KSP's ventral side: the up key is y < 0.
    P.Controls Controls(uint vessel) {
      FlightCtrlState input = FlightInputHandler.state;
      var controls = new P.Controls { Vessel = vessel, Throttle = input.mainThrottle };
      if (inputOverride != null) {
        controls.Pitch = inputOverride.Pitch;
        controls.Yaw = inputOverride.Yaw;
        controls.Roll = inputOverride.Roll;
        controls.RcsTranslation = inputOverride.RcsTranslation;
        return controls;
      }
      controls.Pitch = input.pitch - input.pitchTrim;
      controls.Yaw = input.yaw - input.yawTrim;
      controls.Roll = input.roll - input.rollTrim;
      controls.RcsTranslation = new P.Vec3d { X = -input.X, Y = -input.Y, Z = -input.Z };
      return controls;
    }

    // The flexed poses of a vessel's actuator parts and of its control point
    // (specs/design/control.md CTL-21; VesselInput.poses): position and
    // rotation in the root part's axes, protocol convention, as
    // world::relative_pose gives a rest pose. Not for a packed vessel,
    // whose parts sit at rest.
    void Poses(LiveVessel lv, P.VesselInput vi) {
      Vessel v = lv.Vessel;
      if (!v.loaded || v.packed || v.rootPart == null) return;
      Transform root = v.rootPart.transform;
      Quaternion toRoot = Quaternion.Inverse(root.rotation);
      uint controlPoint = controlStates.TryGetValue(lv.Id, out P.VesselControlState c) ? c.ControlPoint : 0;
      List<Part> parts = v.parts;
      for (int i = 0; i < parts.Count; i++) {
        Part part = parts[i];
        uint id = part.persistentId;
        bool wanted = id == controlPoint;
        if (!wanted && NovaPartModule.Loaded.TryGetValue(id, out NovaPartModule nova)) {
          // A reaction wheel is known by the torque it is sent.
          P.PartOutput output = Output(id);
          P.Vec3d wheel = output != null ? output.WheelTorque : null;
          wanted = nova.HasActuator || wheel != null && (wheel.X != 0.0 || wheel.Y != 0.0 || wheel.Z != 0.0);
        }
        if (!wanted) continue;
        Vector3 at = root.InverseTransformPoint(part.transform.position);
        vi.Poses.Add(new P.PartPose {
          Part = id,
          Position = new P.Vec3d { X = at.x, Y = at.z, Z = at.y },
          Rotation = Frames.ToProto(Frames.FromUnity(toRoot * part.transform.rotation)),
        });
      }
    }

    // KSP follows the server's switches and control point for every vessel
    // it holds (VesselOutput.control), every physics frame, so that stock's
    // lamps, navball and input axes agree with the server's. The switches
    // are written straight into the vessel's action group states, which is
    // what stock's lamps read; ToggleGroup and SetGroup, which are the
    // player's way in and are patched into commands (Patches.cs 30-31), are
    // not called. The control point is the part's control transform
    // (NovaPartModule.ControlTransform) as the vessel's reference.
    void MirrorControl() {
      if (controlStates.Count == 0) return;
      foreach (LiveVessel lv in live.Values) {
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD || !controlStates.TryGetValue(lv.Id, out P.VesselControlState c)) continue;
        if (v.ActionGroups[KSPActionGroup.SAS] != c.Sas) v.ActionGroups[KSPActionGroup.SAS] = c.Sas;
        if (v.ActionGroups[KSPActionGroup.RCS] != c.Rcs) v.ActionGroups[KSPActionGroup.RCS] = c.Rcs;
        if (c.ControlPoint == 0 || !v.loaded || !NovaPartModule.Loaded.TryGetValue(c.ControlPoint, out NovaPartModule nova)) continue;
        Part part = nova.part;
        if (part == null || part.vessel != v) continue;
        Transform reference = nova.ControlTransform();
        if (part.GetReferenceTransform() != reference) part.SetReferenceTransform(reference);
        if (v.GetReferenceTransformPart() != part) v.SetReferenceTransform(part);
      }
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
          if (result.Status == P.Status.StatusSuperseded) {
            // It crossed a Separate directive. Not a fault: the directive's
            // identities are taken, and what KSP holds that differs from
            // them is found and reported again by TrackStructure.
            stats.Superseded++;
            Log.Info("an event crossed a separation and was not applied: " + result.Message);
          } else if (result.Status != P.Status.StatusOk) {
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
        if (vessel.Control != null) controlStates[vessel.Vessel] = vessel.Control;
      }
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
          // The rails handoff (proto/nova_control.proto, OnRails): on
          // rails the vessel's trajectory is the server's. In flight that
          // is the orbit the server derives from the state vector of the
          // centre of mass, which it sends back (SetOrbit) for KSP to hold
          // the vessel to; on the ground, the place it stands.
          if (v.packed) {
            var onRails = new P.OnRails { Vessel = lv.Id, Kinematics = Frames.Of(v, true) };
            if (!v.LandedOrSplashed) Frames.OrbitState(v, onRails);
            QueueEvent(new P.Event { OnRails = onRails });
            stats.OnRails++;
          } else {
            QueueEvent(new P.Event { OffRails = new P.OffRails { Vessel = lv.Id } });
            stats.OffRails++;
          }
          if (!v.packed && firstUnpackAt == 0f) firstUnpackAt = Time.realtimeSinceStartup;
        }
      }
    }

    // ---- The active vessel: the server's choice -------------------------------
    //
    // proto/nova_control.proto, SetActiveVessel. Which vessel the player
    // flies is the server's to say: in every desired world, and by this
    // directive whenever it changes in between (the player asked to switch;
    // the active vessel ended and the server chose the next). KSP never
    // keeps a choice of its own: every physics frame its active vessel is
    // made the server's, and stock's ways of switching are requests to the
    // server instead (Patches.cs).

    // The vessel the server last said is flown; 0 for none.
    uint serverActive;
    // A directive received while a desired world was waiting to be applied:
    // it was sent after that world, so it holds after it.
    uint? activeAfterWorld;
    // Set while this code switches KSP's active vessel itself.
    public bool SwitchingByNova { get; private set; }

    void OnSetActiveVessel(P.SetActiveVessel directive) {
      stats.ActiveDirectives++;
      if (!desiredApplied && desired != null) activeAfterWorld = directive.Vessel;
      else serverActive = directive.Vessel;
    }

    // The server's id of a KSP vessel; 0 if it is not one the server knows.
    public uint ServerIdOf(Vessel vessel) {
      LiveVessel lv = vessel != null ? Find(vessel) : null;
      return lv != null ? lv.Id : 0;
    }

    // Make KSP fly the vessel the server says is flown. With none (the
    // last vessel ended), or one KSP does not hold, KSP is left as it is.
    void FollowActive() {
      if (!Active || epoch == 0 || !desiredApplied || sceneLoading || !FlightGlobals.ready) return;
      if (serverActive == 0 || !live.TryGetValue(serverActive, out LiveVessel lv)) return;
      Vessel vessel = lv.Vessel;
      if (vessel == null || vessel.state == Vessel.State.DEAD || vessel == FlightGlobals.ActiveVessel) return;
      Log.Info("the server's active vessel is " + serverActive + "; switching KSP to it");
      SwitchingByNova = true;
      try {
        if (FlightGlobals.ForceSetActiveVessel(vessel)) {
          FlightInputHandler.ResumeVesselCtrlState(vessel);
          stats.ActiveSwitches++;
        }
      } finally {
        SwitchingByNova = false;
      }
    }

    // ---- Separate: what the server decided ----------------------------------
    //
    // proto/nova_control.proto, "Who changes a vessel's structure". The
    // server has already separated the vessel in its world; the directive
    // says where to break and what the result is. Nothing here is reported
    // back as a split.

    void OnSeparate(P.Separate directive) {
      pendingSeparations.Add(new PendingSeparation { Directive = directive, Epoch = receivedEpoch != 0 ? receivedEpoch : epoch });
      stats.SeparationsReceived++;
    }

    // Carry out the directives that are due. One is due when it belongs to
    // the timeline the scene is on, the game is running (a joint is broken
    // between physics steps), and any desired world sent before it has been
    // applied: directives and desired worlds take effect in the order the
    // server sent them.
    void RunSeparations() {
      if (pendingSeparations.Count == 0 || State != Link.Up) return;
      if (!HighLogic.LoadedSceneIsFlight || !FlightGlobals.ready || epoch == 0 || sceneLoading || FlightDriver.Pause) return;
      while (pendingSeparations.Count > 0) {
        PendingSeparation next = pendingSeparations[0];
        if (next.Epoch != epoch) return;
        if (!desiredApplied && desired != null && (desired.Epoch != epoch || next.Directive.Id > desired.LastSeparation)) return;
        pendingSeparations.RemoveAt(0);
        Separate(next.Directive);
      }
    }

    void Separate(P.Separate directive) {
      live.TryGetValue(directive.Vessel, out LiveVessel original);
      bool exists = FlightGlobals.FindLoadedPart(directive.Part, out Part part) && Alive(part);
      string note = null;
      if (!exists) {
        note = "part " + directive.Part + " no longer exists";
      } else if (part.parent == null || original == null || part.vessel != original.Vessel) {
        note = "part " + directive.Part + " was no longer attached within vessel " + directive.Vessel;
      } else {
        Part above = part.parent;
        Vector3 away = (part.transform.position - above.transform.position).normalized;
        part.decouple(0f);
        // Newton-seconds to each side; KSP's rigid bodies are in tonnes, so
        // its impulse unit is the kilonewton-second.
        float impulse = (float)(directive.Impulse / 1000.0);
        if (impulse > 0f && part.rb != null && above.rb != null) {
          part.rb.AddForce(away * impulse, ForceMode.Impulse);
          above.rb.AddForce(-away * impulse, ForceMode.Impulse);
        }
        stats.SeparationsExecuted++;
      }

      // The identities are the server's whatever KSP could do: its world
      // has changed. What KSP holds that differs from them (a destroyed
      // part, a piece in further pieces) is found by TrackStructure and
      // reported against them.
      var record = new Dictionary<string, object> {
        ["id"] = directive.Id,
        ["vessel"] = directive.Vessel,
        ["part"] = directive.Part,
        ["impulse"] = directive.Impulse,
        ["executed"] = note == null,
        ["note"] = note,
        ["ut"] = Planetarium.GetUniversalTime(),
      };
      var identities = new List<object>();
      foreach (P.VesselIdentity identity in directive.Results) {
        LiveVessel lv = Adopt(identity, original, identity.Vessel == directive.Vessel);
        var entry = new Dictionary<string, object> {
          ["vessel"] = identity.Vessel,
          ["root_part"] = identity.RootPart,
          ["parts"] = new List<object>(new List<uint>(identity.Parts ?? new uint[0]).ConvertAll(x => (object)x)),
          ["hash"] = BitConverter.ToString(identity.StructureHash ?? new byte[0]).Replace("-", "").ToLowerInvariant(),
          ["ksp_id"] = lv.Vessel != null ? lv.Vessel.persistentId : 0,
          ["ksp_object"] = lv.Vessel != null ? lv.Vessel.GetInstanceID() : 0,
        };
        if (lv.Vessel != null) {
          // Where KSP has its root at the moment of separation, for the
          // harness to compare with where the server held it.
          P.Kinematics k = Frames.Of(lv.Vessel);
          entry["position"] = new List<object> { k.Position.X, k.Position.Y, k.Position.Z };
        }
        identities.Add(entry);
      }
      record["result"] = identities;
      separationLog.Add(record);

      // Its models (`vessel`'s, then the new one's), now that the scene has
      // its structure.
      foreach (P.AeroModel model in directive.Aeroes) Aero.Models.Adopt(model, epoch);

      separationsApplied = directive.Id;
      if (note != null) {
        separationNotes.Add(new P.SeparationNote { Id = directive.Id, Note = note });
        Log.Info("separation " + directive.Id + ": " + note + "; the server's identities were taken all the same");
      }
    }

    // Give the scene one of the identities a Separate directive carries.
    LiveVessel Adopt(P.VesselIdentity identity, LiveVessel original, bool isOriginal) {
      LiveVessel lv = isOriginal ? original : null;
      if (lv == null) {
        lv = new LiveVessel { Id = identity.Vessel, Verified = true };
        foreach (uint id in identity.Parts ?? new uint[0])
          lv.Parent[id] = original != null && original.Parent.TryGetValue(id, out uint parent) ? parent : 0;
        live[lv.Id] = lv;
      }
      Update(lv, identity);
      if (isOriginal && lv.Vessel != null) return lv;

      // The KSP vessel standing for it is the one its root part is in. If
      // the root part is gone, none is: the server's vessel ends with its
      // root, and TrackStructure reports the survivors as new vessels.
      Vessel vessel = null;
      if (FlightGlobals.FindLoadedPart(identity.RootPart, out Part root) && Alive(root)) vessel = root.vessel;
      if (vessel != null) {
        foreach (LiveVessel other in live.Values)
          if (other != lv && other.Vessel == vessel) vessel = null;
      }
      lv.Vessel = vessel;
      if (vessel != null) {
        limbo.Remove(vessel);
        AdoptId(vessel, identity.Vessel);
        lv.Situation = Frames.Situation(vessel.situation);
        lv.Packed = vessel.packed;
      }
      return lv;
    }

    static bool Alive(Part part) =>
      part != null && part.State != PartStates.DEAD && part.vessel != null && part.vessel.state != Vessel.State.DEAD;

    // ---- Breakage: what physics decided --------------------------------------
    //
    // Compare each server vessel's part set with where those parts are now
    // in KSP. Parts that are in another KSP vessel have broken away
    // (VesselSplit); parts that are gone were destroyed (PartDestroyed).
    // What the server itself decided never shows up here: by the time this
    // runs, a Separate directive's identities have been taken, and the
    // scene agrees with them.
    //
    // Everything is reported explicitly: the server works nothing out. A
    // destroyed part is reported only once nothing is attached beyond it
    // (children before parents, after the split that takes the survivors
    // away). When a vessel's root part is destroyed, KSP makes a new vessel
    // of each part that was on it; the server's vessel ends with its root,
    // so every survivor is reported as a new vessel and none keeps the id.
    //
    // While a breakage is unanswered the new vessels have no server id, so
    // nothing more is reported until the answer is in.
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
        // The vessel is wherever its root part is, and nowhere if that is
        // gone: then every surviving part has left it.
        if (root != null && root.vessel != lv.Vessel) lv.Vessel = root.vessel;
        Vessel home = root != null ? lv.Vessel : null;
        foreach (KeyValuePair<uint, Part> kv in where) {
          if (kv.Value.vessel == home) continue;
          if (away == null) away = new Dictionary<Vessel, List<uint>>();
          if (!away.TryGetValue(kv.Value.vessel, out List<uint> set)) away[kv.Value.vessel] = set = new List<uint>();
          set.Add(kv.Key);
        }
        if (dead == null && away == null) continue;

        if (where.Count == 0) {
          QueueEvent(new P.Event { VesselDestroyed = new P.VesselDestroyed { Vessel = lv.Id } });
          foreach (uint id in lv.Parts) outputs.Remove(id);
          Aero.Models.Drop(lv.Id);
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
            if (ancestor != null && ancestor.vessel != home && away != null && away.TryGetValue(ancestor.vessel, out List<uint> set)) set.Add(id);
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
      // The vessel's models stay: its surviving pieces fly on their
      // `alone` coefficients (aero plan Decision 11) until theirs come.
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
      public int Superseded;
      public int SeparationsReceived;
      public int SeparationsExecuted;
      public int ActiveDirectives, ActiveSwitches;
      public int GhostsMade, GhostsRemoved, SetOrbits, WarpLimits, OnRails, OffRails;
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
