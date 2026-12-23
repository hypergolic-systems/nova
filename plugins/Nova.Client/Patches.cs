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
  //    42.  OrbitDriver.updateFromParameters, for a loaded vessel in
  //         flight while Nova is in charge (a puppet, or the piece a
  //         decouple just made of one): stock would place it from its orbit
  //         at KSP's UT, and removes a vessel whose orbit gives NaN there.
  //         A decouple on a packed puppet makes the new piece's orbit from
  //         the parent's, which for a climb straight up is all but radial
  //         (eccentricity ~0.995): stock's solver gave NaN and the piece
  //         vanished from KSP ("had a NaN Orbit and was removed"). A puppet
  //         is placed from the stream (Puppet.cs, PlaceAt); its orbit
  //         follows from that. Only for a vessel of the server's (as 16
  //         and 17): a loaded vessel Nova does not know (one stock or a
  //         mod spawned) is still placed by stock. A new piece of a
  //         decouple is known before stock's next orbit update reaches it:
  //         the directive adopts it in the same call that decouples it
  //         (FrameExchange.Separate, Regroup), and stock calls this only
  //         from OrbitDriver.Start, UpdateOrbit and scene or vessel
  //         switches, all later. A puppet before its first snapshot stands
  //         where the Reconcile put it.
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
  //    30-31. ActionGroupList.ToggleGroup / SetGroup, for the SAS, RCS and gear
  //         groups of a vessel the server knows, in flight: the one funnel
  //         under stock's T, R and G keys, the F key's hold, and the lamps'
  //         buttons. They become the SetSas, SetRcs and SetLegs commands, which name
  //         the state wanted (Switches.cs; SetGroup only when it would change
  //         it), and the group stays as it is; the server's answer comes
  //         back in VesselOutput.control, which
  //         the client writes straight into the group states
  //         (FrameExchange.MirrorControl), not through these.
  //    32.  VesselAutopilot.Update: stock's SAS switches itself on from the
  //         SAS group and then flies the vessel through fly-by-wire. It
  //         never acts: SAS is the server's, and so is every actuator.
  //    45.  FlightGlobals.CycleSpeedModes, the one funnel under a click on
  //         the speed display (the navball's and the cockpit's): it becomes
  //         the SetReferenceFrame command (CTL-25). The display changes
  //         when the server's answer comes back (FrameExchange.
  //         MirrorControl, through SetSpeedMode).
  //    46.  FlightGlobals.UpdateSpeedMode (private): stock's own switch
  //         between surface and orbit with altitude, and to target near
  //         one. It never acts: the server switches the frame. So stock's
  //         Target display is not reached: the server has no targets yet.
  //
  // I. Heat is the server's (AERO-18, D27). Stock's thermal model still
  //    runs on a puppet (FlightIntegrator works on a packed vessel too),
  //    from stock's own air and drag cubes.
  //    33.  Part._CheckPartTemp, _CheckPartPressure and _CheckPartG (stock's
  //         Part.Update calls all three): a part of the server's never
  //         explodes on KSP's own, from overheating, from stock's air
  //         pressure, or from the g a puppet's placement seems to give it
  //         (a snap of the playout reads as a huge acceleration): what
  //         becomes of a part is the server's (DestroyParts). Stock's
  //         temperatures are left to its displays.
  //
  // J. The clock is the server's (specs/architecture.md §6, D30).
  //    38.  FlightDriver.SetPause: the pause menu (Esc) and everything else
  //         that pauses the flight. The server is asked to stop or run its
  //         clock (SetPaused); stock pauses as before, so its menu shows,
  //         and resumes as before: its setting the shown warp again, which
  //         restores Time.timeScale, is let through 39 as the server's rate.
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
  //    43.  ApplicationLauncher.Show, in flight where Nova's UI is installed
  //         (NovaClient.NovaUiPresent): stock's app launcher stays hidden.
  //         Stock hides it at every change of scene and shows it again as
  //         the next scene is ready, and after its dialogs; the rest of
  //         stock's flight chrome is switched off once (FlightChrome.cs).
  //    44.  Vessel.AddPhysicsHoldLock (private): stock locks every ship
  //         control ("physicsHold") when the active vessel is loaded on the
  //         pad, until its physics starts, and lifts it only as the vessel
  //         unpacks (GoOffRails). A puppet never unpacks, so the throttle,
  //         staging and the SAS and RCS keys would stay locked for the whole
  //         flight. The physics is the server's, and what the player's input
  //         does before it holds the vessel is the server's to decide.
  //
  // K. How KSP draws the home body (HomeFrame.cs, where they are and why).
  //    47-48. PSystemSetup.SetSpaceCentre and SetFlight (private), and
  //    49.    Planetarium.UpdateCBsRecursive (private): the home body stands
  //         at angle 0 in every scene loaded.
  //    50.  FloatingOrigin.setOffset: its centre on a grid.
  //
  // L. The body the world turns with.
  //    51.  OrbitPhysicsManager.setDominantBody (private): low over a body
  //         stock turns its world with it (CelestialBody.inverseRotation),
  //         and it lets go only as the vessel climbs out. A quickload or a
  //         revert that goes to another body in the live scene, which stock
  //         never does, left both turning: each writes the world's one angle
  //         (Planetarium.InverseRotAngle) in every frame, and the body
  //         flown over was drawn turned by the other's. The body left lets
  //         go first, by stock's own way out.
  //
  // M. The map view.
  //    52.  MapView.OnDestroy (private), a postfix: a scene's map is gone, so
  //         the map is not up. The flag that says it is (MapIsEnabled) is
  //         static, and stock clears it here for the tracking station's map
  //         only: a flight left with its map open left the flag set in the
  //         space centre, the main menu and the game after it, where all that
  //         is drawn near the camera only outside the map (Nova's ground, and
  //         stock's sky, sun and fog) took the map to be up. Whether Nova is
  //         in charge makes no difference.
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
        // (From one flight scene to the next FlightGlobals still holds the
        // last one's vessel, destroyed; a flight whose vessel is destroyed
        // under it stays ready.)
        if (!FlightGlobals.ready && FlightGlobals.ActiveVessel == null) return true;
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

    [HarmonyPatch(typeof(OrbitDriver), "updateFromParameters", new[] { typeof(bool) })]
    static class PuppetOrbitPlacement {
      static bool Prefix(OrbitDriver __instance) =>
        !(InCharge && HighLogic.LoadedSceneIsFlight && __instance.vessel != null && __instance.vessel.loaded && NovaClient.Instance.Knows(__instance.vessel));
    }

    // L. The body the world turns with.
    [HarmonyPatch(typeof(OrbitPhysicsManager), "setDominantBody")]
    static class LeavingBody {
      static void Prefix(OrbitPhysicsManager __instance, CelestialBody body) {
        CelestialBody left = __instance.dominantBody;
        if (InCharge && left != null && left != body && left.inverseRotation) OrbitPhysicsManager.SetRotatingFrame(false);
      }
    }

    // J. The clock is the server's.
    [HarmonyPatch(typeof(FlightDriver), nameof(FlightDriver.SetPause))]
    static class SetPause {
      // Stock resumes by setting its warp again at the index it shows
      // (TimeWarp.SetRate), which is what sets Time.timeScale back from the
      // pause's 0. The index shown is the server's rate (FollowWarp), so that
      // one call is the viewer showing it, and goes through: refused, as
      // stock's own changes are (39), KSP would run no physics frame again
      // and stock's per-frame work (a part's mass from the server's ramp)
      // would stop.
      static void Prefix(bool pauseState, out bool __state) {
        __state = false;
        if (!InCharge) return;
        if (FlightDriver.Pause != pauseState) NovaClient.Instance.AskPaused(pauseState);
        if (!pauseState && NovaClient.Instance.WarpCaller == Viewer.WarpSource.Stock) {
          NovaClient.Instance.WarpCaller = Viewer.WarpSource.Follow;
          __state = true;
        }
      }

      static void Postfix(bool __state) {
        if (__state && NovaClient.Instance != null) NovaClient.Instance.WarpCaller = Viewer.WarpSource.Stock;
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

    [HarmonyPatch(typeof(ApplicationLauncher), nameof(ApplicationLauncher.Show))]
    static class AppLauncherShow {
      static bool Prefix() => !(InCharge && HighLogic.LoadedSceneIsFlight && NovaClient.NovaUiPresent);
    }

    [HarmonyPatch(typeof(Vessel), "AddPhysicsHoldLock")]
    static class PhysicsHoldLock {
      static bool Prefix() => !InCharge;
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
    static bool IsSwitch(KSPActionGroup group) => group == KSPActionGroup.SAS || group == KSPActionGroup.RCS || group == KSPActionGroup.Gear;

    // The player flipped SAS, RCS or the landing gear on `list`'s vessel, or set it to `to`:
    // the server is asked for the state that comes to, unless it is in it.
    static void AskSwitch(ActionGroupList list, KSPActionGroup group, bool? to = null) {
      NovaClient nova = NovaClient.Instance;
      uint id = list.v != null ? nova.ServerIdOf(list.v) : 0;
      if (id == 0) {
        Log.Info(group + " switched on a vessel the server does not know; ignored");
        return;
      }
      Switches.Which which = group == KSPActionGroup.SAS ? Switches.Which.Sas : group == KSPActionGroup.RCS ? Switches.Which.Rcs : Switches.Which.Legs;
      bool expected = nova.SwitchExpected(id, which, list[group]);
      bool on = to ?? !expected;
      if (on != expected) nova.SetSwitch(id, which, on);
    }

    [HarmonyPatch(typeof(ActionGroupList), nameof(ActionGroupList.ToggleGroup))]
    static class ToggleGroup {
      static bool Prefix(ActionGroupList __instance, KSPActionGroup group) {
        if (!InCharge || !HighLogic.LoadedSceneIsFlight || !IsSwitch(group)) return true;
        AskSwitch(__instance, group);
        return false;
      }
    }

    [HarmonyPatch(typeof(ActionGroupList), nameof(ActionGroupList.SetGroup))]
    static class SetGroup {
      static bool Prefix(ActionGroupList __instance, KSPActionGroup group, bool active) {
        if (!InCharge || !HighLogic.LoadedSceneIsFlight || !IsSwitch(group)) return true;
        AskSwitch(__instance, group, active);
        return false;
      }
    }

    [HarmonyPatch(typeof(VesselAutopilot), nameof(VesselAutopilot.Update))]
    static class StockSas {
      static bool Prefix() => !InCharge;
    }

    [HarmonyPatch(typeof(FlightGlobals), nameof(FlightGlobals.CycleSpeedModes))]
    static class CycleSpeedModes {
      static bool Prefix() {
        if (!InCharge) return true;
        NovaClient nova = NovaClient.Instance;
        uint id = nova.ServerIdOf(FlightGlobals.ActiveVessel);
        const Switches.Which frame = Switches.Which.OrbitFrame;
        if (id != 0) nova.SetSwitch(id, frame, !nova.SwitchExpected(id, frame, FlightGlobals.speedDisplayMode == FlightGlobals.SpeedDisplayModes.Orbit));
        return false;
      }
    }

    [HarmonyPatch(typeof(FlightGlobals), "UpdateSpeedMode")]
    static class StockSpeedMode {
      static bool Prefix() => !InCharge;
    }

    // I. Heat is the server's.
    static bool StockMayDestroy(Part p) => !InCharge || p == null || p.vessel == null || NovaClient.Instance.ServerIdOf(p.vessel) == 0;

    [HarmonyPatch(typeof(Part), nameof(Part._CheckPartTemp))]
    static class CheckPartTemp {
      static bool Prefix(Part p) => StockMayDestroy(p);
    }

    [HarmonyPatch(typeof(Part), nameof(Part._CheckPartPressure))]
    static class CheckPartPressure {
      static bool Prefix(Part p) => StockMayDestroy(p);
    }

    [HarmonyPatch(typeof(Part), nameof(Part._CheckPartG))]
    static class CheckPartG {
      static bool Prefix(Part p) => StockMayDestroy(p);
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

    [HarmonyPatch(typeof(MapView), "OnDestroy")]
    static class MapGone {
      static void Postfix() => MapView.MapIsEnabled = false;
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
