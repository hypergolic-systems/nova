using System;
using System.Collections.Generic;
using System.Globalization;
using UnityEngine;
using P = Nova.Protocol.Control;
using S = Nova.Core.Persistence.Protos;

namespace Nova.Client {

  // Materialise (specs/architecture.md §7): one vessel's KSP objects from a
  // server definition and kinematic state.
  //
  // The definition is written as the VESSEL node of a stock save and handed
  // to stock's own loader (ProtoVessel), so parts, joints, colliders and
  // placement are built by the code path stock uses for every load, and
  // nothing here patches it. The node carries the server's ids in the
  // fields stock reads its ids from (decision D18), no MODULE nodes (the
  // Nova module holds no state) and no RESOURCE nodes (there are none).
  static class Materialiser {
    static string Num(double v) => v.ToString("R", CultureInfo.InvariantCulture);
    static string Num(float v) => v.ToString("R", CultureInfo.InvariantCulture);
    static string Vec(Vector3 v) => Num(v.x) + "," + Num(v.y) + "," + Num(v.z);
    static string Quat(Quaternion q) => Num(q.x) + "," + Num(q.y) + "," + Num(q.z) + "," + Num(q.w);

    // KSP wants a Guid as well; make it a function of the server's id so it
    // is the same every time the vessel is materialised.
    public static Guid VesselGuid(uint id) => new Guid((int)id, 0x4e6f, 0x7661, 0, 0, 0, 0, 0, 0, 0, 1);

