using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using UnityEngine;

namespace Nova.TestDriver {

  // What tools/mac-bench needs of a KSP that draws: how long every frame
  // took, a camera held over a place of the ground, a vessel and the Sun put
  // where they are wanted, a picture. Stock only: the same code measures
  // stock's ground and Nova's (which answers PQS.GetSurfaceHeight too).
  static class BenchCommands {

    [Command("bench_info", "The screen, the graphics device and the settings that decide a frame's time, as Unity has them now.")]
    static object Info(Args a) {
      return new Dictionary<string, object> {
        ["screen"] = Screen.width + "x" + Screen.height,
        ["full_screen"] = Screen.fullScreenMode.ToString(),
        ["display"] = Screen.currentResolution.width + "x" + Screen.currentResolution.height,
        ["display_hz"] = Screen.currentResolution.refreshRate,
        ["dpi"] = Screen.dpi,
        ["focused"] = Application.isFocused,
        ["run_in_background"] = Application.runInBackground,
        ["device"] = SystemInfo.graphicsDeviceName,
        ["device_type"] = SystemInfo.graphicsDeviceType.ToString(),
        ["device_version"] = SystemInfo.graphicsDeviceVersion,
        ["render_threads"] = SystemInfo.renderingThreadingMode.ToString(),
        ["vram_mb"] = SystemInfo.graphicsMemorySize,
        ["dxt5"] = SystemInfo.SupportsTextureFormat(TextureFormat.DXT5),
        ["bc5"] = SystemInfo.SupportsTextureFormat(TextureFormat.BC5),
        ["bc7"] = SystemInfo.SupportsTextureFormat(TextureFormat.BC7),
        ["cpu"] = SystemInfo.processorType,
        ["os"] = SystemInfo.operatingSystem,
        ["vsync"] = QualitySettings.vSyncCount,
        ["target_fps"] = Application.targetFrameRate,
        ["anti_aliasing"] = QualitySettings.antiAliasing,
        ["anisotropic"] = QualitySettings.anisotropicFiltering.ToString(),
        ["texture_limit"] = QualitySettings.masterTextureLimit,
        ["shadow_cascades"] = QualitySettings.shadowCascades,
        ["shadow_distance"] = QualitySettings.shadowDistance,
        ["pixel_lights"] = QualitySettings.pixelLightCount,
        ["terrain_shader"] = GameSettings.TERRAIN_SHADER_QUALITY,
        ["terrain_detail"] = PQSCache.PresetList != null ? PQSCache.PresetList.preset : null,
        ["scatter"] = PQSCache.PresetList != null && GameSettings.PLANET_SCATTER,
        ["ui_scale"] = GameSettings.UI_SCALE,
      };
    }

    [Command("bench_screen", "Set the window's size in pixels. Args: width, height. It takes a few frames.")]
    static object SetScreen(Args a) {
      Screen.SetResolution(a.Int("width", 1600), a.Int("height", 900), FullScreenMode.Windowed);
      return true;
    }

    [Command("bench_anisotropic", "Filtering of textures seen at a slant. Args: mode (ForceEnable, as KSP sets it; Enable: as each texture asks; Disable). Not kept.")]
    static object Anisotropic(Args a) {
      QualitySettings.anisotropicFiltering = (AnisotropicFiltering)Enum.Parse(typeof(AnisotropicFiltering), a.RequireStr("mode"));
      return QualitySettings.anisotropicFiltering.ToString();
    }

    [Command("bench_ui", "Show or hide KSP's flight UI, as F2 does. Args: on.")]
    static object Ui(Args a) {
      if (a.Bool("on", true)) GameEvents.onShowUI.Fire(); else GameEvents.onHideUI.Fire();
      return true;
    }

    [Command("bench_frames", "Every frame's time. Args: on (default true). on=true starts a record afresh; on=false ends it and gives, a number a frame: frame_ms (from one Update to the next), main_cpu_ms (what the main thread ran, macOS only), process_cpu_ms (all threads), scripts_and_draw_ms (Update to the end of drawing on the main thread), gpu_ms (Unity's own timer; empty where it has none), gc (garbage collections).")]
    static object Frames(Args a) {
      if (a.Bool("on", true)) { FrameRecorder.Begin(); return true; }
      return FrameRecorder.End();
    }

