using System;
using System.Collections.Generic;
using System.IO;
using KSP.UI.Screens;
using UnityEngine;

namespace Nova.TestDriver {

  // Every command is a static method tagged [Command]. To add one, add a
  // method here (or in any file in this assembly): it is discovered by
  // reflection. Return any JSON-writable value; throw CommandException for
  // expected failures.
  public static class Commands {
    // The driver only overwrites save folders it owns: those whose name
    // starts with OwnedPrefix, or that carry the marker file it writes on
    // creation. (The marker alone is not enough: a mod that rewrites the
    // save folder, as old Nova does, removes it.)
    const string Marker = ".nova-testdriver";
    const string OwnedPrefix = "nova-harness";

    [Command("status", "Scene, clocks, warp, active vessel summary and log counters. Cheap; poll it.")]
    static object Status(Args a) {
      var result = new Dictionary<string, object> {
        ["scene"] = HighLogic.LoadedScene,
        ["transitioning"] = SceneState.Transitioning,
        ["requested_scene"] = SceneState.Requested,
        ["scene_loads"] = SceneState.LoadCount,
        ["game"] = HighLogic.CurrentGame != null && HighLogic.LoadedSceneIsGame ? HighLogic.SaveFolder : null,
        ["ut"] = HighLogic.LoadedSceneIsGame ? Planetarium.GetUniversalTime() : 0.0,
        ["realtime"] = Time.realtimeSinceStartup,
        ["fixed_time"] = Time.fixedTime,
        ["frame"] = Time.frameCount,
        ["time_scale"] = Time.timeScale,
        ["fixed_dt"] = Time.fixedDeltaTime,
        ["max_dt"] = Time.maximumDeltaTime,
        ["frame_dt"] = Time.unscaledDeltaTime,
        ["paused"] = HighLogic.LoadedSceneIsFlight && FlightDriver.Pause,
        ["log"] = LogCapture.Counts(),
      };
      if (TimeWarp.fetch != null) {
        result["warp"] = new Dictionary<string, object> {
          ["rate"] = TimeWarp.CurrentRate,
          ["index"] = TimeWarp.CurrentRateIndex,
          ["mode"] = TimeWarp.WarpMode,
        };
      }
      // flight_ready means "safe to actuate": see Settled, and Ready.
      bool flightReady = HighLogic.LoadedSceneIsFlight && FlightGlobals.ready && FlightGlobals.ActiveVessel != null;
      result["flight_ready"] = flightReady && Ready(FlightGlobals.ActiveVessel);
      result["vessel"] = flightReady ? VesselSummary(FlightGlobals.ActiveVessel) : null;
      return result;
    }

    static Dictionary<string, object> VesselSummary(Vessel v) {
      return new Dictionary<string, object> {
        ["name"] = KSP.Localization.Localizer.Format(v.vesselName),
        ["raw_name"] = v.vesselName,
        ["id"] = v.id.ToString(),
        ["type"] = v.vesselType,
        ["situation"] = v.situation,
        ["body"] = v.mainBody != null ? v.mainBody.bodyName : null,
        ["loaded"] = v.loaded,
        ["packed"] = v.packed,
        ["easing"] = Easing(v),
        ["landed"] = v.Landed,
        ["ground_contacts"] = GroundContacts(v),
        ["parts"] = v.loaded ? v.parts.Count : v.protoVessel.protoPartSnapshots.Count,
        ["crew"] = v.GetCrewCount(),
        ["altitude"] = v.altitude,
        ["height_from_terrain"] = v.heightFromTerrain,
        ["latitude"] = v.latitude,
        ["longitude"] = v.longitude,
        ["srf_speed"] = v.srfSpeed,
        ["vertical_speed"] = v.verticalSpeed,
        ["obt_speed"] = v.obt_speed,
        ["mass"] = v.loaded ? v.GetTotalMass() : 0f,
        ["mission_time"] = v.missionTime,
        ["stage"] = v.currentStage,
        ["throttle"] = v.ctrlState != null ? v.ctrlState.mainThrottle : 0f,
        ["controllable"] = v.IsControllable,
      };
    }

    static bool Easing(Vessel v) {
      return v.loaded && v.precalc != null && v.precalc.isEasingGravity;
    }

    static int GroundContacts(Vessel v) {
      if (!v.loaded) return 0;
      int n = 0;
      foreach (var part in v.parts) if (part.GroundContact || part.PermanentGroundContact) n++;
      return n;
    }

