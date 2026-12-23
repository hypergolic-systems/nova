using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // The sea over one patch of ground: an object of its own under the
  // patch's, with the patch's mesh.
  sealed class Water {
    public GameObject Object;
    public MeshFilter Filter;
    public MeshRenderer Renderer;
    // All of the patch is so deep that it cannot be seen from above; and so
    // is what it leaves out.
    public bool Hidden, Deep;
    // Its bed cannot be seen well enough for its skirts to show.
    public bool Skirts;
    // The patch's centre above the sea's level, m.
    public float Above;
    public Sea.Body Of;
  }

  // Nova's sea, where the ground is Nova's (Nova/Sea in
  // tools/terrain-shaders, whose interface is the comment there; the waves
  // are SeaWaves.cs). It is only drawn: the server's sea is flat, and
  // vessels meet it at its level.
  //
  // It has no quadtree: each patch of ground with some of it under water is
  // drawn a second time by the sea's shader, which sets its vertices on the
  // sea's level. Stock's sphere of sea stays alive and is not drawn, as
  // stock's land is (StockTerrain.cs).
  //
  // Ground deeper than can be seen is not drawn while the eye is above the
  // water, nor cut finer for its roughness: over deep sea there is one patch
  // where stock had two.
  static class Sea {
    // Beside Nova.Client.dll, from tools/terrain-shaders/build.sh.
    const string File = "nova-sea";
    // Water hides all beneath it at this depth, m (its shader lets a
    // thousandth through at 40).
    const double HidesM = 50.0;
    // Ground this little above the level may be wetted by a wave, m.
    const double WetsM = 0.6;
    // The eye's height above which each tile of waves is not worked out
    // anew: it is too fine to be seen to move.
    static readonly double[] StillFrom = { 25000.0, 7000.0, 900.0 };

    public sealed class Body {
      public NovaTerrain.Ground Ground;
      public Material Ocean, Bed;
      public PQS Stock;
      // The haze over the ground, given back when the eye leaves the water.
      public float Haze, HazeHeight;
      public Color HazeColour, Inside;
      public float Opacity = -1f, NearEnds;
    }

    static Shader sea, waves;
    static readonly List<Body> bodies = new List<Body>();
    static readonly HashSet<PQS> hidden = new HashSet<PQS>();
    static readonly Stack<Water> spare = new Stack<Water>();
    static MaterialPropertyBlock block;
    static RenderTexture[] tiles;
    static RenderTexture lace;
    static Material[] drawing;
    static readonly Vector4[][] state = new Vector4[SeaWaves.Tiles.Length][];
    static readonly SeaClock clock = new SeaClock();
    static bool inside;
    static Body drawn;
    // TEST HOOKS ONLY: the sea's time held, or NaN; and what it all cost.
    static double held = double.NaN;
    static bool unseen, still;
    static double ms, worstMs, fillMs, worstFillMs;
    static int frames, fills;

    static readonly int MorphId = Shader.PropertyToID("_Morph"), UpId = Shader.PropertyToID("_Up"), TexOffsetId = Shader.PropertyToID("_TexOffset"),
      SkirtsId = Shader.PropertyToID("_Skirts"), AboveId = Shader.PropertyToID("_Above"), SurfId = Shader.PropertyToID("_Surf"), OpacityId = Shader.PropertyToID("_Opacity"), NearEndsId = Shader.PropertyToID("_NearEnds"), InsideId = Shader.PropertyToID("_Inside"), SamplesId = Shader.PropertyToID("_Samples"), ReachId = Shader.PropertyToID("_Reach"), CullId = Shader.PropertyToID("_Cull"), SunId = Shader.PropertyToID("_Sun"),
      WaveId = Shader.PropertyToID("_Wave"), HazeId = Shader.PropertyToID("_HazeDensity"), HazeHeightId = Shader.PropertyToID("_HazeScaleHeight"), HazeColourId = Shader.PropertyToID("_HazeColour");

    // Loads its shaders; why it cannot be drawn, or null.
    public static string Problem() {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return null;
      string path = Path.Combine(Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location), File);
      if (!System.IO.File.Exists(path)) return "Nova's sea (" + File + ", beside Nova.Client.dll in GameData/Nova) is missing.";
      AssetBundle bundle = AssetBundle.LoadFromFile(path);
      if (bundle == null) return "Nova's sea (" + File + ") cannot be loaded: it is damaged, or not for this version of Unity.";
      sea = bundle.LoadAsset<Shader>("Sea");
      waves = bundle.LoadAsset<Shader>("SeaWaves");
      bundle.Unload(false);
      if (sea == null || waves == null) return "Nova's sea (" + File + ") is not whole.";
      // The newest of what is set here.
      if (!new Material(sea).HasProperty(ReachId)) return "Nova's sea (" + File + ") is older than Nova.Client.dll beside it.";
      if (!sea.isSupported || !waves.isSupported || !SystemInfo.SupportsRenderTextureFormat(RenderTextureFormat.ARGBHalf))
        return "Nova's sea (" + File + ") cannot be used here: it is for another platform, or the graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ") cannot run it.";
      return null;
    }

    // A body whose ground is drawn with `bed`: if it has a sea, it is Nova's
    // from here on.
    public static void Add(NovaTerrain.Ground ground, Material bed) {
      if (ground.Info.Sea == 0) return;
      CelestialBody body = ground.Body;
      PQS stock = body.ocean && body.pqsController.ChildSpheres != null ? Array.Find(body.pqsController.ChildSpheres, s => s.name == body.name + "Ocean") : null;
      if (stock != null) hidden.Add(stock);
      else Log.Error("sea: stock's sea of " + body.bodyName + " is not found, and is drawn with Nova's");
      if (sea == null) return;
      var b = new Body {
        Ground = ground, Bed = bed, Stock = stock, Ocean = new Material(sea) { name = "Nova sea of " + body.bodyName },
        Haze = bed.GetFloat(HazeId), HazeHeight = bed.GetFloat(HazeHeightId), HazeColour = bed.GetColor(HazeColourId), Inside = body.oceanFogColorStart,
      };
      if (tiles == null) MakeTiles();
      Wear(b.Ocean);
      b.Ocean.SetFloat("_PlanetRadius", (float)ground.Info.Radius);
      b.Ocean.SetFloat(HazeId, b.Haze);
      b.Ocean.SetFloat(HazeHeightId, b.HazeHeight);
      b.Ocean.SetColor(HazeColourId, b.HazeColour);
      b.Ocean.SetColor("_Below", b.Inside);
      bodies.Add(b);
    }

    // Whether a sphere is a sea of stock's that Nova draws instead.
    public static bool Replaces(PQS sphere) => hidden.Count > 0 && hidden.Contains(sphere);
    // Whether a body's sea is Nova's.
    public static bool Replaces(CelestialBody body) => bodies.Exists(b => b.Ground.Body == body && b.Stock != null);

    // ---- The waves' textures

    static void MakeTiles() {
      int n = SeaWaves.Tiles.Length;
      tiles = new RenderTexture[n];
      drawing = new Material[n];
      for (int i = 0; i < n; i++) {
        SeaWaves.Tile t = SeaWaves.Tiles[i];
        tiles[i] = Texture(t.Pixels, RenderTextureFormat.ARGBHalf, "Nova sea, waves " + i);
        // KSP has all textures at nine or more: the shader sees to it (_Slant).
      tiles[i].anisoLevel = 4;
        drawing[i] = new Material(waves) { name = "Nova sea, waves " + i };
        drawing[i].SetFloat("_Count", t.Waves.Length);
        drawing[i].SetFloat("_Size", (float)t.SizeM);
        drawing[i].SetFloat("_Choppy", (float)t.Chop);
        state[i] = new Vector4[SeaWaves.MostWaves];
        for (int k = 0; k < t.Waves.Length; k++) state[i][k] = new Vector4(t.Waves[k].X, t.Waves[k].Y, (float)t.Waves[k].Height, 0f);
      }
      lace = Texture(512, RenderTextureFormat.ARGB32, "Nova sea, foam");
      lace.anisoLevel = 4;
    }

    static RenderTexture Texture(int side, RenderTextureFormat format, string name) =>
      new RenderTexture(side, side, 0, format, RenderTextureReadWrite.Linear) { name = name, useMipMap = true, autoGenerateMips = true, wrapMode = TextureWrapMode.Repeat, filterMode = FilterMode.Trilinear };

    static void Wear(Material m) {
      m.SetTexture("_Swell", tiles[0]);
      m.SetTexture("_Chop", tiles[1]);
      m.SetTexture("_Ripple", tiles[2]);
      m.SetTexture("_Lace", lace);
      var lay = new Vector4[SeaWaves.Tiles.Length];
      var rough = new Vector4(0f, 0f, 0f, SeaWaves.FinerThanAll);
      for (int i = 0; i < lay.Length; i++) {
        SeaWaves.Tile t = SeaWaves.Tiles[i];
        lay[i] = new Vector4(t.AX, t.AY, t.BX, t.BY);
        rough[i] = (float)SeaWaves.MeanSquareSlope(t);
      }
      // Not kept by Unity when a material's shader changes.
      m.SetVectorArray("_Lay", lay);
      m.SetVector("_Rough", rough);
    }

    static void DrawTiles(double seconds, double altitude) {
      RenderTexture before = RenderTexture.active;
      // Lost with the graphics device, or not drawn yet.
      bool fresh = !lace.IsCreated();
      if (fresh) Graphics.Blit(null, lace, drawing[0], 1);
      for (int i = 0; i < tiles.Length; i++) {
        if (altitude > StillFrom[i] && tiles[i].IsCreated()) continue;
        SeaWaves.Wave[] w = SeaWaves.Tiles[i].Waves;
        for (int k = 0; k < w.Length; k++) state[i][k].w = (float)SeaWaves.PhaseAt(w[k], seconds);
        drawing[i].SetVectorArray(WaveId, state[i]);
        Graphics.Blit(null, tiles[i], drawing[i], 0);
      }
      RenderTexture.active = before;
    }

    // ---- Each frame, once the patches to draw are chosen

    // `eye`: about the planet's centre in the PQS's axes, m. `camera`: KSP's,
    // or the nearer of its two.
    public static void Draw(NovaTerrain.Ground ground, Vector3d eye, Camera camera, float opacity, List<Patch> shown) {
      long start = Stopwatch.GetTimestamp();
      Body b = null;
      foreach (Body o in bodies) if (o.Ground == ground) b = o;
      clock.Step(Planetarium.GetUniversalTime(), Time.unscaledDeltaTime);
      if (b == null) return;
      double seconds = double.IsNaN(held) ? clock.Seconds : held, altitude = eye.magnitude - ground.Info.Radius;
      bool under = altitude < -3.0;
      if (!under && altitude < 3.0) under = altitude < SeaWaves.At(eye.x, eye.y, eye.z, ground.Info.Radius - ground.Radius(eye.normalized), seconds);
      if (under != inside || b != drawn) {
        inside = under;
        drawn = b;
        // Stock tints parts and sky by the same altitude (UnderwaterFog).
        b.Ocean.SetFloat(InsideId, under ? 1f : 0f);
        b.Bed.SetFloat(HazeId, under ? 1f / 45f : b.Haze);
        b.Bed.SetFloat(HazeHeightId, under ? 1e7f : b.HazeHeight);
        b.Bed.SetColor(HazeColourId, under ? b.Inside : b.HazeColour);
        foreach (Patch p in shown) Show(p);
      }
      if (b.Opacity != opacity) {
        b.Ocean.SetFloat(OpacityId, b.Opacity = opacity);
        // Fading, before the ground and all it draws first: Sea.shader.
        b.Ocean.renderQueue = opacity < 1f ? (int)RenderQueue.Geometry - 50 : -1;
      }
      if (b.NearEnds != camera.farClipPlane) b.Ocean.SetFloat(NearEndsId, b.NearEnds = camera.farClipPlane);
      b.Ocean.SetFloat(SamplesId, QualitySettings.antiAliasing);
      Vector3 sun = (Planetarium.fetch.Sun.position - camera.transform.position).normalized;
      b.Ocean.SetVector(SunId, new Vector4(sun.x, sun.y, sun.z, 1f));
      // From higher than any wave its underside is only seen beyond the horizon.
      b.Ocean.SetFloat(CullId, (float)(altitude > 10.0 ? CullMode.Back : CullMode.Off));
      double surf = seconds / 7.0;
      b.Ocean.SetFloat(SurfId, (float)(surf - Math.Floor(surf)));
      if (!still) DrawTiles(seconds, altitude);
      double took = (Stopwatch.GetTimestamp() - start) * 1e3 / Stopwatch.Frequency;
      ms += took;
      worstMs = Math.Max(worstMs, took);
      frames++;
    }

    // ---- Patches (PatchPool)

    // What a patch leaves out of the ground, m: nothing that matters where
    // it is out of sight.
    public static double ErrorOf(Patch p, double errorM) => IsDeep(p) ? 0.0 : errorM;

    public static bool IsDeep(Patch p) => p.Water != null && p.Water.Deep;

    // TEST HOOKS ONLY (op=planet_watch): how many of the patches drawn have
    // ground under the level and not their sea over it; -1 if there is no
    // sea at all. `hidden`: those not drawn, being behind nearer ground.
    internal static int Lost(NovaTerrain.Ground ground, PatchTree tree, byte[] hidden) {
      Body b = bodies.Find(o => o.Ground == ground);
      if (b == null || b.Ocean == null || tiles == null || !Array.TrueForAll(tiles, t => t.IsCreated())) return -1;
      int lost = 0, wet = 0;
      for (int i = 0; i < tree.Drawn.Count; i++) {
        if (hidden[i] != 0) continue;
        Patch p = ((PlanetView.Node)tree.Drawn[i]).Patch;
        if (p.Mesh == null) continue;
        Water w = p.Water;
        // By its middle vertex, which its centre is, not by what Fill found.
        if (w == null) { if (p.Centre.magnitude < ground.Info.Radius) lost++; }
        else if (w.Of == b && w.Renderer.enabled && w.Object.activeInHierarchy && w.Object.transform.parent == p.Transform && w.Filter.sharedMesh == p.Mesh && w.Renderer.sharedMaterial == b.Ocean) wet++;
        else lost++;
      }
      return wet == 0 && lost > 0 ? -1 : lost;
    }

    // Gives a patch its sea, if any of it is under water in its own shape or
    // its parent's.
    public static unsafe void Fill(Patch p, ref Native.MeshView view, Material bed) {
      Body b = null;
      foreach (Body o in bodies) if (o.Bed == bed) b = o;
      if (b == null) return;
      long start = Stopwatch.GetTimestamp();
      double radius = b.Ground.Info.Radius, r = p.Centre.magnitude, above = r - radius;
      double x = p.Centre.x / r, y = p.Centre.y / r, z = p.Centre.z / r, lowest = double.MaxValue, highest = double.MinValue;
      int n = Math.Min((int)view.VertexCount, Side * Side);
      // `more`: the square of a vertex's distance from the planet's centre, less
      // the patch's own. It is all of the main thread's work for dry land.
      for (int i = 0; i < n; i++) {
        Native.Vertex* v = view.Vertices + i;
        double vx = v->Position.x, vy = v->Position.y, vz = v->Position.z;
        for (int k = 0; k < 2; k++) {
          double more = 2.0 * r * (vx * x + vy * y + vz * z) + vx * vx + vy * vy + vz * vz;
          if (more < lowest) lowest = more;
          if (more > highest) highest = more;
          vx += v->Morph.x; vy += v->Morph.y; vz += v->Morph.z;
        }
      }
      lowest = above + lowest / (r + Math.Sqrt(r * r + lowest));
      highest = above + highest / (r + Math.Sqrt(r * r + highest));
      // A patch that leaves out more than this may have water in it that no
      // vertex of it has; it is seen when it is split.
      if (lowest <= WetsM) Wet(p, ref view, b, above, radius, lowest, highest);
      double took = (Stopwatch.GetTimestamp() - start) * 1e3 / Stopwatch.Frequency;
      fillMs += took;
      worstFillMs = Math.Max(worstFillMs, took);
      fills++;
    }

    static unsafe void Wet(Patch p, ref Native.MeshView view, Body b, double above, double radius, double lowest, double highest) {
      // Unity culls by the mesh's bounds, and the sea is not where the mesh
      // is. It is smooth: a few places and how much it can bulge between them.
      Vector3 low = Vector3.positiveInfinity, high = Vector3.negativeInfinity;
      for (int j = 0; j < Side; j += 4) for (int i = 0; i < Side; i += 4) {
        Native.Vertex* v = view.Vertices + j * Side + i;
        Vector3d on = p.Centre + (Vector3d)v->Position;
        Vector3 over = on * (radius / on.magnitude) - p.Centre;
        low = Vector3.Min(low, over);
        high = Vector3.Max(high, over);
      }
      double apart = (high - low).magnitude / 8.0;
      Vector3 more = Tall + Vector3.one * (float)(apart * apart / (2.0 * radius));
      Bounds held = p.Mesh.bounds;
      held.Encapsulate(low - more);
      held.Encapsulate(high + more);
      p.Mesh.bounds = held;
      Water w = spare.Count > 0 ? spare.Pop() : New();
      w.Of = b;
      w.Above = (float)above;
      w.Hidden = highest < -HidesM;
      w.Deep = highest + view.ErrorM < -HidesM;
      w.Skirts = highest < -20.0;
      w.Filter.sharedMesh = p.Mesh;
      w.Renderer.sharedMaterial = b.Ocean;
      w.Object.transform.SetParent(p.Transform, false);
      w.Object.layer = p.Object.layer;
      p.Water = w;
    }
    // A patch's own vertices are so many each way; its skirts follow.
    const int Side = 33;
    // Higher than any wave, m.
    internal const float TopM = 2f;
    static readonly Vector3 Tall = new Vector3(TopM, TopM, TopM);

    static Water New() {
      var w = new Water { Object = new GameObject("Nova sea") };
      w.Filter = w.Object.AddComponent<MeshFilter>();
      w.Renderer = w.Object.AddComponent<MeshRenderer>();
      w.Renderer.enabled = false;
      w.Renderer.shadowCastingMode = ShadowCastingMode.Off;
      w.Renderer.receiveShadows = false;
      w.Renderer.lightProbeUsage = LightProbeUsage.Off;
      w.Renderer.reflectionProbeUsage = ReflectionProbeUsage.Off;
      return w;
    }

    public static void SetMorph(Patch p, float morph) {
      Water w = p.Water;
      if (w == null) return;
      if (block == null) block = new MaterialPropertyBlock();
      double r = p.Centre.magnitude;
      block.SetFloat(MorphId, morph);
      block.SetFloat(AboveId, w.Above);
      block.SetFloat(SkirtsId, w.Skirts ? 1f : 0f);
      block.SetVector(UpId, new Vector4((float)(p.Centre.x / r), (float)(p.Centre.y / r), (float)(p.Centre.z / r), (float)r));
      block.SetVector(TexOffsetId, new Vector4(PatchTree.Wrap(p.Centre.x), PatchTree.Wrap(p.Centre.y), PatchTree.Wrap(p.Centre.z), 0f));
      w.Renderer.SetPropertyBlock(block);
    }

    // Whether a patch's ground is left out: its sea hides it.
    public static bool Hides(Patch p) => p.Water != null && p.Water.Hidden && !inside && !(p.Water.Renderer == null);

    // After a patch is shown or hidden.
    public static void Show(Patch p) {
      Water w = p.Water;
      if (w == null) return;
      w.Renderer.enabled = p.Shown && !unseen;
      p.Renderer.enabled = p.Shown && !Hides(p);
    }

    public static void Free(Patch p) {
      Water w = p.Water;
      if (w == null) return;
      p.Water = null;
      if (w.Object == null) return;
      w.Renderer.enabled = false;
      w.Filter.sharedMesh = null;
      spare.Push(w);
    }

    // ---- TEST HOOK ONLY (op=sea): what is drawn, what it costs; `seconds`
    // holds the sea's time there, NaN lets it go. And what is left out, to
    // see what it costs, until it is set back: `drawn` false: all of the sea
    // (the globe shows where the ground is not drawn for it); `tiles` false:
    // the waves' textures, which stand still; `twice` false: the second lay of
    // the coarse waves; `slant` and `reach`: Sea.shader's _Slant and _Reach (0
    // for none).
    internal static object Hook(double? seconds, bool? drawn, bool? tiles, bool? twice, double? slant, double[] reach) {
      if (seconds != null) held = seconds.Value;
      if (drawn != null) {
        unseen = !drawn.Value;
        if (PlanetView.Instance != null) foreach (Patch p in PlanetView.Instance.Shown) Show(p);
      }
      if (tiles != null) still = !tiles.Value;
      foreach (Body o in bodies) {
        if (twice != null) {
          Wear(o.Ocean);
          if (!twice.Value) o.Ocean.SetVectorArray("_Lay", Array.ConvertAll(SeaWaves.Tiles, t => new Vector4(t.AX, t.AY, 0f, 0f)));
        }
        if (slant != null) o.Ocean.SetFloat("_Slant", (float)slant.Value);
        if (reach != null) o.Ocean.SetVector(ReachId, new Vector4((float)reach[0], (float)reach[1], (float)reach[2], (float)reach[3]));
      }
      int wet = 0, deep = 0, bare = 0;
      if (PlanetView.Instance != null) foreach (Patch p in PlanetView.Instance.Shown) {
        if (p.Water == null) continue;
        if (!p.Water.Renderer.enabled) { bare++; continue; }
        wet++;
        if (Hides(p)) deep++;
      }
      var answer = new Dictionary<string, object> {
        ["seconds"] = double.IsNaN(held) ? clock.Seconds : held, ["held"] = !double.IsNaN(held), ["inside"] = inside, ["patches"] = wet, ["deep"] = deep, ["not_drawn"] = bare,
        ["frames"] = frames, ["ms_a_frame"] = ms / Math.Max(1, frames), ["worst_ms"] = worstMs,
        ["fills"] = fills, ["ms_a_fill"] = fillMs / Math.Max(1, fills), ["worst_fill_ms"] = worstFillMs,
      };
      ms = worstMs = fillMs = worstFillMs = 0.0;
      frames = fills = 0;
      return answer;
    }
  }
}