    [Command("bench_sun", "Move the clock forward to when the Sun stands so high over a place, in its morning. Args: body, latitude, longitude, elevation (degrees), set (default true; false only gives how many seconds that is away). Put the vessel at the place some frames after.")]
    static object Sun(Args a) {
      CelestialBody body = Body(a);
      const double rad = Math.PI / 180.0;
      Vector3d sun = FlightGlobals.Bodies[0].position;
      double lat = a.RequireNum("latitude") * rad, declination = body.GetLatitude(sun) * rad;
      double cos = (Math.Sin(a.Num("elevation", 35) * rad) - Math.Sin(lat) * Math.Sin(declination)) / (Math.Cos(lat) * Math.Cos(declination));
      double hour = Math.Acos(Math.Max(-1.0, Math.Min(1.0, cos))) / rad;
      // The Sun goes west round the body once a solar day.
      double turn = body.GetLongitude(sun) - (a.RequireNum("longitude") + hour);
      turn -= 360.0 * Math.Floor(turn / 360.0);
      double wait = turn / 360.0 * body.solarDayLength;
      if (a.Bool("set", true)) Planetarium.SetUniversalTime(Planetarium.GetUniversalTime() + wait);
      return wait;
    }

    [Command("bench_place", "Put the active vessel (stock's own, not Nova's) at a place, falling gently. Args: body, latitude, longitude, height (m above the ground or sea, default 5).")]
    static object Place(Args a) {
      Flying();
      FlightGlobals.fetch.SetVesselPosition(FlightGlobals.Bodies.IndexOf(Body(a)), a.RequireNum("latitude"), a.RequireNum("longitude"), a.Num("height", 5), 0.0, 90.0, true, true);
      ForgetTheWay();
      return true;
    }

    [Command("bench_orbit", "Put the active vessel (stock's own) into a circular equatorial orbit. Args: body, altitude (m), longitude (where over the ground).")]
    static object Orbit(Args a) {
      Flying();
      CelestialBody body = Body(a);
      double anomaly = (a.Num("longitude", 0) + body.rotationAngle) * Math.PI / 180.0;
      FlightGlobals.fetch.SetShipOrbit(FlightGlobals.Bodies.IndexOf(body), 0.0, body.Radius + a.RequireNum("altitude"), 0.0, 0.0, anomaly, 0.0, 0.0);
      ForgetTheWay();
      return true;
    }

    // As stock's cheat menu does after such a jump. The ground's shader adds
    // up every shift of the origin in single precision: with a planet's
    // distance in it the textures are drawn in smears, and in less time.
    static void ForgetTheWay() => FloatingOrigin.ResetTerrainShaderOffset();

    [Command("bench_angle", "How far a body has turned, degrees: a longitude and this make an angle in its orbits' plane. Args: body.")]
    static object Angle(Args a) => Body(a).rotationAngle;

    [Command("bench_camera", "Hold the flight camera over a place of the body the vessel is at. Args: latitude, longitude, above (m, over ground or sea), heading, pitch, field (degrees); target (default true: stock's ground is built finest round the camera; false where a mod draws it); along, fall (m/s, by the wall clock: ahead over the ground at the same height above it, and down to `least` m above it); on=false gives it back. The vessel must be near.")]
    static object HoldCamera(Args a) {
      Flying();
      if (!a.Bool("on", true)) { BenchCamera.GiveBack(); return true; }
      BenchCamera.Hold(a.RequireNum("latitude"), a.RequireNum("longitude"), a.RequireNum("above"), a.Num("heading", 270), a.Num("pitch", -10), a.Num("field", 60), a.Bool("target", true), a.Num("along", 0), a.Num("fall", 0), a.Num("least", 2));
      return true;
    }

