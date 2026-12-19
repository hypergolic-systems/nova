using System.Collections.Generic;
using KSP.UI.Screens;
using UnityEngine;

namespace Nova.Client {

  // Stock's flight chrome, where Nova's UI draws its own (NovaUiPresent):
  // the navball with its speed display, SAS modes and delta-v gauge (Nova's
  // navball and tapes, its propulsion readout), the time frame (mission
  // time, warp, alarms: Nova's top bar), the top frame (altimeter, vertical
  // speed, lights, gear, brakes, abort: the top bar and the tapes; the keys
  // still work), the stage and docking modes' input gauges and the mode
  // selector (under the propulsion readout; M still opens the map), the
  // crew portraits (the rack's Crew section) and the app launcher (patched
  // off in flight, Patches.cs 43). The staging stack is hidden apart
  // (Editor.cs HideStockStaging). The map view's own vessel filters stay:
  // the map is KSP's.
  //
  // The panels stay active: stock's transitions animate them with
  // coroutines (UIPanelTransition, as the view goes to the map or IVA and
  // back), which log an error for every inactive one. Each is concealed
  // instead: faded and deaf to the pointer (a CanvasGroup, as the editor's
  // toolbar), and its renderers switched off, since the navball's sphere,
  // the stage tumblers and the altimeter are meshes a CanvasGroup does not
  // fade. Both are held every frame (KeepStockFlightUiHidden), and the
  // renderers looked for again every second in case stock has made new ones.
  // Nothing of Nova's reads these panels: KSP's switches and control point
  // are written into the vessel itself (FrameExchange.MirrorControl), and
  // warp lives in TimeWarp, outside the UI. Stock's kerbal cameras behind the
  // portraits stay as they were.
  public sealed partial class NovaClient {
    const string FlightUi = "_UIMaster/MainCanvas/Flight/";

    static readonly string[] StockFlightPanels = {
      "NavballFrame",
      "TimeFrame",
      "TopFrame",
      "UIModeFrame/EVACollapseGroup/UIModeStage",
      "UIModeFrame/EVACollapseGroup/UIModeDocking",
      "UIModeFrame/EVACollapseGroup/UIModeSelector",
    };

    const string StockCrewPortraits = "CrewFrame";

    // The panels concealed in this flight scene (destroyed with it), and
    // the renderers under them.
    static readonly List<Transform> hiddenFlightPanels = new List<Transform>();
    static readonly List<Renderer> hiddenFlightRenderers = new List<Renderer>();
    static int flightRenderersFound;

    // As the flight scene is ready: GameObject.Find sees active objects
    // only, and they are all active then.
    static void HideStockFlightUi() {
      if (!NovaUiPresent) return;
      var missing = new List<string>();
      hiddenFlightPanels.Clear();
      foreach (string path in StockFlightPanels) {
        GameObject panel = GameObject.Find(FlightUi + path);
        if (panel == null) missing.Add(path);
        else hiddenFlightPanels.Add(panel.transform);
      }
      GameObject crew = GameObject.Find(FlightUi + StockCrewPortraits);
      if (crew == null) missing.Add(StockCrewPortraits);
      else hiddenFlightPanels.Add(crew.transform);
      FindFlightRenderers();
      KeepStockFlightUiHidden();
      if (ApplicationLauncher.Instance != null) ApplicationLauncher.Instance.Hide();
      if (missing.Count > 0) Log.Warn("stock's flight UI: not found, so left shown: " + string.Join(", ", missing.ToArray()));
      Log.Info("stock's navball, time and top frames, input gauges, mode selector, crew portraits and app launcher are hidden");
    }

    static void FindFlightRenderers() {
      hiddenFlightRenderers.Clear();
      foreach (Transform panel in hiddenFlightPanels) {
        if (panel != null) hiddenFlightRenderers.AddRange(panel.GetComponentsInChildren<Renderer>(true));
      }
      flightRenderersFound = Time.frameCount;
    }

    // Called every frame.
    static void KeepStockFlightUiHidden() {
      if (hiddenFlightPanels.Count == 0) return;
      if (!HighLogic.LoadedSceneIsFlight) {
        hiddenFlightPanels.Clear();
        hiddenFlightRenderers.Clear();
        return;
      }
      if (Time.frameCount - flightRenderersFound > 60) FindFlightRenderers();
      foreach (Transform panel in hiddenFlightPanels) {
        if (panel != null && !Concealed(panel)) Conceal(panel);
      }
      foreach (Renderer r in hiddenFlightRenderers) {
        if (r != null && r.enabled) r.enabled = false;
      }
    }

    // Whether any of it can be seen.
    internal static bool StockFlightUiShown() {
      foreach (string path in StockFlightPanels) {
        GameObject panel = GameObject.Find(FlightUi + path);
        if (panel == null) continue;
        if (!Concealed(panel.transform)) return true;
        foreach (Renderer r in panel.GetComponentsInChildren<Renderer>()) {
          if (r.enabled) return true;
        }
      }
      GameObject crew = GameObject.Find(FlightUi + StockCrewPortraits);
      if (crew != null && !Concealed(crew.transform)) return true;
      ApplicationLauncher launcher = ApplicationLauncher.Instance;
      return launcher != null && launcher.launcherSpace != null && launcher.launcherSpace.gameObject.activeSelf;
    }
  }
}
