using System;
using System.IO;
using UnityEngine;

namespace Nova.Client.Planet {

  // TEST HOOKS ONLY (op=planet_look, op=planet_film): holds the flight camera
  // over a place of the ground, Nova's or stock's, for pictures: latitude,
  // longitude, metres above the ground, heading and pitch, degrees; then
  // falling (to 2 m) and going along its heading at so many m/s.
  //
  // The vessel has to be near the place, or there are holes in the picture
  // (HeldRange): a place too far from it is refused, unless `far`, for what
  // is neither looked at nor measured; and going there is logged.
  [DefaultExecutionOrder(9999)]
  sealed class HeldCamera : MonoBehaviour {
    static HeldCamera held;
    internal static bool On => held != null;
    double latitude, longitude, above, heading, pitch, fall, along, field;
    // Metres above the radius rather than the ground.
    bool level;
    // Under the ground too: in a cave.
    bool free;
    bool told;
    double height = double.NaN;
    // Filming: a frame shown is this much of the camera's time, s.
    string film;
    int shot, shots;
    double step;

    public static object Look(double latitude, double longitude, double above, double heading, double pitch, double fall, double along, double field, bool level, bool free, bool on, bool far) {
      if (on && !far) {
        CelestialBody of = FlightGlobals.currentMainBody;
        Vector3d there = of.GetWorldSurfacePosition(latitude, longitude, above + (level ? 0.0 : Math.Max(0.0, of.pqsController.GetSurfaceHeight(of.GetRelSurfaceNVector(latitude, longitude)) - of.Radius)));
        double away = there.magnitude;
        if (HeldRange.TooFar(away, above)) throw new ArgumentException("the vessel is " + (away / 1000.0).ToString("F0") + " km from there: the picture would have holes (HeldRange). Put a vessel beside it, or say far=true");
      }
      if (on && held == null) held = new GameObject("Nova held camera").AddComponent<HeldCamera>();
      if (!on) {
        if (held != null) Destroy(held.gameObject);
        held = null;
        FlightCamera.fetch.ActivateUpdate();
        return true;
      }
      held.latitude = latitude; held.longitude = longitude; held.above = above; held.heading = heading; held.pitch = pitch;
      held.fall = fall; held.along = along; held.field = field; held.level = level; held.free = free; held.told = far;
      held.height = double.NaN;
      held.film = null;
      FlightCamera.fetch.DeactivateUpdate();
      // Stock's ground is fine round this, else round the vessel.
      PQS pqs = FlightGlobals.currentMainBody.pqsController;
      if (NovaTerrain.Of(pqs) == null) pqs.SetTarget(FlightCamera.fetch.transform);
      return true;
    }

    // From the held place on, every frame written to `directory`.
    public static object Film(string directory, int shots, double step) {
      if (held == null) throw new InvalidOperationException("no camera is held");
      Directory.CreateDirectory(directory);
      held.film = directory; held.shot = 0; held.shots = shots; held.step = step;
      return true;
    }
    public static object Filmed() => held == null || held.film == null ? -1 : held.shot;

