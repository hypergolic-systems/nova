using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // What the headless harness can ask and do (mod/Nova.TestDriver calls
  // Call by reflection through its `nova` command, so neither assembly
  // references the other). Nothing here is reachable in normal play.
  public static class TestHooks {
    public static object Call(string op, Dictionary<string, object> args) {
      NovaClient nova = NovaClient.Instance;
      if (nova == null) throw new InvalidOperationException("Nova.Client is not running");
      return nova.Hook(op, args ?? new Dictionary<string, object>());
    }
  }

  public sealed partial class NovaClient {
    static string Text(Dictionary<string, object> args, string name, string fallback) =>
      args.TryGetValue(name, out object v) && v != null ? v.ToString() : fallback;

    internal object Hook(string op, Dictionary<string, object> args) {
      switch (op) {
        case "status": return HookStatus();
        case "vessels": return HookVessels();
        case "new_game": NewGame(Text(args, "title", "Harness")); return true;
        case "launch":
          launchRequestedAt = Time.realtimeSinceStartup;
          Launch(Text(args, "craft", "slice"), Text(args, "site", "LaunchPad"));
          return true;
        case "stage": Stage(); return true;
        case "quicksave": Quicksave(); return true;
        case "quickload": Quickload(); return true;
        case "revert": RevertToLaunch(); return true;
        case "reset_measurements": stats.ResetMeasurements(); return true;
        case "watch":
          watches.Add(Convert.ToDouble(args["ut"], System.Globalization.CultureInfo.InvariantCulture));
          return true;
        case "samples": return new List<object>(samples.ToArray());
        case "thrust_changes": return new List<object>(thrustChanges.ToArray());
        case "separations": return new List<object>(separationLog.ToArray());
        case "attach_nodes": return HookAttachNodes(Text(args, "part", ""));
        case "reported_parts": return HookReportedParts();
        case "switch_to": SwitchTo(Convert.ToUInt32(args["vessel"], System.Globalization.CultureInfo.InvariantCulture)); return true;
        // Stock's way of switching vessel (the [ and ] keys, the map view),
        // to prove it is a request to the server and not a switch.
        case "stock_switch": {
          uint id = Convert.ToUInt32(args["vessel"], System.Globalization.CultureInfo.InvariantCulture);
          if (!live.TryGetValue(id, out LiveVessel target) || target.Vessel == null) throw new ArgumentException("no live vessel " + id);
          bool force = Text(args, "force", "false") == "true";
          return force ? FlightGlobals.ForceSetActiveVessel(target.Vessel) : FlightGlobals.SetActiveVessel(target.Vessel);
        }
        // Stock's own choice of the next vessel after the active one's
        // root is destroyed (FlightLogger), which must do nothing.
        case "stock_attempt_switch": {
          if (FlightLogger.fetch == null) throw new InvalidOperationException("no FlightLogger");
          FlightLogger.fetch.AttemptVesselSwitch();
          return true;
        }
        // The stock entry points, to prove the patches route them.
        case "stock_quicksave": QuickSaveLoad.QuickSave(); return true;
        case "stock_revert": FlightDriver.RevertToLaunch(); return true;
        case "stock_save": return GamePersistence.SaveGame("persistent", HighLogic.SaveFolder, SaveMode.OVERWRITE);
        // Stock's way into the editor, which RequestScene then answers.
        case "stock_editor": EditorDriver.StartEditor(EditorFacility.VAB); return true;
        case "failure_dialog": return failureShown;
        // Destroy a part the way a collision does (Part.explode): KSP makes
        // a vessel of each part attached to it, and then it is gone.
        case "explode": {
          uint id = Convert.ToUInt32(args["part"], System.Globalization.CultureInfo.InvariantCulture);
          if (!FlightGlobals.FindLoadedPart(id, out Part doomed) || doomed == null) throw new ArgumentException("no loaded part " + id);
          doomed.explode();
          return true;
        }
        default: throw new ArgumentException("unknown nova op '" + op + "'");
      }
    }

    // UTs the harness wants the active vessel sampled at: the first physics
    // frame at or after each.
    readonly List<double> watches = new List<double>();
    readonly List<object> samples = new List<object>();
    // Every change of the thrust applied to a part: part, UT, newtons.
    readonly List<object> thrustChanges = new List<object>();
    readonly Dictionary<uint, double> lastThrust = new Dictionary<uint, double>();
    // Every Separate directive carried out: what it said, whether the joint
    // was there to break, and the KSP vessels its identities went to.
    readonly List<object> separationLog = new List<object>();

    // Every part as it was reported to the server, attach nodes and all:
    // what the harness writes out as the extracted attach-node file.
    static object HookReportedParts() {
      List<object> Nodes(List<P.AttachNode> nodes) {
        var list = new List<object>();
        foreach (P.AttachNode node in nodes) list.Add(Described(node));
        return list;
      }
      var parts = new List<object>();
      foreach (P.LoadedPart part in Install.Reported) {
        var variants = new List<object>();
        foreach (P.VariantNodes variant in part.Variants)
          variants.Add(new Dictionary<string, object> { ["name"] = variant.Variant, ["nodes"] = Nodes(variant.AttachNodes) });
        parts.Add(new Dictionary<string, object> {
          ["name"] = part.Name,
          ["nodes"] = Nodes(part.AttachNodes),
          ["surface"] = part.SurfaceNode != null ? Described(part.SurfaceNode) : null,
          ["variants"] = variants,
        });
      }
      return parts;
    }

    static Dictionary<string, object> Described(P.AttachNode node) => new Dictionary<string, object> {
      ["id"] = node.Id,
      ["kind"] = node.Kind == P.NodeKind.NodeKindDock ? "dock" : node.Kind == P.NodeKind.NodeKindSurface ? "surface" : "stack",
      ["position"] = new List<object> { node.Position.X, node.Position.Y, node.Position.Z },
      ["orientation"] = new List<object> { node.Orientation.X, node.Orientation.Y, node.Orientation.Z },
      ["size"] = node.Size,
    };

    // A prefab's stack and dock nodes as KSP holds them now: what the
    // server stacked the craft from must agree with.
    static object HookAttachNodes(string name) {
      AvailablePart info = PartLoader.getPartInfoByName(name);
      if (info == null || info.partPrefab == null) throw new ArgumentException("no part '" + name + "'");
      var nodes = new List<object>();
      foreach (AttachNode node in info.partPrefab.attachNodes)
        nodes.Add(new Dictionary<string, object> {
          ["id"] = node.id,
          ["position"] = new List<object> { node.position.x, node.position.y, node.position.z },
          ["size"] = node.size,
        });
      return nodes;
    }
    // Each vessel as read back from KSP straight after the last reconcile,
    // and again at the end of that physics frame, which is the state the
    // first FrameInput of the new timeline reports.
    readonly List<object> placed = new List<object>();
    readonly List<object> placedAtFrameEnd = new List<object>();
    bool capturePlacedAtFrameEnd;

    static Dictionary<string, object> Sample(uint id, Vessel v, bool frameEnd) {
      P.Kinematics k = Frames.Of(v, frameEnd);
      double mass = 0;
      if (v.loaded) foreach (Part part in v.parts) mass += (part.mass + part.resourceMass) * 1000.0;
      return new Dictionary<string, object> {
        ["id"] = id,
        ["ut"] = Planetarium.GetUniversalTime(),
        ["fixed_time"] = Time.fixedTime,
        ["position"] = new List<object> { k.Position.X, k.Position.Y, k.Position.Z },
        ["velocity"] = new List<object> { k.Velocity.X, k.Velocity.Y, k.Velocity.Z },
        ["rotation"] = new List<object> { k.Rotation.X, k.Rotation.Y, k.Rotation.Z, k.Rotation.W },
        ["angular_velocity"] = new List<object> { k.AngularVelocity.X, k.AngularVelocity.Y, k.AngularVelocity.Z },
        ["situation"] = v.situation.ToString(),
        ["altitude"] = v.mainBody.GetAltitude(v.rootPart != null ? v.rootPart.transform.position : v.transform.position),
        ["vertical_speed"] = v.verticalSpeed,
        ["mass"] = mass,
        ["throttle"] = v.ctrlState != null ? v.ctrlState.mainThrottle : 0f,
        ["packed"] = v.packed,
      };
    }

    // Called at the end of every physics frame in flight.
    void Observe() {
      double ut = Planetarium.GetUniversalTime();
      if (capturePlacedAtFrameEnd) {
        capturePlacedAtFrameEnd = false;
        placedAtFrameEnd.Clear();
        foreach (LiveVessel each in live.Values)
          if (each.Vessel != null) placedAtFrameEnd.Add(Sample(each.Id, each.Vessel, true));
      }

      foreach (KeyValuePair<uint, NovaPartModule> kv in NovaPartModule.Loaded) {
        double thrust = kv.Value.AppliedThrust;
        if (lastThrust.TryGetValue(kv.Key, out double before) ? before == thrust : thrust == 0.0) continue;
        lastThrust[kv.Key] = thrust;
        thrustChanges.Add(new Dictionary<string, object> { ["part"] = kv.Key, ["ut"] = ut, ["thrust"] = thrust, ["epoch"] = epoch });
      }
      if (watches.Count == 0) return;
      Vessel v = FlightGlobals.ActiveVessel;
      LiveVessel lv = v != null ? Find(v) : null;
      if (lv == null) return;
      for (int i = watches.Count - 1; i >= 0; i--) {
        if (ut < watches[i]) continue;
        Dictionary<string, object> sample = Sample(lv.Id, v, true);
        sample["wanted_ut"] = watches[i];
        samples.Add(sample);
        watches.RemoveAt(i);
      }
    }

    object HookStatus() {
      Announcement a = server.Announcement;
      var result = new Dictionary<string, object> {
        ["state"] = State.ToString(),
        ["active"] = Active,
        ["failure"] = Failure,
        ["epoch"] = epoch,
        ["server_scene"] = serverScene.ToString(),
        ["desired_applied"] = desiredApplied,
        ["scene_loading"] = sceneLoading,
        ["server_running"] = server.Running,
        ["server_pid"] = a != null ? a.Pid : 0,
        ["control"] = a != null ? a.Control : null,
        ["topics_url"] = welcome != null ? welcome.TopicsUrl : null,
        ["topics_token"] = welcome != null ? welcome.TopicsToken : null,
        ["server_log"] = welcome != null ? welcome.LogPath : null,
        ["server_build"] = welcome != null ? welcome.Build : null,
        ["protocol"] = (int)P.ProtocolVersion.ProtocolVersionCurrent,
        ["data_dir"] = dataDirectory,
        ["install_reported"] = installReported,
        ["install_accepted"] = installAccepted,
        ["install_refused"] = refused,
        ["install_warnings"] = new List<object>(installWarnings.ToArray()),
        ["install_problems"] = new List<object>(installProblems.ToArray()),
        ["server_active"] = serverActive,
        ["active_directives"] = stats.ActiveDirectives,
        ["active_switches"] = stats.ActiveSwitches,
        ["definitions"] = definitions,
        ["simulated_parts"] = new List<object>(Install.Simulated.ToArray()),
        ["gamedata"] = gameData,
        ["warnings"] = Log.Warnings,
        ["errors"] = Log.Errors,
        ["ut"] = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : 0.0,
        ["frames"] = stats.Frames,
        ["stale_frames"] = stats.StaleFrames,
        ["last_output_seq"] = (double)lastOutputSeq,
        ["seq"] = (double)seq,
        ["part_outputs"] = stats.PartOutputs,
        ["outputs_held"] = outputs.Count,
        ["event_failures"] = stats.EventFailures,
        ["events_awaiting"] = awaiting.Count,
        ["splits"] = stats.Splits,
        ["superseded"] = stats.Superseded,
        ["separations_received"] = stats.SeparationsReceived,
        ["separations_executed"] = stats.SeparationsExecuted,
        ["separations_applied"] = separationsApplied,
        ["separations_waiting"] = pendingSeparations.Count,
        ["bytes_sent"] = connection != null ? connection.BytesSent : 0,
        ["bytes_received"] = connection != null ? connection.BytesReceived : 0,
        ["frame_cost_mean_us"] = stats.CostMeanMicros,
        ["frame_cost_max_us"] = stats.CostMaxMicros,
        ["frame_cost_samples"] = stats.CostCount,
        ["lag_mean_frames"] = stats.LagMean,
        ["lag_max_frames"] = stats.LagMax,
        ["scene_to_ready_s"] = adoptedAt - sceneRequestedAt,
        ["launch_to_ready_s"] = launchRequestedAt > 0 && adoptedAt > launchRequestedAt ? adoptedAt - launchRequestedAt : -1.0,
        ["launch_to_physics_s"] = launchRequestedAt > 0 && firstUnpackAt > launchRequestedAt ? firstUnpackAt - launchRequestedAt : -1.0,
        ["reconcile"] = new Dictionary<string, object> {
          ["count"] = stats.Reconciles,
          ["kept"] = stats.Kept,
          ["rebuilt"] = stats.Rebuilt,
          ["materialised"] = stats.Materialised,
          ["torn_down"] = stats.TornDown,
          ["parts_reused"] = stats.PartsReused,
          ["parts_built"] = stats.PartsBuilt,
          ["last_ms"] = stats.LastReconcileMs,
          ["last_kept"] = stats.LastKept,
          ["last_rebuilt"] = stats.LastRebuilt,
          ["last_materialised"] = stats.LastMaterialised,
          ["last_torn_down"] = stats.LastTornDown,
          ["last_parts_reused"] = stats.LastPartsReused,
          ["last_parts_built"] = stats.LastPartsBuilt,
        },
      };
      result["placed"] = new List<object>(placed.ToArray());
      result["placed_at_frame_end"] = new List<object>(placedAtFrameEnd.ToArray());
      var commands = new Dictionary<string, object>();
      foreach (KeyValuePair<string, Dictionary<string, object>> kv in lastResults) commands[kv.Key] = kv.Value;
      result["commands"] = commands;
      return result;
    }

    // Both sides of every vessel: what KSP has, and what the server last
    // said about the same parts.
    object HookVessels() {
      var list = new List<object>();
      double ut = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : 0.0;
      foreach (LiveVessel lv in live.Values) {
        Vessel v = lv.Vessel;
        var entry = new Dictionary<string, object> {
          ["id"] = lv.Id,
          ["hash"] = BitConverter.ToString(lv.Hash ?? new byte[0]).Replace("-", "").ToLowerInvariant(),
          ["server_parts"] = new List<object>(lv.Parts.ConvertAll(x => (object)x)),
          ["exists"] = v != null && v.state != Vessel.State.DEAD,
        };
        if (v != null && v.state != Vessel.State.DEAD) {
          P.Kinematics k = Frames.Of(v);
          entry["ksp_id"] = v.persistentId;
          entry["ksp_object"] = v.GetInstanceID();
          entry["name"] = v.vesselName;
          entry["active"] = v == FlightGlobals.ActiveVessel;
          entry["loaded"] = v.loaded;
          entry["packed"] = v.packed;
          entry["situation"] = v.situation.ToString();
          entry["controllable"] = v.IsControllable;
          entry["position"] = new List<object> { k.Position.X, k.Position.Y, k.Position.Z };
          entry["velocity"] = new List<object> { k.Velocity.X, k.Velocity.Y, k.Velocity.Z };
          entry["rotation"] = new List<object> { k.Rotation.X, k.Rotation.Y, k.Rotation.Z, k.Rotation.W };
          entry["angular_velocity"] = new List<object> { k.AngularVelocity.X, k.AngularVelocity.Y, k.AngularVelocity.Z };
          entry["latitude"] = v.latitude;
          entry["longitude"] = v.longitude;
          entry["altitude"] = v.altitude;
          // How far the root part's stack axis is from straight up.
          entry["tilt_deg"] = v.rootPart != null ? Vector3.Angle(v.rootPart.transform.up, (Vector3)v.upAxis) : -1f;
          double kspMass = 0, serverMass = 0, thrust = 0, applied = 0;
          bool serverComplete = true;
          var parts = new List<object>();
          if (v.loaded) {
            foreach (Part part in v.parts) {
              P.PartOutput output = Output(part.persistentId);
              double mass = (part.mass + part.resourceMass) * 1000.0;
              double serverPart = double.NaN;
              if (output != null && output.Mass != null) {
                serverPart = output.Mass.Value + output.Mass.Rate * (ut - output.Mass.Ut);
                serverMass += serverPart;
              } else {
                serverComplete = false;
              }
              kspMass += mass;
              NovaPartModule nova = part.FindModuleImplementing<NovaPartModule>();
              if (output != null) thrust += output.Thrust;
              if (nova != null) applied += nova.AppliedThrust;
              var modules = new List<object>();
              foreach (PartModule m in part.Modules) modules.Add(m.moduleName);
              parts.Add(new Dictionary<string, object> {
                ["id"] = part.persistentId,
                ["name"] = part.partInfo.name,
                ["object"] = part.gameObject.GetInstanceID(),
                ["parent"] = part.parent != null ? part.parent.persistentId : 0,
                ["mass"] = mass,
                ["rb_mass"] = part.rb != null ? part.rb.mass * 1000.0 : 0.0,
                ["server_mass"] = serverPart,
                ["server_mass_rate"] = output != null && output.Mass != null ? output.Mass.Rate : 0.0,
                ["thrust"] = output != null ? output.Thrust : 0.0,
                ["applied_thrust"] = nova != null ? nova.AppliedThrust : 0.0,
                ["modules"] = modules,
                ["resources"] = part.Resources.Count,
                ["state"] = part.State.ToString(),
                ["stage"] = part.inverseStage,
              });
            }
          }
          entry["mass"] = kspMass;
          entry["server_mass"] = serverComplete ? serverMass : double.NaN;
          entry["thrust"] = thrust;
          entry["applied_thrust"] = applied;
          entry["parts"] = parts;
        }
        list.Add(entry);
      }
      var result = new Dictionary<string, object> {
        ["ut"] = ut,
        ["epoch"] = epoch,
        ["vessels"] = list,
        ["ksp_vessel_count"] = FlightGlobals.Vessels != null ? FlightGlobals.Vessels.Count : 0,
        // The vessel KSP is flying, by its id; 0 if it is gone.
        ["ksp_active"] = FlightGlobals.ActiveVessel != null && FlightGlobals.ActiveVessel.state != Vessel.State.DEAD ? FlightGlobals.ActiveVessel.persistentId : 0,
        ["server_active"] = serverActive,
        ["limbo"] = limbo.Count,
      };
      return result;
    }
  }
}
