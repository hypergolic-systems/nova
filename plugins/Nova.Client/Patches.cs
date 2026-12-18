using System;
using HarmonyLib;
using KSP.UI.Screens;

namespace Nova.Client {

  // Every Harmony patch Nova.Client makes, and why. They fall into two
  // groups; none touches how vessels are built or torn down, and none
  // touches a stock behaviour module (those are removed from the prefabs
  // instead: Install.TakeOver).
  //
  // All of them stand aside until Nova is in charge (NovaClient.Active), so
  // a game whose server did not start is plain stock.
  //
  // A. KSP's save path is a no-op (decision D4).
  //    1-3. GamePersistence.SaveGame, all three overloads: nothing is
  //         written. The world is the server's and so are the saves.
  //    4.   Game.Updated: stock's "snapshot the whole scene into the Game"
  //         (every vessel to a ProtoVessel). It runs after every launch and
  //         before every save; with no stock save to feed it is only cost.
  //
  //    5.   GamePersistence.LoadGame: the space centre, the tracking
  //         station and the editor each re-read persistent.sfs when they
  //         start and call Game.Load on what they get (which is what starts
  //         the scene's scenario modules). They are given the Game Nova
  //         built for the scene instead; there is no file.
  //
  // B. What the player asks for goes to the server (architecture §5.3).
  //    6.   HighLogic.LoadScene: a change to a game scene that Nova did not
  //         start is the player asking for it (a building, a pause-menu
  //         button). It becomes RequestScene; the scene changes when the
  //         server answers with EnterScene and the desired world.
  //    6a-6c. MainMenu.startGame / NewGame / LoadGame: clicking "Start Game"
  //         on the main menu skips KSP's save submenu ("Resume Saved" /
  //         "Start New") and creation dialog completely and enters the
  //         server's single persistent save directly (NovaClient.EnterGame).
  //         NewGame and LoadGame route there too as a fallback. Proper named
  //         saves are tracked in issue #137.
  //    7.   StageManager.ActivateNextStage: the one funnel for the staging
  //         key and button. It becomes the Stage command; stock staging
  //         decides nothing.
  //    8-9. QuickSaveLoad.quickSave / quickLoad: F5 and F9 (and the pause
  //         menu's entries, which call the same methods) become Quicksave
  //         and Quickload.
  //    10-11. FlightDriver.RevertToLaunch / RevertToPrelaunch: the pause
  //         menu's revert buttons become RevertToLaunch / RevertToEditor.
  //    11a. LaunchSiteFacility.OnClicked: a click on a launch site in the
  //         space centre. Stock would open its VesselSpawnDialog (a list of
  //         .craft files, launched by stock); instead the launch pad opens
  //         Nova's Launch dialog (SpaceCentre.PadClicked, carried to the UI
  //         on the NovaSpaceCentre topic), whose launch is the server's
  //         LaunchMission. Every other site (the runway) does nothing: Nova
  //         has one launch site (EDIT-32).
  //
  // C. Which vessel is flown is the server's choice (SetActiveVessel).
  //    12.  FlightGlobals.setActiveVessel, the one funnel under
  //         SetActiveVessel and ForceSetActiveVessel: the vessel-switch
  //         keys, the map view's "switch to", a double click on a vessel.
  //         A switch Nova did not make becomes the SwitchTo command and
  //         KSP stays where it is; it follows when the server grants it.
  //         (Stock modules that switch by themselves, docking ports and
  //         the claw, are not on any part Nova simulates; a kerbal on EVA
  //         is not supported yet and would arrive here as a request.)
  //    13.  FlightLogger.AttemptVesselSwitch: stock's own choice of the
  //         next vessel, half a second after the active one's root part is
  //         destroyed. It does nothing: the server has chosen already.
  //    14-15. FlightDriver.StartAndFocusVessel, both overloads: the
  //         tracking station's "fly" and its like. The vessel becomes
  //         SwitchTo, the scene RequestScene. UNVERIFIED in the game: no
  //         vessel is shown outside flight yet, so nothing can be picked.
  //
  // D. The trajectory of a vessel on rails is the server's (decision D11).
  //    16.  OrbitDriver.CheckDominantBody, for a packed vessel of the
  //         server's (materialised and on rails, or a ghost): stock's own
  //         change of a vessel's body when it finds it inside another
  //         sphere of influence. It does nothing: the server's propagation
  //         makes the change, at the instant of the crossing, and sends the
  //         orbit on the other side (SetOrbit). A vessel under physics is
  //         left to stock: where it is, is KSP's to say.
  //    17.  Vessel.CheckKill, for any vessel of the server's (a ghost or a
  //         puppet): stock destroys a vessel on rails that is in more than a
  //         kilopascal of atmosphere, and every puppet is on rails. What
  //         becomes of a vessel is the server's to decide (it destroys one
  //         that reaches the ground too fast).
  //    18-19. SpaceTracking.OnVesselDeleteConfirm / OnRecoverConfirm: the
  //         tracking station's Terminate and Recover, once the player has
  //         confirmed. They become the Terminate and Recover commands; the
  //         vessel leaves the list when the server's next desired world no
  //         longer has it. (Fly is patch 14: stock's FlyVessel ends in
  //         FlightDriver.StartAndFocusVessel.)
  //
  // E. What the player points at (Pointer.cs), for the NovaVesselPointer topic.
  //    20-21. MapNode.OnPointerEnter / OnPointerExit, postfixes: the vessel
  //         whose map icon the pointer is over, in the tracking station and
  //         the flight map view.
  //    22-23. TrackingStationWidget.OnMouseEnter / OnMouseExit, postfixes:
  //         the vessel whose row of the tracking station's list it is over.
  //         Stock's own hover behaviour is not changed by any of the four.
  //
  // F. The editor (architecture §9; Editor.cs).
  //    24.  EditorLogic.launchVessel(string): the one funnel under the
  //         launch button and the launch-site picker. Stock would save a
  //         craft file, run its pre-flight checks and start a flight from
  //         the file; instead the server is asked to launch the craft
  //         document, and the scene changes when it answers.
  //    25.  StageManager.ShowHideStageStack, in the editor, and in flight
  //         where Nova's UI is installed (NovaClient.NovaUiPresent):
  //         stock's staging stack stays hidden. Staging is the server's (the
  //         document's order in the editor, the vessel's stages in flight,
  //         both drawn by Nova's UI); nothing of Nova's is in stock's stack.
  //         (Editor.cs HideStockStaging switches it off as each scene starts.)
  //    25a. EditorLogic.RestoreState(int): the one funnel under stock's
  //         undo and redo (Ctrl-Z, Ctrl-Y, in every tool). Stock would
  //         rebuild the craft from its own list of snapshots; the history
  //         is the document's, on the server, and holds configuration too.
  //         The server is asked for one step and says what the editor is
  //         to hold (SetEditorCraft).
  //    25b. EditorLogic.OnNewShipConfirm: stock's New button, after its
  //         "unsaved changes" dialog. The server starts a new document and
  //         says the editor is to hold nothing.
  //    25c. ShipConstruction.SaveShipToPath(name, path): the funnel under
  //         the Save button and "save and exit". Stock would write a
  //         .craft file; the server saves the document's craft instead.
  //    25e. Part.OnCopy, a postfix: stock tells a part it was made as a
  //         copy of another (Alt-click, a symmetry counterpart). The
  //         client notes of which, so that the report can say (copy_of)
  //         and the server give the copy its source's configuration.
  //    25d. EditorLogic.loadShip: stock's Load button opens its browser of
  //         .craft files. The button is not shown (Editor.cs); should
  //         anything else call it, it does nothing.
  //         Stock's whole editor toolbar is not shown either where Nova's
  //         UI is installed: it draws it (EditorActions.cs, NovaUiPresent). That is not a patch: the toolbar
  //         is made invisible and deaf to the pointer, and stock's keys for
  //         the tools, symmetry, snap and coordinate space (read by the
  //         toolbar's own objects) and its undo keys (25a) work as before.
  //
  // G. Stock simulation that has nothing to simulate.
  //    26.  VesselDeltaV.CheckDirtyAndRun: stock's delta-v calculation, run
  //         a little after any change to a vessel or to the editor's craft.
  //         It works from stock engine modules, which no part Nova
  //         simulates has; and its completion handler in StageManager
  //         throws if the scene has been left in the meantime (seen on a
  //         revert to the editor straight after staging). The setting that
  //         is meant to switch it off (DELTAV_CALCULATIONS_ENABLED, which
  //         the client clears) only keeps it from being switched on again.
  //    27-28. ProtoCrewMember.InventoryMass / ResourceMass: what stock adds
  //         to a crewed part's mass for each kerbal's EVA inventory (the
  //         jetpack and parachute in it, about 49 kg) and the EVA part's
  //         resources, every physics frame (Part.FixedUpdate). A seated
  //         kerbal's mass is the server's (world::Part::mass, 45 kg each
  //         from data/Crew), already in the mass KSP is sent, so both are
  //         0. Stock's third term, PhysicsGlobals.KerbalCrewMass, is a
  //         setting: the client sets it to 0 when the server accepts the
  //         install (NovaClient), and patch 29 keeps it there. Emptying
  //         each kerbal's inventory instead would mean managing stock's
  //         KerbalInventoryScenario, which fills a new kerbal's; a prefix
  //         is lighter, and also keeps the inventory module from being
  //         made for every seated kerbal.
  //    29.  PhysicsGlobals.LoadDatabase, a postfix: Physics.cfg read again
  //         (the debug toolbar's reload) would put stock's crew mass back.
  //
  // H. Attitude control is the server's (specs/design/control.md).
  //    30-31. ActionGroupList.ToggleGroup / SetGroup, for the SAS and RCS
  //         groups of a vessel the server knows, in flight: the one funnel
  //         under stock's T and R keys, the F key's hold, and the lamps'
  //         buttons. They become the ToggleSas and ToggleRcs commands (SetGroup
  //         only when it would change the group) and the group stays as it
  //         is; the server's answer comes back in VesselOutput.control, which
  //         the client writes straight into the group states
  //         (FrameExchange.MirrorControl), not through these.
  //    32.  VesselAutopilot.Update: stock's SAS switches itself on from the
  //         SAS group and then flies the vessel through fly-by-wire. It
  //         never acts: SAS is the server's, and so is every actuator.
  //
  // I. The air's forces are the server's model (aero.md AERO-2;
  //    specs/architecture.md §5.8, D28), applied by NovaPartModule. For a
  //    part a model holds (Aero.Models), stock's drag and lift are off, and
  //    so is the air's heating, which is the server's (AERO-18, D27) and not
  //    built: such a part feels no heat from the air at all.
  //    PhysicsGlobals.ApplyDrag is global and would also stop them on the
  //    parts Nova does not simulate, and PhysicsGlobals.ThermalConvectionEnabled
  //    is global too; only the calls for such a part are switched off. Stock's
  //    other thermal behaviour (conduction, radiation, the sun's and the
  //    body's flux, heat a part makes) goes on.
  //    Stock's lifting surface, control surface, drag modifier and
  //    parachute modules are gone with every module (Install.TakeOver).
  //    33-34. FlightIntegrator.ApplyAeroDrag / ApplyAeroLift: the drag-cube
  //         drag and the body lift, for such a part, are not applied.
  //    35.  FlightIntegrator.CalculateAreaRadiative, a postfix: stock's
  //         radiation and skin mass read this area from the drag cubes; for
  //         such a part it is the model's wetted area.
  //    36.  FlightIntegrator.SetSkinProperties, a postfix: stock heats a part
  //         from the air in two ways, both set up here each thermal step
  //         (FlightIntegrator.cs 5202-5526, read in the loop at 2429).
  //         Convection: a convection area from the flow (5286) gives a
  //         coefficient against the shock's temperature (PrecalcConvection
  //         5548-5549), and UpdateConvection's flux (5602) goes into the skin
  //         (2976-2977). Radiation from the shock: the skin facing the flow
  //         sees a background temperature drawn toward the shock's by the
  //         part's convectionTempMultiplier (PrecalcRadiation 5617, used in
  //         UpdateRadiation 5832-5837). For such a part the postfix takes
  //         stock's own branch for a part with no air about it (5510-5525:
  //         one skin, no convection area, so PrecalcConvection and
  //         UpdateConvection return at once and the flux stays the zero
  //         set at 2632) and sets the multiplier to zero, so its skin sees
  //         the ambient background and not the shock. Stock sets the
  //         multiplier again only in its convection occlusion pass
  //         (UpdateOcclusionConvection, from Update): above Mach 1, each
  //         time that pass runs (every OcclusionMinStep of UT, one pass in
  //         three; 1508-1520, 6831-6886, 7036-7064), and once, back to 1,
  //         when the vessel drops below Mach 1 (6890-6940). This postfix
  //         runs in every physics frame's thermodynamics (2429), before
  //         PrecalcRadiation reads it; nothing else reads it.
  //    37.  FlightIntegrator.UpdateAerodynamics, a postfix: such a part is
  //         shielded from the airstream as the model says (stock's own
  //         shielding came from the cargo bay and fairing modules), and its
  //         rigid body has no angular drag, stock's stand-in for the
  //         damping the model makes. A physicsless part shares its
  //         parent's body, whose own pass sets that.
  //
  // J. The clock is the server's (specs/architecture.md §6, D30).
  //    38.  FlightDriver.SetPause: the pause menu (Esc) and everything else
  //         that pauses the flight. The server is asked to stop or run its
  //         clock (SetPaused); stock pauses as before, so its menu shows.
  //         While paused the viewer sends and draws nothing, and restarts
  //         its clocks when the game resumes (Viewer/Puppet.cs).
  //    39.  TimeWarp.setRate (private): every change of stock's warp rate
  //         goes through it. Only the player's own (stock's warp keys,
  //         handled in TimeWarp.Update, and its warp buttons,
  //         UITimeWarpController.ClickTimewarp0-7 and TimeWarp's
  //         btnSetHighRate/btnSetLowRate; patches 40-41 mark them) becomes
  //         SetWarp, once per rate (Viewer/Warp.cs). Stock's own changes are
  //         refused: its re-assertion every physics frame, its drops for air,
  //         acceleration or a coming impact (its rules read KSP's air and
  //         state: the server keeps its own limits), warp-to, a pause. The
  //         one change let through is the viewer showing the rate the
  //         snapshots carry (FollowWarp).
  //    40.  TimeWarp.Update, prefix and postfix: while it runs with a warp
  //         key pressed this frame (and no warp-to stepping), its setRate
  //         calls are the player's.
  //    41.  UITimeWarpController.ClickTimewarp0-7 and TimeWarp
  //         btnSetHighRate/btnSetLowRate, prefix and postfix: the player's.
  static class Patches {
    public const string HarmonyId = "systems.hypergolic.nova.client";