    void LateUpdate() {
      CelestialBody body = FlightGlobals.currentMainBody;
      // Between two flights there is neither.
      if (!HighLogic.LoadedSceneIsFlight || FlightCamera.fetch == null || body == null) return;
      const double rad = Math.PI / 180.0;
      double dt = film == null ? Time.unscaledDeltaTime : shot > 0 ? step : 0.0;
      above = free ? above - fall * dt : Math.Max(Math.Min(above, 2.0), above - fall * dt);
      latitude += along * dt * Math.Cos(heading * rad) / body.Radius / rad;
      longitude += along * dt * Math.Sin(heading * rad) / body.Radius / rad / Math.Cos(latitude * rad);
      Vector3d up = body.GetRelSurfaceNVector(latitude, longitude);
      double ground = body.pqsController.GetSurfaceHeight(up);
      if (body.ocean) ground = Math.Max(ground, body.Radius);
      // Flying along, it keeps its height and rises only over what is in the
      // way.
      if (double.IsNaN(height) || fall != 0.0) height = level ? body.Radius + above : ground + above;
      if (!free) height = Math.Max(height, ground + Math.Min(above, 2.0));
      Vector3d north = (Vector3d.up - up * up.y).normalized, east = new Vector3d(-Math.Sin(longitude * rad), 0.0, Math.Cos(longitude * rad));
      Vector3d ahead = (north * Math.Cos(heading * rad) + east * Math.Sin(heading * rad)) * Math.Cos(pitch * rad) + up * Math.Sin(pitch * rad);
      if (!told && HeldRange.TooFar(FlightCamera.fetch.transform.position.magnitude, height - ground)) {
        told = true;
        Log.Error("held camera: now " + (FlightCamera.fetch.transform.position.magnitude / 1000f).ToString("F0") + " km from the vessel: what it sees has holes from here on (HeldRange)");
      }
      Quaternion turned = body.bodyTransform.rotation;
      Vector3d at = body.BodyFrame.LocalToWorld((up * height).xzy).xzy + body.position;
      FlightCamera.fetch.transform.SetPositionAndRotation(at, Quaternion.LookRotation(turned * (Vector3)ahead, turned * (Vector3)up));
      foreach (Camera c in FlightCamera.fetch.cameras) { c.transform.localPosition = Vector3.zero; c.transform.localRotation = Quaternion.identity; c.fieldOfView = (float)field; }
      if (film != null && shot <= shots) StartCoroutine(Shoot(shot++));
    }

    System.Collections.IEnumerator Shoot(int n) {
      yield return new WaitForEndOfFrame();
      // The first is of the view before the film.
      if (n == 0) yield break;
      var t = new Texture2D(Screen.width, Screen.height, TextureFormat.RGB24, false);
      t.ReadPixels(new Rect(0, 0, Screen.width, Screen.height), 0, 0);
      File.WriteAllBytes(Path.Combine(film, n.ToString("D4") + ".jpg"), t.EncodeToJPG(90));
      Destroy(t);
    }
  }

  // TEST HOOKS ONLY (op=frame_times): how long frames take, on any ground,
  // with KSP's own limits on the frame rate off while it runs. The first
  // call starts it, each later one answers and starts again.
  sealed class FrameTimes : MonoBehaviour {
    static FrameTimes instance;
    readonly System.Collections.Generic.List<float> frames = new System.Collections.Generic.List<float>();
    int sync, limit;

    public static object Read(bool on) {
      object answer = null;
      if (instance != null && instance.frames.Count > 0) {
        System.Collections.Generic.List<float> f = instance.frames;
        f.Sort();
        answer = new System.Collections.Generic.Dictionary<string, object> {
          ["frames"] = f.Count, ["median_ms"] = f[f.Count / 2] * 1000.0, ["ms_95"] = f[f.Count * 95 / 100] * 1000.0, ["worst_ms"] = f[f.Count - 1] * 1000.0,
          ["device"] = SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName, ["screen"] = Screen.width + " x " + Screen.height,
          ["nova_terrain"] = NovaTerrain.On,
        };
        f.Clear();
      }
      if (!on && instance != null) { Destroy(instance.gameObject); instance = null; }
      if (on && instance == null) instance = new GameObject("Nova frame times").AddComponent<FrameTimes>();
      return answer;
    }

    void Awake() {
      sync = QualitySettings.vSyncCount;
      limit = Application.targetFrameRate;
      QualitySettings.vSyncCount = 0;
      Application.targetFrameRate = -1;
    }
    void OnDestroy() {
      QualitySettings.vSyncCount = sync;
      Application.targetFrameRate = limit;
    }
    void Update() => frames.Add(Time.unscaledDeltaTime);
  }
}
