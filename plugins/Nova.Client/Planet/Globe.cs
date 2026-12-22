using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // The planets as seen from far off: on a body whose ground is Nova's, the
  // globe KSP draws in scaled space (the tracking station, the map, high
  // orbit) wears maps and a mesh baked from that ground (nova_terrain::bake,
  // nova_terrain_ffi's nt_globe) instead of stock's.
  //
  // Only the mesh and what is painted on it change. The object, its shader
  // (the rim of the air, the sea's glint by the colour map's alpha), its
  // collider and its atmosphere stay stock's.
  //
  // A bake takes seconds, so it is made on a thread of its own and kept in
  // the data directory, by the recipe that made it. Until it is ready a
  // coarse one is shown, and stock's globe for the moment before that.
  sealed unsafe class Globes : MonoBehaviour {
    // nova_terrain_ffi::NtGlobe.
    [StructLayout(LayoutKind.Sequential)]
    struct View {
      public IntPtr Colour, Normal;
      public Vertex* Vertices;
      public ushort* Indices;
      public ulong MapBytes;
      public uint Width, VertexCount, IndexCount, Kept;
      public float Ms;
    }
    // nova_terrain_ffi::GlobeVertex.
    [StructLayout(LayoutKind.Sequential)]
    struct Vertex {
      public Vector3 Position, Normal;
      public Vector4 Tangent;
      public Vector2 Uv;
    }
    [DllImport("NovaTerrain")] static extern View* nt_globe(byte[] planet, uint width, uint threads, byte[] keep);
    [DllImport("NovaTerrain")] static extern void nt_globe_free(View* globe);

    // Pixels round a globe: as many as stock's maps have.
    const uint Coarse = 1024;
    static uint Fine(CelestialBody body) => body.Radius > 500000.0 ? 8192u : 4096u;

    sealed class Globe {
      public NovaTerrain.Ground Ground;
      public string Name;
      public uint Width;
      public Renderer Renderer;
      public MeshFilter Filter;
      public Texture2D Colour, Normal;
      public Mesh Mesh;
      // What stock had there, for the test hook's comparison and on quitting.
      public Mesh StockMesh;
      public Texture StockColour, StockNormal;
      public Color StockTint;
      public PQSMod_CelestialBodyTransform Fades;
      public string Made = "";
    }

    static Globes instance;
    static string keep;
    readonly Dictionary<CelestialBody, Globe> globes = new Dictionary<CelestialBody, Globe>();
    // Made by the thread, taken by Update.
    readonly Queue<KeyValuePair<Globe, IntPtr>> ready = new Queue<KeyValuePair<Globe, IntPtr>>();
    volatile bool quitting;
    bool started, shown = true;

    public static void Install(GameObject on, string dataDirectory) {
      if (!NovaTerrain.On || instance != null) return;
      keep = Path.Combine(dataDirectory, "globes");
      instance = on.AddComponent<Globes>();
    }

    // How much of Nova's ground is to be drawn over the globe, 1 to 0, seen
    // from where the camera is: it fades out between the altitudes stock's
    // ground does on that body.
    public static float GroundOpacity(CelestialBody body) {
      if (instance == null || body == null || ScaledCamera.Instance == null || !instance.globes.TryGetValue(body, out Globe g) || g.Fades == null) return 1f;
      double altitude = (ScaledCamera.Instance.transform.position - body.scaledBody.transform.position).magnitude * (double)ScaledSpace.ScaleFactor - body.Radius;
      PQSMod_CelestialBodyTransform.AltitudeFade f = g.Fades.planetFade;
      return 1f - Mathf.Clamp01((float)((altitude - f.fadeStart) / Math.Max(1f, f.fadeEnd - f.fadeStart)));
    }

    // After stock's ScaledSpaceFader has set a globe's own opacity. Stock's
    // comes in while its ground is still whole and is partly clear where the
    // ground begins to fade, so that black shows through both. Ours is whole
    // wherever the ground is not.
    public static void Fade(ScaledSpaceFader fader) {
      if (fader.r == null || instance == null || !instance.globes.ContainsKey(fader.celestialBody)) return;
      if (FlightGlobals.currentMainBody != fader.celestialBody || MapView.MapIsEnabled) return;
      bool behind = PlanetView.Covers(fader.celestialBody) && GroundOpacity(fader.celestialBody) >= 1f;
      fader.r.enabled = !behind;
      if (!behind) fader.r.material.SetFloat(fader.floatName, 1f);
    }

    void Update() {
      if (!started) {
        if (NovaTerrain.Grounds.Count == 0) return;
        started = true;
        Begin();
      }
      // One a frame: the copies into textures are most of a frame's time.
      KeyValuePair<Globe, IntPtr> next;
      lock (ready) {
        if (ready.Count == 0) return;
        next = ready.Dequeue();
      }
      var view = (View*)next.Value;
      try {
        Take(next.Key, *view);
      } finally {
        nt_globe_free(view);
      }
    }

    void Begin() {
      foreach (NovaTerrain.Ground ground in NovaTerrain.Grounds.Values) {
        GameObject scaled = ground.Body.scaledBody;
        Renderer r = scaled != null ? scaled.GetComponent<Renderer>() : null;
        MeshFilter f = scaled != null ? scaled.GetComponent<MeshFilter>() : null;
        if (r == null || f == null || !r.sharedMaterial.HasProperty("_MainTex") || !r.sharedMaterial.HasProperty("_BumpMap")) {
          Log.Error("globes: " + ground.Body.bodyName + " has no globe in scaled space that can wear Nova's");
          continue;
        }
        // `material`, the renderer's own copy: ScaledSpaceFader uses it too.
        Material m = r.material;
        globes[ground.Body] = new Globe {
          Ground = ground, Name = ground.Body.bodyName, Width = Fine(ground.Body), Renderer = r, Filter = f, StockMesh = f.sharedMesh,
          StockColour = m.GetTexture("_MainTex"), StockNormal = m.GetTexture("_BumpMap"), StockTint = m.HasProperty("_Color") ? m.GetColor("_Color") : Color.white,
          Fades = ground.Body.pqsController.GetComponentInChildren<PQSMod_CelestialBodyTransform>(true),
        };
      }
      var work = new List<Globe>(globes.Values);
      new Thread(() => Bake(work)) { IsBackground = true, Name = "Nova globes", Priority = System.Threading.ThreadPriority.BelowNormal }.Start();
    }

    void Bake(List<Globe> work) {
      try {
        // A file may be there and be another recipe's: stock's globe is then
        // shown until the fine bake is done.
        foreach (Globe g in work) if (!File.Exists(Path.Combine(keep, g.Name + "-" + g.Width + ".globe"))) Make(g, Coarse, null);
        foreach (Globe g in work) Make(g, g.Width, keep);
      } catch (Exception e) {
        Log.Error("globes: " + e);
      }
    }

    void Make(Globe g, uint width, string at) {
      if (quitting) return;
      View* view = nt_globe(Text(g.Name), width, 0, at == null ? null : Text(at));
      if (view == null) { Log.Error("globes: " + g.Name + "'s could not be made"); return; }
      lock (ready) ready.Enqueue(new KeyValuePair<Globe, IntPtr>(g, (IntPtr)view));
    }
    static byte[] Text(string s) => Encoding.UTF8.GetBytes(s + "\0");

    void Take(Globe g, View v) {
      var clock = Stopwatch.StartNew();
      Texture2D colour = Map(g.Name + " colour", TextureFormat.BC7, v.Colour, v), normal = Map(g.Name + " normal", TextureFormat.DXT5, v.Normal, v);
      double maps = clock.Elapsed.TotalMilliseconds;
      var mesh = new Mesh { name = "Nova's " + g.Name };
      int n = (int)v.VertexCount;
      Vector3[] at = new Vector3[n], up = new Vector3[n];
      var tangent = new Vector4[n];
      var uv = new Vector2[n];
      for (int i = 0; i < n; i++) { at[i] = v.Vertices[i].Position; up[i] = v.Vertices[i].Normal; tangent[i] = v.Vertices[i].Tangent; uv[i] = StockUv(v.Vertices[i].Uv); }
      var indices = new int[v.IndexCount];
      for (int i = 0; i < indices.Length; i++) indices[i] = v.Indices[i];
      mesh.indexFormat = IndexFormat.UInt16;
      mesh.vertices = at; mesh.normals = up; mesh.tangents = tangent; mesh.uv = uv;
      mesh.triangles = indices;
      mesh.RecalculateBounds();
      Texture2D oldColour = g.Colour, oldNormal = g.Normal;
      Mesh oldMesh = g.Mesh;
      g.Colour = colour; g.Normal = normal; g.Mesh = mesh;
      if (shown) Dress(g);
      if (oldColour != null) { Destroy(oldColour); Destroy(oldNormal); Destroy(oldMesh); }
      g.Made = v.Width + " pixels, " + (v.Kept != 0 ? "read" : "made") + " in " + (v.Ms / 1e3).ToString("F2") + " s, " + (2 * v.MapBytes / 1e6).ToString("F0") + " MB, taken in " + clock.Elapsed.TotalMilliseconds.ToString("F0") + " ms (maps " + maps.ToString("F0") + ")";
      Log.Info("globes: " + g.Name + ", " + g.Made);
    }

    // Stock's own mapping of a globe (0.25 less a turn's share of the
    // longitude, so that it runs west), which the resource overlay's map is
    // made for. Nova's maps run east from 180 degrees west: the material's
    // scale and offset turn the one into the other (Dress).
    static Vector2 StockUv(Vector2 east) => new Vector2(0.75f - east.x, east.y);

    static Texture2D Map(string name, TextureFormat format, IntPtr data, View v) {
      var t = new Texture2D((int)v.Width, (int)v.Width / 2, format, true, true) { name = "Nova's " + name, wrapModeU = TextureWrapMode.Repeat, wrapModeV = TextureWrapMode.Clamp, filterMode = FilterMode.Trilinear, anisoLevel = 9 };
      t.LoadRawTextureData(data, (int)v.MapBytes);
      t.Apply(false, true);
      return t;
    }

    static void Dress(Globe g) {
      if (g.Mesh == null) return;
      Material m = g.Renderer.material;
      g.Filter.sharedMesh = g.Mesh;
      m.SetTexture("_MainTex", g.Colour);
      m.SetTexture("_BumpMap", g.Normal);
      foreach (string map in new[] { "_MainTex", "_BumpMap" }) {
        m.SetTextureScale(map, new Vector2(-1f, 1f));
        m.SetTextureOffset(map, new Vector2(0.75f, 0f));
      }
      // Stock dims the Mun's map with it.
      if (m.HasProperty("_Color")) m.SetColor("_Color", Color.white);
    }

    static void Undress(Globe g) {
      Material m = g.Renderer.material;
      g.Filter.sharedMesh = g.StockMesh;
      m.SetTexture("_MainTex", g.StockColour);
      m.SetTexture("_BumpMap", g.StockNormal);
      foreach (string map in new[] { "_MainTex", "_BumpMap" }) {
        m.SetTextureScale(map, Vector2.one);
        m.SetTextureOffset(map, Vector2.zero);
      }
      if (m.HasProperty("_Color")) m.SetColor("_Color", g.StockTint);
    }

    void OnApplicationQuit() => quitting = true;

    // TEST HOOK ONLY (op=globes): Nova's globes or stock's shown, and how
    // each of Nova's was made.
    internal static object Hook(bool? on) {
      if (instance == null) return null;
      if (on != null) {
        instance.shown = on.Value;
        foreach (Globe g in instance.globes.Values) if (on.Value) Dress(g); else Undress(g);
      }
      var answer = new Dictionary<string, object> { ["shown"] = instance.shown };
      foreach (Globe g in instance.globes.Values) answer[g.Name] = g.Made;
      return answer;
    }
  }
}