    // Throws if the definition cannot be built here (an unknown part).
    public static ConfigNode VesselNode(P.DesiredVessel desired, double ut, IList<S.Kerbal> crew) {
      S.VesselStructure structure = desired.Definition?.Structure;
      if (structure == null || structure.Parts.Count == 0) throw new InvalidOperationException("vessel " + desired.Vessel + " has no parts");
      S.VesselState state = desired.Definition.State ?? new S.VesselState();
      P.Kinematics k = desired.Kinematics ?? new P.Kinematics();
      CelestialBody body = FlightGlobals.Bodies[(int)k.Body];
      Vessel.Situations situation = Frames.Situation(k.Situation);
      bool landed = situation == Vessel.Situations.LANDED || situation == Vessel.Situations.PRELAUNCH;
      bool splashed = situation == Vessel.Situations.SPLASHED;

      Vector3d position = Frames.Vec(k.Position);
      Vector3d velocity = Frames.Vec(k.Velocity);
      Frames.Surface(body, position, ut, out double latitude, out double longitude, out double altitude);
      Quaternion rotation = Frames.SurfaceRelativeRotation(body, Frames.FromProto(k.Rotation), ut);

      // Stock keeps an orbit for every vessel, landed ones included. The
      // inertial frame of the protocol is the frame Orbit works in.
      var orbit = new Orbit();
      if (desired.Orbit != null) {
        orbit = OrbitOf(desired.Orbit);
        body = orbit.referenceBody;
      } else {
        orbit.UpdateFromFixedVectors(position, velocity, body, ut);
      }

      bool commandable = false;
      foreach (S.PartStructure ps in structure.Parts) {
        AvailablePart info = PartLoader.getPartInfoByName(ps.PartName);
        if (info == null || info.partPrefab == null)
          throw new InvalidOperationException("vessel " + desired.Vessel + " uses part '" + ps.PartName + "', which this install does not have");
        NovaPartModule nova = info.partPrefab.FindModuleImplementing<NovaPartModule>();
        if (nova != null && nova.command) commandable = true;
      }

      var node = new ConfigNode("VESSEL");
      node.AddValue("pid", VesselGuid(desired.Vessel).ToString("N"));
      node.AddValue("persistentId", desired.Vessel);
      node.AddValue("name", string.IsNullOrEmpty(state.Name) ? "Vessel " + desired.Vessel : state.Name);
      node.AddValue("type", TypeOf(desired.Kind).ToString());
      node.AddValue("sit", situation.ToString());
      node.AddValue("landed", landed);
      node.AddValue("skipGroundPositioning", false);
      node.AddValue("skipGroundPositioningForDroppedPart", false);
      node.AddValue("vesselSpawning", false);
      node.AddValue("launchedFrom", "LaunchPad");
      node.AddValue("landedAt", situation == Vessel.Situations.PRELAUNCH ? "LaunchPad" : "");
      node.AddValue("displaylandedAt", "");
      node.AddValue("splashed", splashed);
      node.AddValue("met", 0);
      node.AddValue("lct", Num(ut));
      node.AddValue("lastUT", -1);
      node.AddValue("distanceTraveled", 0);
      node.AddValue("root", 0);
      node.AddValue("lat", Num(latitude));
      node.AddValue("lon", Num(longitude));
      node.AddValue("alt", Num(altitude));
      node.AddValue("hgt", -1);
      node.AddValue("nrm", "0,1,0");
      node.AddValue("rot", Quat(rotation));
      node.AddValue("CoM", "0,0,0");
      node.AddValue("stg", 0);
      node.AddValue("prst", false);
      node.AddValue("ref", 0);
      node.AddValue("ctrl", commandable);
      node.AddValue("PQSMin", 0);
      node.AddValue("PQSMax", 0);
      node.AddValue("altDispState", "DEFAULT");

      ConfigNode orbitNode = node.AddNode("ORBIT");
      orbitNode.AddValue("SMA", Num(orbit.semiMajorAxis));
      orbitNode.AddValue("ECC", Num(orbit.eccentricity));
      orbitNode.AddValue("INC", Num(orbit.inclination));
      orbitNode.AddValue("LPE", Num(orbit.argumentOfPeriapsis));
      orbitNode.AddValue("LAN", Num(orbit.LAN));
      orbitNode.AddValue("MNA", Num(orbit.meanAnomalyAtEpoch));
      orbitNode.AddValue("EPH", Num(orbit.epoch));
      orbitNode.AddValue("REF", body.flightGlobalsIndex);

      // Rest poses are kept as the craft was launched (nova.proto,
      // PartStructure.org_pos): take them relative to this vessel's root.
      Vector3 rootPosition = Pos(structure.Parts[0]);
      Quaternion rootInverse = Quaternion.Inverse(Rot(structure.Parts[0]));

      // attN lines: node id and the index of the part on it.
      var attached = new List<KeyValuePair<string, int>>[structure.Parts.Count];
      for (int i = 0; i < attached.Length; i++) attached[i] = new List<KeyValuePair<string, int>>();
      for (int i = 1; i < structure.Parts.Count; i++) {
        S.PartStructure ps = structure.Parts[i];
        S.Attachment a = ps.Attachment;
        if (a == null || a.SrfAttachPos != null || ps.ParentIndex < 0) continue;
        Part child = PartLoader.getPartInfoByName(ps.PartName).partPrefab;
        Part parent = PartLoader.getPartInfoByName(structure.Parts[ps.ParentIndex].PartName).partPrefab;
        if (a.ChildNodeIndex >= 0 && a.ChildNodeIndex < child.attachNodes.Count)
          attached[i].Add(new KeyValuePair<string, int>(child.attachNodes[a.ChildNodeIndex].id, ps.ParentIndex));
        if (a.ParentNodeIndex >= 0 && a.ParentNodeIndex < parent.attachNodes.Count)
          attached[ps.ParentIndex].Add(new KeyValuePair<string, int>(parent.attachNodes[a.ParentNodeIndex].id, i));
      }

      for (int i = 0; i < structure.Parts.Count; i++) {
        S.PartStructure ps = structure.Parts[i];
        AvailablePart info = PartLoader.getPartInfoByName(ps.PartName);
        bool surface = ps.Attachment != null && ps.Attachment.SrfAttachPos != null;
        ConfigNode part = node.AddNode("PART");
        part.AddValue("name", info.name);
        part.AddValue("cid", ps.Id);
        part.AddValue("uid", ps.Id);
        part.AddValue("mid", 1);
        part.AddValue("persistentId", ps.Id);
        part.AddValue("launchID", 1);
        part.AddValue("parent", Math.Max(ps.ParentIndex, 0));
        part.AddValue("position", Vec(rootInverse * (Pos(ps) - rootPosition)));
        part.AddValue("rotation", Quat(rootInverse * Rot(ps)));
        part.AddValue("mirror", "1,1,1");
        part.AddValue("symMethod", "Radial");
        part.AddValue("istg", -1);
        part.AddValue("resPri", 0);
        part.AddValue("dstg", 0);
        part.AddValue("sqor", -1);
        part.AddValue("sepI", -1);
        part.AddValue("sidx", -1);
        part.AddValue("attm", surface ? 1 : 0);
        part.AddValue("sameVesselCollision", false);
        part.AddValue("srfN", surface ? "srfAttach, " + ps.ParentIndex : ", -1");
        foreach (KeyValuePair<string, int> a in attached[i]) part.AddValue("attN", a.Key + ", " + a.Value);
        // The kerbals in its seats, in seat order (crew.md): stock spawns them
        // from the roster by name, which BuildGame and SyncRoster keep.
        if (crew != null) {
          var seated = new List<S.Kerbal>();
          foreach (S.Kerbal kerbal in crew) if (kerbal.State == 1 && kerbal.AssignedPartId == ps.Id) seated.Add(kerbal);
          seated.Sort((a, b) => a.SeatIndex.CompareTo(b.SeatIndex));
          foreach (S.Kerbal kerbal in seated) part.AddValue("crew", kerbal.Name);
        }
        part.AddValue("mass", Num(info.partPrefab.mass));
        part.AddValue("shielded", false);
        part.AddValue("temp", 300);
        part.AddValue("tempExt", 300);
        part.AddValue("tempExtUnexp", 300);
        part.AddValue("staticPressureAtm", 0);
        part.AddValue("expt", 0.5);
        part.AddValue("state", 0);
        part.AddValue("PreFailState", 0);
        part.AddValue("attached", true);
        part.AddValue("autostrutMode", "Off");
        part.AddValue("rigidAttachment", false);
        part.AddValue("flag", "Squad/Flags/default");
        part.AddValue("rTrf", info.name);
        part.AddValue("modCost", 0);
        part.AddValue("modMass", 0);
        part.AddNode("EVENTS");
        part.AddNode("ACTIONS");
        part.AddNode("PARTDATA");
      }

      node.AddNode("ACTIONGROUPS");
      ConfigNode discovery = node.AddNode("DISCOVERY");
      discovery.AddValue("state", -1);
      discovery.AddValue("lastObservedTime", 0);
      discovery.AddValue("lifetime", "Infinity");
      discovery.AddValue("refTime", "Infinity");
      discovery.AddValue("size", 2);
      node.AddNode("FLIGHTPLAN");
      ConfigNode ctrl = node.AddNode("CTRLSTATE");
      ctrl.AddValue("mainThrottle", Num(desired.Throttle));
      node.AddNode("VESSELMODULES");
      return node;
    }