    [Command("bench_view", "What stands before the camera: the body, the Sun's elevation, how far the camera is from the vessel, and stock's terrain quads (drawn, triangles, all).")]
    static object View(Args a) {
      Flying();
      Vessel v = FlightGlobals.ActiveVessel;
      CelestialBody body = FlightGlobals.currentMainBody;
      Vector3d camera = FlightCamera.fetch.transform.position;
      var result = new Dictionary<string, object> {
        ["body"] = body.bodyName,
        ["sun_elevation"] = 90.0 - Vector3d.Angle(FlightGlobals.Bodies[0].position - camera, camera - body.position),
        ["camera_latitude"] = body.GetLatitude(camera),
        ["camera_longitude"] = body.GetLongitude(camera),
        ["camera_altitude"] = body.GetAltitude(camera),
        ["vessel_away_m"] = (v.GetWorldPos3D() - camera).magnitude,
        ["vessel_height_m"] = v.heightFromTerrain,
        ["paused"] = FlightDriver.Pause,
        ["cameras"] = Camera.allCamerasCount,
        ["loading_mask"] = Loading(),
      };
      PQS pqs = body.pqsController;
      if (pqs != null) {
        int all = 0, drawn = 0;
        long triangles = 0;
        foreach (PQ q in pqs.GetComponentsInChildren<PQ>(true)) {
          all++;
          if (q.meshRenderer == null || !q.meshRenderer.enabled || !q.gameObject.activeInHierarchy || !q.meshRenderer.isVisible) continue;
          drawn++;
          if (q.mesh != null) triangles += q.mesh.GetIndexCount(0) / 3;
        }
        result["stock_quads"] = all;
        result["stock_quads_drawn"] = drawn;
        result["stock_triangles_drawn"] = triangles;
      }
      return result;
    }

    [Command("bench_scene", "What a frame draws, to compare two that ought to take as long: cameras, lights, shadow settings, reflection probes, bodies whose terrain is alive, and the renderers seen, by layer and by material's shader.")]
    static object Scene(Args a) {
      var cameras = new List<object>();
      foreach (Camera c in Camera.allCameras)
        cameras.Add(c.name + " mask " + c.cullingMask.ToString("x") + " near " + c.nearClipPlane + " far " + c.farClipPlane + " path " + c.actualRenderingPath + " hdr " + c.allowHDR + " msaa " + c.allowMSAA + " depth " + c.depthTextureMode + (c.targetTexture != null ? " to " + c.targetTexture.width : ""));
      var lights = new List<object>();
      foreach (Light l in UnityEngine.Object.FindObjectsOfType<Light>())
        if (l.enabled && l.gameObject.activeInHierarchy) lights.Add(l.name + " " + l.type + " " + l.intensity + " shadows " + l.shadows + " " + l.shadowStrength + " resolution " + l.shadowResolution + " mask " + l.cullingMask.ToString("x"));
      var probes = new List<object>();
      foreach (ReflectionProbe p in UnityEngine.Object.FindObjectsOfType<ReflectionProbe>())
        probes.Add(p.name + " enabled " + p.enabled + " " + p.refreshMode + " " + p.timeSlicingMode + " resolution " + p.resolution + " mask " + p.cullingMask.ToString("x"));
      var alive = new List<object>();
      foreach (PQS p in UnityEngine.Object.FindObjectsOfType<PQS>())
        if (p.isAlive) alive.Add(p.name + " active " + p.isActive + " quads " + p.quadCount + " to " + p.maxLevel + " target " + (p.target != null ? p.target.name : null) + " material " + (p.surfaceMaterial != null ? p.surfaceMaterial.shader.name : null));
      var seen = new SortedDictionary<string, int>();
      foreach (Renderer r in UnityEngine.Object.FindObjectsOfType<Renderer>()) {
        if (!r.isVisible || !r.enabled) continue;
        string key = LayerMask.LayerToName(r.gameObject.layer) + " / " + (r.sharedMaterial != null ? r.sharedMaterial.shader.name : "none") + " / casts " + r.shadowCastingMode;
        seen.TryGetValue(key, out int n);
        seen[key] = n + 1;
      }
      var renderers = new SortedDictionary<string, object>();
      foreach (var kv in seen) renderers[kv.Key] = kv.Value;
      return new Dictionary<string, object> {
        ["cameras"] = cameras, ["lights"] = lights, ["probes"] = probes, ["terrain"] = alive, ["renderers"] = renderers,
        ["shadow_distance"] = QualitySettings.shadowDistance, ["shadow_cascades"] = QualitySettings.shadowCascades,
        ["shadow_projection"] = QualitySettings.shadowProjection.ToString(), ["shadow_resolution"] = QualitySettings.shadowResolution.ToString(),
        ["anti_aliasing"] = QualitySettings.antiAliasing, ["lod_bias"] = QualitySettings.lodBias,
      };
    }