    public static void Install() {
      var harmony = new Harmony(HarmonyId);
      harmony.PatchAll(typeof(Patches).Assembly);
      int count = 0;
      foreach (var method in harmony.GetPatchedMethods()) {
        count++;
        Log.Info("patched " + method.DeclaringType.Name + "." + method.Name);
      }
      Log.Info(count + " stock methods patched");
    }

    static bool InCharge => NovaClient.Instance != null && NovaClient.Instance.Active;

    [HarmonyPatch(typeof(GamePersistence), nameof(GamePersistence.SaveGame), new[] { typeof(string), typeof(string), typeof(SaveMode), typeof(GameScenes) })]
    static class SaveGameByName {
      static bool Prefix(ref string __result) {
        if (!InCharge) return true;
        __result = string.Empty;
        return false;
      }
    }

    [HarmonyPatch(typeof(GamePersistence), nameof(GamePersistence.SaveGame), new[] { typeof(Game), typeof(string), typeof(string), typeof(SaveMode) })]
    static class SaveGameOfGame {
      static bool Prefix(ref string __result) {
        if (!InCharge) return true;
        __result = string.Empty;
        return false;
      }
    }

    [HarmonyPatch(typeof(GamePersistence), nameof(GamePersistence.SaveGame), new[] { typeof(GameBackup), typeof(string), typeof(string), typeof(SaveMode) })]
    static class SaveGameOfBackup {
      static bool Prefix(ref string __result) {
        if (!InCharge) return true;
        __result = string.Empty;
        return false;
      }
    }

