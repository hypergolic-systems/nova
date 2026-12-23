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
  //      It is put there before stock works anything out from it, and again
  //      after stock has moved it. It goes back to the vessel once that is
  //      drawn out of the ground, and has not come there through it: on its
  //      way it may be drawn out of a ridge's far side, or in a cave under
  //      the plain it fell on.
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
    // at, whether that was in a cave, what it hung on then, and when that was
    // (Time.time, which stands in a pause).
    static CelestialBody of;
    static Transform on;
    static Vector3d open;
    static bool inCave;
    static float seen;
    // While the vessel is in the ground: where stock would have what the
    // camera looks at, on what it hangs on.
    static bool held;
    static Vector3 stocks;
    // Since when it has been out again, s: one that breaks up as it touches
    // is out of the ground and in it from frame to frame, and the hold ends
    // only once it stays out.
    const float StaysOut = 0.05f;
    static float outSince = float.PositiveInfinity;

    [HarmonyPatch(typeof(FlightCamera), "UpdateCameraTransform")]
    static class Placed {
      static void Prefix(FlightCamera __instance) {
        CelestialBody body = FlightGlobals.fetch != null ? FlightGlobals.currentMainBody : null;
        Transform pivot = __instance.transform.parent;
        if (body == null || pivot == null) { of = null; held = false; return; }
        Judge(body, __instance, pivot);
        if (held) pivot.position = PlanetView.InWorld(body, open);
      }

      static void Postfix(FlightCamera __instance, Vector3 ___endPos) {
        Transform camera = __instance.transform, pivot = camera.parent;
        if (of == null || pivot == null) return;
        if (held) {
          stocks = Vector3.Lerp(stocks, ___endPos, __instance.pivotTranslateSharpness * Time.unscaledDeltaTime);
          pivot.position = PlanetView.InWorld(of, open);
        } else {
          Follow(of, __instance, pivot);
        }
        NovaTerrain.Ground g = NovaTerrain.Of(of);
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

    // C1. The camera hangs on the pivot, and that on the vessel, whose centre
    // stock takes it to over seconds: it is the centre that says whether the
    // vessel is in the ground.
    static void Judge(CelestialBody body, FlightCamera camera, Transform pivot) {
      // Not since a frame ago: the map was open, or a kerbal's view.
      bool known = of == body && seen >= Time.time - 1.5f * Time.deltaTime;
      bool gone = pivot.parent == null;
      // What is left of a vessel that is gone is where it was held.
      if (!known || !gone && on != pivot.parent) { known = false; held = false; }
      of = body;
      on = pivot.parent;
      seen = Time.time;
      if (gone && held) return;
      Vector3d centre = PlanetView.InBody(body, gone ? pivot.position : on.TransformPoint(Centre(camera)));
      if (Under(body, centre, out double surface)) {
        outSince = float.PositiveInfinity;
        if (held) return;
        if (!known) {
          // Never seen out of it: onto the ground.
          open = centre.normalized * surface;
          inCave = false;
        }
        stocks = pivot.localPosition;
        held = true;
      } else if (held) {
        if (Through(body, camera.vesselTarget, centre)) { outSince = float.PositiveInfinity; return; }
        outSince = Math.Min(outSince, Time.unscaledTime);
        if (Time.unscaledTime < outSince + StaysOut) return;
        // Stock's place for it, or the vessel's centre if that is in the
        // ground.
        pivot.localPosition = stocks;
        if (Under(body, PlanetView.InBody(body, pivot.position), out _)) pivot.position = PlanetView.InWorld(body, centre);
        held = false;
        outSince = float.PositiveInfinity;
      }
    }

    // Where it looks while it is not held, for when it will be. In a cave
    // what stock takes to the vessel's centre comes there through its air.
    static void Follow(CelestialBody body, FlightCamera camera, Transform pivot) {
      open = PlanetView.InBody(body, pivot.position);
      inCave = InCave(body, open);
      double surface = Surface(body, open);
      if (inCave || open.magnitude >= surface) return;
      Vector3d centre = on != null ? PlanetView.InBody(body, on.TransformPoint(Centre(camera))) : open;
      inCave = InCave(body, centre);
      if (!inCave) { open = open.normalized * surface; return; }
      open = centre + (open - centre) * Native.OpenWay(NovaTerrain.Of(body).Handle, centre, open, Clear);
      pivot.position = PlanetView.InWorld(body, open);
    }

    static Vector3 Centre(FlightCamera c) =>
      c.targetMode == FlightCamera.TargetMode.Vessel && c.vesselTarget != null ? c.vesselTarget.localCoM
      : c.targetMode == FlightCamera.TargetMode.Part && c.partTarget != null ? c.partTarget.CoMOffset : Vector3.zero;

    // Whether there is ground between where the server last had a vessel and
    // where it is drawn. Of one it no longer has, drawn until word of its end
    // comes, there is.
    static bool Through(CelestialBody body, Vessel vessel, Vector3d drawn) {
      const double Step = 2.0, Most = 200.0;
      if (vessel == null) return false;
      if (!NovaClient.DrawnAhead(vessel, out Vector3d ahead)) return true;
      Vector3d from = PlanetView.InBody(body, PlanetView.InWorld(body, drawn) - ahead);
      double n = Math.Min(Math.Ceiling((drawn - from).magnitude / Step), Most);
      for (int i = 1; i < n; i++) if (Under(body, from + (drawn - from) * (i / n), out _)) return true;
      return false;
    }

    static bool Under(CelestialBody body, Vector3d at, out double surface) {
      surface = Surface(body, at);
      return at.magnitude < surface && !InCave(body, at);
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
      return new Dictionary<string, object> { ["pitch"] = c.camPitch, ["heading"] = c.camHdg, ["distance"] = c.Distance, ["least_height_near"] = c.minHeightAtMinDist, ["least_height_far"] = c.minHeightAtMaxDist,
        // Whether what it looks at is held, and how high the craft is drawn.
        ["held"] = held, ["craft_above"] = FlightGlobals.ActiveVessel != null ? Recorder.Above(FlightGlobals.currentMainBody, FlightGlobals.ActiveVessel.CoM, out _) : double.NaN };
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
        Vector3d ahead = Vector3d.zero;
        bool known = alive && NovaClient.DrawnAhead(v, out ahead);
        Frames.Add(new Dictionary<string, object> {
          ["frame"] = Time.frameCount, ["real"] = Time.realtimeSinceStartup, ["ut"] = Planetarium.GetUniversalTime(),
          ["target"] = FlightCamera.fetch.targetMode.ToString(), ["alive"] = alive, ["held"] = held, ["map"] = MapView.MapIsEnabled,
          ["vessel"] = alive ? v.persistentId : 0, ["craft"] = alive ? Triple(PlanetView.InBody(body, v.CoM)) : null,
          ["camera"] = Triple(eye), ["pivot"] = Triple(looked), ["ahead"] = Triple(PlanetView.InBody(body, camera.position + camera.forward) - eye),
          // Metres above the drawn ground, below zero under it; and whether
          // that is in a cave's air.
          ["camera_above"] = Above(body, camera.position, out bool cave), ["camera_in_cave"] = cave,
          ["pivot_above"] = Above(body, pivot.position, out cave), ["pivot_in_cave"] = cave,
          ["vessel_above"] = alive ? Above(body, v.CoM, out cave) : double.NaN, ["vessel_in_cave"] = alive && cave,
          // How far it is drawn from where the newest snapshot has it, and
          // how high that is.
          ["ahead_m"] = known ? ahead.magnitude : double.NaN, ["server_above"] = known ? Above(body, (Vector3d)v.CoM - ahead, out cave) : double.NaN,
        });
      }

      static List<object> Triple(Vector3d v) => new List<object> { v.x, v.y, v.z };

      internal static double Above(CelestialBody body, Vector3d world, out bool cave) {
        Vector3d at = PlanetView.InBody(body, world);
        cave = InCave(body, at);
        NovaTerrain.Ground g = NovaTerrain.Of(body);
        return at.magnitude - (g != null ? g.Radius(at.normalized) : Quad(body, at));
      }
    }
  }
}
