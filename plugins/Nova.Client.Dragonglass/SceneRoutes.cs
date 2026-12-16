using Dragonglass.Telemetry.Topics;
using UnityEngine;

namespace Nova.Client.Dragonglass {

  // Nova's UI modules for KSP's scenes, registered in Dragonglass's
  // SceneMapTopic: when KSP enters a scene listed here, Dragonglass's shell
  // imports the module and mounts its default export. The modules are the
  // UI bundle's scene entries (ui/apps/nova), installed as GameData/Nova/UI
  // and named @nova/<entry> by Dragonglass's import map.
  //
  // MainMenu, not Instantly: SceneMapTopic.Instance is set as Dragonglass's
  // telemetry host is enabled, later than an Instantly addon wakes. The
  // overrides last across scene changes, so once covers every scene after.
  //
  // UNTESTED in the game: Dragonglass does not run headless.
  [KSPAddon(KSPAddon.Startup.MainMenu, true)]
  public sealed class SceneRoutes : MonoBehaviour {
    void Awake() {
      SceneMapTopic topic = SceneMapTopic.Instance;
      if (topic == null) {
        Debug.LogWarning("[Nova] Dragonglass's SceneMapTopic is not there; Nova's UI is not routed to any scene");
        return;
      }
      // Scene ids are KSP's GameScenes names.
      topic.SetOverride("MAINMENU", "@nova/mainmenu");
      topic.SetOverride("FLIGHT", "@nova/flight");
      topic.SetOverride("EDITOR", "@nova/editor");
      topic.SetOverride("SPACECENTER", "@nova/spacecenter");
      Debug.Log("[Nova] Nova's UI routed: MAINMENU, FLIGHT, EDITOR, SPACECENTER -> @nova/{mainmenu,flight,editor,spacecenter}");
    }
  }
}
