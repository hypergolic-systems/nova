using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // The lava over one patch of ground: an object of its own under the
  // patch's, with those of its triangles that have lava or are lit by it.
  sealed class Molten {
    public GameObject Object;
    public MeshFilter Filter;
    public MeshRenderer Renderer;
    public Lava.Body Of;
    // The patch's centre above the sea's level, and from the lake's middle to
    // the east and north, m.
    public float Above, East, North;
    // From its centre to its farthest corner, m.
    public float Reach;
  }

  // Lava, where nova-terrain has it on a planet whose ground is Nova's: on
  // the patches near the eye, as a ribbon from farther off to orbit and in
  // the map, its steam where it meets the sea, and its light. It is only
  // drawn: the server's ground there is solid, at the lava's level.
  //
  // Where an edit has moved the ground there is no lava: the library says so,
  // in a patch's figures and in the nodes (Renew).
  static unsafe class Lava {
    // Beside Nova.Client.dll, from tools/terrain-shaders/build.sh.
    const string File = "nova-lava";
    // Coarser patches are only drawn where the ribbon is (LavaLook.cginc,
    // NEAR_TO, m).
    const uint LeastLevel = 9;
    const double NearTo = 2300.0;
    // Farther than this it is drawn in scaled space, m: KSP's cameras for the
    // rest end at 750 km.
    const double ScaledFrom = 500000.0;
    // Farther than this its steam is not drawn, nor its lamps lit, m.
    const double SteamTo = 45000.0;
    // KSP's layers of what stands about: parts, kerbals on EVA, loose things
    // and wheels. Not the globes in scaled space, nor cockpits.
    const int Craft = 1 << 0 | 1 << 1 | 1 << 17 | 1 << 19 | 1 << 26 | 1 << 27;
    // Of the lamps, m.
    const float LakeLights = 1700f, FlowLights = 130f;

    public sealed class Body {
      public NovaTerrain.Ground Ground;
      public Material Bed, Ribbon, Steam;
      // Of a patch (LavaMeshes.Parts); and with the ribbon's.
      public Material[] OnGround, Skinned;
      public LavaRibbon Shape;
      public Vector3 East, North;
      public GameObject Far, Plumes;
      public MeshRenderer FarRenderer, PlumesRenderer;
      public Light Lake, Flow;
      public float NearEnds = -1f;
      // How much of the lake the edits left, 0 to 1.
      public float Left = 1f;
      // The library once gave no lake for a change to the ground.
      public bool Kept;
      public bool Scaled;
      // Where the lava nearest to the craft was last looked for, about the
      // lake's middle; and that lava.
      public Vector3 LitFrom = Vector3.positiveInfinity;
      public LavaRibbon.Point LitBy;
    }

    static Shader onGround, ribbon, steam;
    static Texture[] skin;
    static readonly List<Body> bodies = new List<Body>();
    static readonly Stack<Molten> spare = new Stack<Molten>();
    static readonly List<Patch> shown = new List<Patch>();
    static readonly SeaClock clock = new SeaClock();
    static MaterialPropertyBlock block;
    static readonly LavaMeshes.OnGround[] points = new LavaMeshes.OnGround[ushort.MaxValue];
    static readonly ushort[] triangles = new ushort[3 * ushort.MaxValue], placed = new ushort[ushort.MaxValue];
    // TEST HOOKS ONLY: the lava's time held, or NaN; and what it all cost.
    static double held = double.NaN, ms, worstMs, fillMs, worstFillMs;
    static int frames, fills;

    static readonly int MorphId = Shader.PropertyToID("_Morph"), UpId = Shader.PropertyToID("_Up"), AboveId = Shader.PropertyToID("_Above"), FromLakeId = Shader.PropertyToID("_FromLake"),
      ClockId = Shader.PropertyToID("_Clock"), SteamId = Shader.PropertyToID("_Steam"), NearEndsId = Shader.PropertyToID("_NearEnds"), AloneId = Shader.PropertyToID("_Alone"), SlantId = Shader.PropertyToID("_Slant"), LeftId = Shader.PropertyToID("_Left");

    [DllImport("NovaTerrain")] [return: MarshalAs(UnmanagedType.I1)] static extern bool nt_mesh_lava(IntPtr h, ulong mesh, out LavaView lava);
    [DllImport("NovaTerrain")] static extern uint nt_lava_nodes(IntPtr h, NtLavaNode* nodes, uint capacity);
    [DllImport("NovaTerrain")] [return: MarshalAs(UnmanagedType.I1)] static extern bool nt_lava_lake(IntPtr h, Vector3d* middle, Vector3d* east, Vector3d* north, double halfM, uint side, float* off);

    // Loads its shaders; why it cannot be drawn, or null.
    public static string Problem() {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return null;
      string path = Path.Combine(Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location), File);
      if (!System.IO.File.Exists(path)) return "Nova's lava (" + File + ", beside Nova.Client.dll in GameData/Nova) is missing.";
      AssetBundle bundle = AssetBundle.LoadFromFile(path);
      if (bundle == null) return "Nova's lava (" + File + ") cannot be loaded: it is damaged, or not for this version of Unity.";
      onGround = bundle.LoadAsset<Shader>("Lava");
      ribbon = bundle.LoadAsset<Shader>("LavaRibbon");
      steam = bundle.LoadAsset<Shader>("LavaSteam");
      skin = new Texture[] { bundle.LoadAsset<Texture2D>("Crust"), bundle.LoadAsset<Texture2D>("Relief") };
      bundle.Unload(false);
      if (onGround == null || ribbon == null || steam == null) return "Nova's lava (" + File + ") is not whole.";
      // First: a shader of another platform has fewer passes, too.
      foreach (Shader s in new[] { onGround, ribbon, steam }) {
        if (!s.isSupported) return "Nova's lava (" + File + ") cannot be used here: it is for another platform, or the graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ") cannot run it.";
      }
      // The newest of what is in it, and of what is set here.
      if (skin[0] == null || skin[1] == null || !new Material(onGround).HasProperty(SlantId) || !new Material(ribbon).HasProperty(LeftId) || new Material(ribbon).passCount < 2) return "Nova's lava (" + File + ") is older than Nova.Client.dll beside it.";
      return null;
    }

    // A body whose ground is drawn with `bed`.
    public static void Add(NovaTerrain.Ground ground, Material bed) {
      if (onGround == null || nt_lava_nodes(ground.Handle, null, 0) == 0) return;
      var b = new Body { Ground = ground, Bed = bed, OnGround = new[] { new Material(onGround), new Material(onGround) }, Ribbon = new Material(ribbon), Steam = new Material(steam) };
      LavaMeshes.Parts(b.OnGround[0], b.OnGround[1]);
      b.Skinned = new[] { b.OnGround[0], b.OnGround[1], b.Ribbon };
      Renew(b);
      if (b.Shape == null) { Log.Error("lava: the library says of no node on " + ground.Body.bodyName + " that it is the lake's: there is no lava"); return; }
      foreach (Material m in new[] { b.OnGround[0], b.OnGround[1], b.Ribbon, b.Steam }) {
        m.name = "Nova lava of " + ground.Body.bodyName;
        LavaMeshes.Wear(m, skin);
        m.SetVector("_East", b.East);
        m.SetVector("_North", b.North);
        m.SetFloat("_PlanetRadius", (float)ground.Info.Radius);
        foreach (string name in new[] { "_HazeDensity", "_HazeScaleHeight" }) m.SetFloat(name, bed.GetFloat(name));
        m.SetColor("_HazeColour", bed.GetColor("_HazeColour"));
      }
      // The trade wind, from the east.
      b.Steam.SetVector("_Wind", (b.East * -0.9f + b.North * 0.4f).normalized);
      b.Lake = Lamp("Nova lava, the lake's light", LakeLights, Craft | 1 << 15);
      // The ground has the flow's light already (Lava.shader).
      b.Flow = Lamp("Nova lava, the flow's light", FlowLights, Craft);
      LavaMeshes.Warm(b.OnGround[0], b.OnGround[1], b.Ribbon, b.Steam);
      bodies.Add(b);
      Log.Info("lava: " + ground.Body.bodyName + " has " + b.Shape.Mouths.Count + " places where it meets the sea");
    }

    static Vector3 Up(Body b) => new Vector3((float)b.Shape.Up.X, (float)b.Shape.Up.Y, (float)b.Shape.Up.Z);

    static Light Lamp(string name, float range, int layers) {
      var l = new GameObject(name).AddComponent<Light>();
      UnityEngine.Object.DontDestroyOnLoad(l.gameObject);
      l.type = LightType.Point;
      // Worked out with the Sun's, not in a pass of its own.
      l.renderMode = LightRenderMode.ForceVertex;
      l.shadows = LightShadows.None;
      l.color = new Color(1f, 0.30f, 0.07f);
      l.range = range;
      l.cullingMask = layers;
      l.enabled = false;
      return l;
    }

    // The streams from afar and their steam, from the library's nodes: once,
    // and again when the ground's edits are others (GroundChanges.Renews).
    public static void Renew(NovaTerrain.Ground ground) { foreach (Body b in bodies) if (b.Ground == ground) Renew(b); }
    static void Renew(Body b) {
      var nodes = new NtLavaNode[nt_lava_nodes(b.Ground.Handle, null, 0)];
      fixed (NtLavaNode* n = nodes) nt_lava_nodes(b.Ground.Handle, n, (uint)nodes.Length);
      LavaRibbon shape = LavaRibbon.Of(nodes, b.Ground.Info.Radius);
      if (shape == null) {
        // Better the lava as it was than none to draw about.
        if (b.Shape != null && !b.Kept) Log.Error("lava: the library no longer says where the lake on " + b.Ground.Body.bodyName + " is: from afar the lava stays as it was before the last change to the ground");
        b.Kept = true;
        return;
      }
      b.Shape = shape;
      b.LitFrom = Vector3.positiveInfinity;
      Vector3 up = Up(b);
      LavaMeshes.Level(up, out b.East, out b.North);
      Cut(b);
      var up4 = new Vector4(up.x, up.y, up.z, (float)b.Shape.Middle.Length);
      foreach (Material m in b.Skinned) m.SetFloat("_LakeM", b.Shape.LakeM);
      b.Ribbon.SetVector(UpId, up4);
      b.Steam.SetVector(UpId, up4);
      Far(ref b.Far, ref b.FarRenderer, LavaMeshes.Ribbon(b.Shape), b.Ribbon);
      Far(ref b.Plumes, ref b.PlumesRenderer, LavaMeshes.Steam(b.Shape), b.Steam);
    }
    // The lake as the edits left it, for afar; the patches have their own.
    static void Cut(Body b) {
      Vector3d middle = Library(new Vector3d(b.Shape.Up.X, b.Shape.Up.Y, b.Shape.Up.Z)), east = Library(b.East), north = Library(b.North);
      var off = new float[LavaRibbon.CutSide * LavaRibbon.CutSide];
      bool cut;
      fixed (float* o = off) cut = nt_lava_lake(b.Ground.Handle, &middle, &east, &north, LavaRibbon.CutOver * b.Shape.LakeM, LavaRibbon.CutSide, o);
      LavaMeshes.Cut(b.Ribbon, cut ? off : null);
      b.Left = b.Ribbon.GetFloat(LeftId);
    }
    // The PQS's axes to the library's: +Z north.
    static Vector3d Library(Vector3d v) => new Vector3d(v.x, v.z, v.y);

    static void Far(ref GameObject o, ref MeshRenderer r, Mesh mesh, Material material) {
      if (o == null) {
        o = new GameObject("Nova lava") { layer = 15 };
        UnityEngine.Object.DontDestroyOnLoad(o);
        o.AddComponent<MeshFilter>();
        r = o.AddComponent<MeshRenderer>();
        Plain(r);
        r.sharedMaterial = material;
      }
      var filter = o.GetComponent<MeshFilter>();
      if (filter.sharedMesh != null) UnityEngine.Object.Destroy(filter.sharedMesh);
      filter.sharedMesh = mesh;
    }
    static void Plain(MeshRenderer r) {
      r.enabled = false;
      r.shadowCastingMode = ShadowCastingMode.Off;
      r.receiveShadows = false;
      r.lightProbeUsage = LightProbeUsage.Off;
      r.reflectionProbeUsage = ReflectionProbeUsage.Off;
    }

    // ---- Each frame, whether ground is drawn or not. `camera`: KSP's, or the
    // nearer of its two; null where there is none.

    public static void Draw(Camera camera) {
      if (bodies.Count == 0) return;
      long start = Stopwatch.GetTimestamp();
      clock.Step(Planetarium.GetUniversalTime(), Time.unscaledDeltaTime);
      CelestialBody at = camera != null && FlightGlobals.fetch != null ? FlightGlobals.currentMainBody : null;
      foreach (Body b in bodies) Draw(b, at == b.Ground.Body ? camera : null);
      double took = (Stopwatch.GetTimestamp() - start) * 1e3 / Stopwatch.Frequency;
      ms += took;
      worstMs = Math.Max(worstMs, took);
      frames++;
    }

    static void Draw(Body b, Camera camera) {
      bool map = MapView.MapIsEnabled;
      if (camera == null || b.Far == null) { Off(b); return; }
      CelestialBody body = b.Ground.Body;
      var middle = new Vector3d(b.Shape.Middle.X, b.Shape.Middle.Y, b.Shape.Middle.Z);
      Vector3d lake = body.BodyFrame.LocalToWorld(middle.xzy).xzy + body.position;
      Vector3d eye = (Vector3d)(map ? ScaledSpace.ScaledToLocalSpace(PlanetariumCamera.Camera.transform.position) : (Vector3d)camera.transform.position);
      double away = (eye - lake).magnitude, high = Math.Max(0.0, (eye - body.position).magnitude - body.Radius), r = body.Radius;
      // Behind the planet, crater wall and all.
      if (away - b.Shape.ReachM > Math.Sqrt(high * (2 * r + high)) + Math.Sqrt(2000.0 * 2 * r)) { Off(b); return; }

      double seconds = double.IsNaN(held) ? clock.Seconds : held;
      Vector4 now = LavaMeshes.Clock(seconds);
      foreach (Material m in b.Skinned) m.SetVector(ClockId, now);

      bool scaled = map || away > ScaledFrom;
      if (scaled != b.Scaled || b.NearEnds < 0f) {
        b.Scaled = scaled;
        b.NearEnds = -1f;
        b.Far.layer = scaled ? 10 : 15;
        b.Far.transform.localScale = Vector3.one * (scaled ? ScaledSpace.InverseScaleFactor : 1f);
        b.Ribbon.SetFloat(AloneId, scaled ? 1f : 0f);
      }
      if (b.NearEnds != camera.farClipPlane) {
        b.NearEnds = camera.farClipPlane;
        foreach (Material m in b.OnGround) m.SetFloat(NearEndsId, b.NearEnds);
        b.Steam.SetFloat(NearEndsId, b.NearEnds);
        b.Ribbon.SetFloat(NearEndsId, scaled ? 0f : b.NearEnds);
      }
      Quaternion turned = body.bodyTransform.rotation;
      b.Far.transform.SetPositionAndRotation(scaled ? (Vector3)ScaledSpace.LocalToScaledSpace(lake) : (Vector3)lake, turned);
      b.FarRenderer.enabled = true;

      bool close = !map && away < SteamTo;
      b.PlumesRenderer.enabled = close && b.Shape.Mouths.Count > 0;
      if (close) {
        b.Steam.SetFloat(SteamId, (float)LavaTime.Steam(seconds));
        b.Plumes.transform.SetPositionAndRotation(lake, turned);
      }
      Lamps(b, close, (Vector3)eye, lake, turned);
      // Where the ribbon is all there is, no patch need be drawn.
      foreach (Patch p in shown) {
        if (p.Molten == null || p.Molten.Of != b) continue;
        bool near = !map && ((Vector3d)p.Transform.position - eye).magnitude - p.Molten.Reach < NearTo;
        if (p.Molten.Renderer.enabled != near) p.Molten.Renderer.enabled = near;
      }
    }

    static void Off(Body b) {
      if (b.FarRenderer == null || !b.FarRenderer.enabled) return;
      b.FarRenderer.enabled = b.PlumesRenderer.enabled = b.Lake.enabled = b.Flow.enabled = false;
      b.LitFrom = Vector3.positiveInfinity;
      foreach (Patch p in shown) if (p.Molten != null && p.Molten.Of == b) p.Molten.Renderer.enabled = false;
    }

    // One over the lake for the crater's walls, one at the flow beside the
    // vessel for the vessel.
    static void Lamps(Body b, bool on, Vector3 eye, Vector3d lake, Quaternion turned) {
      b.Lake.enabled = on;
      Vessel vessel = on && HighLogic.LoadedSceneIsFlight ? FlightGlobals.ActiveVessel : null;
      Vector3 up = turned * Up(b);
      float night = 1f - Mathf.SmoothStep(0f, 1f, (Vector3.Dot(up, ((Vector3)(Planetarium.fetch.Sun.position - lake)).normalized) + 0.12f) / 0.24f);
      if (on) {
        b.Lake.transform.position = (Vector3)lake + up * 60f;
        b.Lake.intensity = Mathf.Lerp(0.5f, 2.4f, night) * b.Left;
      }
      if (vessel == null) { b.Flow.enabled = false; b.LitFrom = Vector3.positiveInfinity; return; }
      // From under the lava nearest to it: a craft on or beside a flow is lit
      // from below and from that side. On it there is lava all round, and
      // what is seen of the craft is what the lava on the eye's side lights.
      Vector3 craft = vessel.transform.position;
      craft += Vector3.ClampMagnitude(Vector3.ProjectOnPlane(eye - craft, up), 8f);
      Vector3 from = Quaternion.Inverse(turned) * (Vector3)((Vector3d)craft - lake);
      if ((from - b.LitFrom).sqrMagnitude > 0.25f) {
        b.LitFrom = from;
        b.Flow.enabled = b.Shape.Nearest(from.x, from.y, from.z, FlowLights, out b.LitBy);
      }
      if (!b.Flow.enabled) return;
      LavaRibbon.Point n = b.LitBy;
      b.Flow.transform.position = (Vector3)lake + turned * new Vector3(n.X, n.Y, n.Z) - up * 4f;
      b.Flow.intensity = Mathf.Lerp(0.5f, 3f, night) * (1f - n.Crust) * Mathf.Clamp01(n.HalfM / 15f);
    }

    // ---- Patches (PatchPool)

    // Gives a patch its lava, if it has any or is lit by it.
    public static void Fill(Patch p, ref Native.MeshView view, Material bed) {
      Body b = null;
      foreach (Body o in bodies) if (o.Bed == bed) b = o;
      if (b == null || view.Key.Level < LeastLevel || !nt_mesh_lava(b.Ground.Handle, view.MeshId, out LavaView lava)) return;
      long start = Stopwatch.GetTimestamp();
      var all = (NtLavaVertex*)lava.Vertices;
      int n = 0, m = 0, count = (int)view.VertexCount;
      Array.Clear(placed, 0, count);
      for (int i = 0; i + 2 < view.IndexCount; i += 3) {
        ushort* t = (ushort*)view.Indices + i;
        if (!Lit(all + t[0]) && !Lit(all + t[1]) && !Lit(all + t[2])) continue;
        // A skirt is there for lava to have no gap; the light on the ground
        // is added, and would be twice there along every patch's side.
        if ((t[0] >= LavaMeshes.Surface || t[1] >= LavaMeshes.Surface || t[2] >= LavaMeshes.Surface) && !IsLava(all + t[0]) && !IsLava(all + t[1]) && !IsLava(all + t[2])) continue;
        for (int k = 0; k < 3; k++) {
          int v = t[k];
          if (placed[v] == 0) {
            Native.Vertex* g = view.Vertices + v;
            NtLavaVertex* l = all + v;
            points[n] = new LavaMeshes.OnGround {
              Position = g->Position, Normal = g->Normal, Morph = g->Morph, Way = new Vector4(l->FlowX, l->FlowY, l->FlowZ, v < LavaMeshes.Surface ? 0f : Vector3.Distance(g->Position, view.Vertices[LavaMeshes.Top(v)].Position)),
              Flow = new Vector4(l->AlongM, l->AcrossM, l->SpeedMS, l->Crust), Edge = Edge(l),
            };
            placed[v] = (ushort)++n;
          }
          triangles[m++] = (ushort)(placed[v] - 1);
        }
      }
      if (m == 0) return;
      Molten w = spare.Count > 0 ? spare.Pop() : New();
      var bounds = new Bounds();
      bounds.SetMinMax(view.BoundsMin, view.BoundsMax);
      w.Of = b;
      w.Reach = bounds.center.magnitude + bounds.extents.magnitude;
      var middle = new Vector3d(b.Shape.Middle.X, b.Shape.Middle.Y, b.Shape.Middle.Z);
      Vector3d from = p.Centre - middle;
      w.Above = (float)(p.Centre.magnitude - b.Ground.Info.Radius);
      w.East = (float)Vector3d.Dot(from, b.East);
      w.North = (float)Vector3d.Dot(from, b.North);
      w.Filter.sharedMesh = LavaMeshes.Ground(points, n, triangles, m, bounds);
      w.Renderer.sharedMaterials = b.OnGround;
      w.Object.transform.SetParent(p.Transform, false);
      w.Object.layer = p.Object.layer;
      p.Molten = w;
      double took = (Stopwatch.GetTimestamp() - start) * 1e3 / Stopwatch.Frequency;
      fillMs += took;
      worstFillMs = Math.Max(worstFillMs, took);
      fills++;
    }
    static Vector4 Edge(NtLavaVertex* l) => new Vector4(l->EdgeM, l->Share, l->ParentsEdgeM, l->ParentsShare);
    static bool IsLava(NtLavaVertex* l) => l->EdgeM > 0f || l->ParentsEdgeM > 0f;
    static bool Lit(NtLavaVertex* l) => LavaMeshes.Drawn(Edge(l));

    static Molten New() {
      var w = new Molten { Object = new GameObject("Nova lava") };
      w.Filter = w.Object.AddComponent<MeshFilter>();
      w.Renderer = w.Object.AddComponent<MeshRenderer>();
      Plain(w.Renderer);
      return w;
    }

    public static void SetMorph(Patch p, float morph) {
      Molten w = p.Molten;
      if (w == null) return;
      if (block == null) block = new MaterialPropertyBlock();
      double r = p.Centre.magnitude;
      block.SetFloat(MorphId, morph);
      block.SetFloat(AboveId, w.Above);
      block.SetVector(FromLakeId, new Vector4(w.East, w.North, 0f, 0f));
      block.SetVector(UpId, new Vector4((float)(p.Centre.x / r), (float)(p.Centre.y / r), (float)(p.Centre.z / r), (float)r));
      w.Renderer.SetPropertyBlock(block);
    }

    // After a patch is shown or hidden. Draw, later in the frame, sees to
    // those too far off.
    public static void Show(Patch p) {
      if (p.Molten == null) return;
      p.Molten.Renderer.enabled = p.Shown && p.Molten.Of.FarRenderer.enabled;
      if (p.Shown) shown.Add(p);
      else shown.Remove(p);
    }

    public static void Free(Patch p) {
      Molten w = p.Molten;
      if (w == null) return;
      p.Molten = null;
      if (w.Object == null) return;
      w.Renderer.enabled = false;
      UnityEngine.Object.Destroy(w.Filter.sharedMesh);
      w.Filter.sharedMesh = null;
      spare.Push(w);
    }

    // ---- TEST HOOK ONLY (op=lava): what is drawn, what it costs; `seconds`
    // holds the lava's time there, NaN lets it go; `slant`: Lava.shader's
    // _Slant; `parts`: which of its drawings there are, of "solid", "rest",
    // "ribbon", "steam", or "all".
    internal static object Hook(double? seconds, double? slant, string parts) {
      if (seconds != null) held = seconds.Value;
      foreach (Body b in bodies) {
        if (slant != null) foreach (Material m in b.Skinned) m.SetFloat(SlantId, (float)slant.Value);
        if (parts == null) continue;
        Func<string, bool> has = name => parts == "all" || Array.IndexOf(parts.Split(','), name) >= 0;
        b.OnGround[0].SetFloat("_Part", has("solid") ? 1f : 3f);
        // Alone it draws what the other does as well, after the ground.
        b.OnGround[1].SetFloat("_Part", !has("rest") ? 3f : has("solid") ? 2f : 0f);
        b.FarRenderer.forceRenderingOff = !has("ribbon");
        b.PlumesRenderer.forceRenderingOff = !has("steam");
      }
      int on = 0;
      foreach (Patch p in shown) if (p.Molten != null && p.Molten.Renderer.enabled) on++;
      var answer = new Dictionary<string, object> {
        ["seconds"] = double.IsNaN(held) ? clock.Seconds : held, ["held"] = !double.IsNaN(held), ["patches"] = on, ["patches_with_lava"] = shown.Count,
        ["ribbon"] = bodies.Count > 0 && bodies[0].FarRenderer.enabled, ["scaled"] = bodies.Count > 0 && bodies[0].Scaled, ["steam"] = bodies.Count > 0 && bodies[0].PlumesRenderer.enabled,
        ["frames"] = frames, ["ms_a_frame"] = ms / Math.Max(1, frames), ["worst_ms"] = worstMs, ["fills"] = fills, ["ms_a_fill"] = fillMs / Math.Max(1, fills), ["worst_fill_ms"] = worstFillMs,
      };
      ms = worstMs = fillMs = worstFillMs = 0.0;
      frames = fills = 0;
      return answer;
    }
  }
}
