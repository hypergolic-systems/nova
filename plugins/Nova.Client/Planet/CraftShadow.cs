using System.Collections.Generic;
using Nova.Client.Viewer;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // The Sun's shadow of craft on Nova's ground. Unity makes one shadow for the
  // whole screen: it draws the depth of all the ground again, and works out
  // the shadow of every pixel, for a shadow a few metres across. In its place
  // each craft near has a map of its own, fitted to it, drawn from the Sun by
  // a camera of ours. The ground looks only at those (NovaTerrain.cginc), and
  // so do the craft, whose shadow Unity still collects on the screen, by a
  // shader of ours (ScreenShadow.shader); Unity's own map of the Sun must be
  // there for that, but nothing is taken from it, and it is made tiny.
  //
  // A map stands still about its craft, wherever the camera is, so the edges
  // of a shadow do not crawl.
  //
  // Only craft are drawn into the maps. Where something else near throws a
  // shadow, buildings or the walls of a cave, Unity's shadow is used for all,
  // as in stock; and where there are many craft, for which it costs no more
  // than for one. Between the two one fades into the other.
  //
  // After PlanetView (10000), whose patches it looks through.
  [DefaultExecutionOrder(10001)]
  sealed class CraftShadow : MonoBehaviour {
    // KSP's layers: 15 local scenery, the ground among it.
    const int Scenery = 15;
    // How often what casts is measured, and what stands about is looked for, s.
    const float MeasureEvery = 0.25f, LookEvery = 1f;
    // The parts of a craft are looked through again at least this often, s.
    const float RenderersEvery = 5f;
    // Something this many times its own size away throws no shadow here
    // unless the Sun is within a degree of the horizon.
    const float Reach = 60f;
    // A craft this many times its size away is a pixel or two, and gets no map.
    const float Seen = 500f;
    // Unity's shadow stays this long after there were too many craft for maps
    // of their own, s: pieces of one come and go.
    const float CrowdedFor = 3f;
    // A graphics card's driver makes a shader ready when it first draws with
    // it, which took half a second at the first change-over on a body. So each
    // way is drawn when a flight is entered, behind KSP's loading screen: both,
    // the maps alone, and Unity's alone when the maps are gone.
    static readonly float[] First = { 0.5f, 0.5f, 0.5f, 0f, 0f, 0f, 1f, 1f, 1f };
    // From the maps to Unity's shadow and back, s.
    const float Fade = 0.4f;

    static Shader caster, screen;
    static CraftShadow instance;
    // Test hook: never.
    static bool off;

    sealed class Craft {
      public Vessel Vessel;
      public readonly List<Renderer> Renderers = new List<Renderer>();
      public int Parts = -1;
      public float Looked, Measured = float.MinValue;
      // The middle of its map, on the craft, and the map's half width, m.
      public Vector3 Middle;
      public double Width, Reach;
      public bool Here;
      // Its place among those near when they were last looked at.
      public int Order = int.MaxValue;
    }
    readonly Dictionary<Vessel, Craft> craft = new Dictionary<Vessel, Craft>();
    readonly List<Vessel> gone = new List<Vessel>();
    readonly List<Craft> near = new List<Craft>();
    readonly List<ShadowFit.Map> each = new List<ShadowFit.Map>();
    readonly List<Renderer> found = new List<Renderer>();
    readonly Plane[] planes = new Plane[6];
    readonly ShadowFit.Side[] sides = new ShadowFit.Side[6];
    readonly bool[] seen = new bool[ShadowMaps.Most];
    Camera[] cameras = new Camera[16];
    readonly Collider[] about = new Collider[256];
    ShadowMaps maps;
    // How much of Unity's shadow there is, 0 to 1: at 0 there are the maps
    // alone, at 1 there are none. Between, both: as Unity's has the craft's in
    // it too, that is as dark throughout, and all others fade.
    float share = 1f;
    bool on => share < 1f;
    // Nothing was drawn before this that could fade.
    bool fresh = true;
    // Frames drawn of this flight as `First` has them.
    // KSP's cameras do not draw in each that passes behind the screen.
    int begun;
    bool drawn;
    bool among, broken;
    string why = "";
    float looked = float.MinValue, crowded = float.MinValue;
    Light sun;
    readonly SunShadow unitys = new SunShadow();

    // The two shaders, from the ground's bundle.
    public static string Problem(AssetBundle bundle) {
      caster = bundle.LoadAsset<Shader>("CraftShadow");
      screen = bundle.LoadAsset<Shader>("ScreenShadow");
      return caster != null && screen != null ? null : "not whole";
    }

    public static void Install(GameObject on) {
      if (!NovaTerrain.On || instance != null || caster == null) return;
      if (!caster.isSupported || !screen.isSupported || !SystemInfo.SupportsRenderTextureFormat(RenderTextureFormat.Shadowmap)) {
        Log.Info("terrain: craft have Unity's shadow: this graphics card cannot draw them maps of their own");
        return;
      }
      ShadowMaps.Empty();
      instance = on.AddComponent<CraftShadow>();
    }

    void OnEnable() { Camera.onPreCull += BeforeCulling; Camera.onPreRender += BeforeDrawing; Camera.onPostRender += AfterDrawing; }
    void OnDisable() { Camera.onPreCull -= BeforeCulling; Camera.onPreRender -= BeforeDrawing; Camera.onPostRender -= AfterDrawing; Turn(1f); }

    void LateUpdate() {
      unitys.Back();
      try {
        if (!broken) Decide();
      } catch (System.Exception e) {
        // Half of each shadow is worse than Unity's.
        broken = true;
        why = "it went wrong";
        Log.Error("terrain: craft have Unity's shadow from now on: " + e);
        Turn(1f);
      }
      PlanetView view = PlanetView.Instance;
      if (view != null) foreach (Patch p in view.Shown) PatchPool.Receive(p, share > 0f);
    }

    void Decide() {
      if (!HighLogic.LoadedSceneIsFlight) begun = 0;
      bool was = drawn;
      drawn = false;
      PlanetView view = PlanetView.Instance;
      if (HighLogic.LoadedSceneIsFlight && MapView.MapIsEnabled && on) { maps.Rest(); return; }
      why = Never(view);
      if (why != null) {
        fresh = true;
        Turn(1f);
        return;
      }
      why = Why(view);
      if (why == null || on || begun < First.Length) {
        if (maps == null) maps = new ShadowMaps(transform, caster);
        // In a break-up every piece is new: not measured each frame for nothing.
        float now = Time.realtimeSinceStartup;
        if ((on || now - crowded > MeasureEvery) && !Fit()) crowded = now;
        if (why == null && now - crowded < CrowdedFor) why = "there are too many craft";
      }
      float to = why == null ? 0f : 1f;
      bool first = begun < First.Length && near.Count > 0 && sun.intensity > 0f;
      // A frame that took long is not half of the fade.
      if (first && was) begun++;
      Turn(first && begun < First.Length ? First[begun] : fresh ? to : Mathf.MoveTowards(share, to, Mathf.Min(Time.unscaledDeltaTime, 0.05f) / Fade));
      fresh = first;
      if (on) { Look(); maps.Make(FlightCamera.fetch.mainCamera.cullingMask & ~(1 << Scenery), seen); }
    }

    // Why there is nothing here to choose between, or null.
    string Never(PlanetView view) {
      if (!HighLogic.LoadedSceneIsFlight || FlightCamera.fetch == null || view == null || view.Shown.Count == 0) {
        looked = crowded = float.MinValue;
        craft.Clear();
        return "no ground is drawn in flight";
      }
      sun = Sun.Instance != null ? Sun.Instance.sunLight : null;
      return sun == null || !sun.isActiveAndEnabled || sun.shadows == LightShadows.None || QualitySettings.shadows == ShadowQuality.Disable ? "the Sun throws no shadows" : null;
    }

    // Why the shadow is Unity's, or null.
    string Why(PlanetView view) {
      if (off) return "switched off";
      Vector3 eye = FlightCamera.fetch.mainCamera.transform.position;
      float far = QualitySettings.shadowDistance;
      float cave = far * (on ? 1f : 1.1f);
      foreach (Patch p in view.Shown) if (p.Cave && p.Renderer.bounds.SqrDistance(eye) < cave * cave) return "a cave is near";
      if (Time.realtimeSinceStartup - looked > LookEvery) {
        looked = Time.realtimeSinceStartup;
        among = Among(eye, far);
      }
      return among ? "something stands near" : null;
    }

    // Whether something that is no craft may throw a shadow here: buildings,
    // found by their colliders. Nova's ground has none.
    bool Among(Vector3 eye, float far) {
      int n = Physics.OverlapSphereNonAlloc(eye, far * (among ? 1.1f : 1f), about, 1 << Scenery, QueryTriggerInteraction.Ignore);
      if (n == about.Length) return true;
      for (int i = 0; i < n; i++) {
        Bounds b = about[i].bounds;
        about[i] = null;
        // What there is to see goes a little farther than it went away.
        float reach = Reach * b.extents.magnitude * (among ? 1.1f : 1f);
        if (b.SqrDistance(eye) < reach * reach) return true;
      }
      return false;
    }

    // Which of the maps can be seen by any camera. All that moves cameras,
    // craft and the Sun has done so.
    void Look() {
      bool all = Others();
      for (int i = 0; i < seen.Length; i++) seen[i] = all;
      if (all || sun.intensity <= 0f) return;
      Vec3 along = V(sun.transform.forward);
      foreach (Camera c in FlightCamera.fetch.cameras) {
        if (c == null || !c.isActiveAndEnabled) continue;
        GeometryUtility.CalculateFrustumPlanes(c, planes);
        for (int i = 0; i < sides.Length; i++) sides[i] = new ShadowFit.Side(V(planes[i].normal), planes[i].distance);
        for (int i = 0; i < maps.Maps.Count; i++) seen[i] = seen[i] || ShadowFit.Seen(maps.Maps[i], along, V(c.transform.position), QualitySettings.shadowDistance, sides);
      }
    }
    // Whether a camera that is not KSP's for the flight draws the ground: a
    // mod's. One that its mod draws by hand is not found.
    bool Others() {
      if (cameras.Length < Camera.allCamerasCount) cameras = new Camera[2 * Camera.allCamerasCount];
      int n = Camera.GetAllCameras(cameras);
      bool any = false;
      for (int i = 0; i < n; i++) {
        any = any || (cameras[i].cullingMask & 1 << Scenery) != 0 && !Flights(cameras[i]);
        cameras[i] = null;
      }
      return any;
    }

    void Turn(float to) {
      bool were = on, cast = share > 0f;
      share = to;
      // The ground without a shadow pass is not in the depth Unity collects by.
      if (cast != share > 0f) GroundMaterial.Cast(share > 0f);
      if (on == were) return;
      if (on) unitys.Take(screen);
      else {
        unitys.Give();
        maps?.Stop();
      }
    }

    // The maps this frame's craft need; false if they need more than there are.
    bool Fit() {
      foreach (Craft c in craft.Values) c.Here = false;
      near.Clear();
      Vessel flown = FlightGlobals.ActiveVessel;
      if (flown != null) Add(flown);
      foreach (Vessel v in FlightGlobals.VesselsLoaded) if (v != flown) Add(v);
      gone.Clear();
      foreach (var c in craft) if (!c.Value.Here) gone.Add(c.Key);
      foreach (Vessel v in gone) craft.Remove(v);
      // Those that had maps keep them when there are too many. The flown one is
      // first of those that are new.
      for (int i = 1; i < near.Count; i++) {
        Craft c = near[i];
        int j = i;
        for (; j > 0 && near[j - 1].Order > c.Order; j--) near[j] = near[j - 1];
        near[j] = c;
      }
      each.Clear();
      for (int i = 0; i < near.Count; i++) {
        near[i].Order = i;
        each.Add(new ShadowFit.Map(V(Frame(near[i]).TransformPoint(near[i].Middle)), near[i].Width, near[i].Reach));
      }
      return ShadowFit.Maps(each, ShadowMaps.Most, maps.Maps);
    }

    void Add(Vessel v) {
      if (v == null || v.rootPart == null || v.parts == null) return;
      if (!craft.TryGetValue(v, out Craft c)) craft[v] = c = new Craft { Vessel = v };
      c.Here = true;
      float now = Time.realtimeSinceStartup;
      if (c.Parts != v.parts.Count || now - c.Looked > RenderersEvery) {
        c.Parts = v.parts.Count;
        c.Looked = now;
        c.Measured = float.MinValue;
        c.Renderers.Clear();
        foreach (Part p in v.parts) {
          if (p == null) continue;
          // The hidden too: a canopy is shown long after it is looked for.
          p.GetComponentsInChildren(true, found);
          foreach (Renderer r in found) if (r.shadowCastingMode != ShadowCastingMode.Off && r.gameObject.layer != Scenery && (r is MeshRenderer || r is SkinnedMeshRenderer) && ShadowMaps.Draws(r.sharedMaterial)) c.Renderers.Add(r);
        }
        found.Clear();
      }
      if (now - c.Measured > MeasureEvery) {
        c.Measured = now;
        Measure(c);
      }
      if (c.Width <= 0) return;
      Vector3 at = Frame(c).TransformPoint(c.Middle);
      if (v == FlightGlobals.ActiveVessel || (at - FlightCamera.fetch.mainCamera.transform.position).magnitude < Seen * c.Reach) near.Add(c);
      else c.Order = int.MaxValue;
    }

    static Transform Frame(Craft c) => c.Vessel.rootPart.transform;

    static void Measure(Craft c) {
      var all = new Bounds();
      bool any = false;
      foreach (Renderer r in c.Renderers) {
        if (r == null || !r.enabled || !r.gameObject.activeInHierarchy) continue;
        if (any) all.Encapsulate(r.bounds); else { all = r.bounds; any = true; }
      }
      if (!any) { c.Width = 0; return; }
      Vector3 held = Frame(c).TransformPoint(c.Middle);
      c.Reach = Reaches(c, held);
      // Its middle stays where it is on the craft as long as its map does.
      if (c.Width > 0 && ShadowFit.Width(c.Reach, c.Width) == c.Width) return;
      c.Middle = Frame(c).InverseTransformPoint(all.center);
      c.Reach = Reaches(c, all.center);
      c.Width = ShadowFit.Width(c.Reach, 0);
    }

    static double Reaches(Craft c, Vector3 from) {
      float reach = 0f;
      foreach (Renderer r in c.Renderers) {
        if (r == null || !r.enabled || !r.gameObject.activeInHierarchy) continue;
        Bounds b = r.bounds;
        reach = Mathf.Max(reach, (b.center - from).magnitude + b.extents.magnitude);
      }
      return reach;
    }

    static Vec3 V(Vector3 v) => new Vec3(v.x, v.y, v.z);

    // The last moment before a frame is drawn: the Sun and all craft are where
    // they will be drawn.
    void BeforeCulling(Camera c) {
      if (!on || sun == null || maps == null) return;
      unitys.Back();
      if (Flights(c)) unitys.Flight(sun, share, c.nearClipPlane <= 100f && Sees(c));
      if (!maps.Has(c)) return;
      CelestialBody body = FlightGlobals.currentMainBody;
      if (c == maps.First) maps.Aim(sun, body != null ? body.bodyTransform.up : Vector3.up, sun.shadows == LightShadows.Soft && QualitySettings.shadows == ShadowQuality.All, QualitySettings.shadowDistance);
      unitys.Map(sun);
    }

    // Unity collects a whole screen's shadow for the craft alone: the ground
    // has the maps. So the Sun throws none for a camera that sees no craft,
    // nor for the one KSP has for what is beyond 400 m, where craft are a few
    // pixels large.
    bool Sees(Camera c) {
      GeometryUtility.CalculateFrustumPlanes(c, planes);
      foreach (ShadowFit.Map m in maps.Maps)
        if (GeometryUtility.TestPlanesAABB(planes, new Bounds(new Vector3((float)m.At.X, (float)m.At.Y, (float)m.At.Z), 2f * (float)m.Width * Vector3.one))) return true;
      return false;
    }
    // Whether it is one of KSP's own for the flight.
    static bool Flights(Camera c) {
      if (FlightCamera.fetch != null) foreach (Camera f in FlightCamera.fetch.cameras) if (f == c) return true;
      return false;
    }
    void AfterDrawing(Camera c) {
      unitys.Back();
      drawn = drawn || HighLogic.LoadedSceneIsFlight && Flights(c);
    }

    // The flight's own cameras take the Sun's shadow from the maps; any other,
    // the inside of a craft among them, has Unity's.
    void BeforeDrawing(Camera c) {
      if (on && sun != null) SunShadow.Collect(sun, Flights(c), share);
    }

    // TEST HOOK ONLY (op=craft_shadow): what it does, and switched off for the
    // comparison.
    internal static object Hook(bool? wanted) {
      if (instance == null) return null;
      if (wanted != null) off = !wanted.Value;
      var widths = new List<object>();
      if (instance.on) foreach (ShadowFit.Map m in instance.maps.Maps) widths.Add(System.Math.Round(m.Width, 2) + " wide, reach " + System.Math.Round(m.Reach, 2));
      return new Dictionary<string, object> { ["on"] = instance.on, ["share"] = instance.share, ["begun"] = instance.begun, ["why_not"] = instance.why, ["maps"] = widths, ["seen"] = instance.seen.Clone(), ["others"] = instance.Others(), ["craft"] = instance.craft.Count, ["unitys"] = Settings() };
    }

    // What of Unity's is changed while the maps are on, as it now is.
    static string Settings() {
      Light l = Sun.Instance != null ? Sun.Instance.sunLight : null;
      Shader s = GraphicsSettings.GetCustomShader(BuiltinShaderType.ScreenSpaceShadows);
      return GraphicsSettings.GetShaderMode(BuiltinShaderType.ScreenSpaceShadows) + ", " + (s != null ? s.name : "none") + ", " + GroundMaterial.Lod
        + (l != null ? ", " + l.shadows + ", " + l.shadowStrength + ", " + l.shadowCustomResolution : "");
    }
  }
}
