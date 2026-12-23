using System;
using System.Collections.Generic;
using System.Reflection.Emit;
using HarmonyLib;
using Nova.Client.Planet;
using UnityEngine;

namespace Nova.Client {

  // Stock's flight camera kept out of the ground. Stock's vessels are never in
  // it and its terrain has colliders; Nova's break both:
  //
  //  C1. A vessel KSP draws may be in the ground, on Nova's planets and on
  //      stock's: the flown one is drawn ahead of the server, and goes on
  //      along its way until word comes that it crashed, tens of metres at
  //      speed. The camera then goes on looking at the last place out of the
  //      ground where it had what it looks at, and does not follow it down.
  //  C2. Stock keeps its camera above its terrain by a ray cast at the
  //      terrain's colliders, and Nova's surface has none. That ray
  //      (FlightCamera.UpdateCameraTransform) also meets Nova's ground, by
  //      its height: stock then holds its camera's pitch, and turns the view
  //      up, as over its own.
  //  C3. On Nova's ground, after stock has placed the camera: in a cave it
  //      comes in as far as it can see its vessel from, elsewhere it is
  //      lifted over the ground under it, which may be a hillside. Stock
  //      turns it to its pivot from wherever it is, and moves it from there,
  //      a little each frame.
  //
  // On stock's ground the camera is stock's own but for C1.
  static class GroundCamera {
    // Metres the camera keeps off Nova's ground and a cave's rock.
    const double Clear = 0.6;

    // The last place out of the ground (body-fixed) of what the camera looks
    // at, whether that was in a cave, and what it hung on then.
    static CelestialBody of;
    static Transform on;
    static Vector3d open;
    static bool inCave;
    // While what it looks at is in the ground: where that is on what it
    // hangs on.
    static bool held;
    static Vector3 hung;

    [HarmonyPatch(typeof(FlightCamera), "UpdateCameraTransform")]
    static class Placed {
      static void Postfix(FlightCamera __instance) {
        CelestialBody body = FlightGlobals.fetch != null ? FlightGlobals.currentMainBody : null;
        Transform camera = __instance.transform, pivot = camera.parent;
        if (body == null || pivot == null) { of = null; return; }
        Hold(body, pivot);
        NovaTerrain.Ground g = NovaTerrain.Of(body);
        if (g != null) Lift(g, camera, pivot);
      }
    }

    [HarmonyPatch(typeof(FlightCamera), "UpdateCameraTransform")]
    static class Ray {
      static bool Prepare() => NovaTerrain.On;
      static IEnumerable<CodeInstruction> Transpiler(IEnumerable<CodeInstruction> code) {
        var stock = AccessTools.Method(typeof(Physics), nameof(Physics.Raycast), new[] {
          typeof(Vector3), typeof(Vector3), typeof(RaycastHit).MakeByRefType(), typeof(float), typeof(int), typeof(QueryTriggerInteraction) });
        int found = 0;
        foreach (CodeInstruction c in code) {
          if (c.Calls(stock)) {
            found++;
            c.opcode = OpCodes.Call;
            c.operand = AccessTools.Method(typeof(GroundCamera), nameof(Cast));
          }
          yield return c;
        }
        if (found != 1) throw new InvalidOperationException("FlightCamera.UpdateCameraTransform casts " + found + " rays, not one");
      }
    }

    // C1. The camera hangs on the pivot, which hangs on the vessel, and is
    // moved along.
    static void Hold(CelestialBody body, Transform pivot) {
      bool known = of == body && on == pivot.parent;
      if (!known || on == null) held = false;
      of = body;
      on = pivot.parent;
      Vector3d looked = PlanetView.InBody(body, held ? on.TransformPoint(hung) : pivot.position);
      double surface = Surface(body, looked);
      bool under = looked.magnitude < surface, cave = under && InCave(body, looked);
      if (!under || cave) {
        if (held) pivot.localPosition = hung;
        held = false;
        open = looked;
        inCave = cave;
        return;
      }
      if (!known) {
        // Never seen out of it: onto the ground.
        open = looked.normalized * surface;
        inCave = false;
      }
      if (!held && on != null) {
        hung = pivot.localPosition;
        held = true;
      }
      pivot.position = PlanetView.InWorld(body, open);
    }

    // C2. Stock casts straight down through its pivot from as far above it as
    // the camera is from it, and reads only the height of what it hits: a
    // building's collider, or our ground, whichever is higher.
    static bool Cast(Vector3 from, Vector3 down, out RaycastHit hit, float far, int layers, QueryTriggerInteraction triggers) {
      bool met = Physics.Raycast(from, down, out hit, far, layers, triggers);
      NovaTerrain.Ground g = FlightGlobals.fetch != null ? NovaTerrain.Of(FlightGlobals.currentMainBody) : null;
      if (g == null) return met;
      Vector3d pivot = PlanetView.InBody(g.Body, from + down * (far / 2));
      double reach = PlanetView.InBody(g.Body, from).magnitude - Surface(g.Body, pivot);
      if (reach < 0.0 || reach > (met ? hit.distance : far) || InCave(g.Body, pivot)) return met;
      hit.point = from + down * (float)reach;
      hit.distance = (float)reach;
      return true;
    }

    // C3.
    static void Lift(NovaTerrain.Ground g, Transform camera, Transform pivot) {
      Vector3d eye = PlanetView.InBody(g.Body, camera.position);
      if (inCave) {
        double way = Native.OpenWay(g.Handle, PlanetView.InBody(g.Body, pivot.position), eye, Clear);
        if (way < 1.0) camera.position = Vector3.Lerp(pivot.position, camera.position, (float)way);
        return;
      }
      double least = Surface(g.Body, eye) + Clear;
      if (eye.magnitude < least) camera.position = PlanetView.InWorld(g.Body, eye.normalized * least);
    }