    // A vessel is settled when it is off rails, gravity has eased in, and,
    // if KSP considers it landed, at least one part has re-established
    // ground contact. Stock KSP only re-evaluates Landed on collision
    // events: a vessel staged in the few frames between leaving rails and
    // its parts touching the ground again never gets one, and its situation
    // stays LANDED for the whole flight. A human cannot hit that window; a
    // script hits it every time, so scripts must wait for flight_ready.
    // A mod that draws vessels KSP does not simulate (Nova.Client: every
    // vessel a packed puppet placed from a server's stream) says itself
    // when its flight is ready, by putting a Func<bool?> into the app
    // domain under this name (null: it is not in charge, stock's rule
    // holds); the driver stays free of any reference to it. Stock's own
    // rule (Settled) is for vessels KSP's physics holds.
    public const string ReadySlot = "ksp-harness.flight_ready";

    static bool Ready(Vessel v) {
      bool? viewer = AppDomain.CurrentDomain.GetData(ReadySlot) is Func<bool?> f ? f() : null;
      return viewer ?? Settled(v);
    }

    static bool Settled(Vessel v) {
      return v.loaded && !v.packed && !Easing(v) && (!v.Landed || GroundContacts(v) > 0);
    }

    static Vessel RequireActiveVessel() {
      if (!HighLogic.LoadedSceneIsFlight || !FlightGlobals.ready || FlightGlobals.ActiveVessel == null)
        throw new CommandException("no active vessel (scene " + HighLogic.LoadedScene + ")");
      return FlightGlobals.ActiveVessel;
    }

    [Command("vessel", "Active vessel in detail: summary, resource totals, parts with their modules.")]
    static object VesselDetail(Args a) {
      var v = RequireActiveVessel();
      var result = VesselSummary(v);
      var resources = new SortedDictionary<string, object>();
      var totals = new Dictionary<string, double[]>();
      var parts = new List<object>();
      foreach (var part in v.parts) {
        var modules = new List<object>();
        foreach (PartModule m in part.Modules) modules.Add(m.moduleName);
        parts.Add(new Dictionary<string, object> {
          ["name"] = part.partInfo != null ? part.partInfo.name : part.name,
          ["flight_id"] = part.flightID,
          ["stage"] = part.inverseStage,
          ["state"] = part.State,
          ["mass"] = part.mass + part.GetResourceMass(),
          ["modules"] = modules,
        });
        foreach (PartResource r in part.Resources) {
          if (!totals.TryGetValue(r.resourceName, out var t)) totals[r.resourceName] = t = new double[2];
          t[0] += r.amount;
          t[1] += r.maxAmount;
        }
      }
      foreach (var kv in totals)
        resources[kv.Key] = new Dictionary<string, object> { ["amount"] = kv.Value[0], ["max"] = kv.Value[1] };
      result["resources"] = resources;
      result["part_list"] = parts;
      return result;
    }

    [Command("vessels", "Summary of every vessel in the flight state.")]
    static object Vessels(Args a) {
      if (!HighLogic.LoadedSceneIsFlight && HighLogic.LoadedScene != GameScenes.TRACKSTATION && HighLogic.LoadedScene != GameScenes.SPACECENTER)
        throw new CommandException("no vessel list in scene " + HighLogic.LoadedScene);
      var list = new List<object>();
      foreach (var v in FlightGlobals.Vessels) list.Add(VesselSummary(v));
      return list;
    }

    [Command("log", "Captured errors and exceptions with seq > since (default 0). Args: since, limit.")]
    static object Log(Args a) {
      return new Dictionary<string, object> {
        ["counts"] = LogCapture.Counts(),
        ["entries"] = LogCapture.Since((long)a.Num("since", 0), a.Int("limit", 50)),
      };
    }

    [Command("dialogs", "Titles of popup dialogs currently on screen (they can block a headless run).")]
    static object Dialogs(Args a) {
      var list = new List<object>();
      foreach (var d in UnityEngine.Object.FindObjectsOfType<PopupDialog>())
        list.Add(d.dialogToDisplay != null ? d.dialogToDisplay.title : d.name);
      return list;
    }

    static string SaveDir(string name) {
      if (name.IndexOfAny(new[] { '/', '\\' }) >= 0 || name.StartsWith(".") || name == "scenarios" || name == "training")
        throw new CommandException("invalid save name '" + name + "'");
      return Path.Combine(KSPUtil.ApplicationRootPath, "saves/" + name);
    }