    // The server's kind of vessel as stock's vessel type.
    public static VesselType TypeOf(P.VesselKind kind) {
      switch (kind) {
        case P.VesselKind.VesselKindProbe: return VesselType.Probe;
        case P.VesselKind.VesselKindShip: return VesselType.Ship;
        default: return VesselType.Debris;
      }
    }

    static Orbit OrbitOf(P.Orbit o) =>
      new Orbit(o.Inclination * 180.0 / Math.PI, o.Eccentricity, o.SemiMajorAxis, o.Lan * 180.0 / Math.PI,
        o.ArgumentOfPeriapsis * 180.0 / Math.PI, o.MeanAnomalyAtEpoch, o.Epoch, FlightGlobals.Bodies[(int)o.Body]);

    // A ghost (specs/architecture.md §7, decision D12): a vessel of the
    // server's world that is not materialised, as the stock object every
    // stock display already knows how to show: an unloaded Vessel, which
    // has an orbit (or a place on the ground), a name, a type and an id,
    // and no Part objects. Its VESSEL node is the one stock saves for any
    // vessel out of physics range, with one PART entry, which stock needs
    // to tell a vessel from nothing (it is the vessel's root part by name,
    // and is never built: a ghost is never loaded).
    public static ConfigNode GhostNode(P.GhostVessel ghost, double ut) {
      P.Kinematics k = ghost.Kinematics ?? new P.Kinematics();
      CelestialBody body = FlightGlobals.Bodies[(int)(ghost.Orbit != null ? ghost.Orbit.Body : k.Body)];
      Vessel.Situations situation = Frames.Situation(k.Situation);
      bool landed = situation == Vessel.Situations.LANDED || situation == Vessel.Situations.PRELAUNCH;
      bool splashed = situation == Vessel.Situations.SPLASHED;
      Vector3d position = Frames.Vec(k.Position);
      Vector3d velocity = Frames.Vec(k.Velocity);
      Frames.Surface(body, position, ut, out double latitude, out double longitude, out double altitude);
      Quaternion rotation = Frames.SurfaceRelativeRotation(body, Frames.FromProto(k.Rotation), ut);
      Orbit orbit;
      if (ghost.Orbit != null) {
        orbit = OrbitOf(ghost.Orbit);
      } else {
        orbit = new Orbit();
        orbit.UpdateFromFixedVectors(position, velocity, body, ut);
      }

      var node = new ConfigNode("VESSEL");
      node.AddValue("pid", VesselGuid(ghost.Vessel).ToString("N"));
      node.AddValue("persistentId", ghost.Vessel);
      node.AddValue("name", string.IsNullOrEmpty(ghost.Name) ? "Vessel " + ghost.Vessel : ghost.Name);
      node.AddValue("type", TypeOf(ghost.Kind).ToString());
      node.AddValue("sit", situation.ToString());
      node.AddValue("landed", landed);
      node.AddValue("skipGroundPositioning", false);
      node.AddValue("skipGroundPositioningForDroppedPart", false);
      node.AddValue("vesselSpawning", false);
      node.AddValue("launchedFrom", "LaunchPad");
      node.AddValue("landedAt", "");
      node.AddValue("displaylandedAt", "");
      node.AddValue("splashed", splashed);
      node.AddValue("met", 0);
      node.AddValue("lct", Num(ut));
      node.AddValue("lastUT", -1);
      node.AddValue("distanceTraveled", 0);
      node.AddValue("root", 0);
      node.AddValue("lat", Num(latitude));
      node.AddValue("lon", Num(longitude));
      node.AddValue("alt", Num(altitude));
      node.AddValue("hgt", -1);
      node.AddValue("nrm", "0,1,0");
      node.AddValue("rot", Quat(rotation));
      node.AddValue("CoM", "0,0,0");
      node.AddValue("stg", 0);
      node.AddValue("prst", false);
      node.AddValue("ref", 0);
      node.AddValue("ctrl", ghost.Kind != P.VesselKind.VesselKindDebris);
      node.AddValue("PQSMin", 0);
      node.AddValue("PQSMax", 0);
      node.AddValue("altDispState", "DEFAULT");

      ConfigNode orbitNode = node.AddNode("ORBIT");
      orbitNode.AddValue("SMA", Num(orbit.semiMajorAxis));
      orbitNode.AddValue("ECC", Num(orbit.eccentricity));
      orbitNode.AddValue("INC", Num(orbit.inclination));
      orbitNode.AddValue("LPE", Num(orbit.argumentOfPeriapsis));
      orbitNode.AddValue("LAN", Num(orbit.LAN));
      orbitNode.AddValue("MNA", Num(orbit.meanAnomalyAtEpoch));
      orbitNode.AddValue("EPH", Num(orbit.epoch));
      orbitNode.AddValue("REF", body.flightGlobalsIndex);

      AvailablePart info = string.IsNullOrEmpty(ghost.RootPart) ? null : PartLoader.getPartInfoByName(ghost.RootPart);
      if (info != null && GhostParts) {
        ConfigNode part = node.AddNode("PART");
        part.AddValue("name", info.name);
        part.AddValue("cid", 0);
        part.AddValue("uid", 0);
        part.AddValue("mid", 0);
        // Not the server's part id: the part is not in the scene, and the
        // id is free for the day the vessel is materialised beside it.
        part.AddValue("persistentId", 0);
        part.AddValue("launchID", 1);
        part.AddValue("parent", 0);
        part.AddValue("position", "0,0,0");
        part.AddValue("rotation", "0,0,0,1");
        part.AddValue("mirror", "1,1,1");
        part.AddValue("symMethod", "Radial");
        part.AddValue("istg", -1);
        part.AddValue("resPri", 0);
        part.AddValue("dstg", 0);
        part.AddValue("sqor", -1);
        part.AddValue("sepI", -1);
        part.AddValue("sidx", -1);
        part.AddValue("attm", 0);
        part.AddValue("sameVesselCollision", false);
        part.AddValue("srfN", ", -1");
        part.AddValue("mass", Num(info.partPrefab.mass));
        part.AddValue("shielded", false);
        part.AddValue("temp", 300);
        part.AddValue("tempExt", 300);
        part.AddValue("tempExtUnexp", 300);
        part.AddValue("staticPressureAtm", 0);
        part.AddValue("expt", 0.5);
        part.AddValue("state", 0);
        part.AddValue("PreFailState", 0);
        part.AddValue("attached", true);
        part.AddValue("autostrutMode", "Off");
        part.AddValue("rigidAttachment", false);
        part.AddValue("flag", "Squad/Flags/default");
        part.AddValue("rTrf", info.name);
        part.AddValue("modCost", 0);
        part.AddValue("modMass", 0);
        part.AddNode("EVENTS");
        part.AddNode("ACTIONS");
        part.AddNode("PARTDATA");
      }

      node.AddNode("ACTIONGROUPS");
      ConfigNode discovery = node.AddNode("DISCOVERY");
      discovery.AddValue("state", -1);
      discovery.AddValue("lastObservedTime", 0);
      discovery.AddValue("lifetime", "Infinity");
      discovery.AddValue("refTime", "Infinity");
      discovery.AddValue("size", 2);
      node.AddNode("FLIGHTPLAN");
      node.AddNode("CTRLSTATE");
      node.AddNode("VESSELMODULES");
      return node;
    }