    static bool InCave(CelestialBody body, Vector3d at) {
      NovaTerrain.Ground g = NovaTerrain.Of(body);
      return g != null && Native.InCave(g.Handle, at);
    }

    // The drawn ground's distance from the centre at a place; 0 where the
    // place is well above it, or none is there.
    static double Surface(CelestialBody body, Vector3d at) {
      const double Near = 10.0;
      NovaTerrain.Ground g = NovaTerrain.Of(body);
      if (g != null) return at.magnitude > g.Info.Radius + g.Info.MaxRelief + Near ? 0.0 : g.Radius(at.normalized);
      // Stock's heights are up to some 5 m off its quads: only near them is
      // it worth looking for the quad.
      PQS pqs = body.pqsController;
      if (pqs == null || at.magnitude > pqs.GetSurfaceHeight(at.normalized) + Near) return 0.0;
      double quad = Quad(body, at);
      return double.IsNaN(quad) ? 0.0 : quad;
    }

    // Of stock's terrain quads at a place, colliders as they are drawn; NaN
    // where none has one. Buildings are on their layer too.
    static readonly RaycastHit[] hits = new RaycastHit[32];
    static double Quad(CelestialBody body, Vector3d at) {
      const float Above = 5000f;
      Vector3 up = (PlanetView.InWorld(body, at) - body.position).normalized;
      Vector3 from = (Vector3)PlanetView.InWorld(body, at) + up * Above;
      int n = Physics.RaycastNonAlloc(from, -up, hits, 2f * Above, 1 << 15, QueryTriggerInteraction.Ignore);
      double highest = double.NaN;
      for (int i = 0; i < n; i++) {
        if (hits[i].collider.GetComponentInParent<PQ>() == null) continue;
        double r = at.magnitude + Above - hits[i].distance;
        if (!(r <= highest)) highest = r;
      }
      return highest;
    }

    // ---- TEST HOOKS ONLY (op=camera, op=camera_frames) ------------------------

    static Recorder recorder;

    // Points the flight camera, radians and metres, as the player's mouse
    // would; what is not said stays.
    public static object Point(double pitch, double heading, double distance) {
      FlightCamera c = FlightCamera.fetch;
      if (!double.IsNaN(pitch)) c.camPitch = (float)pitch;
      if (!double.IsNaN(heading)) c.camHdg = (float)heading;
      if (!double.IsNaN(distance)) c.SetDistanceImmediate((float)distance);
      return new Dictionary<string, object> { ["pitch"] = c.camPitch, ["heading"] = c.camHdg, ["distance"] = c.Distance, ["least_height_near"] = c.minHeightAtMinDist, ["least_height_far"] = c.minHeightAtMaxDist };
    }

    // Every frame drawn in flight from `on` until it is off, and what was
    // recorded, which clears it.
    public static object Record(bool on) {
      if (on && recorder == null) recorder = new GameObject("Nova camera record").AddComponent<Recorder>();
      List<object> answer = recorder != null ? recorder.Frames : new List<object>();
      if (recorder != null) recorder.Frames = new List<object>();
      if (!on && recorder != null) { UnityEngine.Object.Destroy(recorder.gameObject); recorder = null; }
      return answer;
    }

    // After all that moves the camera (PlanetView at 10000, the held one).
    [DefaultExecutionOrder(20000)]
    sealed class Recorder : MonoBehaviour {
      public List<object> Frames = new List<object>();
      void Awake() => DontDestroyOnLoad(gameObject);

      void LateUpdate() {
        CelestialBody body = FlightGlobals.fetch != null ? FlightGlobals.currentMainBody : null;
        if (!HighLogic.LoadedSceneIsFlight || body == null || FlightCamera.fetch == null || Frames.Count >= 20000) return;
        Transform camera = FlightCamera.fetch.transform, pivot = camera.parent;
        if (pivot == null) return;
        Vessel v = FlightGlobals.ActiveVessel;
        bool alive = v != null && v.state != Vessel.State.DEAD;
        Vector3d eye = PlanetView.InBody(body, camera.position), looked = PlanetView.InBody(body, pivot.position);
        Frames.Add(new Dictionary<string, object> {
          ["frame"] = Time.frameCount, ["real"] = Time.realtimeSinceStartup, ["ut"] = Planetarium.GetUniversalTime(),
          ["target"] = FlightCamera.fetch.targetMode.ToString(), ["alive"] = alive,
          ["camera"] = Triple(eye), ["pivot"] = Triple(looked), ["ahead"] = Triple(PlanetView.InBody(body, camera.position + camera.forward) - eye),
          // Metres above the drawn ground, below zero under it; and whether
          // that is in a cave's air.
          ["camera_above"] = Above(body, camera.position, out bool cave), ["camera_in_cave"] = cave,
          ["pivot_above"] = Above(body, pivot.position, out cave), ["pivot_in_cave"] = cave,
          ["vessel_above"] = alive ? Above(body, v.CoM, out cave) : double.NaN, ["vessel_in_cave"] = alive && cave,
        });
      }

      static List<object> Triple(Vector3d v) => new List<object> { v.x, v.y, v.z };

      static double Above(CelestialBody body, Vector3d world, out bool cave) {
        Vector3d at = PlanetView.InBody(body, world);
        cave = InCave(body, at);
        NovaTerrain.Ground g = NovaTerrain.Of(body);
        return at.magnitude - (g != null ? g.Radius(at.normalized) : Quad(body, at));
      }
    }
  }
}
