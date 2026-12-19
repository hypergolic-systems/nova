using System.Collections.Generic;
using System.Reflection;
using HarmonyLib;
using UnityEngine;
using Waterfall;
using Waterfall.EffectControllers;

namespace Nova.Client.Waterfall {

  // Patches Waterfall once, as KSP loads the assembly.
  [KSPAddon(KSPAddon.Startup.Instantly, true)]
  public sealed class Bridge : MonoBehaviour {
    public const string HarmonyId = "systems.hypergolic.nova.client.waterfall";

    void Awake() {
      var harmony = new Harmony(HarmonyId);
      harmony.PatchAll(typeof(Bridge).Assembly);
      Debug.Log("[Nova] Waterfall's controllers are fed from the server on the parts Nova draws");
    }
  }

  // ModuleWaterfallFX.LoadControllers, on a part Nova draws (Effects.Drawn):
  // the controllers that read stock's modules or KSP's air are made Nova's
  // (Controllers.cs), each from the same config node, so community effect
  // packs load unchanged; every other kind is Waterfall's own. On any other
  // part, Waterfall's own method runs.
  //
  // The whole method is replaced rather than Waterfall's tables changed:
  // its legacy dispatch falls back to its ThrottleController by type
  // (DetermineControllerTypeFromLegacyConfigNode), so a table without it
  // throws, and one with two types for a node name is inconsistent.
  [HarmonyPatch(typeof(ModuleWaterfallFX), "LoadControllers")]
  static class LoadControllers {
    static readonly AccessTools.FieldRef<ModuleWaterfallFX, List<WaterfallController>> All =
      AccessTools.FieldRefAccess<ModuleWaterfallFX, List<WaterfallController>>("allControllers");

    static bool Prefix(ModuleWaterfallFX __instance, ConfigNode node) {
      if (!Effects.Drawn(__instance.part)) return true;
      List<WaterfallController> all = All(__instance);
      all.Clear();
      foreach (ConfigNode child in node.GetNodes()) {
        WaterfallController controller = Create(child);
        if (controller == null || __instance.FindController(controller.name) != null) continue;
        controller.mask = 1ul << all.Count;
        all.Add(controller);
      }
      return false;
    }

    // One controller from its node: CONTROLLER { linkedTo = ... } (the old
    // form) or THROTTLECONTROLLER and the like.
    static WaterfallController Create(ConfigNode node) {
      string kind = null;
      if (node.name == WaterfallConstants.LegacyControllerNodeName) {
        // Waterfall takes a legacy controller with no kind for a throttle.
        if (!node.TryGetValue(WaterfallController.LegacyControllerTypeNodeName, ref kind)) kind = "throttle";
        WaterfallController nova = Controllers.Create(kind, node);
        if (nova != null) return nova;
        return EffectControllersMetadata.ControllersByLegacyControllerTypeIds.TryGetValue(kind, out var legacy) ? legacy.CreateFromConfig(node) : null;
      }
      WaterfallController ours = Controllers.CreateByNode(node.name, node);
      if (ours != null) return ours;
      return EffectControllersMetadata.ControllersByConfigNodeName.TryGetValue(node.name, out var info) ? info.CreateFromConfig(node) : null;
    }
  }
}