    [Command("bench_picture", "Write what KSP draws to a PNG. Args: file (absolute). Done when the file is there.")]
    static object Picture(Args a) {
      string file = a.RequireStr("file");
      Directory.CreateDirectory(Path.GetDirectoryName(file));
      if (File.Exists(file)) File.Delete(file);
      new GameObject("Bench picture").AddComponent<BenchPicture>().File = file;
      return file;
    }

    // Stock's loading screen, which stays over a flight whose vessels are all
    // packed (as Nova's are) for 400 frames, and shows the UI as it goes.
    static bool Loading() {
      foreach (LoadingBufferMask m in UnityEngine.Object.FindObjectsOfType<LoadingBufferMask>())
        if (m.camera != null && m.camera.enabled) return true;
      return false;
    }

    static void Flying() {
      if (!HighLogic.LoadedSceneIsFlight || FlightGlobals.ActiveVessel == null) throw new CommandException("no vessel in flight");
    }
    static CelestialBody Body(Args a) {
      string name = a.Str("body", "Kerbin");
      return FlightGlobals.Bodies.Find(b => b.bodyName == name) ?? throw new CommandException("no body named " + name);
    }
  }

  // First in every frame, so that a frame is all from one Update to the next.
  [DefaultExecutionOrder(-32000)]
  sealed class FrameRecorder : MonoBehaviour {
    static FrameRecorder instance;
    readonly List<object> frame = new List<object>(), main = new List<object>(), process = new List<object>(), draw = new List<object>(), gpu = new List<object>(), garbage = new List<object>();
    readonly FrameTiming[] timing = new FrameTiming[1];
    long last;
    ulong lastMain, lastProcess;
    int lastGarbage;
    bool started, clocks = true;

    public static void Begin() {
      if (instance != null) DestroyImmediate(instance.gameObject);
      // Held for the length of a record, whatever a scene has set meanwhile.
      QualitySettings.vSyncCount = 0;
      Application.targetFrameRate = -1;
      instance = new GameObject("Bench frames").AddComponent<FrameRecorder>();
    }

    public static object End() {
      if (instance == null) throw new CommandException("no record of frames was begun");
      FrameRecorder r = instance;
      instance = null;
      Destroy(r.gameObject);
      return new Dictionary<string, object> {
        ["frame_ms"] = r.frame, ["main_cpu_ms"] = r.main, ["process_cpu_ms"] = r.process,
        ["scripts_and_draw_ms"] = r.draw, ["gpu_ms"] = r.gpu, ["gc"] = r.garbage,
        ["vsync"] = QualitySettings.vSyncCount, ["target_fps"] = Application.targetFrameRate, ["focused"] = Application.isFocused,
        ["screen"] = Screen.width + "x" + Screen.height,
      };
    }

    void Start() => StartCoroutine(Drawn());

    void Update() {
      long now = Stopwatch.GetTimestamp();
      ulong nowMain = 0, nowProcess = 0;
      if (clocks) {
        try {
          nowMain = clock_gettime_nsec_np(ThreadCpuTime);
          nowProcess = clock_gettime_nsec_np(ProcessCpuTime);
        } catch (Exception) { clocks = false; }
      }
      int collected = GC.CollectionCount(0);
      if (started) {
        frame.Add((now - last) * 1000.0 / Stopwatch.Frequency);
        if (clocks) { main.Add((nowMain - lastMain) / 1e6); process.Add((nowProcess - lastProcess) / 1e6); }
        garbage.Add(collected - lastGarbage);
      }
      started = true;
      last = now; lastMain = nowMain; lastProcess = nowProcess; lastGarbage = collected;
      FrameTimingManager.CaptureFrameTimings();
      if (FrameTimingManager.GetLatestTimings(1, timing) > 0 && timing[0].gpuFrameTime > 0.0) gpu.Add(timing[0].gpuFrameTime);
    }

