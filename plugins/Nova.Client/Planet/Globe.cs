using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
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
    [DllImport("NovaTerrain")] static extern View* nt_globe(byte[] planet, uint width, uint threads, uint dxt5, byte[] keep, int* stop);
    [DllImport("NovaTerrain")] [return: MarshalAs(UnmanagedType.U1)] static extern bool nt_globe_kept(byte[] planet, uint width, uint dxt5, byte[] keep);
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
      // What stock had there, for the test hook's comparison.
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
    readonly Queue<Taking> ready = new Queue<Taking>();
    Taking taking;
    // Not 0 once the game quits: a bake then gives up, which the game's end
    // would wait for. In memory of its own, never freed, since the bake reads
    // it from outside Mono.
    int* stop;
    // The colours' format: BC7, or DXT5 on a graphics card without it.
    TextureFormat format;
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
      if (fader.r == null || instance == null) return;
      if (!instance.globes.ContainsKey(fader.celestialBody)) {
        if (PlanetView.Covers(fader.celestialBody)) fader.r.enabled = false;
        return;
      }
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
      if (taking == null) {
        lock (ready) {
          if (ready.Count == 0) return;
          taking = ready.Dequeue();
        }
      }
      bool more = false;
      try {
        more = taking.Step();
      } finally {
        if (!more) {
          nt_globe_free(taking.View);
          taking = null;
        }
      }
    }

    void Begin() {
      if (!SystemInfo.SupportsTextureFormat(TextureFormat.DXT5)) {
        Log.Error("globes: this graphics card has no DXT5 textures; the planets' globes stay stock's");
        return;
      }
      format = SystemInfo.SupportsTextureFormat(TextureFormat.BC7) ? TextureFormat.BC7 : TextureFormat.DXT5;
      if (format != TextureFormat.BC7) Log.Info("globes: this graphics card has no BC7 textures; the globes' colours are in DXT5");
      stop = (int*)Marshal.AllocHGlobal(sizeof(int));
      *stop = 0;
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
        foreach (Globe g in work) if (!nt_globe_kept(Text(g.Name), g.Width, Plain, Text(keep))) Make(g, Coarse, null);
        foreach (Globe g in work) Make(g, g.Width, keep);
      } catch (Exception e) {
        Log.Error("globes: " + e);
      }
    }

    void Make(Globe g, uint width, string at) {
      View* view = nt_globe(Text(g.Name), width, 0, Plain, at == null ? null : Text(at), stop);
      if (Volatile.Read(ref *stop) != 0) return;
      if (view == null) { Log.Error("globes: " + g.Name + "'s could not be made"); return; }
      var made = new Taking(this, g, view);
      lock (ready) ready.Enqueue(made);
    }
    uint Plain => format == TextureFormat.BC7 ? 0u : 1u;
    static byte[] Text(string s) => Encoding.UTF8.GetBytes(s + "\0");

    // A globe made, being given to Unity a piece a frame: whole it is a frame
    // that is seen to stick. The globe shown until the last piece is the one
    // before it.
    sealed class Taking {
      // How much of a map is copied in a frame.
      const long PieceBytes = 8L << 20;

      public readonly View* View;
      readonly Globes owner;
      readonly Globe globe;
      // The mesh as Unity takes it, made on the bake's thread.
      readonly Vector3[] at, up;
      readonly Vector4[] tangent;
      readonly Vector2[] uv;
      readonly int[] indices;
      Texture2D colour, normal;
      Mesh mesh;
      int step, frames;
      long copied;
      double total, worst;
      string worstAt = "";

      public Taking(Globes owner, Globe globe, View* view) {
        this.owner = owner; this.globe = globe; View = view;
        int n = (int)view->VertexCount;
        at = new Vector3[n]; up = new Vector3[n]; tangent = new Vector4[n]; uv = new Vector2[n];
        for (int i = 0; i < n; i++) {
          Vertex v = view->Vertices[i];
          at[i] = v.Position; up[i] = v.Normal; tangent[i] = v.Tangent; uv[i] = StockUv(v.Uv);
        }
        indices = new int[view->IndexCount];
        for (int i = 0; i < indices.Length; i++) indices[i] = view->Indices[i];
      }

      // Whether there is more to do.
      public bool Step() {
        var clock = Stopwatch.StartNew();
        string what = "";
        bool done = true;
        switch (step) {
          case 0: what = "colour, made"; colour = Map(owner.format); break;
          case 1: what = "colour, copied"; done = Copy(View->Colour, colour); break;
          case 2: what = "colour, sent"; colour.Apply(false, true); break;
          case 3: what = "normal, made"; normal = Map(TextureFormat.DXT5); break;
          case 4: what = "normal, copied"; done = Copy(View->Normal, normal); break;
          case 5: what = "normal, sent"; normal.Apply(false, true); break;
          case 6: what = "mesh"; Shape(); break;
          case 7: what = "worn"; Wear(); break;
        }
        if (done) step++;
        double ms = clock.Elapsed.TotalMilliseconds;
        frames++;
        total += ms;
        if (ms > worst) { worst = ms; worstAt = what; }
        if (step < 8) return true;
        globe.Made = View->Width + " pixels, " + (View->Kept != 0 ? "read" : "made") + " in " + (View->Ms / 1e3).ToString("F2") + " s, " + (2 * View->MapBytes / 1e6).ToString("F0") + " MB, taken in " + total.ToString("F0") + " ms over " + frames + " frames, the longest " + worst.ToString("F0") + " ms (" + worstAt + ")";
        Log.Info("globes: " + globe.Name + ", " + globe.Made);
        return false;
      }

      Texture2D Map(TextureFormat format) =>
        new Texture2D((int)View->Width, (int)View->Width / 2, format, true, true) { name = "Nova's " + globe.Name, wrapModeU = TextureWrapMode.Repeat, wrapModeV = TextureWrapMode.Clamp, filterMode = FilterMode.Trilinear, anisoLevel = 9 };

      bool Copy(IntPtr from, Texture2D to) {
        NativeArray<byte> into = to.GetRawTextureData<byte>();
        long all = (long)View->MapBytes, piece = Math.Min(PieceBytes, all - copied);
        if (into.Length != all) throw new InvalidOperationException(to.name + " has room for " + into.Length + " bytes, not " + all);
        Buffer.MemoryCopy((byte*)from + copied, (byte*)into.GetUnsafePtr() + copied, piece, piece);
        copied += piece;
        if (copied < all) return false;
        copied = 0;
        return true;
      }

      void Shape() {
        mesh = new Mesh { name = "Nova's " + globe.Name, indexFormat = IndexFormat.UInt16 };
        mesh.vertices = at; mesh.normals = up; mesh.tangents = tangent; mesh.uv = uv;
        mesh.triangles = indices;
        mesh.RecalculateBounds();
      }

      void Wear() {
        Texture2D oldColour = globe.Colour, oldNormal = globe.Normal;
        Mesh oldMesh = globe.Mesh;
        globe.Colour = colour; globe.Normal = normal; globe.Mesh = mesh;
        if (owner.shown) Dress(globe);
        if (oldColour != null) { Destroy(oldColour); Destroy(oldNormal); Destroy(oldMesh); }
      }
    }

    // Stock's own mapping of a globe (0.25 less a turn's share of the
    // longitude, so that it runs west), which the resource overlay's map is
    // made for. Nova's maps run east from 180 degrees west: the material's
    // scale and offset turn the one into the other (Dress).
    static Vector2 StockUv(Vector2 east) => new Vector2(0.75f - east.x, east.y);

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
      // Stock dims the Mun's map with it (0.73). Nova's colours are the
      // ground's own, so that nothing changes where the globe takes over.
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

    void OnApplicationQuit() {
      if (stop != null) Volatile.Write(ref *stop, 1);
    }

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