    [HarmonyPatch(typeof(Game), nameof(Game.Updated), new[] { typeof(GameScenes) })]
    static class GameUpdated {
      static bool Prefix(Game __instance, ref Game __result) {
        if (!InCharge) return true;
        __result = __instance;
        return false;
      }
    }

    [HarmonyPatch(typeof(GamePersistence), nameof(GamePersistence.LoadGame), new[] { typeof(string), typeof(string), typeof(bool), typeof(bool) })]
    static class LoadGame {
      static bool Prefix(string saveFolder, ref Game __result) {
        if (!InCharge || saveFolder != NovaClient.SaveFolder || HighLogic.CurrentGame == null) return true;
        __result = HighLogic.CurrentGame;
        return false;
      }
    }

    [HarmonyPatch(typeof(HighLogic), nameof(HighLogic.LoadScene), new[] { typeof(GameScenes) })]
    static class LoadScene {
      static bool Prefix(GameScenes scene) {
        NovaClient nova = NovaClient.Instance;
        if (!InCharge || nova.LoadingByNova) return true;
        Protocol.Control.Scene wanted = NovaClient.FromKsp(scene);
        if (wanted == Protocol.Control.Scene.SceneUnspecified) return true;
        // To the main menu from outside a game (boot, settings, credits)
        // is not a change of the server's scene.
        if (scene == GameScenes.MAINMENU && !HighLogic.LoadedSceneIsGame) return true;
        Log.Info("scene " + scene + " asked for; requesting it from the server");
        nova.RequestScene(wanted);
        return false;
      }
    }