    System.Collections.IEnumerator Drawn() {
      var end = new WaitForEndOfFrame();
      while (true) {
        yield return end;
        if (started) draw.Add((Stopwatch.GetTimestamp() - last) * 1000.0 / Stopwatch.Frequency);
      }
    }

    // time.h of macOS: CLOCK_THREAD_CPUTIME_ID, CLOCK_PROCESS_CPUTIME_ID.
    const int ThreadCpuTime = 16, ProcessCpuTime = 12;
    [DllImport("/usr/lib/libSystem.dylib")]
    static extern ulong clock_gettime_nsec_np(int clock);
  }

  // After stock's camera, and after everything that moves the world.
  [DefaultExecutionOrder(9999)]
  sealed class BenchCamera : MonoBehaviour {
    static BenchCamera held;
    double latitude, longitude, above, heading, pitch, along, fall, least;
    float field;

    public static void Hold(double latitude, double longitude, double above, double heading, double pitch, double field, bool target, double along, double fall, double least) {
      if (held == null) held = new GameObject("Bench camera").AddComponent<BenchCamera>();
      held.latitude = latitude; held.longitude = longitude; held.above = above;
      held.heading = heading; held.pitch = pitch; held.field = (float)field;
      held.along = along; held.fall = fall; held.least = least;
      FlightCamera.fetch.DeactivateUpdate();
      PQS pqs = FlightGlobals.currentMainBody.pqsController;
      if (target && pqs != null) pqs.SetTarget(FlightCamera.fetch.transform);
    }
    public static void GiveBack() {
      if (held == null) return;
      Destroy(held.gameObject);
      held = null;
      FlightCamera.fetch.ActivateUpdate();
    }

    void LateUpdate() {
      if (!HighLogic.LoadedSceneIsFlight || FlightCamera.fetch == null) return;
      CelestialBody body = FlightGlobals.currentMainBody;
      const double rad = Math.PI / 180.0;
      double seconds = Time.unscaledDeltaTime;
      if (fall != 0) above = Math.Max(least, above - fall * seconds);
      if (along != 0) {
        double way = along * seconds / body.Radius / rad;
        latitude += way * Math.Cos(heading * rad);
        longitude += way * Math.Sin(heading * rad) / Math.Cos(latitude * rad);
      }
      Vector3d up = body.GetRelSurfaceNVector(latitude, longitude);
      double ground = body.pqsController != null ? body.pqsController.GetSurfaceHeight(up) : body.Radius;
      if (body.ocean) ground = Math.Max(ground, body.Radius);
      Vector3d north = (Vector3d.up - up * up.y).normalized, east = new Vector3d(-Math.Sin(longitude * rad), 0.0, Math.Cos(longitude * rad));
      Vector3d ahead = (north * Math.Cos(heading * rad) + east * Math.Sin(heading * rad)) * Math.Cos(pitch * rad) + up * Math.Sin(pitch * rad);
      Quaternion turned = body.bodyTransform.rotation;
      Vector3d at = body.BodyFrame.LocalToWorld((up * (ground + above)).xzy).xzy + body.position;
      FlightCamera.fetch.transform.SetPositionAndRotation(at, Quaternion.LookRotation(turned * (Vector3)ahead, turned * (Vector3)up));
      foreach (Camera c in FlightCamera.fetch.cameras) {
        c.transform.localPosition = Vector3.zero;
        c.transform.localRotation = Quaternion.identity;
        c.fieldOfView = field;
      }
    }
  }

  sealed class BenchPicture : MonoBehaviour {
    public string File;

    System.Collections.IEnumerator Start() {
      yield return new WaitForEndOfFrame();
      var t = new Texture2D(Screen.width, Screen.height, TextureFormat.RGB24, false);
      t.ReadPixels(new Rect(0, 0, Screen.width, Screen.height), 0, 0);
      // Renamed into place, so that a file seen is a whole one.
      System.IO.File.WriteAllBytes(File + ".part", t.EncodeToPNG());
      System.IO.File.Move(File + ".part", File);
      Destroy(t);
      Destroy(gameObject);
    }
  }
}
