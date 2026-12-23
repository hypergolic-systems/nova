using System;
using System.Collections.Generic;
using System.Reflection.Emit;
using HarmonyLib;
using Nova.Client.Planet;
using Nova.Client.Viewer;
using UnityEngine;

namespace Nova.Client {

  // Stock's flight camera kept out of the ground. Stock's vessels are never in
  // it and its terrain has colliders; Nova's break both:
  //
  //  C1. A vessel KSP draws may be in the ground, on Nova's planets and on
  //      stock's: the flown one is drawn ahead of the server, and goes on
  //      along its way until word comes that it crashed, tens of metres at
  //      speed; one that slides or bounces is drawn a little in it at each
  //      touch. GroundLook says where the camera looks then. It is put there
  //      before stock works anything out from it, and again after stock has
  //      moved it, and stock's own place for it is kept by stock's rule.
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
  // On stock's ground the camera is stock's own but for C1, and that while C1
  // has it look elsewhere it is lifted over the ground there too.
  static class GroundCamera {
    // Metres the camera keeps off Nova's ground and a cave's rock.
    const double Clear = 0.6;

    static readonly GroundLook look = new GroundLook();
    static readonly Around around = new Around();
    // The camera hangs on the pivot, and that on the craft: where stock would
    // have the pivot there, and where it was left. Found elsewhere, stock put
    // it there (a new target).
    static Vector3 stocks, left;
    // Frames of a pause, in most of which stock leaves its camera alone.
    static int paused;

    [HarmonyPatch(typeof(FlightCamera), "LateUpdate")]
    static class Paused {
      static void Prefix(FlightCamera __instance) { if (FlightDriver.Pause && __instance.updateActive) paused++; }
    }

    [HarmonyPatch(typeof(FlightCamera), "UpdateCameraTransform")]
    static class Placed {
      static void Prefix(FlightCamera __instance) {
        CelestialBody body = FlightGlobals.fetch != null ? FlightGlobals.currentMainBody : null;
        Transform pivot = __instance.transform.parent;
        if (body == null || pivot == null) { around.Body = null; return; }
        if (around.Body != body) look.Forget();
        around.Body = body;
        if (!pivot.localPosition.Equals(left)) stocks = pivot.localPosition;
        Transform on = pivot.parent;
        Vector3 centre = Centre(__instance, out Vessel craft);
        centre = on != null ? on.TransformPoint(centre) : pivot.position;
        Vector3d ahead = Vector3d.zero;
        asked.Restart();
        look.Next(around, new GroundLook.Frame {
          Number = Time.frameCount - paused, Seconds = Time.unscaledDeltaTime,
          Target = on != null ? (uint)on.GetInstanceID() : 0,
          Centre = V(PlanetView.InBody(body, centre)), Stock = V(PlanetView.InBody(body, on != null ? on.TransformPoint(stocks) : pivot.position)),
          // What is no craft is where it is.
          Known = on == null || craft == null || NovaClient.DrawnAhead(craft, out ahead),
          Server = V(PlanetView.InBody(body, (Vector3d)centre - ahead)),
        });
        asked.Stop();
        if (look.Stocks) pivot.localPosition = stocks; else pivot.position = Looked;
      }

      static void Postfix(FlightCamera __instance, Vector3 ___endPos) {
        Transform camera = __instance.transform, pivot = camera.parent;
        if (around.Body == null || pivot == null) return;
        if (look.Stocks) {
          stocks = pivot.localPosition;
        } else {
          stocks = Vector3.Lerp(stocks, ___endPos, __instance.pivotTranslateSharpness * Time.unscaledDeltaTime);
          pivot.position = Looked;
        }
        left = pivot.localPosition;
        NovaTerrain.Ground g = NovaTerrain.Of(around.Body);
        if (g != null || !look.Stocks) Lift(g, camera);
      }
    }

    static Vector3 Looked => PlanetView.InWorld(around.Body, V(look.Look));
    static Vec3 V(Vector3d v) => new Vec3(v.x, v.y, v.z);
    static Vector3d V(Vec3 v) => new Vector3d(v.X, v.Y, v.Z);

    // The ground round a body, for the rule.
    sealed class Around : ICameraGround {
      public CelestialBody Body;
      public double Surface(Vec3 at) => GroundCamera.Surface(Body, V(at));
      public bool InCave(Vec3 at) => GroundCamera.InCave(Body, V(at));
      public double OpenWay(Vec3 from, Vec3 to) => Native.OpenWay(NovaTerrain.Of(Body).Handle, V(from), V(to), Clear);
    }