    // Whether a ghost's node names its root part (see GhostNode). The spike
    // for decision D12 ran both ways; NOVA_GHOST_PARTS=0 is the other.
    public static readonly bool GhostParts = Environment.GetEnvironmentVariable("NOVA_GHOST_PARTS") != "0";

    // In a running scene: a ghost, now.
    public static Vessel SpawnGhost(P.GhostVessel ghost, double ut) {
      ConfigNode node = GhostNode(ghost, ut);
      var proto = new ProtoVessel(node, HighLogic.CurrentGame);
      proto.Load(HighLogic.CurrentGame.flightState);
      Vessel vessel = proto.vesselRef;
      if (vessel == null) throw new InvalidOperationException("stock did not create ghost vessel " + ghost.Vessel);
      if (!HighLogic.CurrentGame.flightState.protoVessels.Contains(proto)) HighLogic.CurrentGame.flightState.protoVessels.Add(proto);
      return vessel;
    }

    static Vector3 Pos(S.PartStructure ps) => ps.OrgPos == null ? Vector3.zero : new Vector3(ps.OrgPos.X, ps.OrgPos.Y, ps.OrgPos.Z);
    static Quaternion Rot(S.PartStructure ps) =>
      ps.OrgRot == null || ps.OrgRot.X == 0 && ps.OrgRot.Y == 0 && ps.OrgRot.Z == 0 && ps.OrgRot.W == 0
        ? Quaternion.identity
        : new Quaternion(ps.OrgRot.X, ps.OrgRot.Y, ps.OrgRot.Z, ps.OrgRot.W);

