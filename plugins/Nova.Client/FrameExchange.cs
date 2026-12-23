using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // What the control channel carries for the vessels in the scene
  // (specs/architecture.md §5.1, §5.5): the parts' state that is not motion
  // (PartUpdates, applied as it arrives), the server's choice of the vessel
  // flown (SetActiveVessel), and the structure directives it sends for
  // every change it made (Separate, DestroyParts), carried out in the
  // order it sent them. Motion is the real-time channel's (Viewer/,
  // Puppet.cs). KSP reports nothing about its vessels: every change to one
  // is the server's.
  public sealed partial class NovaClient {
    // A server vessel and the KSP object standing for it.
    sealed class LiveVessel {
      public uint Id;
      public Vessel Vessel;
      public byte[] Hash;
      // The structure revision the scene holds for it (VesselMotion
      // .structure_revision): motion of another is not placed.
      public ulong Revision;
      // Server order: root first, parents before children.
      public List<uint> Parts = new List<uint>();
      public Dictionary<uint, uint> Parent = new Dictionary<uint, uint>();
      public P.Situation Situation;
      public bool Verified;
    }

    // The timeline the client is on: the epoch of the last Reconcile applied.
    uint epoch;
    float sceneRequestedAt;

    readonly Dictionary<uint, LiveVessel> live = new Dictionary<uint, LiveVessel>();

    // The last output the server sent for each part, by part id.
    static readonly Dictionary<uint, P.PartOutput> outputs = new Dictionary<uint, P.PartOutput>();

    public static P.PartOutput Output(uint part) => outputs.TryGetValue(part, out var o) ? o : null;

    // The timeline those outputs are of (`epoch`): 0 with no client.
    public static uint Timeline => Instance != null ? Instance.epoch : 0;

    // The last SAS and RCS switches, control point and reference frame the
    // server sent for each vessel (VesselOutput.control), mirrored into KSP by MirrorControl.
    readonly Dictionary<uint, P.VesselControlState> controlStates = new Dictionary<uint, P.VesselControlState>();

    // A structure directive received and not yet carried out, with the
    // timeline it was sent on.
    struct PendingDirective {
      public P.Separate Separate;
      public P.DestroyParts Destroy;
      public uint Epoch;
      public uint Id => Separate != null ? Separate.Id : Destroy.Id;
    }
    readonly List<PendingDirective> pendingDirectives = new List<PendingDirective>();
    // The epoch of the last Reconcile received (applied or not): directives
    // that follow it belong to that timeline.
    uint receivedEpoch;
    // The id of the last structure directive carried out.
    uint directivesApplied;

    // A new timeline: nothing in flight on the old one means anything now.
    void ResetTimeline(uint newEpoch) {
      if (newEpoch == epoch) return;
      epoch = newEpoch;
      pendingDirectives.RemoveAll(p => p.Epoch != newEpoch);
      outputs.Clear();
      controlStates.Clear();
      switches.Clear();
      ViewerTimeline(newEpoch);
    }

    // ---- Parts' state -------------------------------------------------------

    void OnPartUpdates(P.PartUpdates updates) {
      if (updates.Epoch != epoch) {
        stats.StaleUpdates++;
        return;
      }
      foreach (P.VesselOutput vessel in updates.Vessels) {
        if (vessel.Full && live.TryGetValue(vessel.Vessel, out LiveVessel lv))
          foreach (uint part in lv.Parts) outputs.Remove(part);
        foreach (P.PartOutput part in vessel.Parts) {
          outputs[part.Part] = part;
          stats.PartOutputs++;
        }
        if (vessel.Control != null) controlStates[vessel.Vessel] = vessel.Control;
      }
    }

    // KSP follows the server's switches, control point and (for the vessel
    // it flies) reference frame for every vessel
    // it holds (VesselOutput.control), every frame, so that stock's lamps,
    // navball and input axes agree with the server's. The switches are
    // written straight into the vessel's action group states, which is what
    // stock's lamps read; ToggleGroup and SetGroup, which are the player's
    // way in and are patched into commands (Patches.cs 30-31), are not
    // called. The control point is the part's control transform
    // (NovaPartModule.ControlTransform) as the vessel's reference. The frame
    // (CTL-25) is stock's speed display mode, which stock's navball and
    // Dragonglass's (its flight topic) both read; stock's own changes of it
    // are patched off (Patches.cs 45-46).
    void MirrorControl() {
      if (controlStates.Count == 0) return;
      foreach (LiveVessel lv in live.Values) {
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD || !controlStates.TryGetValue(lv.Id, out P.VesselControlState c)) continue;
        if (v.ActionGroups[KSPActionGroup.SAS] != c.Sas) v.ActionGroups[KSPActionGroup.SAS] = c.Sas;
        if (v.ActionGroups[KSPActionGroup.RCS] != c.Rcs) v.ActionGroups[KSPActionGroup.RCS] = c.Rcs;
        if (v.ActionGroups[KSPActionGroup.Gear] != c.Legs) v.ActionGroups[KSPActionGroup.Gear] = c.Legs;
        if (v == FlightGlobals.ActiveVessel) {
          FlightGlobals.SpeedDisplayModes mode = c.Frame == P.ReferenceFrame.ReferenceFrameOrbit
            ? FlightGlobals.SpeedDisplayModes.Orbit : FlightGlobals.SpeedDisplayModes.Surface;
          if (FlightGlobals.speedDisplayMode != mode) FlightGlobals.SetSpeedMode(mode);
        }
        if (c.ControlPoint == 0 || !v.loaded || !NovaPartModule.Loaded.TryGetValue(c.ControlPoint, out NovaPartModule nova)) continue;
        Part part = nova.part;
        if (part == null || part.vessel != v) continue;
        Transform reference = nova.ControlTransform();
        if (part.GetReferenceTransform() != reference) part.SetReferenceTransform(reference);
        if (v.GetReferenceTransformPart() != part) v.SetReferenceTransform(part);
      }
    }

    LiveVessel Find(Vessel vessel) {
      foreach (LiveVessel lv in live.Values) if (lv.Vessel == vessel) return lv;
      return null;
    }

    // ---- The active vessel: the server's choice -------------------------------
    //
    // proto/nova_control.proto, SetActiveVessel. Which vessel the player
    // flies is the server's to say: in every desired world, and by this
    // directive whenever it changes in between (the player asked to switch;
    // the active vessel ended and the server chose the next). KSP never
    // keeps a choice of its own: every frame its active vessel is made the
    // server's, and stock's ways of switching are requests to the server
    // instead (Patches.cs).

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

    // ---- Structure directives: what the server decided --------------------------
    //
    // specs/architecture.md D19, §5.5. The server has already made the
    // change in its world and its physics; the directive says what to
    // change in the scene and what the result is. KSP applies no force and
    // reports nothing back: the pieces are puppets the stream places.

    void OnSeparate(P.Separate directive) {
      Restructured(directive.Results);
      pendingDirectives.Add(new PendingDirective { Separate = directive, Epoch = receivedEpoch != 0 ? receivedEpoch : epoch });
      stats.SeparationsReceived++;
    }

    void OnDestroyParts(P.DestroyParts directive) {
      Restructured(directive.Results);
      pendingDirectives.Add(new PendingDirective { Destroy = directive, Epoch = receivedEpoch != 0 ? receivedEpoch : epoch });
      stats.DestructionsReceived++;
    }

    // A stage under way is seen through once the stream has these.
    void Restructured(List<P.VesselIdentity> results) {
      foreach (P.VesselIdentity identity in results) playout.Hold.Restructured(identity.Vessel, identity.StructureRevision);
    }

    // Carry out the directives that are due. One is due when it belongs to
    // the timeline the scene is on and any desired world sent before it has
    // been applied: directives and desired worlds take effect in the order
    // the server sent them.
    void RunDirectives() {
      if (pendingDirectives.Count == 0 || State != Link.Up) return;
      if (!HighLogic.LoadedSceneIsFlight || !FlightGlobals.ready || epoch == 0 || sceneLoading) return;
      while (pendingDirectives.Count > 0) {
        PendingDirective next = pendingDirectives[0];
        if (next.Epoch != epoch) return;
        if (!desiredApplied && desired != null && (desired.Epoch != epoch || next.Id > desired.LastSeparation)) return;
        pendingDirectives.RemoveAt(0);
        if (next.Separate != null) Separate(next.Separate);
        else Destroy(next.Destroy);
        directivesApplied = next.Id;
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
        part.decouple(0f);
        stats.SeparationsExecuted++;
      }
      Regroup(original, directive.Results, directive.Id, directive.Vessel, note, "separate");
      if (note != null) Log.Info("separation " + directive.Id + ": " + note + "; the server's identities were taken all the same");
    }

    void Destroy(P.DestroyParts directive) {
      live.TryGetValue(directive.Vessel, out LiveVessel original);
      // Children before parents: what hangs below a destroyed part is a
      // vessel of its own by the time its parent goes.
      var doomed = new List<Part>();
      foreach (uint id in directive.Parts)
        if (FlightGlobals.FindLoadedPart(id, out Part part) && Alive(part)) doomed.Add(part);
      doomed.Sort((a, b) => Depth(b).CompareTo(Depth(a)));
      foreach (Part part in doomed) {
        foreach (Part child in new List<Part>(part.children)) if (Array.IndexOf(directive.Parts, child.persistentId) < 0) child.decouple(0f);
        outputs.Remove(part.persistentId);
        part.Die();
        stats.PartsDestroyed++;
      }
      Regroup(original, directive.Results, directive.Id, directive.Vessel, null, "destroy_parts");
      bool survives = false;
      foreach (P.VesselIdentity identity in directive.Results) survives |= identity.Vessel == directive.Vessel;
      if (!survives) live.Remove(directive.Vessel);
    }

    static int Depth(Part part) {
      int d = 0;
      for (Part p = part.parent; p != null; p = p.parent) d++;
      return d;
    }

    // Give the scene the identities a structure directive carries. The
    // identities are the server's whatever KSP could do: its world has
    // changed.
    void Regroup(LiveVessel original, List<P.VesselIdentity> result, uint id, uint vessel, string note, string kind) {
      var record = new Dictionary<string, object> {
        ["id"] = id,
        ["kind"] = kind,
        ["vessel"] = vessel,
        ["executed"] = note == null,
        ["note"] = note,
        ["ut"] = Planetarium.GetUniversalTime(),
      };
      var identities = new List<object>();
      foreach (P.VesselIdentity identity in result) {
        LiveVessel lv = Adopt(identity, original, identity.Vessel == vessel);
        identities.Add(new Dictionary<string, object> {
          ["vessel"] = identity.Vessel,
          ["root_part"] = identity.RootPart,
          ["parts"] = new List<object>(new List<uint>(identity.Parts ?? new uint[0]).ConvertAll(x => (object)x)),
          ["ksp_id"] = lv.Vessel != null ? lv.Vessel.persistentId : 0,
          ["ksp_object"] = lv.Vessel != null ? lv.Vessel.GetInstanceID() : 0,
        });
      }
      record["result"] = identities;
      separationLog.Add(record);
    }

    // Give the scene one of the identities a directive carries.
    LiveVessel Adopt(P.VesselIdentity identity, LiveVessel original, bool isOriginal) {
      LiveVessel lv = isOriginal ? original : null;
      if (lv == null) {
        lv = new LiveVessel { Id = identity.Vessel, Verified = true };
        foreach (uint id in identity.Parts ?? new uint[0])
          lv.Parent[id] = original != null && original.Parent.TryGetValue(id, out uint parent) ? parent : 0;
        live[lv.Id] = lv;
        if (original != null) playout.Part(original.Id, lv.Id);
      }
      Update(lv, identity);
      // The KSP vessel standing for it is the one its root part is in.
      Vessel vessel = null;
      if (FlightGlobals.FindLoadedPart(identity.RootPart, out Part root) && Alive(root)) vessel = root.vessel;
      if (vessel != null) {
        foreach (LiveVessel other in live.Values)
          if (other != lv && other.Vessel == vessel) vessel = null;
      }
      lv.Vessel = vessel;
      if (vessel != null) {
        AdoptId(vessel, identity.Vessel);
        HoldAsPuppet(vessel);
      }
      return lv;
    }

    static bool Alive(Part part) =>
      part != null && part.State != PartStates.DEAD && part.vessel != null && part.vessel.state != Vessel.State.DEAD;

    static void Update(LiveVessel lv, P.VesselIdentity identity) {
      lv.Hash = identity.StructureHash ?? new byte[0];
      lv.Revision = identity.StructureRevision;
      lv.Parts = new List<uint>(identity.Parts ?? new uint[0]);
      var parents = new Dictionary<uint, uint>();
      foreach (uint id in lv.Parts) {
        uint parent = lv.Parent.TryGetValue(id, out uint p) ? p : 0;
        parents[id] = parent != 0 && lv.Parts.Contains(parent) ? parent : 0;
      }
      lv.Parent = parents;
    }

    // Decision D18: KSP's vessel id is the server's. A vessel KSP made by
    // itself (a part decoupled) has an id of KSP's choosing until it takes
    // the server's.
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
      public long StaleUpdates;
      public long PartOutputs;
      public int SeparationsReceived, SeparationsExecuted, DestructionsReceived, PartsDestroyed;
      public int ActiveDirectives, ActiveSwitches;
      public long Placements;
      public int GhostsMade, GhostsRemoved, SetOrbits, WarpLimits;
      public int Reconciles;
      public int Kept, Rebuilt, Materialised, TornDown;
      public int PartsReused, PartsBuilt;
      public double LastReconcileMs;
      public int LastKept, LastRebuilt, LastMaterialised, LastTornDown, LastPartsReused, LastPartsBuilt;
    }

    readonly Stats stats = new Stats();
    float launchRequestedAt;
    float adoptedAt;
  }
}