    [HarmonyPatch(typeof(LaunchSiteFacility), "OnClicked")]
    static class LaunchSiteClicked {
      static bool Prefix(LaunchSiteFacility __instance) {
        if (!InCharge) return true;
        if (__instance.launchSiteName == "LaunchPad") SpaceCentre.PadClicked();
        return false;
      }
    }

    [HarmonyPatch(typeof(MainMenu), "startGame")]
    static class MainMenuStartGame {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.EnterGame();
        return false;
      }
    }

    [HarmonyPatch(typeof(MainMenu), "NewGame")]
    static class MainMenuNewGame {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.EnterGame();
        return false;
      }
    }

    [HarmonyPatch(typeof(MainMenu), "LoadGame")]
    static class MainMenuLoadGame {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.EnterGame();
        return false;
      }
    }

    [HarmonyPatch(typeof(FlightGlobals), "setActiveVessel", new[] { typeof(Vessel), typeof(bool), typeof(bool) })]
    static class SetActiveVessel {
      static bool Prefix(Vessel v, ref bool __result) {
        NovaClient nova = NovaClient.Instance;
        if (!InCharge || nova.SwitchingByNova) return true;
        // A flight scene starting: nothing is flown yet, and stock focuses
        // the vessel the Game names, which is the one the server named.
        if (ReferenceEquals(FlightGlobals.ActiveVessel, null)) return true;
        __result = false;
        uint id = nova.ServerIdOf(v);
        if (id == 0) {
          Log.Info("a switch to a vessel the server does not know was asked for; ignored");
          return false;
        }
        Log.Info("a switch to vessel " + id + " asked for; requesting it from the server");
        nova.SwitchTo(id);
        return false;
      }
    }

    [HarmonyPatch(typeof(FlightLogger), nameof(FlightLogger.AttemptVesselSwitch))]
    static class AttemptVesselSwitch {
      static bool Prefix() => !InCharge;
    }

    [HarmonyPatch(typeof(FlightDriver), nameof(FlightDriver.StartAndFocusVessel), new[] { typeof(string), typeof(int) })]
    static class StartAndFocusVesselFromFile {
      static bool Prefix(int vesselToFocusIdx) {
        NovaClient nova = NovaClient.Instance;
        if (!InCharge || nova.LoadingByNova) return true;
        var vessels = FlightGlobals.Vessels;
        if (vessels != null && vesselToFocusIdx >= 0 && vesselToFocusIdx < vessels.Count && vessels[vesselToFocusIdx] != null)
          nova.SwitchTo(vessels[vesselToFocusIdx].persistentId);
        nova.RequestScene(Protocol.Control.Scene.SceneFlight);
        return false;
      }
    }

    [HarmonyPatch(typeof(FlightDriver), nameof(FlightDriver.StartAndFocusVessel), new[] { typeof(Game), typeof(int) })]
    static class StartAndFocusVesselFromGame {
      static bool Prefix(Game stateToLoad, int vesselToFocusIdx) {
        NovaClient nova = NovaClient.Instance;
        if (!InCharge || nova.LoadingByNova) return true;
        var vessels = stateToLoad != null && stateToLoad.flightState != null ? stateToLoad.flightState.protoVessels : null;
        if (vessels != null && vesselToFocusIdx >= 0 && vesselToFocusIdx < vessels.Count && vessels[vesselToFocusIdx] != null)
          nova.SwitchTo(vessels[vesselToFocusIdx].persistentId);
        nova.RequestScene(Protocol.Control.Scene.SceneFlight);
        return false;
      }
    }

    // D. The trajectory of a vessel on rails is the server's (decision D11).
    [HarmonyPatch(typeof(OrbitDriver), nameof(OrbitDriver.CheckDominantBody))]
    static class CheckDominantBody {
      static bool Prefix(OrbitDriver __instance, ref bool __result) {
        if (!InCharge) return true;
        Vessel vessel = __instance.vessel;
        if (vessel == null || !vessel.packed || !NovaClient.Instance.Knows(vessel)) return true;
        __result = false;
        return false;
      }
    }

    [HarmonyPatch(typeof(Vessel), nameof(Vessel.CheckKill))]
    static class CheckKill {
      static bool Prefix(Vessel __instance) => !(InCharge && NovaClient.Instance.Knows(__instance));
    }

    // J. The clock is the server's.
    [HarmonyPatch(typeof(FlightDriver), nameof(FlightDriver.SetPause))]
    static class SetPause {
      static void Prefix(bool pauseState) {
        if (InCharge && FlightDriver.Pause != pauseState) NovaClient.Instance.AskPaused(pauseState);
      }
    }

    [HarmonyPatch(typeof(TimeWarp), "setRate", new[] { typeof(int), typeof(bool), typeof(bool), typeof(bool), typeof(bool) })]
    static class WarpRate {
      static bool Prefix(TimeWarp __instance, int rateIdx, ref bool __result) {
        if (!InCharge) return true;
        float[] rates = __instance.Mode == TimeWarp.Modes.LOW ? __instance.physicsWarpRates : __instance.warpRates;
        double rate = rates != null && rates.Length > 0 ? rates[Math.Max(0, Math.Min(rates.Length - 1, rateIdx))] : 1.0;
        if (NovaClient.Instance.StockWarp(rate)) return true;
        __result = false;
        return false;
      }
    }

    // While the player's own warp input is handled, setRate is theirs.
    static void PlayerWarp(bool on) {
      NovaClient nova = NovaClient.Instance;
      if (nova == null || nova.WarpCaller == Viewer.WarpSource.Follow) return;
      nova.WarpCaller = on ? Viewer.WarpSource.Player : Viewer.WarpSource.Stock;
    }

    static readonly AccessTools.FieldRef<TimeWarp, bool> SetAutoWarp = AccessTools.FieldRefAccess<TimeWarp, bool>("setAutoWarp");

    [HarmonyPatch(typeof(TimeWarp), "Update")]
    static class WarpKeys {
      static void Prefix(TimeWarp __instance) {
        if (!InCharge || SetAutoWarp(__instance)) return;
        if (GameSettings.TIME_WARP_INCREASE.GetKeyDown() || GameSettings.TIME_WARP_DECREASE.GetKeyDown() || GameSettings.TIME_WARP_STOP.GetKeyDown())
          PlayerWarp(true);
      }
      static void Postfix() => PlayerWarp(false);
    }

    [HarmonyPatch]
    static class WarpButtons {
      static System.Collections.Generic.IEnumerable<System.Reflection.MethodBase> TargetMethods() {
        for (int i = 0; i <= 7; i++) {
          var m = AccessTools.Method(typeof(KSP.UI.UITimeWarpController), "ClickTimewarp" + i);
          if (m != null) yield return m;
        }
        yield return AccessTools.Method(typeof(TimeWarp), "btnSetHighRate");
        yield return AccessTools.Method(typeof(TimeWarp), "btnSetLowRate");
      }
      static void Prefix() { if (InCharge) PlayerWarp(true); }
      static void Postfix() => PlayerWarp(false);
    }

    [HarmonyPatch(typeof(SpaceTracking), "OnVesselDeleteConfirm")]
    static class TrackingStationTerminate {
      static bool Prefix(SpaceTracking __instance) {
        if (!InCharge) return true;
        NovaClient.Instance.FromTrackingStation(__instance, false);
        return false;
      }
    }

    [HarmonyPatch(typeof(SpaceTracking), "OnRecoverConfirm")]
    static class TrackingStationRecover {
      static bool Prefix(SpaceTracking __instance) {
        if (!InCharge) return true;
        NovaClient.Instance.FromTrackingStation(__instance, true);
        return false;
      }
    }

    // E. What the player points at, for the NovaVesselPointer topic (Pointer.cs).
    //    Postfixes: stock's own hover is untouched.
    [HarmonyPatch(typeof(KSP.UI.Screens.Mapview.MapNode), nameof(KSP.UI.Screens.Mapview.MapNode.OnPointerEnter))]
    static class MapNodeEnter {
      static void Postfix(KSP.UI.Screens.Mapview.MapNode __instance) => Pointer.EnterMapNode(__instance);
    }

    [HarmonyPatch(typeof(KSP.UI.Screens.Mapview.MapNode), nameof(KSP.UI.Screens.Mapview.MapNode.OnPointerExit))]
    static class MapNodeExit {
      static void Postfix(KSP.UI.Screens.Mapview.MapNode __instance) => Pointer.ExitMapNode(__instance);
    }

    [HarmonyPatch(typeof(TrackingStationWidget), nameof(TrackingStationWidget.OnMouseEnter))]
    static class ListRowEnter {
      static void Postfix(TrackingStationWidget __instance) => Pointer.EnterListRow(__instance);
    }

    [HarmonyPatch(typeof(TrackingStationWidget), nameof(TrackingStationWidget.OnMouseExit))]
    static class ListRowExit {
      static void Postfix(TrackingStationWidget __instance) => Pointer.ExitListRow(__instance);
    }

    [HarmonyPatch(typeof(EditorLogic), nameof(EditorLogic.launchVessel), new[] { typeof(string) })]
    static class EditorLaunch {
      static bool Prefix(string siteName) {
        if (!InCharge) return true;
        NovaClient.Instance.LaunchFromEditor(siteName);
        return false;
      }
    }

    [HarmonyPatch(typeof(StageManager), nameof(StageManager.ShowHideStageStack))]
    static class ShowHideStageStack {
      static bool Prefix() => !(InCharge && (HighLogic.LoadedSceneIsEditor || HighLogic.LoadedSceneIsFlight && NovaClient.NovaUiPresent));
    }

    [HarmonyPatch(typeof(EditorLogic), "RestoreState")]
    static class EditorRestoreState {
      static bool Prefix(int offset) {
        if (!InCharge) return true;
        if (offset != 0) NovaClient.Instance.EditorHistory(offset < 0);
        return false;
      }
    }

    [HarmonyPatch(typeof(EditorLogic), "OnNewShipConfirm")]
    static class EditorNewShip {
      static bool Prefix() {
        if (!InCharge) return true;
        // What stock's own confirmation does first: the dialog's lock goes.
        InputLockManager.RemoveControlLock("SaveConfirmationDialog");
        GameEvents.onEditorNewShipDialogDismiss.Fire();
        NovaClient.Instance.EditorNewCraft();
        return false;
      }
    }

    [HarmonyPatch(typeof(ShipConstruction), nameof(ShipConstruction.SaveShipToPath), new[] { typeof(string), typeof(string) })]
    static class EditorSaveShip {
      static bool Prefix(string shipName, string path, ref string __result) {
        if (!InCharge) return true;
        NovaClient.Instance.EditorSaveCraft(shipName);
        __result = path;
        return false;
      }
    }

    [HarmonyPatch(typeof(Part), nameof(Part.OnCopy))]
    static class PartCopied {
      static void Postfix(Part __instance, Part original) {
        if (InCharge && HighLogic.LoadedSceneIsEditor) NovaClient.Instance.NoteCopy(__instance, original);
      }
    }

    [HarmonyPatch(typeof(EditorLogic), "loadShip")]
    static class EditorLoadShip {
      static bool Prefix() => !InCharge;
    }

    [HarmonyPatch(typeof(VesselDeltaV), "CheckDirtyAndRun")]
    static class DeltaVCalculations {
      static bool Prefix() => !InCharge;
    }

    [HarmonyPatch(typeof(ProtoCrewMember), nameof(ProtoCrewMember.InventoryMass))]
    static class CrewInventoryMass {
      static bool Prefix(ref float __result) {
        if (!InCharge) return true;
        __result = 0f;
        return false;
      }
    }

    [HarmonyPatch(typeof(ProtoCrewMember), nameof(ProtoCrewMember.ResourceMass))]
    static class CrewResourceMass {
      static bool Prefix(ref float __result) {
        if (!InCharge) return true;
        __result = 0f;
        return false;
      }
    }

    [HarmonyPatch(typeof(PhysicsGlobals), nameof(PhysicsGlobals.LoadDatabase), new Type[0])]
    static class PhysicsReloaded {
      static void Postfix() {
        if (InCharge) PhysicsGlobals.KerbalCrewMass = 0f;
      }
    }

    // H. Attitude control is the server's.
    static bool IsSwitch(KSPActionGroup group) => group == KSPActionGroup.SAS || group == KSPActionGroup.RCS;

    // The player flipped SAS or RCS on `list`'s vessel: the server is asked.
    static void AskToggle(ActionGroupList list, KSPActionGroup group) {
      NovaClient nova = NovaClient.Instance;
      uint id = list.v != null ? nova.ServerIdOf(list.v) : 0;
      if (id == 0) {
        Log.Info(group + " switched on a vessel the server does not know; ignored");
        return;
      }
      if (group == KSPActionGroup.SAS) nova.ToggleSas(id);
      else nova.ToggleRcs(id);
    }

    [HarmonyPatch(typeof(ActionGroupList), nameof(ActionGroupList.ToggleGroup))]
    static class ToggleGroup {
      static bool Prefix(ActionGroupList __instance, KSPActionGroup group) {
        if (!InCharge || !HighLogic.LoadedSceneIsFlight || !IsSwitch(group)) return true;
        AskToggle(__instance, group);
        return false;
      }
    }

    [HarmonyPatch(typeof(ActionGroupList), nameof(ActionGroupList.SetGroup))]
    static class SetGroup {
      static bool Prefix(ActionGroupList __instance, KSPActionGroup group, bool active) {
        if (!InCharge || !HighLogic.LoadedSceneIsFlight || !IsSwitch(group)) return true;
        if (__instance[group] != active) AskToggle(__instance, group);
        return false;
      }
    }

    [HarmonyPatch(typeof(VesselAutopilot), nameof(VesselAutopilot.Update))]
    static class StockSas {
      static bool Prefix() => !InCharge;
    }

    static Aero.Models.Held Model(Part part) => InCharge && part != null ? Aero.Models.Of(part.persistentId) : null;

    [HarmonyPatch(typeof(FlightIntegrator), "ApplyAeroDrag")]
    static class ApplyAeroDrag {
      static bool Prefix(Part part) => Model(part) == null;
    }

    [HarmonyPatch(typeof(FlightIntegrator), "ApplyAeroLift")]
    static class ApplyAeroLift {
      static bool Prefix(Part part) => Model(part) == null;
    }

    [HarmonyPatch(typeof(FlightIntegrator), "CalculateAreaRadiative")]
    static class CalculateAreaRadiative {
      static void Postfix(Part part, ref double __result) {
        Aero.Models.Held held = Model(part);
        if (held != null) __result = held.Model.WettedM2;
      }
    }

    [HarmonyPatch(typeof(FlightIntegrator), nameof(FlightIntegrator.SetSkinProperties))]
    static class SetSkinProperties {
      static void Postfix(FlightIntegrator __instance, PartThermalData ptd) {
        if (Model(ptd.part) == null) return;
        Part part = ptd.part;
        if (ptd.exposed) __instance.UnifySkinTemp(ptd);
        ptd.exposed = false;
        ptd.convectionArea = part.skinExposedArea = part.skinUnexposedMassMult = 0.0;
        part.skinExposedAreaFrac = part.skinExposedMassMult = 1.0;
        ptd.convectionTempMultiplier = 0.0;
      }
    }

    [HarmonyPatch(typeof(FlightIntegrator), "UpdateAerodynamics")]
    static class UpdateAerodynamics {
      static void Postfix(Part part) {
        Aero.Models.Held held = Model(part);
        if (held == null) return;
        part.ShieldedFromAirstream = held.Model.Shielded;
        if (part.rb != null) part.rb.angularDrag = 0f;
      }
    }

    [HarmonyPatch(typeof(StageManager), nameof(StageManager.ActivateNextStage))]
    static class ActivateNextStage {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.Stage();
        return false;
      }
    }

    [HarmonyPatch(typeof(QuickSaveLoad), "quickSave", new[] { typeof(bool) })]
    static class QuickSave {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.Quicksave();
        return false;
      }
    }

    [HarmonyPatch(typeof(QuickSaveLoad), "quickLoad", new[] { typeof(string), typeof(string) })]
    static class QuickLoad {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.Quickload();
        return false;
      }
    }

    [HarmonyPatch(typeof(FlightDriver), nameof(FlightDriver.RevertToLaunch))]
    static class RevertToLaunch {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.RevertToLaunch();
        return false;
      }
    }

    [HarmonyPatch(typeof(FlightDriver), nameof(FlightDriver.RevertToPrelaunch))]
    static class RevertToPrelaunch {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient.Instance.RevertToEditor();
        return false;
      }
    }
  }
}
