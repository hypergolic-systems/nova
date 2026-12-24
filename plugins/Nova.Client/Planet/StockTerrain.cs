using System.Collections.Generic;
using HarmonyLib;
using UnityEngine;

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
  //  T5. PQSCity2.Orientate sets a Making History site's launch pad on the
  //      ground, and its legs down to it (PositionMobileLaunchPad), by
  //      casting rays at stock's terrain colliders. Nova's surface has none,
  //      and the pad would hang metres up with its legs folded: so for the
  //      length of that call the ground round it has one.
  //
  //  T6. PQSCity.Orientate puts most of stock's models on the ground, but
  //      some at a height of their own, made for stock's ground (Tylo's
  //      cave, Vall's ring of stones): those are moved up or down by what
  //      Nova's ground differs there. Worked out once in a KSP process, with
  //      the edits to the ground there are then: a later edit under a model,
  //      or another save's, leaves it off by the edit's depth.
  //
  // Stock's flight camera, which finds its ground by such rays too, is
  // GroundCamera's.
  //
  // With Nova's planets off, none of these is made. The sea is a PQS of its own: T2 and T3 hold for it too where Nova draws the sea (Sea.cs).
  static class StockTerrain {
    static bool Ours(PQS pqs) => NovaTerrain.Of(pqs) != null || Sea.Replaces(pqs);

    [HarmonyPatch(typeof(PQS), "Mod_OnVertexBuildHeight")]
    static class VertexHeight {
      static bool Prepare() => NovaTerrain.On;
      static bool Prefix(PQS __instance, PQS.VertexBuildData data) {
        NovaTerrain.Ground ground = NovaTerrain.Of(__instance);
        if (ground == null || asStock) return true;
        // Stock's own quads are building, not StockQuads' stand-in.
        if (data.buildQuad != null && data.buildQuad.gameObject.activeSelf) return true;
        data.vertHeight = ground.Radius(data.directionFromCenter);
        return false;
      }
    }

    // Set while T6 asks for the height of stock's own ground.
    static bool asStock;

    [HarmonyPatch(typeof(PQSCity), nameof(PQSCity.Orientate))]
    static class FixedModel {
      static readonly HashSet<PQSCity> Moved = new HashSet<PQSCity>();
      // As stock asks for a model it does put on the ground: the ground's
      // mods answer though no quad is being built.
      static readonly System.Reflection.MethodInfo SurfaceHeight = AccessTools.Method(typeof(PQS), "GetSurfaceHeight", new[] { typeof(Vector3d), typeof(bool) });
      static double Height(PQS sphere, Vector3d up) => (double)SurfaceHeight.Invoke(sphere, new object[] { up, true });

      static bool Prepare() => NovaTerrain.On;
      // Stock allows no height to be asked for (allowReposition) until the
      // sphere is set up. The offset is moved once and for good, for every
      // later call starts from it.
      static void Prefix(PQSCity __instance, bool allowReposition) {
        PQSCity city = __instance;
        if (!allowReposition || !city.repositionToSphere || city.repositionToSphereSurface) return;
        if (city.sphere == null || NovaTerrain.Of(city.sphere) == null || Moved.Contains(city)) return;
        Vector3d up = ((Vector3d)city.repositionRadial).normalized;
        double nova, stock;
        // A height may fail in another mod's terrain. Stock then places the
        // model as it would, and the next call tries again.
        try {
          nova = Height(city.sphere, up);
          asStock = true;
          try { stock = Height(city.sphere, up); } finally { asStock = false; }
        } catch (System.Exception e) {
          Log.Error(city.sphere.name + "'s " + city.name + " is not moved to Nova's ground: " + e);
          return;
        }
        Moved.Add(city);
        double shift = StockFit.ModelShift(stock, nova);
        if (shift == 0.0) return;
        city.repositionRadiusOffset += shift;
        Log.Info(city.sphere.name + "'s " + city.name + " moved " + System.Math.Abs(shift).ToString("F0") + " m " + (shift > 0.0 ? "up" : "down") + ", to Nova's ground");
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

    [HarmonyPatch(typeof(PQSCity2), nameof(PQSCity2.Orientate))]
    static class SitePad {
      // The layer of stock's terrain colliders, and the ground asked for:
      // beyond the end of a pad's ramps, which are cast for too.
      const int Layer = 15;
      const int Steps = 40;
      const double StepM = 5;
      // From farther than this from the origin stock casts none.
      const float NearM = 7000;

      static bool Prepare() => NovaTerrain.On;
      static void Prefix(PQSCity2 __instance, bool ___raycastCompleted, out GameObject __state) {
        __state = null;
        PQSCity2 city = __instance;
        if (!city.snapToSurface || !city.raycastSurface || ___raycastCompleted) return;
        if (city.sphere == null || city.celestialBody == null || !Ours(city.sphere)) return;
        if (((Vector3)city.celestialBody.GetWorldSurfacePosition(city.lat, city.lon, city.alt)).magnitude > NearM) return;
        __state = Ground(city);
      }
      static void Finalizer(GameObject __state) {
        if (__state == null) return;
        Remove(__state, __state.GetComponent<MeshCollider>().sharedMesh);
      }
      static void Remove(GameObject ground, Mesh mesh) {
        Object.DestroyImmediate(ground);
        if (mesh != null) Object.DestroyImmediate(mesh);
      }

      static GameObject Ground(PQSCity2 city) {
        CelestialBody body = city.celestialBody;
        double degrees = StepM / body.Radius * 180 / System.Math.PI;
        double shrinks = System.Math.Cos(city.lat * System.Math.PI / 180);
        Vector3d middle = body.GetWorldSurfacePosition(city.lat, city.lon, city.alt);
        const int side = Steps + 1;
        var vertices = new Vector3[side * side];
        for (int i = 0; i < vertices.Length; i++) {
          double lat = city.lat + (i / side - Steps / 2) * degrees, lon = city.lon + (i % side - Steps / 2) * degrees / shrinks;
          double height = city.sphere.GetSurfaceHeight(body.GetRelSurfaceNVector(lat, lon)) - body.Radius;
          vertices[i] = body.GetWorldSurfacePosition(lat, lon, height) - middle;
        }
        var triangles = new List<int>();
        for (int y = 0; y < Steps; y++) {
          for (int x = 0; x < Steps; x++) {
            int a = y * side + x;
            triangles.AddRange(new[] { a, a + side, a + 1, a + 1, a + side, a + side + 1 });
          }
        }
        // A ray goes through a triangle from behind: they must face up.
        Vector3 up = body.GetSurfaceNVector(city.lat, city.lon);
        if (Vector3.Dot(Vector3.Cross(vertices[side] - vertices[0], vertices[1] - vertices[0]), up) < 0) triangles.Reverse();
        var ground = new GameObject("Nova ground under " + city.objectName) { layer = Layer };
        Mesh mesh = null;
        try {
          ground.transform.position = middle;
          mesh = new Mesh { vertices = vertices, triangles = triangles.ToArray() };
          ground.AddComponent<MeshCollider>().sharedMesh = mesh;
          Physics.SyncTransforms();
          return ground;
        } catch {
          // The finalizer never hears of it, and it must not stay.
          Remove(ground, mesh);
          throw;
        }
      }
    }
  }
}