    // The stock Game KSP needs to hold a scene: nothing of the world but the
    // vessels to materialise in it (none outside flight). See
    // specs/architecture.md §13, "Minimal stock Game".
    //
    // The vessels' kinematics are as of `world.Ut`; the scene starts at
    // `ut`, which is later when KSP's clock has moved on since the server
    // described the world.
    public static Game BuildGame(P.Reconcile world, bool flight, string title, double ut, bool ghosts) {
      var root = new ConfigNode("FLIGHTSTATE");
      root.AddValue("version", Versioning.GetVersionString());
      root.AddValue("UT", Num(ut));
      int active = 0;
      if (flight) {
        for (int i = 0; i < world.Vessels.Count; i++) {
          root.AddNode(VesselNode(world.Vessels[i], world.Ut, world.Crews));
          if (world.Vessels[i].Vessel == world.ActiveVessel) active = i;
        }
      }
      // Ghosts after the materialised vessels, so that the index of the
      // active vessel is as counted above.
      if (ghosts) foreach (P.GhostVessel ghost in world.Ghosts) root.AddNode(GhostNode(ghost, world.Ut));
      root.AddValue("activeVessel", active);

      var game = new Game();
      game.Title = title;
      game.Mode = Game.Modes.SANDBOX;
      game.Parameters = GameParameters.GetDefaultParameters(Game.Modes.SANDBOX, GameParameters.Preset.Normal);
      // Stock's comms network would decide which vessels can be controlled
      // from the stock command modules, which are gone. Comms are Nova's.
      game.Parameters.Difficulty.EnableCommNet = false;
      game.flagURL = "Squad/Flags/default";
      game.startScene = GameScenes.SPACECENTER;
      // The server's kerbals (crew.md): KSP's roster only mirrors them.
      game.CrewRoster = new KerbalRoster(Game.Modes.SANDBOX);
      SyncRoster(game.CrewRoster, world.Crews);
      // The scenario modules stock gives a new sandbox game. The scenes'
      // own UI expects them (without AlarmClockScenario the space centre
      // throws on arrival). They hold no world state that matters, and none
      // of it is saved. Not the asteroid spawner: vessels are the server's.
      foreach (KSPScenarioType scenario in KSPScenarioType.GetAllScenarioTypesInAssemblies()) {
        if (!scenario.ScenarioAttributes.HasCreateOption(ScenarioCreationOptions.AddToNewSandboxGames)) continue;
        if (scenario.ModuleType == typeof(ScenarioDiscoverableObjects)) continue;
        if (scenario.ModuleType == typeof(CommNet.CommNetScenario)) continue;
        game.AddProtoScenarioModule(scenario.ModuleType, scenario.ScenarioAttributes.TargetScenes);
      }
      game.flightState = new FlightState(root, game);
      game.flightState.universalTime = ut;
      game.flightState.activeVesselIdx = active;
      return game;
    }

