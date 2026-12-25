using System;
using System.Collections.Generic;
using KSP.UI.Screens;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // What the headless harness can ask and do (plugins/Nova.TestDriver calls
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
        // C# in KSP, as DevEval evaluates it (DevTools.cs).
        case "eval": return HookEval(args);
        case "vessels": return HookVessels();
        // The player's input as the wire carries it (ControlSample: pitch,
        // yaw, roll; x, y, z along the control point's protocol +x, +y,
        // +z), sent instead of stock's until `clear=true`.
        case "input": {
          if (Text(args, "clear", "false").ToLowerInvariant() == "true") {
            inputOverride = null;
            return true;
          }
          inputOverride = new[] {
            Number(args, "pitch", 0), Number(args, "yaw", 0), Number(args, "roll", 0),
            Number(args, "x", 0), Number(args, "y", 0), Number(args, "z", 0),
          };
          return true;
        }
        // A pilot outside KSP: the stick as `input` sets it and stock's
        // throttle, in one call, answered with the newest snapshot as it
        // came (nova_realtime.proto Snapshot, base64) and the tick of the
        // last input sent (the next is for a later one).
        case "fly": {
          inputOverride = new[] {
            Number(args, "pitch", 0), Number(args, "yaw", 0), Number(args, "roll", 0),
            Number(args, "x", 0), Number(args, "y", 0), Number(args, "z", 0),
          };
          FlightInputHandler.state.mainThrottle = (float)Number(args, "throttle", 0);
          return HookPilotView();
        }
        // Each puppet as stock has it after the frame (latitude, longitude,
        // altitude of its root part, read in LateUpdate) against where the
        // pose it was placed from is at its UT, and the viewer's clocks.
        case "placement": return HookPlacement();
        // The server's newest snapshot as the viewer received it: the truth
        // KSP draws from (every materialised vessel's root motion at the
        // snapshot's UT; the flown vessel's response model, present only
        // while the server's physics holds it).
        case "snapshot": return HookSnapshot();
        // What drawing Nova's planets costs, since the last reset.
        case "planet_hidden": Planet.PlanetView.DrawHidden = Text(args, "drawn", "false") == "true"; Planet.PlanetView.AboutM = Number(args, "about", Planet.PlanetView.AboutM); Planet.PlanetView.JudgeAgain(); return true;
        // `stands=false`: the ground under craft is drawn like any other.
        case "planet":
          if (args.ContainsKey("stands")) Planet.PlanetView.NoneStand = Text(args, "stands", "true") != "true";
          return Planet.PlanetView.Hook(Text(args, "reset", "false") == "true", Number(args, "rough", 0), Number(args, "shaped", 0));
        // What the view did in each frame, from `on=true` until `on=false`.
        case "planet_trace": return Planet.PlanetView.HookTrace(Text(args, "on", "true") == "true");
        // Nova's globes in scaled space (on=true) or stock's (on=false), and
        // how each was made.
        case "globes": return Planet.Globes.Hook(args.ContainsKey("on") ? Text(args, "on", "true") == "true" : (bool?)null);
        // The air before the globe near a planet: drawn (on=true) or left out
        // (on=false), to compare what a frame takes.
        case "globe_air": return Planet.Globes.HookAir(args.ContainsKey("on") ? Text(args, "on", "true") == "true" : (bool?)null);
        // Nova's Jool (on=true) or stock's (on=false).
        case "gas_giant": return Planet.GasGiants.Hook(args.ContainsKey("on") ? Text(args, "on", "true") == "true" : (bool?)null);
        // The shadows of craft from maps of their own (on=true) or Unity's.
        case "craft_shadow": return Planet.CraftShadow.Hook(args.ContainsKey("on") ? Text(args, "on", "true") == "true" : (bool?)null);
        // Every frame judged for ground that ought to be drawn and is not,
        // from `on=true` until `on=false`; answers what was found so far.
        case "planet_watch": return Planet.PlanetView.HookWatch(Text(args, "on", "true") == "true", Text(args, "reset", "false") == "true");
        // The surface as Unity draws it against the generator's ground.
        case "planet_check": return Planet.PlanetView.HookCheck((int)Number(args, "places", 100), Number(args, "within", 50), Text(args, "at", "camera") == "craft");
        // Holds the flight camera over a place of the ground, for pictures.
        case "planet_look":
          return Planet.HeldCamera.Look(Number(args, "latitude", 0), Number(args, "longitude", 0), Number(args, "above", 100), Number(args, "heading", 0), Number(args, "pitch", 0), Number(args, "fall", 0), Number(args, "along", 0),
            Number(args, "field", 60), Text(args, "level", "false") == "true", Text(args, "free", "false") == "true", Text(args, "on", "true") == "true", Text(args, "far", "false") == "true");
        // Points the player's own flight camera: `pitch` and `heading`, radians,
        // and `distance`, m. `camera_frames` records where it is above the
        // ground in every frame from `on=true` until `on=false`, and gives
        // what it has.
        case "camera": return GroundCamera.Point(Number(args, "pitch", double.NaN), Number(args, "heading", double.NaN), Number(args, "distance", double.NaN));
        case "camera_frames": return GroundCamera.Record(Text(args, "on", "true") == "true");
        // Asks the server for a change to the ground of `body` at `latitude`,
        // `longitude` (degrees): `shape` crater, mound or flatten, `radius`
        // and `height` (a crater's depth), m.
        case "terrain_edit": {
          var edit = new P.DevTerrainEdit { Body = (uint)Number(args, "body", FlightGlobals.currentMainBody.flightGlobalsIndex), Latitude = Number(args, "latitude", 0) * Math.PI / 180.0, Longitude = Number(args, "longitude", 0) * Math.PI / 180.0 };
          double radius = Number(args, "radius", 30), height = Number(args, "height", 8);
          switch (Text(args, "shape", "crater")) {
            case "crater": edit.Crater = new P.TerrainCrater { RadiusM = radius, DepthM = height }; break;
            case "mound": edit.Mound = new P.TerrainMound { RadiusM = radius, HeightM = height }; break;
            case "flatten": edit.Flatten = new P.TerrainFlatten { RadiusM = radius, HeightM = height }; break;
            default: throw new ArgumentException("no such shape");
          }
          Planet.PlanetView.HookAsked();
          Send("terrain_edit", new P.Command { DevTerrainEdit = edit });
          return true;
        }
        // What became of the changes since the last call: how long each took
        // from the command (else from the list) to be drawn.
        case "terrain_changes": return Planet.PlanetView.HookChanges();
        // How far the active vessel is above the ground as it is drawn.
        case "planet_stand": return Planet.PlanetView.HookStand(FlightGlobals.ActiveVessel);
        // Nova's sea: what is drawn and what it costs; `seconds` holds its
        // time there ("NaN" lets it go on); `drawn`, `tiles`, `twice`,
        // `slant` and `reach` leave parts of it out (Sea.Hook).
        case "sea": {
          Func<string, bool?> flag = name => args.ContainsKey(name) ? Text(args, name, "") == "true" : (bool?)null;
          List<double> reach = args.ContainsKey("reach") ? Numbers(args, "reach") : null;
          if (reach != null && reach.Count != 4) throw new ArgumentException("reach wants four numbers: swell, chop, ripples, foam, m");
          return Planet.Sea.Hook(args.ContainsKey("seconds") ? Number(args, "seconds", double.NaN) : (double?)null, flag("drawn"), flag("tiles"), flag("twice"),
            args.ContainsKey("slant") ? Number(args, "slant", 2) : (double?)null, reach?.ToArray());
        }
        // The same of the lava; `slant` and `parts` as Lava.Hook has them.
        case "lava": return Planet.Lava.Hook(args.ContainsKey("seconds") ? Number(args, "seconds", double.NaN) : (double?)null, args.ContainsKey("slant") ? Number(args, "slant", 2) : (double?)null, args.ContainsKey("parts") ? Text(args, "parts", "all") : null);
        // How long frames have taken since the last call.
        case "frame_times": return Planet.FrameTimes.Read(Text(args, "on", "true") == "true");
        // From there on, `frames` pictures `step` s apart into `directory`;
        // with neither, how many there are.
        case "planet_film": return args.ContainsKey("directory") ? Planet.HeldCamera.Film(Text(args, "directory", ""), (int)Number(args, "frames", 60), Number(args, "step", 1.0 / 30)) : Planet.HeldCamera.Filmed();
        // Every pose each puppet is placed at, frame by frame, from
        // `on=true` (the record cleared) until `on=false`; `tracked` gives
        // what was recorded and clears it, and `heard` the snapshots that
        // arrived meanwhile, each as `snapshot` gives the newest. `frames`
        // gives every frame KSP drew meanwhile, and whether the picture
        // stood in it: what a puppet's own frames are counted against.
        case "track": return HookTrack(args);
        case "tracked": return HookTracked();
        case "heard": return HookHeard();
        case "frames": return HookFrames();
        // The player's warp, as stock's warp keys set it (Patches.cs 40):
        // stock's setRate called with the change marked the player's. With
        // `button`, through stock's own warp button instead
        // (UITimeWarpController.ClickTimewarpN, Patches.cs 41).
        case "player_warp": return HookPlayerWarp(args);
        // DEVELOPMENT AND TESTS ONLY (DevOverloadJoint, DevSetMotion): a
        // joint of the server's physics overloaded, a vessel put somewhere.
        case "dev_overload_joint":
          Send("dev_overload_joint", new P.Command { DevOverloadJoint = new P.DevOverloadJoint {
            Vessel = (uint)Number(args, "vessel", 0), Part = (uint)Number(args, "part", 0), Factor = Number(args, "factor", 1e6) } });
          return true;
        case "dev_set_motion": {
          var m = new P.DevSetMotion {
            Vessel = (uint)Number(args, "vessel", 0),
            Position = new P.Vec3d { X = Number(args, "px", 0), Y = Number(args, "py", 0), Z = Number(args, "pz", 0) },
            Velocity = new P.Vec3d { X = Number(args, "vx", 0), Y = Number(args, "vy", 0), Z = Number(args, "vz", 0) },
            Rotation = new P.Quatd { X = Number(args, "qx", 0), Y = Number(args, "qy", 0), Z = Number(args, "qz", 0), W = Number(args, "qw", 1) },
            AngularVelocity = new P.Vec3d { X = Number(args, "wx", 0), Y = Number(args, "wy", 0), Z = Number(args, "wz", 0) },
            TranslationOnly = Text(args, "translation_only", "false").ToLowerInvariant() == "true",
          };
          Send("dev_set_motion", new P.Command { DevSetMotion = m });
          return true;
        }
        case "new_game": NewGame(Text(args, "title", "Harness")); return true;
        case "launch":
          launchRequestedAt = Time.realtimeSinceStartup;
          Launch(Text(args, "craft", "slice"), Text(args, "site", "LaunchPad"));
          return true;
        case "stage": Stage(); return true;
        case "quicksave": Quicksave(); return true;
        case "quickload": Quickload(); return true;
        case "revert": RevertToLaunch(); return true;
        case "watch":
          watches.Add(Convert.ToDouble(args["ut"], System.Globalization.CultureInfo.InvariantCulture));
          return true;
        case "samples": return new List<object>(samples.ToArray());
        case "thrust_changes": return new List<object>(thrustChanges.ToArray());
        case "separations": return new List<object>(separationLog.ToArray());
        case "attach_nodes": return HookAttachNodes(Text(args, "part", ""));
        case "reported_parts": return HookReportedParts();
        case "part_meshes": return HookPartMeshes();
        // What the mod would answer a SendMeshes asking for every mesh of
        // a part's FIXED report, base64 (nothing is sent).
        case "part_meshes_answer": {
          string part = Text(args, "part", "");
          List<P.PartMeshes> sent = PartMeshes.Reported(part) ?? throw new ArgumentException("no meshes reported for " + part);
          var request = new P.SendMeshes();
          foreach (P.PartMeshes state in sent)
            for (int i = 0; i < state.Meshes.Count; i++) request.Wanteds.Add(new P.MeshWanted { Part = part, State = state.State, Mesh = (uint)i });
          var answers = new List<object>();
          foreach (P.PartMeshes answer in PartMeshes.Answer(request)) {
            answers.Add(Encoded(answer));
          }
          return answers;
        }
        case "prefabs": return HookPrefabs();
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
        // The pause menu's revert as the player reaches it: the menu opened
        // (which pauses), then its button's own call.
        case "stock_revert": PauseMenu.Display(); FlightDriver.RevertToLaunch(); return true;
        case "stock_save": return GamePersistence.SaveGame("persistent", HighLogic.SaveFolder, SaveMode.OVERWRITE);
        // Stock's way into the editor, which RequestScene then answers.
        case "stock_editor": EditorDriver.StartEditor(EditorFacility.VAB); return true;
        // Stock's Start Game button on the main menu, which skips KSP's
        // save submenu and enters the server's single persistent save.
        case "stock_main_menu_start": {
          MainMenu menu = UnityEngine.Object.FindObjectOfType<MainMenu>();
          if (menu == null) throw new InvalidOperationException("no MainMenu in scene " + HighLogic.LoadedScene);
          menu.startBtn.onTap();
          return true;
        }
        // A click on the launch pad, as the patch takes it (Patches.cs,
        // LaunchSiteClicked): Nova's Launch dialog is told to open.
        case "pad_click": {
          if (!Active) throw new InvalidOperationException("Nova is not in charge");
          SpaceCentre.PadClicked();
          return SpaceCentre.PadClicks;
        }
        // Stock's own click on a launch site's building, to prove the patch
        // routes it (site: LaunchPad by default, or Runway).
        case "stock_pad_click": {
          string site = Text(args, "site", "LaunchPad");
          foreach (LaunchSiteFacility facility in UnityEngine.Object.FindObjectsOfType<LaunchSiteFacility>()) {
            if (facility.launchSiteName != site) continue;
            HarmonyLib.AccessTools.Method(typeof(LaunchSiteFacility), "OnClicked").Invoke(facility, null);
            return SpaceCentre.PadClicks;
          }
          throw new InvalidOperationException("no launch site " + site + " in scene " + HighLogic.LoadedScene);
        }
        case "pad_clicks": return SpaceCentre.PadClicks;
        // ---- The editor (EditorHooks.cs) -------------------------------------
        case "editor": return HookEditor();
        case "editor_part_list": return HookEditorPartList();
        case "editor_pick": return HookEditorPick(args);
        case "editor_attach": return HookEditorAttach(args);
        case "editor_detach": return HookEditorDetach(args);
        case "editor_drop": return HookEditorDrop();
        case "editor_delete": return HookEditorDelete();
        // Stock's undo and redo (Ctrl+Z, Ctrl+Y).
        case "editor_undo": HarmonyLib.AccessTools.Method(typeof(EditorLogic), "RestoreState").Invoke(EditorLogic.fetch, new object[] { -1 }); return true;
        case "editor_redo": HarmonyLib.AccessTools.Method(typeof(EditorLogic), "RestoreState").Invoke(EditorLogic.fetch, new object[] { 1 }); return true;
        // Stock's launch button.
        case "editor_launch": EditorLogic.fetch.launchVessel(); return true;
        case "editor_copy": return HookEditorCopy(args);
        case "editor_reroot": return HookEditorReroot(args);
        case "editor_offset": return HookEditorTweak(args, false);
        case "editor_rotate": return HookEditorTweak(args, true);
        case "editor_save": return HookEditorSave(args);
        case "editor_new": return HookEditorNew();
        case "editor_open": return HookEditorOpen(args);
        case "editor_load_button": return EditorLogic.fetch != null && EditorLogic.fetch.loadBtn != null && EditorLogic.fetch.loadBtn.gameObject.activeInHierarchy;
        // Stock's toolbar, which Nova's UI replaces (EditorActions.cs): is
        // it shown, where it is, what the server's directives did to the
        // editor, and what the editor shows ([tool, symmetry, mirror, snap,
        // space, held], as the NovaEditorState topic says it).
        case "editor_toolbar": {
          Transform bar = StockToolbar(EditorLogic.fetch);
          return new Dictionary<string, object> {
            ["shown"] = StockToolbarShown(),
            ["nova_ui"] = NovaUiPresent,
            ["path"] = bar == null ? "" : PathOf(bar),
            ["parts_list_shown"] = StockPartsListShown(),
            ["actions"] = editorActionsDone,
            ["last_action"] = editorLastAction,
            ["state"] = EditorToolState.Frame(),
            ["gizmo_tools_locked"] = InputLockManager.IsLocked(ControlTypes.EDITOR_GIZMO_TOOLS),
            ["locks"] = string.Join(", ", new List<string>(InputLockManager.lockStack.Keys).ToArray()),
            ["held"] = EditorLogic.SelectedPart != null,
            ["fsm_state"] = EditorLogic.fetch != null ? EditorLogic.fetch.currentStateName : "",
          };
        }
        // Carry out an EditorAction directive as if the server had sent it
        // (the client's half alone; the scenarios send it through the
        // server).
        case "editor_action":
          OnEditorAction(new P.EditorAction { Kind = (P.EditorActionKind)Convert.ToInt32(args["kind"]), Arg = args.ContainsKey("arg") ? Convert.ToUInt32(args["arg"]) : 0u, Part = Text(args, "part", "") });
          return EditorToolState.Frame();
        // Close every popup dialog as a player would (a new game's welcome
        // to the editor holds the editor's locks, among them the offset and
        // rotate tools', while it is up). Returns their titles.
        case "dismiss_dialogs": {
          var titles = new List<object>();
          foreach (PopupDialog dialog in UnityEngine.Object.FindObjectsOfType<PopupDialog>()) {
            titles.Add(dialog.dialogToDisplay != null ? dialog.dialogToDisplay.title : dialog.name);
            dialog.Dismiss();
          }
          // A new game's welcome to a building (ScenarioNewGameIntro:
          // intro_Editor, intro_TS, ...) and stock's What's New dialog take
          // their locks (time warp among what they lock) off when their page
          // is left, which dismissing the window does not do.
          foreach (string id in new List<string>(InputLockManager.lockStack.Keys))
            if (id.StartsWith("intro_") || id == "whatsNewDialog") InputLockManager.RemoveControlLock(id);
          return titles;
        }
        // Where each control of stock's editor toolbar is in the UI's tree.
        case "editor_ui_paths": {
          EditorLogic e = EditorLogic.fetch;
          var paths = new Dictionary<string, object>();
          var named = new Dictionary<string, Component> {
            ["save"] = e.saveBtn, ["launch"] = e.launchBtn, ["exit"] = e.exitBtn, ["new"] = e.newBtn, ["load"] = e.loadBtn,
            ["tools"] = e.toolsUI, ["parts_tab"] = e.partPanelBtn, ["actions_tab"] = e.actionPanelBtn, ["crew_tab"] = e.crewPanelBtn,
            ["cargo_tab"] = e.cargoPanelBtn, ["switch"] = e.switchEditorBtn, ["coords"] = e.coordSpaceBtn, ["radial"] = e.radialSymmetryBtn,
            ["symmetry"] = e.symmetryButton, ["snap"] = e.angleSnapButton, ["name"] = e.shipNameField, ["description"] = e.shipDescriptionField,
            ["flag"] = e.flagBrowserButton, ["parts_list"] = EditorPartList.Instance,
          };
          foreach (var kv in named) paths[kv.Key] = kv.Value == null ? "" : PathOf(kv.Value.transform);
          Transform editorRoot = StockToolbar(e);
          var children = new List<object>();
          if (editorRoot != null) foreach (Transform child in editorRoot) children.Add(child.name + (child.gameObject.activeSelf ? "" : " (inactive)"));
          paths["children_of_common"] = children;
          return paths;
        }
        // Stock's staging stack, which Nova's UI replaces in the editor and
        // in flight.
        case "stock_stager_shown": {
          StageManager stages = StageManager.Instance;
          var anchor = stages == null ? null : HarmonyLib.AccessTools.Field(typeof(StageManager), "mainListAnchor")?.GetValue(stages) as Component;
          return anchor != null && anchor.gameObject.activeInHierarchy;
        }
        // The rest of stock's flight chrome Nova's UI replaces (FlightChrome.cs).
        case "stock_flight_ui_shown": return StockFlightUiShown();
        // Stock's revert to the editor (the pause menu's button).
        case "stock_revert_to_editor": FlightDriver.RevertToPrelaunch(EditorFacility.VAB); return true;
        case "failure_dialog": return failureShown;
        // Destroy a part the way a collision does (Part.explode): KSP makes
        // a vessel of each part attached to it, and then it is gone.
        case "explode": {
          uint id = Convert.ToUInt32(args["part"], System.Globalization.CultureInfo.InvariantCulture);
          if (!FlightGlobals.FindLoadedPart(id, out Part doomed) || doomed == null) throw new ArgumentException("no loaded part " + id);
          doomed.explode();
          return true;
        }
        // The ground sent to the server (Terrain.cs); with `body`, `lat` and
        // `lon` (degrees) also the surface there both ways: as a patch
        // samples it and as stock's TerrainAltitude has it.
        case "terrain": return HookTerrain(args);
        // What the last look at a launch site's scenery found (`site`, by
        // default the launch pad) against where KSP draws it now; with
        // `again=true`, look at the sites once more in this scene.
        case "scenery":
          if (Text(args, "again", "false").ToLowerInvariant() == "true") sceneryGatheredIn.Clear();
          return SceneryAsDrawn(Text(args, "site", "LaunchPad"));
        // Every finest-level quad stock has built against the same quad
        // built as the server is sent it (StockQuads.cs).
        case "terrain_quads": return HookTerrainQuads();
        // One quad as a TerrainWanted for it would be answered now
        // (TerrainQuad, base64; nothing is sent).
        case "terrain_quad": {
          var body = FlightGlobals.Bodies[(int)Number(args, "body", FlightGlobals.GetHomeBodyIndex())];
          var key = new Viewer.QuadKey((uint)Number(args, "face", 0), (uint)Number(args, "level", 0), (uint)Number(args, "x", 0), (uint)Number(args, "y", 0));
          P.TerrainQuad quad = StockQuads.Build(body, key, out string why, out bool _);
          if (quad == null) throw new ArgumentException("no quad " + key + " of " + body.bodyName + ": " + why);
          return Encoded(quad);
        }
        // ---- The world beyond the flight scene ------------------------------
        case "ksp_vessels": return HookKspVessels();
        case "tracking": return HookTracking();
        // What the player has before them now, in stock's own objects: the
        // text of each popup dialog, and the messages on the screen.
        case "on_screen": {
          var dialogs = new List<object>();
          foreach (PopupDialog dialog in UnityEngine.Object.FindObjectsOfType<PopupDialog>()) {
            var text = new List<string>();
            foreach (TMPro.TextMeshProUGUI t in dialog.GetComponentsInChildren<TMPro.TextMeshProUGUI>())
              if (t.isActiveAndEnabled) text.Add(t.text);
            dialogs.Add(string.Join("\n", text.ToArray()));
          }
          var messages = new List<object>();
          if (ScreenMessages.Instance != null)
            foreach (ScreenMessage m in ScreenMessages.Instance.ActiveMessages)
              if (m.textInstance != null && m.textInstance.isActiveAndEnabled) messages.Add(m.textInstance.text.text);
          return new Dictionary<string, object> { ["dialogs"] = dialogs, ["messages"] = messages, ["modal"] = InputLockManager.GetControlLock("UIMasterController:ModalDialog") != ControlTypes.None };
        }
        // The main menu's Start Game.
        case "start_game": EnterGame(); return true;
        case "notices": return new List<object>(notices.ToArray());
        // What is holding stock's controls (time warp among them) locked.
        case "input_locks": {
          var locks = new Dictionary<string, object>();
          foreach (KeyValuePair<string, ulong> kv in InputLockManager.lockStack) locks[kv.Key] = ((ControlTypes)kv.Value).ToString();
          locks["timewarp_unlocked"] = InputLockManager.IsUnlocked(ControlTypes.TIMEWARP);
          return locks;
        }
        case "request_scene": {
          string name = Text(args, "scene", "TRACKSTATION");
          RequestScene(FromKsp((GameScenes)Enum.Parse(typeof(GameScenes), name)));
          return true;
        }
        // DEVELOPMENT AND TESTS ONLY (DevPlace): a vessel straight onto rails.
        case "dev_place": {
          var place = new P.DevPlace { Craft = Text(args, "craft", "slice"), Name = Text(args, "name", ""), Activate = Text(args, "activate", "false").ToLowerInvariant() == "true" };
          if (args.ContainsKey("sma")) {
            place.Orbit = new P.Orbit {
              Body = (uint)Number(args, "body", FlightGlobals.GetHomeBodyIndex()),
              SemiMajorAxis = Number(args, "sma", 0), Eccentricity = Number(args, "ecc", 0), Inclination = Number(args, "inc", 0),
              Lan = Number(args, "lan", 0), ArgumentOfPeriapsis = Number(args, "argp", 0),
              MeanAnomalyAtEpoch = Number(args, "mna", 0), Epoch = Number(args, "epoch", 0),
            };
          } else {
            place.Surface = new P.SurfacePlace {
              Site = Text(args, "site", ""), Body = (uint)Number(args, "body", FlightGlobals.GetHomeBodyIndex()),
              Latitude = Number(args, "lat", 0) * Math.PI / 180.0, Longitude = Number(args, "lon", 0) * Math.PI / 180.0, Altitude = Number(args, "alt", 0),
            };
          }
          Send("dev_place", new P.Command { DevPlace = place });
          return true;
        }
        // The tracking station's own controls, as the player works them:
        // stock's handlers, which the patches route to the server.
        case "ts_select": {
          KSP.UI.Screens.SpaceTracking station = Station();
          uint id = Convert.ToUInt32(args["vessel"], System.Globalization.CultureInfo.InvariantCulture);
          Vessel vessel = null;
          if (id != 0 && (!FlightGlobals.FindVessel(id, out vessel) || vessel == null)) throw new ArgumentException("KSP has no vessel " + id);
          station.SetVessel(vessel, true);
          return true;
        }
        // Stock's filter buttons above the list: show every kind of vessel
        // (debris is off until the player turns it on), or put it back.
        case "ts_filter": {
          Station();
          int before = MapViewFiltering.GetFilterState();
          if (args.ContainsKey("state")) MapViewFiltering.SetFilter((MapViewFiltering.VesselTypeFilter)(int)Number(args, "state", before));
          else MapViewFiltering.SetFilter(MapViewFiltering.VesselTypeFilter.All);
          return before;
        }
        case "ts_fly": Invoke(Station(), "BtnOnClick_FlySelectedVessel"); return true;
        case "ts_terminate": Invoke(Station(), "OnVesselDeleteConfirm"); return true;
        case "ts_recover": Invoke(Station(), "OnRecoverConfirm"); return true;
        case "set_target": {
          uint id = Convert.ToUInt32(args["vessel"], System.Globalization.CultureInfo.InvariantCulture);
          if (!FlightGlobals.FindVessel(id, out Vessel vessel) || vessel == null) throw new ArgumentException("KSP has no vessel " + id);
          FlightGlobals.fetch.SetVesselTarget(vessel, true);
          return TargetId();
        }
        // Opens or closes flight's map, or (no `open`) only says whether stock
        // takes the map to be up, in any scene.
        case "map": {
          string open = Text(args, "open", "").ToLowerInvariant();
          if (open == "true" && !MapView.MapIsEnabled) MapView.EnterMapView();
          if (open == "false" && MapView.MapIsEnabled) MapView.ExitMapView();
          return MapView.MapIsEnabled;
        }
        // The pointer, with no mouse: stock's own hover handlers are called
        // for the vessel's map icon or its row in the tracking station.
        case "pointer": return HookPointer();
        case "pointer_enter": HookHover(args, true); return HookPointer();
        case "pointer_exit": HookHover(args, false); return HookPointer();
        // ---- KSP's own orbital mechanics, to check the server's against ---
        case "bodies": return HookBodies(args);
        case "orbit_probe": return HookOrbitProbe(args);
        case "stock_patch": return HookStockPatch(args);
        default: throw new ArgumentException("unknown nova op '" + op + "'");
      }
    }

    static List<object> Objects(double[] values) {
      var list = new List<object>();
      if (values != null) foreach (double x in values) list.Add(x);
      return list;
    }

    static double Number(Dictionary<string, object> args, string name, double fallback) =>
      args.TryGetValue(name, out object v) && v != null ? Convert.ToDouble(v, System.Globalization.CultureInfo.InvariantCulture) : fallback;

    static List<double> Numbers(Dictionary<string, object> args, string name) {
      var list = new List<double>();
      if (!args.TryGetValue(name, out object v) || v == null) return list;
      if (v is System.Collections.IEnumerable many && !(v is string)) {
        foreach (object x in many) list.Add(Convert.ToDouble(x, System.Globalization.CultureInfo.InvariantCulture));
      } else {
        foreach (string x in v.ToString().Split(new[] { ',', ' ' }, StringSplitOptions.RemoveEmptyEntries))
          list.Add(double.Parse(x, System.Globalization.CultureInfo.InvariantCulture));
      }
      return list;
    }

    static KSP.UI.Screens.SpaceTracking Station() {
      if (KSP.UI.Screens.SpaceTracking.Instance == null) throw new InvalidOperationException("not in the tracking station");
      return KSP.UI.Screens.SpaceTracking.Instance;
    }

    static void Invoke(object target, string method) =>
      HarmonyLib.AccessTools.Method(target.GetType(), method).Invoke(target, null);

    static List<object> Vec(Vector3d v) => new List<object> { v.x, v.y, v.z };

    static Dictionary<string, object> Elements(Orbit o) => new Dictionary<string, object> {
      ["body"] = o.referenceBody != null ? o.referenceBody.flightGlobalsIndex : -1,
      ["sma"] = o.semiMajorAxis,
      ["ecc"] = o.eccentricity,
      ["inc"] = o.inclination * Math.PI / 180.0,
      ["lan"] = o.LAN * Math.PI / 180.0,
      ["argp"] = o.argumentOfPeriapsis * Math.PI / 180.0,
      ["mna"] = o.meanAnomalyAtEpoch,
      ["epoch"] = o.epoch,
    };

    static Orbit OrbitFrom(Dictionary<string, object> args) => new Orbit(
      Number(args, "inc", 0) * 180.0 / Math.PI, Number(args, "ecc", 0), Number(args, "sma", 0), Number(args, "lan", 0) * 180.0 / Math.PI,
      Number(args, "argp", 0) * 180.0 / Math.PI, Number(args, "mna", 0), Number(args, "epoch", 0),
      FlightGlobals.Bodies[(int)Number(args, "body", FlightGlobals.GetHomeBodyIndex())]);

    object HookTerrain(Dictionary<string, object> args) {
      TerrainStats t = terrainStats;
      var answer = new Dictionary<string, object> {
        ["wanted"] = t.Wanted,
        ["answered"] = t.Answered,
        ["unanswerable"] = t.Unanswerable,
        ["quads_stock_built"] = t.QuadsStockBuilt,
        ["queued"] = terrainJobs.Count,
        ["spread_over_frames"] = t.SpreadOverFrames,
        ["quads"] = t.Quads,
        ["last_ms"] = t.LastMs,
        ["last_frames"] = t.LastFrames,
        ["last_quads"] = t.LastQuads,
        ["longest_frame_ms"] = t.LongestFrameMs,
        ["building_frames"] = t.BuildingFrames,
        ["total_ms"] = t.TotalMs,
        ["scenery_looks"] = t.SceneryLooks,
        ["scenery_offered"] = t.SceneryOffered,
        ["scenery_sent"] = t.ScenerySent,
        ["last_scenery"] = t.LastScenery,
        ["below_terrain_sent"] = t.BelowTerrainSent,
      };
      if (args.TryGetValue("body", out object b) && b != null) {
        var inv = System.Globalization.CultureInfo.InvariantCulture;
        int index = Convert.ToInt32(b, inv);
        if (FlightGlobals.Bodies == null || index < 0 || index >= FlightGlobals.Bodies.Count) throw new ArgumentException("no body " + index);
        if (!args.TryGetValue("lat", out object latArg) || latArg == null || !args.TryGetValue("lon", out object lonArg) || lonArg == null)
          throw new ArgumentException("body needs lat and lon (degrees)");
        CelestialBody body = FlightGlobals.Bodies[index];
        double lat = Convert.ToDouble(latArg, inv), lon = Convert.ToDouble(lonArg, inv);
        double la = lat * Math.PI / 180.0, lo = lon * Math.PI / 180.0;
        var dir = new Viewer.Vec3(Math.Cos(la) * Math.Cos(lo), Math.Cos(la) * Math.Sin(lo), Math.Sin(la));
        answer["pqs_m"] = SurfaceRadius(body, dir) - body.Radius;
        answer["ground_m"] = GroundRadius(body, dir) - body.Radius;
        answer["stock_m"] = body.TerrainAltitude(lat, lon, true);
        answer["highest_terrain_m"] = HighestTerrain(body);
        answer["radius_max_m"] = body.pqsController != null ? body.pqsController.radiusMax - body.pqsController.radius : 0.0;
      }
      return answer;
    }

    // A message as its bytes, base64.
    static string Encoded<T>(T message) {
      using (var buffer = new System.IO.MemoryStream()) {
        ProtoBuf.Serializer.Serialize(buffer, message);
        return Convert.ToBase64String(buffer.ToArray());
      }
    }

    // Each finest-level quad stock has built (and not subdivided) on any
    // body, against the one StockQuads builds under the same key: whether
    // its place on the cube and its matrix are stock's to the bit, and how
    // far its vertices are from stock's: the quad's shape (each vertex from
    // its first, in the quad's own frame, where stock keeps them), and each
    // vertex where stock's quad origin (PQ.positionPlanet) puts it.
    object HookTerrainQuads() {
      int compared = 0, placeExact = 0, matrixExact = 0;
      double shape = 0.0, absolute = 0.0, radial = 0.0, drawnAbsolute = 0.0, drawnRadial = 0.0;
      var keys = new List<object>();
      foreach (PQ q in UnityEngine.Object.FindObjectsOfType<PQ>()) {
        PQS pqs = q.sphereRoot;
        if (pqs == null || q.quadRoot == null || !q.isBuilt || q.isSubdivided || q.verts == null || q.subdivision != StockQuads.MaxLevel(pqs)) continue;
        int face = StockQuads.FaceOf(q.quadRoot);
        if (face < 0) continue;
        Vector3d ax = q.quadRoot.planeRotation * Vector3d.right, az = q.quadRoot.planeRotation * Vector3d.forward;
        double cells = 1 << q.subdivision;
        uint x = (uint)Math.Floor((Vector3d.Dot(q.positionPlanePosition, ax) + 1.0) / 2.0 * cells);
        uint y = (uint)Math.Floor((Vector3d.Dot(q.positionPlanePosition, az) + 1.0) / 2.0 * cells);
        var key = new Viewer.QuadKey((uint)face, (uint)q.subdivision, x, y);
        Vector3d[] mine = StockQuads.VerticesOf(pqs, key, out string why);
        if (mine == null) throw new InvalidOperationException("quad " + key + " cannot be built: " + why);
        StockQuads.Place(pqs, key, out Vector3d place, out Matrix4x4 matrix);
        compared++;
        if (place == q.positionPlanePosition) placeExact++;
        if (matrix == q.quadMatrix) matrixExact++;
        CelestialBody body = null;
        foreach (CelestialBody cb in FlightGlobals.Bodies) if (cb.pqsController == pqs) body = cb;
        Vector3d[] drawn = body != null ? StockQuads.Drawn(body, q) : null;
        if (drawn != null)
          for (int k = 0; k < mine.Length && k < drawn.Length; k++) {
            drawnAbsolute = Math.Max(drawnAbsolute, (mine[k] - drawn[k]).magnitude);
            drawnRadial = Math.Max(drawnRadial, Math.Abs(mine[k].magnitude - drawn[k].magnitude));
          }
        for (int k = 0; k < mine.Length && k < q.verts.Length; k++) {
          Vector3d theirs = (Vector3d)q.verts[k] - (Vector3d)q.verts[0];
          shape = Math.Max(shape, ((mine[k] - mine[0]) - theirs).magnitude);
          Vector3d at = q.positionPlanet + (Vector3d)q.verts[k];
          absolute = Math.Max(absolute, (mine[k] - at).magnitude);
          radial = Math.Max(radial, Math.Abs(mine[k].magnitude - at.magnitude));
        }
        if (keys.Count < 8) keys.Add(pqs.name + " " + key);
      }
      return new Dictionary<string, object> {
        ["compared"] = compared,
        ["place_exact"] = placeExact,
        ["matrix_exact"] = matrixExact,
        ["shape_m"] = shape,
        ["absolute_m"] = absolute,
        ["radial_m"] = radial,
        // The exact quad against where stock draws it (StockQuads.Drawn).
        ["drawn_absolute_m"] = drawnAbsolute,
        ["drawn_radial_m"] = drawnRadial,
        ["some"] = keys,
      };
    }

    // Every vessel KSP holds, whatever the server knows of it: the scene's
    // vessels must be exactly the server's.
    object HookKspVessels() {
      var list = new List<object>();
      double ut = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : 0.0;
      if (FlightGlobals.Vessels != null) {
        foreach (Vessel v in FlightGlobals.Vessels) {
          if (v == null || v.state == Vessel.State.DEAD) continue;
          var entry = new Dictionary<string, object> {
            ["id"] = v.persistentId,
            ["name"] = v.vesselName,
            ["type"] = v.vesselType.ToString(),
            ["situation"] = v.situation.ToString(),
            ["loaded"] = v.loaded,
            ["packed"] = v.packed,
            ["ghost"] = IsGhost(v),
            ["materialised"] = Find(v) != null,
            ["part_objects"] = v.parts != null ? v.parts.Count : 0,
            ["proto_parts"] = v.protoVessel != null ? v.protoVessel.protoPartSnapshots.Count : -1,
            ["body"] = v.mainBody != null ? v.mainBody.flightGlobalsIndex : -1,
            ["body_name"] = v.mainBody != null ? v.mainBody.bodyName : "",
            ["latitude"] = v.latitude,
            ["longitude"] = v.longitude,
            ["altitude"] = v.altitude,
            ["map_object"] = v.mapObject != null,
            ["orbit_renderer"] = v.orbitRenderer != null,
            ["orbit_drawn"] = v.orbitRenderer != null && v.orbitRenderer.drawMode != OrbitRendererBase.DrawMode.OFF,
            ["patched_conics"] = v.patchedConicSolver != null,
            ["target"] = HighLogic.LoadedSceneIsFlight && TargetId() == v.persistentId,
            ["discovery"] = v.DiscoveryInfo != null ? v.DiscoveryInfo.Level.ToString() : "",
          };
          if (v.orbit != null && v.orbit.referenceBody != null) {
            entry["orbit"] = Elements(v.orbit);
            if (!v.LandedOrSplashed) {
              Frames.OrbitState(v.orbit, ut, out Vector3d position, out Vector3d velocity);
              entry["position"] = Vec(position);
              entry["velocity"] = Vec(velocity);
            } else {
              P.Kinematics k = Frames.Drawn(v);
              entry["position"] = new List<object> { k.Position.X, k.Position.Y, k.Position.Z };
              entry["velocity"] = new List<object> { k.Velocity.X, k.Velocity.Y, k.Velocity.Z };
            }
          }
          list.Add(entry);
        }
      }
      return new Dictionary<string, object> {
        ["ut"] = ut,
        ["scene"] = HighLogic.LoadedScene.ToString(),
        ["vessels"] = list,
        ["ghosts"] = ghosts.Count,
        ["target"] = HighLogic.LoadedSceneIsFlight ? TargetId() : 0,
        ["warp_rate"] = TimeWarp.fetch != null ? TimeWarp.CurrentRate : 1f,
        ["warp_index"] = TimeWarp.fetch != null ? TimeWarp.CurrentRateIndex : 0,
      };
    }

    // The tracking station as stock shows it: the rows of its list and
    // what is selected.
    object HookTracking() {
      KSP.UI.Screens.SpaceTracking station = Station();
      var rows = new List<object>();
      var widgets = HarmonyLib.Traverse.Create(station).Field("vesselWidgets").GetValue<List<KSP.UI.Screens.TrackingStationWidget>>();
      if (widgets != null) {
        foreach (KSP.UI.Screens.TrackingStationWidget widget in widgets) {
          if (widget == null || widget.vessel == null) continue;
          rows.Add(new Dictionary<string, object> {
            ["id"] = widget.vessel.persistentId,
            ["name"] = widget.vessel.vesselName,
            ["type"] = widget.vessel.vesselType.ToString(),
            ["shown"] = widget.gameObject.activeInHierarchy,
          });
        }
      }
      Vessel selected = station.SelectedVessel;
      return new Dictionary<string, object> {
        ["rows"] = rows,
        ["selected"] = selected != null ? selected.persistentId : 0,
        ["fly_enabled"] = station.FlyButton != null && station.FlyButton.interactable,
        ["recover_enabled"] = station.RecoverButton != null && station.RecoverButton.interactable,
        ["terminate_enabled"] = station.DeleteButton != null && station.DeleteButton.interactable,
        ["map_target"] = PlanetariumCamera.fetch != null && PlanetariumCamera.fetch.target != null && PlanetariumCamera.fetch.target.vessel != null
          ? PlanetariumCamera.fetch.target.vessel.persistentId : 0,
      };
    }

    static object HookPointer() {
      var keepOut = new List<object>();
      foreach (Pointer.Rect r in Pointer.KeepOut) keepOut.Add(new List<object> { r.X, r.Y, r.W, r.H });
      return new Dictionary<string, object> {
        ["hovered"] = Pointer.Hovered,
        ["source"] = Pointer.Source,
        ["anchor"] = new List<object> { Pointer.Anchor.X, Pointer.Anchor.Y, Pointer.Anchor.W, Pointer.Anchor.H },
        ["selected"] = Pointer.Selected,
        ["keep_out"] = keepOut,
        ["revision"] = Pointer.Revision,
        ["frame"] = Pointer.Frame(),
      };
    }

    // Call stock's hover handler for a vessel's row in the tracking
    // station's list (where=list) or its map icon (where=map).
    void HookHover(Dictionary<string, object> args, bool enter) {
      uint id = Convert.ToUInt32(args["vessel"], System.Globalization.CultureInfo.InvariantCulture);
      if (Text(args, "where", "list") == "list") {
        var widgets = HarmonyLib.Traverse.Create(Station()).Field("vesselWidgets").GetValue<List<KSP.UI.Screens.TrackingStationWidget>>();
        KSP.UI.Screens.TrackingStationWidget row = widgets != null ? widgets.Find(w => w != null && w.vessel != null && w.vessel.persistentId == id) : null;
        if (row == null) throw new ArgumentException("the tracking station's list has no row for vessel " + id);
        if (enter) row.OnMouseEnter(null); else row.OnMouseExit(null);
        return;
      }
      if (!FlightGlobals.FindVessel(id, out Vessel vessel) || vessel == null) throw new ArgumentException("KSP has no vessel " + id);
      KSP.UI.Screens.Mapview.MapNode node = vessel.mapObject != null ? vessel.mapObject.uiNode : null;
      if (node == null && vessel.orbitRenderer != null)
        node = HarmonyLib.Traverse.Create(vessel.orbitRenderer).Field("objectNode").GetValue<KSP.UI.Screens.Mapview.MapNode>();
      if (node == null) throw new InvalidOperationException("vessel " + id + " has no map icon");
      if (enter) node.OnPointerEnter(null); else node.OnPointerExit(null);
    }

    // Stock's air at fixed altitudes (0, 1, 5, 10, 20 and 40 km, half the
    // depth, 1 m below the top), as CelestialBody gives it; null for a body
    // with none.
    static object StockAir(CelestialBody body) {
      if (!body.atmosphere) return null;
      var samples = new List<object>();
      double depth = body.atmosphereDepth;
      foreach (double h in new[] { 0.0, 1000.0, 5000.0, 10000.0, 20000.0, 40000.0, depth / 2.0, depth - 1.0 }) {
        double kpa = body.GetPressure(h);
        double k = body.GetTemperature(h);
        double density = body.GetDensity(kpa, k);
        samples.Add(new Dictionary<string, object> {
          ["altitude_m"] = h,
          ["pa"] = kpa * 1000.0,
          ["k"] = k,
          ["kg_m3"] = density,
          ["m_s"] = body.GetSpeedOfSound(kpa, density),
        });
      }
      return new Dictionary<string, object> { ["depth_m"] = depth, ["samples"] = samples };
    }

    // The bodies as KSP has them now, and where its own orbits put them at
    // the UTs asked for (`uts`), each relative to its parent in the
    // protocol's frame: the server's ephemeris is checked against these.
    static object HookBodies(Dictionary<string, object> args) {
      double now = Planetarium.GetUniversalTime();
      List<double> uts = Numbers(args, "uts");
      var list = new List<object>();
      List<CelestialBody> bodies = FlightGlobals.Bodies;
      for (int i = 0; i < bodies.Count; i++) {
        CelestialBody body = bodies[i];
        CelestialBody parent = body.orbit != null ? body.orbit.referenceBody : null;
        var entry = new Dictionary<string, object> {
          ["index"] = i,
          ["name"] = body.bodyName,
          ["parent"] = parent != null && parent != body ? bodies.IndexOf(parent) : -1,
          ["mu"] = body.gravParameter,
          ["radius"] = body.Radius,
          ["soi"] = body.sphereOfInfluence,
          ["rotates"] = body.rotates,
          ["rotation_period"] = body.rotationPeriod,
          ["initial_rotation"] = body.initialRotation * Math.PI / 180.0,
          ["tidally_locked"] = body.tidallyLocked,
          // As the install reports them (Install.cs).
          ["ocean"] = body.ocean,
          ["highest_terrain_m"] = HighestTerrain(body),
          // Stock's own air, for the harness to hold Nova's data against
          // (fleet/ephemeris); nothing of Nova's reads it.
          ["air"] = StockAir(body),
          // Where the scene has it now, from its transform: what is drawn,
          // and what a vessel's position is measured from.
          ["scene_position"] = parent != null && parent != body ? Vec(Frames.DirectionToInertial(body.position - parent.position)) : Vec(Vector3d.zero),
          // The direction of the prime meridian at the equator now, from
          // the body's own transform.
          // (Only in flight: elsewhere stock does not turn the bodies.)
          ["meridian"] = Vec(Frames.DirectionToInertial(body.GetSurfaceNVector(0.0, 0.0))),
          // The angle stock has the body turned by now, radians.
          ["rotation_angle"] = body.rotationAngle * Math.PI / 180.0,
          // And the Sun, from here, as stock's solar panels see it.
          ["sun_direction"] = Vec(Frames.DirectionToInertial((Planetarium.fetch.Sun.position - body.position).normalized)),
        };
        if (parent != null && parent != body) {
          entry["orbit"] = Elements(body.orbit);
          var at = new List<object>();
          foreach (double ut in uts) {
            Frames.OrbitState(body.orbit, ut, out Vector3d position, out Vector3d velocity);
            at.Add(new Dictionary<string, object> { ["ut"] = ut, ["position"] = Vec(position), ["velocity"] = Vec(velocity) });
          }
          entry["at"] = at;
        }
        list.Add(entry);
      }
      return new Dictionary<string, object> { ["ut"] = now, ["bodies"] = list };
    }

    // A stock Orbit object made from the elements given, evaluated at the
    // UTs asked for: KSP's own Kepler propagation.
    static object HookOrbitProbe(Dictionary<string, object> args) {
      Orbit orbit = OrbitFrom(args);
      var at = new List<object>();
      foreach (double ut in Numbers(args, "uts")) {
        Frames.OrbitState(orbit, ut, out Vector3d position, out Vector3d velocity);
        at.Add(new Dictionary<string, object> { ["ut"] = ut, ["position"] = Vec(position), ["velocity"] = Vec(velocity) });
      }
      return new Dictionary<string, object> { ["orbit"] = Elements(orbit), ["at"] = at };
    }

    // Stock's patched conics for the orbit given, from `ut`: how its patch
    // ends and what follows, for as many patches as asked.
    static object HookStockPatch(Dictionary<string, object> args) {
      Orbit patch = OrbitFrom(args);
      double ut = Number(args, "ut", Planetarium.GetUniversalTime());
      int count = (int)Number(args, "patches", 3);
      var pars = new PatchedConics.SolverParameters();
      var list = new List<object>();
      patch.StartUT = ut;
      patch.EndUT = ut + patch.period;
      patch.patchStartTransition = Orbit.PatchTransitionType.INITIAL;
      for (int i = 0; i < count; i++) {
        var next = new Orbit();
        bool more = PatchedConics.CalculatePatch(patch, next, patch.StartUT, pars, null);
        var entry = Elements(patch);
        entry["start_ut"] = patch.StartUT;
        entry["end_ut"] = patch.EndUT;
        entry["end"] = patch.patchEndTransition.ToString();
        list.Add(entry);
        if (!more || patch.patchEndTransition == Orbit.PatchTransitionType.FINAL) break;
        patch = next;
      }
      return list;
    }

    // UTs the harness wants the active vessel sampled at: the first physics
    // frame at or after each.
    readonly List<double> watches = new List<double>();
    readonly List<object> samples = new List<object>();
    // Every change of the thrust drawn on a part (the server's): part, UT, newtons.
    readonly List<object> thrustChanges = new List<object>();
    readonly Dictionary<uint, double> lastThrust = new Dictionary<uint, double>();
    // Every Separate directive carried out: what it said, whether the joint
    // was there to break, and the KSP vessels its identities went to.
    readonly List<object> separationLog = new List<object>();

    // Every part as it was reported to the server, attach nodes and all:
    // what the harness writes out as the extracted attach-node file.
    // The prefab of every part the server simulates, as the takeover left
    // it: what any instance of the part will start from.
    static object HookPrefabs() {
      var parts = new List<object>();
      foreach (string name in Install.Simulated) {
        AvailablePart info = PartLoader.getPartInfoByName(name);
        Part prefab = info != null ? info.partPrefab : null;
        var modules = new List<object>();
        if (prefab != null)
          foreach (PartModule module in prefab.Modules) modules.Add(module != null ? module.GetType().Name : "(null)");
        parts.Add(new Dictionary<string, object> {
          ["name"] = name,
          ["loaded"] = prefab != null,
          ["modules"] = modules,
          ["resources"] = prefab != null ? prefab.Resources.Count : 0,
          ["staging_icon"] = prefab != null ? prefab.stagingIcon ?? "" : "",
        });
      }
      return parts;
    }

    static object HookReportedParts() {
      List<object> Nodes(List<P.AttachNode> nodes) {
        var list = new List<object>();
        foreach (P.AttachNode node in nodes) list.Add(Described(node));
        return list;
      }
      List<object> Corner(P.Vec3d v) => new List<object> { v.X, v.Y, v.Z };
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
          // The box of what shows of its model, in its own axes.
          ["bounds"] = part.Bounds != null ? new List<object> { Corner(part.Bounds.Min), Corner(part.Bounds.Max) } : null,
        });
      }
      return parts;
    }

    // Each part's mesh assembly as it was first reported (before any
    // SendMeshes answer): per part and state, the placements counted by
    // how they are given, and the PartMeshes message itself, base64.
    static object HookPartMeshes() {
      var list = new List<object>();
      foreach (var part in PartMeshes.Reports()) {
        foreach (P.PartMeshes state in part.Value) {
          int files = 0, triangles = 0;
          foreach (P.MeshPlacement m in state.Meshes) {
            if (m.Triangles != null) triangles++;
            else files++;
          }
          using (var buffer = new System.IO.MemoryStream()) {
            ProtoBuf.Serializer.Serialize(buffer, state);
            list.Add(new Dictionary<string, object> {
              ["name"] = state.Name,
              ["state"] = state.State.ToString(),
              ["files"] = files,
              ["triangles"] = triangles,
              ["proto"] = Convert.ToBase64String(buffer.ToArray()),
            });
          }
        }
      }
      return list;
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
    // Each vessel as read back from KSP straight after the last reconcile.
    readonly List<object> placed = new List<object>();

    Dictionary<string, object> Sample(uint id, Vessel v) {
      P.Kinematics k = Frames.Drawn(v);
      double mass = 0, serverMass = 0;
      double ut = Planetarium.GetUniversalTime();
      if (v.loaded) foreach (Part part in v.parts) {
        mass += (part.mass + part.resourceMass) * 1000.0;
        P.PartOutput output = Output(part.persistentId);
        serverMass += output != null && output.Mass != null ? output.Mass.Value + output.Mass.Rate * (ut - output.Mass.Ut) : double.NaN;
      }
      // The pose the puppet was placed at this frame, in the server's frame
      // at its own UT (a predicted pose runs ahead of KSP's UT): where KSP
      // draws the vessel, the placement check (op=placement) says, to a
      // centimetre.
      bool placedNow = lastPlaced.TryGetValue(id, out Placed p);
      return new Dictionary<string, object> {
        ["drawn_ut"] = placedNow ? p.Ut : ut,
        ["drawn_position"] = placedNow ? new List<object> { p.Inertial.x, p.Inertial.y, p.Inertial.z } : null,
        ["drawn_velocity"] = placedNow ? new List<object> { p.Velocity.x, p.Velocity.y, p.Velocity.z } : null,
        ["server_mass"] = serverMass,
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

    // Called at the end of every frame in flight (ViewerLate).
    void Observe() {
      double ut = Planetarium.GetUniversalTime();

      foreach (KeyValuePair<uint, NovaPartModule> kv in NovaPartModule.Loaded) {
        double thrust = kv.Value.DrawnThrust;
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
        Dictionary<string, object> sample = Sample(lv.Id, v);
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
        ["failure_fix"] = refusalFix,
        ["epoch"] = epoch,
        ["server_scene"] = serverScene.ToString(),
        ["desired_applied"] = desiredApplied,
        ["scene_loading"] = sceneLoading,
        // Attached, there is no process of the mod's: no pid, not running.
        ["attach"] = attach != null ? attach.Control : null,
        ["attach_source"] = attach != null ? attach.Source : null,
        // An attach setting was found, whether or not it could be read.
        ["attach_setting"] = attaching,
        ["server_running"] = server.Running,
        ["server_pid"] = a != null ? a.Pid : 0,
        ["control"] = attach != null ? attach.Control : a != null ? a.Control : null,
        ["topics_url"] = welcome != null ? welcome.TopicsUrl : null,
        ["topics_token"] = welcome != null ? welcome.TopicsToken : null,
        ["server_log"] = welcome != null ? welcome.LogPath : null,
        ["server_build"] = welcome != null ? welcome.Build : null,
        ["protocol"] = (int)P.ProtocolVersion.ProtocolVersionCurrent,
        // Attached, the server's data and definitions are its own affair.
        ["data_dir"] = attach != null ? null : dataDirectory,
        ["install_reported"] = installReported,
        ["install_accepted"] = installAccepted,
        ["install_refused"] = refused,
        ["install_warnings"] = new List<object>(installWarnings.ToArray()),
        ["install_problems"] = new List<object>(installProblems.ToArray()),
        ["server_active"] = serverActive,
        ["ghosts"] = ghosts.Count,
        ["ghosts_made"] = stats.GhostsMade,
        ["ghosts_removed"] = stats.GhostsRemoved,
        ["set_orbits"] = stats.SetOrbits,
        ["warp_limits"] = stats.WarpLimits,
        ["warp_limit_ut"] = warpLimit != null ? warpLimit.Ut : 0.0,
        ["warp_limit_rate"] = warpLimit != null ? warpLimit.MaxRate : 0.0,
        ["warp_limit_reason"] = warpLimit != null ? warpLimit.Reason : "",
        ["notices"] = notices.Count,
        ["scene"] = HighLogic.LoadedScene.ToString(),
        ["active_directives"] = stats.ActiveDirectives,
        ["active_switches"] = stats.ActiveSwitches,
        ["definitions"] = attach != null ? null : definitions,
        ["simulated_parts"] = new List<object>(Install.Simulated.ToArray()),
        ["gamedata"] = gameData,
        ["warnings"] = Log.Warnings,
        ["errors"] = Log.Errors,
        ["ut"] = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : 0.0,
        ["stale_updates"] = stats.StaleUpdates,
        ["part_outputs"] = stats.PartOutputs,
        ["outputs_held"] = outputs.Count,
        ["separations_received"] = stats.SeparationsReceived,
        ["separations_executed"] = stats.SeparationsExecuted,
        ["destructions_received"] = stats.DestructionsReceived,
        ["parts_destroyed"] = stats.PartsDestroyed,
        ["directives_applied"] = directivesApplied,
        ["directives_waiting"] = pendingDirectives.Count,
        ["placements"] = stats.Placements,
        ["warp_shown"] = warpRule.ShownRate,
        ["set_warps_sent"] = setWarpsSent,
        ["flight_ready"] = ViewerFlightReady(),
        ["bytes_sent"] = connection != null ? connection.BytesSent : 0,
        ["bytes_received"] = connection != null ? connection.BytesReceived : 0,
        ["scene_to_ready_s"] = adoptedAt - sceneRequestedAt,
        ["launch_to_ready_s"] = launchRequestedAt > 0 && adoptedAt > launchRequestedAt ? adoptedAt - launchRequestedAt : -1.0,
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
      // The part stock's editor holds (a carried subtree's root), by its
      // KSP name; null when nothing is held or outside the editor.
      Part held = HighLogic.LoadedSceneIsEditor ? EditorLogic.SelectedPart : null;
      result["held_part"] = held != null && held.partInfo != null ? held.partInfo.name : null;
      result["placed"] = new List<object>(placed.ToArray());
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
          P.Kinematics k = Frames.Drawn(v);
          entry["ksp_id"] = v.persistentId;
          entry["ksp_object"] = v.GetInstanceID();
          entry["name"] = v.vesselName;
          entry["active"] = v == FlightGlobals.ActiveVessel;
          entry["loaded"] = v.loaded;
          entry["packed"] = v.packed;
          // Placed from the server's stream at the structure KSP holds; and,
          // for the flown vessel, held by the server's physics.
          entry["placed"] = PlacedNow(lv);
          entry["in_physics"] = lv.Id == serverActive && ServerPhysicsHolds(lv.Id);
          // The pose it was last placed at, in the server's frame at its
          // own UT (the flown vessel's runs ahead of KSP's clock).
          if (lastPlaced.TryGetValue(lv.Id, out Placed placedAt)) {
            entry["drawn_ut"] = placedAt.Ut;
            entry["drawn_position"] = new List<object> { placedAt.Inertial.x, placedAt.Inertial.y, placedAt.Inertial.z };
            entry["drawn_velocity"] = new List<object> { placedAt.Velocity.x, placedAt.Velocity.y, placedAt.Velocity.z };
          }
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
          // The switches as KSP holds them (mirrored from the server), and
          // the control point the server named.
          entry["sas"] = v.ActionGroups[KSPActionGroup.SAS];
          entry["rcs"] = v.ActionGroups[KSPActionGroup.RCS];
          entry["control_point"] = controlStates.TryGetValue(lv.Id, out P.VesselControlState control) ? control.ControlPoint : 0;
          // The frame the server named, and stock's speed display (CTL-25).
          entry["frame"] = control != null ? control.Frame.ToString() : null;
          if (v == FlightGlobals.ActiveVessel) entry["speed_mode"] = FlightGlobals.speedDisplayMode.ToString();
          Part reference = v.GetReferenceTransformPart();
          entry["reference_part"] = reference != null ? reference.persistentId : 0;
          double kspMass = 0, serverMass = 0, thrust = 0;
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
                ["drawn_thrust"] = nova != null ? nova.DrawnThrust : 0.0,
                ["engine_state"] = output != null ? output.EngineState.ToString() : P.EngineState.EngineStateUnspecified.ToString(),
                // Where the deploy animation is posed, 0..1; -1 if none.
                ["deploy"] = nova != null ? nova.DeployPosed : -1.0,
                // A landing leg: how far its strut is drawn pressed in, and
                // its sole above the ground KSP draws under it, m (null: none near).
                ["leg_out"] = output != null && output.Deploy != null ? Math.Min(1.0, Math.Max(0.0, output.Deploy.Value + output.Deploy.Rate * (ut - output.Deploy.Ut))) : -1.0,
                ["leg_pressed"] = nova != null && nova.Leg != null ? (object)nova.Leg.Pressed : null,
                ["leg_gap"] = nova != null && nova.Leg != null && !float.IsNaN(nova.Leg.Gap) ? (object)nova.Leg.Gap : null,
                // Attitude control's settings, as the server last sent them.
                ["gimbal"] = output != null && output.Gimbal != null ? new List<object> { output.Gimbal.X, output.Gimbal.Y } : new List<object> { 0.0, 0.0 },
                ["rcs_throttles"] = Objects(output != null ? output.RcsThrottles : null),
                ["rcs_thrust"] = Objects(output != null ? output.RcsThrusts : null),
                ["wheel_torque"] = output != null && output.WheelTorque != null
                  ? new List<object> { output.WheelTorque.X, output.WheelTorque.Y, output.WheelTorque.Z } : new List<object> { 0.0, 0.0, 0.0 },
                // A parachute's share of its canopy's drag at this UT, and
                // its state, as the server sent them.
                ["chute"] = output != null && output.Chute != null ? output.Chute.Value + output.Chute.Rate * (ut - output.Chute.Ut) : 0.0,
                ["chute_state"] = output != null ? output.ChuteState.ToString() : P.ChuteState.ChuteStateUnspecified.ToString(),
                // The AudioSources behind its sounds (Sounds.cs).
                ["sounds"] = nova != null && nova.Sound != null ? nova.Sound.Describe() : null,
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
          double drawn = 0;
          if (v.loaded) foreach (Part part in v.parts) { NovaPartModule m = part.FindModuleImplementing<NovaPartModule>(); if (m != null) drawn += m.DrawnThrust; }
          entry["drawn_thrust"] = drawn;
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
      };
      return result;
    }
  }
}