    [Command("new_game", "Create and start a fresh game. Args: name (required), mode (SANDBOX|SCIENCE_SANDBOX|CAREER), scene (default SPACECENTER), start (default true; false creates the game and makes it current without loading a scene, so `launch` can go straight to FLIGHT and skip the space centre). Only overwrites saves this driver owns (named nova-harness*, or created by it).")]
    static object NewGame(Args a) {
      string name = a.RequireStr("name");
      var mode = ParseEnum<Game.Modes>(a.Str("mode", "SANDBOX"));
      var scene = ParseEnum<GameScenes>(a.Str("scene", "SPACECENTER"));
      if (HighLogic.LoadedScene == GameScenes.LOADING || HighLogic.LoadedScene == GameScenes.LOADINGBUFFER)
        throw new CommandException("game is still loading");
      string dir = SaveDir(name);
      if (Directory.Exists(dir)) {
        if (!name.StartsWith(OwnedPrefix) && !File.Exists(Path.Combine(dir, Marker)))
          throw new CommandException("save '" + name + "' exists and was not created by the test driver; refusing to overwrite (harness saves are named " + OwnedPrefix + "*)");
        Directory.Delete(dir, true);
      }
      var game = GamePersistence.CreateNewGame(name, mode, GameParameters.GetDefaultParameters(mode, GameParameters.Preset.Normal),
        "Squad/Flags/default", scene, EditorFacility.None);
      File.WriteAllText(Path.Combine(dir, Marker), "Created by Nova.TestDriver. Safe to delete.\n");
      HighLogic.CurrentGame = game;
      HighLogic.SaveFolder = name;
      GameEvents.onGameNewStart.Fire();
      bool start = a.Bool("start", true);
      SceneState.UnstartedGame = !start;
      if (start) game.Start();
      return new Dictionary<string, object> { ["save"] = HighLogic.SaveFolder, ["mode"] = mode, ["started"] = start };
    }

    [Command("load_game", "Load an existing save and start it. Args: name (save folder, required), file (default persistent).")]
    static object LoadGame(Args a) {
      string name = a.RequireStr("name");
      string file = a.Str("file", "persistent");
      if (HighLogic.LoadedScene == GameScenes.LOADING || HighLogic.LoadedScene == GameScenes.LOADINGBUFFER)
        throw new CommandException("game is still loading");
      if (!File.Exists(Path.Combine(SaveDir(name), file + ".sfs")))
        throw new CommandException("no such save: " + name + "/" + file + ".sfs");
      var game = GamePersistence.LoadGame(file, name, true, false);
      if (game == null) throw new CommandException("save " + name + "/" + file + " failed to load or is incompatible");
      HighLogic.CurrentGame = game;
      HighLogic.SaveFolder = name;
      game.Start();
      return new Dictionary<string, object> { ["save"] = name, ["start_scene"] = game.startScene };
    }

    [Command("save_game", "Write the current game. Args: file (default persistent).")]
    static object SaveGame(Args a) {
      if (!HighLogic.LoadedSceneIsGame) throw new CommandException("no game running");
      string file = a.Str("file", "persistent");
      string written = GamePersistence.SaveGame(file, HighLogic.SaveFolder, SaveMode.OVERWRITE);
      return new Dictionary<string, object> { ["save"] = HighLogic.SaveFolder, ["file"] = written };
    }

    [Command("launch", "Launch a craft file into FLIGHT. Args: craft (stock name under Ships/<facility>/, or a path to a .craft), facility (VAB|SPH, default VAB), site (default LaunchPad), crew (default true).")]
    static object Launch(Args a) {
      // A game created with new_game start=false is current but has no
      // scene yet; launching from the main menu is how the space centre
      // is skipped.
      if (HighLogic.CurrentGame == null || string.IsNullOrEmpty(HighLogic.SaveFolder) || HighLogic.LoadedScene == GameScenes.LOADING)
        throw new CommandException("no game running (scene " + HighLogic.LoadedScene + "); use new_game or load_game first");
      // The launch-site facilities (and their spawn points) only exist once
      // the space centre scene has been loaded in this process; without
      // them FlightDriver throws and falls back to the space centre.
      // Launching saves the current scene into the current game first. From
      // inside a flight that would write the old flight's vessels and clock
      // into a game that new_game start=false has just created.
      if (SceneState.UnstartedGame && HighLogic.LoadedSceneIsGame)
        throw new CommandException("a new game was created (start=false) while scene " + HighLogic.LoadedScene + " of the previous game is still loaded; go to MAINMENU before launching into it");
      if (!SceneState.SpaceCenterVisited)
        throw new CommandException("the space centre has not been loaded in this KSP process yet; the first launch must go through it (new_game with start=true)");
      string craft = a.RequireStr("craft");
      string facility = a.Str("facility", "VAB");
      string site = a.Str("site", facility == "SPH" ? "Runway" : "LaunchPad");
      string path = craft.EndsWith(".craft")
        ? (Path.IsPathRooted(craft) ? craft : Path.Combine(KSPUtil.ApplicationRootPath, craft))
        : Path.Combine(KSPUtil.ApplicationRootPath, "Ships/" + facility + "/" + craft + ".craft");
      if (!File.Exists(path)) throw new CommandException("craft file not found: " + path);
      var node = ConfigNode.Load(path);
      if (node == null) throw new CommandException("craft file did not parse: " + path);
      VesselCrewManifest manifest = a.Bool("crew", true)
        ? HighLogic.CurrentGame.CrewRoster.DefaultCrewForVessel(node)
        : VesselCrewManifest.FromConfigNode(node);
      FlightDriver.StartWithNewLaunch(path, HighLogic.CurrentGame.flagURL, site, manifest);
      return new Dictionary<string, object> { ["craft"] = path, ["site"] = site, ["crew"] = manifest.CrewCount };
    }

