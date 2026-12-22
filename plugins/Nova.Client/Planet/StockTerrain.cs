using System.Collections.Generic;
using HarmonyLib;

namespace Nova.Client.Planet {

  // Stock's terrain (PQS) on a body whose ground is Nova's. The sphere
  // stays alive, because the KSC's buildings (PQSCity), the sea (a child
  // sphere) and stock's height queries hang off it; but:
  //
  //  T1. PQS.Mod_OnVertexBuildHeight, under every GetSurfaceHeight and under
  //      StockQuads (the quads sent to a server that asks KSP for ground):
  //      the height is nt_height's. A quad stock builds for itself keeps
  //      stock's heights: nobody sees it.
  //  T2. PQS.UpdateQuads: nothing is subdivided as the camera moves.
  //      PQS.UpdateQuadsInit, which starts a sphere, would subdivide to the
  //      full depth round the camera by itself, and stock gives quads of
  //      that depth colliders: it stops at the sphere's least level.
  //  T3. PQ.SetVisible, PQ.SetMasterVisible: those few are not drawn.
  //  T4. ScaledSpaceFader.Update: the globe in scaled space (Globe.cs) is
  //      hidden while Nova's surface covers all of the body that can be seen,
  //      and is whole behind it once it begins to fade.
  //
  // With Nova's planets off, none of these is made. The sea is a PQS of its own: T2 and T3 hold for it too where Nova draws the sea (Sea.cs).
  static class StockTerrain {
    static bool Ours(PQS pqs) => NovaTerrain.Of(pqs) != null || Sea.Replaces(pqs);

    [HarmonyPatch(typeof(PQS), "Mod_OnVertexBuildHeight")]
    static class VertexHeight {
      static bool Prepare() => NovaTerrain.On;
      static bool Prefix(PQS __instance, PQS.VertexBuildData data) {
        NovaTerrain.Ground ground = NovaTerrain.Of(__instance);
        if (ground == null) return true;
        // Stock's own quads are building, not StockQuads' stand-in.
        if (data.buildQuad != null && data.buildQuad.gameObject.activeSelf) return true;
        data.vertHeight = ground.Radius(data.directionFromCenter);
        return false;
      }
    }

    [HarmonyPatch(typeof(PQS), "UpdateQuads")]
    static class UpdateQuads {
      static bool Prepare() => NovaTerrain.On;
      static bool Prefix(PQS __instance) => !Ours(__instance);
    }

    [HarmonyPatch(typeof(PQS), "UpdateQuadsInit")]
    static class UpdateQuadsInit {
      static bool Prepare() => NovaTerrain.On;
      static void Prefix(PQS __instance, out (int max, int now) __state) {
        __state = (__instance.maxLevel, __instance.maxLevelAtCurrentTgtSpeed);
        if (Ours(__instance)) __instance.maxLevel = __instance.maxLevelAtCurrentTgtSpeed = __instance.minLevel;
      }
      // Quads of the deepest level are kept on a list of the sphere's, which
      // moves them with the floating origin, and are taken off it by their
      // level when they are destroyed. With the deepest level lowered here
      // the coarse ones get onto it and never off: stock's spheres share
      // their quads, so the sea's next quad would be moved by both spheres
      // and drift tens of kilometres from its place. Nobody sees these: none
      // stays on the list.
      static readonly AccessTools.FieldRef<PQS, List<PQ>> Moved = AccessTools.FieldRefAccess<PQS, List<PQ>>("LocalSpacePQList");
      // A finalizer, so that the levels come back whatever stock throws.
      static void Finalizer(PQS __instance, (int max, int now) __state) {
        __instance.maxLevel = __state.max;
        __instance.maxLevelAtCurrentTgtSpeed = __state.now;
        if (!Ours(__instance) || Moved(__instance) == null) return;
        foreach (PQ quad in Moved(__instance)) if (quad != null) quad.quadTransform.parent = __instance.transform;
        Moved(__instance).Clear();
      }
    }

    [HarmonyPatch(typeof(PQ), nameof(PQ.SetVisible))]
    static class QuadVisible {
      static bool Prepare() => NovaTerrain.On;
      static void Postfix(PQ __instance) => Hide(__instance);
    }

    [HarmonyPatch(typeof(PQ), nameof(PQ.SetMasterVisible))]
    static class QuadMasterVisible {
      static bool Prepare() => NovaTerrain.On;
      static void Postfix(PQ __instance) => Hide(__instance);
    }

    static void Hide(PQ quad) {
      if (quad.meshRenderer != null && Ours(quad.sphereRoot)) quad.meshRenderer.enabled = false;
    }

    [HarmonyPatch(typeof(ScaledSpaceFader), "Update")]
    static class Fader {
      static bool Prepare() => NovaTerrain.On;
      static void Postfix(ScaledSpaceFader __instance) => Globes.Fade(__instance);
    }
  }
}