    // KSP's roster made to say what the server's does: every kerbal there,
    // with their trait and whether they are flying, available or dead.
    public static void SyncRoster(KerbalRoster roster, IList<S.Kerbal> crew) {
      if (roster == null || crew == null) return;
      foreach (S.Kerbal kerbal in crew) {
        ProtoCrewMember pcm = roster[kerbal.Name];
        if (pcm == null) {
          pcm = new ProtoCrewMember(ProtoCrewMember.KerbalType.Crew, kerbal.Name);
          pcm.gender = kerbal.Gender == 1 ? ProtoCrewMember.Gender.Female : ProtoCrewMember.Gender.Male;
          pcm.veteran = kerbal.Veteran;
          pcm.seatIdx = -1;
          KerbalRoster.SetExperienceTrait(pcm, kerbal.Trait);
          roster.AddCrewMember(pcm);
        }
        pcm.rosterStatus = kerbal.State == 1 ? ProtoCrewMember.RosterStatus.Assigned
          : kerbal.State == 2 ? ProtoCrewMember.RosterStatus.Dead
          : kerbal.State == 3 ? ProtoCrewMember.RosterStatus.Missing
          : ProtoCrewMember.RosterStatus.Available;
      }
    }

    // In a running flight scene: the same node, loaded now.
    public static Vessel Spawn(P.DesiredVessel desired, double ut, IList<S.Kerbal> crew) {
      SyncRoster(HighLogic.CurrentGame?.CrewRoster, crew);
      ConfigNode node = VesselNode(desired, ut, crew);
      var proto = new ProtoVessel(node, HighLogic.CurrentGame);
      proto.Load(HighLogic.CurrentGame.flightState);
      Vessel vessel = proto.vesselRef;
      if (vessel == null) throw new InvalidOperationException("stock did not create vessel " + desired.Vessel);
      if (!HighLogic.CurrentGame.flightState.protoVessels.Contains(proto)) HighLogic.CurrentGame.flightState.protoVessels.Add(proto);
      // Stock leaves a new vessel unloaded until it notices it is in range.
      // It is wanted now: a vessel has to be loaded to be made active
      // without stock reloading the whole scene around it.
      if (!vessel.loaded) vessel.Load();
      return vessel;
    }
  }
}