    // The centre of what the camera is on, there, and the craft that is or is
    // of.
    static Vector3 Centre(FlightCamera c, out Vessel craft) {
      Part part = c.targetMode == FlightCamera.TargetMode.Part ? c.partTarget : null;
      craft = c.targetMode == FlightCamera.TargetMode.Vessel ? c.vesselTarget : part != null ? part.vessel : null;
      return part != null ? part.CoMOffset : craft != null ? craft.localCoM : Vector3.zero;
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

    // C3. `g` is null over stock's ground.
    static void Lift(NovaTerrain.Ground g, Transform camera) {
      Vector3d eye = PlanetView.InBody(around.Body, camera.position), looked = V(look.Look);
      if (g != null && Native.InCave(g.Handle, looked)) {
        // Seen from over it: from a place on the floor every way out grazes
        // the rock.
        Vector3d over = looked.normalized * (looked.magnitude + 1.5);
        if (!Native.InCave(g.Handle, over)) over = looked;
        double way = Native.OpenWay(g.Handle, over, eye, Clear);
        if (way < 1.0) camera.position = PlanetView.InWorld(g.Body, over + (eye - over) * way);
        return;
      }
      double least = Surface(around.Body, eye) + Clear;
      if (eye.magnitude < least) camera.position = PlanetView.InWorld(around.Body, eye.normalized * least);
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
    // What the rule cost in the last frame.
    static readonly System.Diagnostics.Stopwatch asked = new System.Diagnostics.Stopwatch();

    // Points the flight camera, radians and metres, as the player's mouse
    // would; what is not said stays.
    public static object Point(double pitch, double heading, double distance) {
      FlightCamera c = FlightCamera.fetch;
      if (!double.IsNaN(pitch)) c.camPitch = (float)pitch;
      if (!double.IsNaN(heading)) c.camHdg = (float)heading;
      if (!double.IsNaN(distance)) c.SetDistanceImmediate((float)distance);
      return new Dictionary<string, object> { ["pitch"] = c.camPitch, ["heading"] = c.camHdg, ["distance"] = c.Distance, ["least_height_near"] = c.minHeightAtMinDist, ["least_height_far"] = c.minHeightAtMaxDist,
        // Whether what it looks at is held, and how high the craft is drawn.
        ["held"] = look.Held, ["craft_above"] = FlightGlobals.ActiveVessel != null ? Recorder.Above(FlightGlobals.currentMainBody, FlightGlobals.ActiveVessel.CoM, out _) : double.NaN };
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
        // Its centre as it is drawn: v.CoM is the last physics frame's.
        Vector3 centre = alive ? v.vesselTransform.TransformPoint(v.localCoM) : Vector3.zero;
        Vector3d eye = PlanetView.InBody(body, camera.position), looked = PlanetView.InBody(body, pivot.position);
        Vector3d ahead = Vector3d.zero;
        bool known = alive && NovaClient.DrawnAhead(v, out ahead);
        Frames.Add(new Dictionary<string, object> {
          ["frame"] = Time.frameCount, ["real"] = Time.realtimeSinceStartup, ["dt"] = Time.unscaledDeltaTime, ["ut"] = Planetarium.GetUniversalTime(),
          ["target"] = FlightCamera.fetch.targetMode.ToString(), ["alive"] = alive, ["held"] = look.Held, ["map"] = MapView.MapIsEnabled,
          ["vessel"] = alive ? v.persistentId : 0, ["craft"] = alive ? Triple(PlanetView.InBody(body, centre)) : null,
          ["camera"] = Triple(eye), ["pivot"] = Triple(looked), ["ahead"] = Triple(PlanetView.InBody(body, camera.position + camera.forward) - eye),
          // Metres above the drawn ground, below zero under it; and whether
          // that is in a cave's air.
          ["camera_above"] = Above(body, camera.position, out bool cave), ["camera_in_cave"] = cave,
          ["pivot_above"] = Above(body, pivot.position, out cave), ["pivot_in_cave"] = cave,
          ["vessel_above"] = alive ? Above(body, centre, out cave) : double.NaN, ["vessel_in_cave"] = alive && cave,
          // How far it is drawn from where the newest snapshot has it, and
          // how high that is.
          ["rule_us"] = asked.Elapsed.TotalMilliseconds * 1000.0, ["ahead_m"] = known ? ahead.magnitude : double.NaN, ["server_above"] = known ? Above(body, (Vector3d)centre - ahead, out cave) : double.NaN,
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
