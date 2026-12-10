using System;
using HarmonyLib;
using KSP.UI.Screens;

namespace Nova.Client {

  // Every Harmony patch Nova.Client makes, and why. They fall into two
  // groups; none touches how vessels are built or torn down, and none
  // touches a stock behaviour module (those are removed from the prefabs
  // instead: StockMapping.StripPrefabs).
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
  //    7.   StageManager.ActivateNextStage: the one funnel for the staging
  //         key and button. It becomes the Stage command; stock staging
  //         decides nothing.
  //    8-9. QuickSaveLoad.quickSave / quickLoad: F5 and F9 (and the pause
  //         menu's entries, which call the same methods) become Quicksave
  //         and Quickload.
  //    10-11. FlightDriver.RevertToLaunch / RevertToPrelaunch: the pause
  //         menu's revert buttons become RevertToLaunch / RevertToEditor.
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