    [Command("revert", "Revert the flight. Args: to (launch; default). Fails if KSP holds no post-launch state for this flight (the vessel did not start on the pad or runway).")]
    static object Revert(Args a) {
      RequireActiveVessel();
      string to = a.Str("to", "launch");
      if (to != "launch") throw new CommandException("revert to '" + to + "' is not supported (only: launch)");
      if (!FlightDriver.CanRevertToPostInit || FlightDriver.PostInitState == null)
        throw new CommandException("this flight cannot be reverted to launch");
      FlightDriver.RevertToLaunch();
      return to;
    }

    [Command("scene", "Load a scene. Args: name (MAINMENU|SPACECENTER|TRACKSTATION|...).")]
    static object Scene(Args a) {
      var scene = ParseEnum<GameScenes>(a.RequireStr("name"));
      if (scene == GameScenes.FLIGHT) throw new CommandException("use launch (or load_game on a flight save) to enter FLIGHT");
      if (scene != GameScenes.MAINMENU && HighLogic.CurrentGame == null) throw new CommandException("no game running");
      if (HighLogic.LoadedSceneIsFlight && scene != GameScenes.MAINMENU)
        GamePersistence.SaveGame("persistent", HighLogic.SaveFolder, SaveMode.OVERWRITE);
      HighLogic.LoadScene(scene);
      return scene;
    }

    [Command("stage", "Activate the next stage of the active vessel.")]
    static object Stage(Args a) {
      var v = RequireActiveVessel();
      if (StageManager.Instance == null) throw new CommandException("no StageManager");
      int before = v.currentStage;
      StageManager.ActivateNextStage();
      return new Dictionary<string, object> { ["stage_before"] = before, ["stage"] = v.currentStage };
    }

    [Command("throttle", "Set main throttle. Args: value (0..1).")]
    static object Throttle(Args a) {
      RequireActiveVessel();
      float value = Mathf.Clamp01((float)a.RequireNum("value"));
      FlightInputHandler.state.mainThrottle = value;
      return value;
    }

    [Command("action_group", "Set an action group on the active vessel. Args: group (SAS|RCS|Gear|Light|Brakes|Abort|Custom01..), on (default true).")]
    static object ActionGroup(Args a) {
      var v = RequireActiveVessel();
      var group = ParseEnum<KSPActionGroup>(a.RequireStr("group"));
      bool on = a.Bool("on", true);
      v.ActionGroups.SetGroup(group, on);
      return new Dictionary<string, object> { ["group"] = group, ["on"] = v.ActionGroups[group] };
    }

    [Command("warp", "Set time warp. Args: index (0 = 1x), instant (default true). Rails or physics warp is chosen by KSP from the vessel's situation.")]
    static object Warp(Args a) {
      if (TimeWarp.fetch == null) throw new CommandException("no TimeWarp in scene " + HighLogic.LoadedScene);
      TimeWarp.SetRate(a.Int("index", 0), a.Bool("instant", true), false);
      return new Dictionary<string, object> {
        ["index"] = TimeWarp.CurrentRateIndex,
        ["rate"] = TimeWarp.CurrentRate,
        ["mode"] = TimeWarp.WarpMode,
        ["rails_rates"] = TimeWarp.fetch.warpRates,
        ["physics_rates"] = TimeWarp.fetch.physicsWarpRates,
      };
    }

    [Command("warp_to", "Auto-warp to a universal time. Args: ut (required).")]
    static object WarpTo(Args a) {
      if (TimeWarp.fetch == null) throw new CommandException("no TimeWarp in scene " + HighLogic.LoadedScene);
      double ut = a.RequireNum("ut");
      TimeWarp.fetch.WarpTo(ut);
      return ut;
    }

    [Command("pause", "Pause or resume flight. Args: on (default true).")]
    static object Pause(Args a) {
      if (!HighLogic.LoadedSceneIsFlight) throw new CommandException("not in flight");
      FlightDriver.SetPause(a.Bool("on", true), false);
      return FlightDriver.Pause;
    }

    [Command("unity_time", "Read or set Unity frame pacing. Args (all optional): time_scale, target_fps, capture_fps, vsync, max_dt. time_scale > 1 runs the whole simulation faster than realtime at the normal physics step; KSP resets it whenever the warp rate changes.")]
    static object UnityTime(Args a) {
      if (a.Has("time_scale")) Time.timeScale = (float)a.Num("time_scale", 1);
      if (a.Has("target_fps")) Application.targetFrameRate = a.Int("target_fps", -1);
      if (a.Has("capture_fps")) Time.captureFramerate = a.Int("capture_fps", 0);
      if (a.Has("vsync")) QualitySettings.vSyncCount = a.Int("vsync", 0);
      if (a.Has("max_dt")) Time.maximumDeltaTime = (float)a.Num("max_dt", 0.04);
      return new Dictionary<string, object> {
        ["time_scale"] = Time.timeScale,
        ["target_fps"] = Application.targetFrameRate,
        ["capture_fps"] = Time.captureFramerate,
        ["vsync"] = QualitySettings.vSyncCount,
        ["max_dt"] = Time.maximumDeltaTime,
        ["fixed_dt"] = Time.fixedDeltaTime,
        ["batch_mode"] = Application.isBatchMode,
        ["graphics_device"] = SystemInfo.graphicsDeviceType.ToString(),
      };
    }

    [Command("info", "Static facts: KSP and Unity versions, paths, loaded assemblies.")]
    static object Info(Args a) {
      var assemblies = new List<object>();
      foreach (var la in AssemblyLoader.loadedAssemblies) assemblies.Add(la.name);
      return new Dictionary<string, object> {
        ["ksp_version"] = Versioning.GetVersionString(),
        ["unity_version"] = Application.unityVersion,
        ["root"] = KSPUtil.ApplicationRootPath,
        ["player_log"] = Application.consoleLogPath,
        ["batch_mode"] = Application.isBatchMode,
        ["graphics_device"] = SystemInfo.graphicsDeviceType.ToString(),
        ["managed_memory_mb"] = GC.GetTotalMemory(false) / (1024.0 * 1024.0),
        ["assemblies"] = assemblies,
      };
    }

    // The driver stays independent of Nova: it finds the client's hooks by
    // name at run time, and says so if the client is not installed.
    static System.Reflection.MethodInfo novaHooks;

    [Command("nova", "Call Nova.Client's test hooks (plugins/Nova.Client/TestHooks.cs). Args: op (status|vessels|new_game|launch|stage|quicksave|quickload|revert|...), plus the op's own.")]
    static object Nova(Args a) {
      if (novaHooks == null) {
        foreach (var la in AssemblyLoader.loadedAssemblies) {
          var type = la.assembly.GetType("Nova.Client.TestHooks");
          if (type != null) novaHooks = type.GetMethod("Call", new[] { typeof(string), typeof(Dictionary<string, object>) });
        }
      }
      if (novaHooks == null) throw new CommandException("Nova.Client is not installed in this KSP");
      try {
        return novaHooks.Invoke(null, new object[] { a.RequireStr("op"), a.Raw });
      } catch (System.Reflection.TargetInvocationException e) when (e.InnerException is ArgumentException || e.InnerException is InvalidOperationException) {
        throw new CommandException(e.InnerException.Message);
      }
    }

    [Command("quit", "Quit KSP. Args: code (process exit code, default 0).")]
    static object Quit(Args a) {
      TestDriverAddon.QuitRequested = a.Int("code", 0);
      return true;
    }

    static T ParseEnum<T>(string text) where T : struct {
      if (Enum.TryParse(text, true, out T value) && Enum.IsDefined(typeof(T), value)) return value;
      throw new CommandException("'" + text + "' is not one of: " + string.Join(", ", Enum.GetNames(typeof(T))));
    }
  }
}
