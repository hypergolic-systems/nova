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
  // A full bake takes seconds to minutes, so it is made on threads of its own,
  // only for a planet that is seen large or soon will be (GlobePlan.cs), and
  // kept in the data directory, by the recipe that made it. Until then a
  // coarse one is shown, which is all there is to see of a planet up to some
  // 300 pixels wide. Stock's globes are Nova's a few seconds after KSP has
  // its planets, in the main menu.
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

    // Pixels round a full globe: as many as stock's maps have, and fewer for
    // the smallest, whose ground takes over from the globe farther off for
    // their size.
    static uint Full(CelestialBody body) => body.Radius >= 500000.0 ? 8192u : body.Radius >= 100000.0 ? 4096u : 2048u;
    // How often what the player looks at is asked, s.
    const float LookEvery = 0.2f;
    // How long a frame may go on giving Unity globes, ms.
    const double TakeMs = 4.0;

    sealed class Globe {
      public NovaTerrain.Ground Ground;
      public string Name;
      public readonly GlobePlan.Body Plan = new GlobePlan.Body();
      // Pixels round the one it wears.
      public uint Worn;
      public Renderer Renderer;
      public MeshFilter Filter;
      // Drawn in its place near the planet.
      public GlobeAir Near;
      public ScaledSpaceFader Fader;
      // The baked mesh, whose radius is 1000, against the body in the units
      // of the globe's transform. Those are stock's meshes', and stock's are
      // of radius 1000 for some bodies and about 100 for others (Vall, Bop,
      // Gilly, Pol).
      public float Size;
      public Texture2D Colour, Normal;
      public Mesh Mesh;
      // What stock had there, for the test hook's comparison.
      public Mesh StockMesh;
      public Texture StockColour, StockNormal;
      public Color StockTint;
      public string Made = "";
    }

    static Globes instance;
    static string keep;
    readonly Dictionary<CelestialBody, Globe> globes = new Dictionary<CelestialBody, Globe>();
    // The same in KSP's order, and what is planned for each. The plans are
    // locked by `plans`, which wakes the threads.
    readonly List<Globe> inOrder = new List<Globe>();
    readonly List<GlobePlan.Body> plans = new List<GlobePlan.Body>();
    float looked = float.MinValue;
    // Made by the threads, taken by Update.
    readonly Queue<Taking> ready = new Queue<Taking>();
    Taking taking;
    // One of the two threads that make globes.
    sealed class Maker {
      // Makes ready what will be needed, not what is.
      public bool Ahead;
      // Not 0 once its bake is to be given up, as when the game quits, whose
      // end would wait for it. In memory of its own, never freed, since the
      // bake reads it from outside Mono.
      public int* Stop;
      // What it is at: an index, -1 for nothing.
      public int At = -1;
      public uint Width;
    }
    readonly Maker[] makers = { new Maker(), new Maker { Ahead = true } };
    bool quitting;
    // The colours' format: BC7, or DXT5 on a graphics card without it.
    TextureFormat format;
    bool started, shown = true;

    public static void Install(GameObject on, string dataDirectory) {
      if (!NovaTerrain.On || instance != null) return;
      keep = Path.Combine(dataDirectory, "globes");
      instance = on.AddComponent<Globes>();
    }

    // After stock's ScaledSpaceFader has set a globe's own opacity. Stock's
    // comes in while its ground is still whole and is partly clear where the
    // ground begins to fade, so that black shows through both. Ours is whole
    // wherever the ground is not, and near the planet it is another that stands
    // in for it (GlobeAir.cs).
    public static void Fade(ScaledSpaceFader fader) {
      if (fader.r == null || instance == null) return;
      if (!instance.globes.TryGetValue(fader.celestialBody, out Globe g)) {
        if (PlanetView.Covers(fader.celestialBody)) fader.r.enabled = false;
        return;
      }
      g.Fader = fader;
      if (FlightGlobals.currentMainBody != fader.celestialBody || MapView.MapIsEnabled) g.Near.Show(false);
      else Behind(g);
    }

    // The same once more, when it is known how much of the ground this frame
    // has: stock's fader runs before that, and one frame would have the last
    // one's globe, or none behind a ground that lets it be seen.
    public static void Follow(CelestialBody body) {
      if (instance != null && body != null && !MapView.MapIsEnabled && FlightGlobals.currentMainBody == body && instance.globes.TryGetValue(body, out Globe g) && g.Fader != null && g.Fader.r != null) Behind(g);
    }

    // TEST HOOKS ONLY (op=planet_watch): whether what is drawn of a globe is
    // not what belongs behind `ground` of the ground.
    public static bool Astray(CelestialBody body, float ground) {
      if (instance == null || !instance.globes.TryGetValue(body, out Globe g) || g.Fader == null) return false;
      double size = ground >= 1f ? 0.0 : GlobeFade.Size(ground, g.Near.HasAir);
      return g.Renderer.enabled || Math.Abs(g.Near.Drawn - size) > 1e-6;
    }

    // TEST HOOKS ONLY (op=globe_air): the air before the globe of the body
    // flown at, drawn or left out; and what is drawn of the globe.
    internal static object HookAir(bool? on) {
      if (on != null) GlobeAir.Without = !on.Value;
      CelestialBody body = FlightGlobals.currentMainBody;
      if (instance == null || body == null || !instance.globes.TryGetValue(body, out Globe g)) return null;
      return new Dictionary<string, object> {
        ["on"] = !GlobeAir.Without, ["body"] = body.bodyName, ["has_air"] = g.Near.HasAir, ["near"] = g.Near.Drawn > 0.0, ["size"] = g.Near.Drawn,
        ["air"] = g.Near.HasAir ? PlanetView.AirOver(body) : 0.0, ["ground"] = PlanetView.Opacity(body),
      };
    }

    static void Behind(Globe g) {
      ScaledSpaceFader fader = g.Fader;
      float ground = PlanetView.Opacity(fader.celestialBody);
      double air = g.Near.HasAir ? PlanetView.AirOver(fader.celestialBody) : 0.0;
      bool behind = ground >= 1f, near = !behind && (ground > 0f || air > 0.0);
      fader.r.enabled = !behind;
      if (!behind) fader.r.material.SetFloat(fader.floatName, 1f);
      g.Near.Show(near, GlobeFade.Size(ground, g.Near.HasAir), air);
    }

    void Update() {
      if (!started) {
        if (NovaTerrain.Grounds.Count == 0) return;
        started = true;
        Begin();
      }
      Look();
      var clock = Stopwatch.StartNew();
      bool stepped = false;
      do {
        if (taking == null) {
          lock (ready) {
            if (ready.Count == 0) return;
            taking = ready.Dequeue();
          }
        }
        // One that would hold the frame up by itself has it to itself.
        bool alone = taking.Long;
        if (alone && stepped) return;
        stepped = true;
        bool more = false;
        try {
          more = taking.Step();
          if (!more) lock (plans) GlobePlan.Wear(taking.Globe.Plan);
        } catch (Exception e) {
          Log.Error("globes: Unity did not take " + taking.Globe.Name + "'s of " + taking.View->Width + " pixels: " + e);
          taking.Drop();
          lock (plans) {
            GlobePlan.Fail(taking.Globe.Plan, taking.View->Width, taking.Globe.Worn);
            Monitor.PulseAll(plans);
          }
        }
        if (!more) {
          nt_globe_free(taking.View);
          taking = null;
        }
        if (alone) return;
      } while (clock.Elapsed.TotalMilliseconds < TakeMs);
    }

    // Tells the threads what the player looks at.
    void Look() {
      if (inOrder.Count == 0 || Time.realtimeSinceStartup - looked < LookEvery) return;
      looked = Time.realtimeSinceStartup;
      GameScenes scene = HighLogic.LoadedScene;
      bool map = MapView.MapIsEnabled || scene == GameScenes.TRACKSTATION;
      Camera eye = map || scene == GameScenes.FLIGHT || scene == GameScenes.SPACECENTER ? ScaledCamera.Instance != null ? ScaledCamera.Instance.cam : null : null;
      CelestialBody focus = map && PlanetariumCamera.fetch != null && PlanetariumCamera.fetch.target != null ? PlanetariumCamera.fetch.target.celestialBody : null;
      CelestialBody home = FlightGlobals.GetHomeBody(), flown = scene == GameScenes.FLIGHT ? FlightGlobals.currentMainBody : null;
      lock (plans) {
        foreach (Globe g in inOrder) {
          CelestialBody body = g.Ground.Body;
          double disc = 0;
          if (eye != null && !PlanetView.Covers(body)) {
            double r = body.Radius * ScaledSpace.InverseScaleFactor, d = (eye.transform.position - body.scaledBody.transform.position).magnitude;
            // As near as the map lets one come: a click or two away.
            if (body == focus) d = Math.Min(d, 2 * r);
            disc = eye.pixelHeight * r / (Math.Sqrt(Math.Max(d * d - r * r, 1e-4 * r * r)) * Math.Tan(eye.fieldOfView * 0.5 * Math.PI / 180.0));
          }
          g.Plan.Disc = disc;
          g.Plan.Soon = body == home || body == flown;
        }
        foreach (Maker m in makers) if (!m.Ahead && m.At >= 0 && GlobePlan.GiveUp(plans, m.At, m.Width)) Volatile.Write(ref *m.Stop, 1);
        Monitor.PulseAll(plans);
      }
    }

    void Begin() {
      if (!SystemInfo.SupportsTextureFormat(TextureFormat.DXT5)) {
        Log.Error("globes: this graphics card has no DXT5 textures; the planets' globes stay stock's");
        return;
      }
      format = SystemInfo.SupportsTextureFormat(TextureFormat.BC7) ? TextureFormat.BC7 : TextureFormat.DXT5;
      if (format != TextureFormat.BC7) Log.Info("globes: this graphics card has no BC7 textures; the globes' colours are in DXT5");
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
        var globe = new Globe {
          Ground = ground, Name = ground.Body.bodyName, Renderer = r, Filter = f, StockMesh = f.sharedMesh,
          Size = (float)StockFit.GlobeSize(ground.Body.Radius, ScaledSpace.InverseScaleFactor, scaled.transform.lossyScale.x),
          StockColour = m.GetTexture("_MainTex"), StockNormal = m.GetTexture("_BumpMap"), StockTint = m.HasProperty("_Color") ? m.GetColor("_Color") : Color.white,
        };
        globe.Plan.Full = Full(ground.Body);
        for (uint w = GlobePlan.Coarse; w <= globe.Plan.Full; w *= 2) if (nt_globe_kept(Text(globe.Name), w, Plain, Text(keep))) globe.Plan.Kept |= w;
        globe.Near = new GlobeAir(ground, r, f);
        globes[ground.Body] = globe;
        inOrder.Add(globe);
        plans.Add(globe.Plan);
      }
      foreach (Maker m in makers) {
        m.Stop = (int*)Marshal.AllocHGlobal(sizeof(int));
        *m.Stop = 0;
        new Thread(() => Work(m)) { IsBackground = true, Name = m.Ahead ? "Nova globes ahead" : "Nova globes", Priority = System.Threading.ThreadPriority.BelowNormal }.Start();
      }
    }

    void Work(Maker m) {
      try {
        while (true) {
          Globe g;
          lock (plans) {
            uint width = 0;
            while (!quitting) {
              m.At = m.Ahead ? GlobePlan.Soon(plans) : GlobePlan.Seen(plans, out width);
              if (m.At >= 0) break;
              Monitor.Wait(plans);
            }
            if (quitting) return;
            m.Width = m.Ahead ? plans[m.At].Full : width;
            *m.Stop = 0;
            Making(m, m.Width);
            g = inOrder[m.At];
          }
          Outcome made;
          try {
            made = Make(g, m);
          } catch (Exception e) {
            Log.Error("globes: " + g.Name + "'s of " + m.Width + " pixels: " + e);
            made = Outcome.Failed;
          }
          lock (plans) {
            Making(m, 0);
            if (made == Outcome.Failed) GlobePlan.Fail(g.Plan, m.Width, g.Plan.Have);
            m.At = -1;
            Monitor.PulseAll(plans);
          }
        }
      } catch (Exception e) {
        Log.Error("globes: " + e);
      }
    }
    void Making(Maker m, uint width) {
      if (m.Ahead) plans[m.At].Readying = width; else plans[m.At].Making = width;
    }

    enum Outcome { Made, GivenUp, Failed }
    Outcome Make(Globe g, Maker m) {
      // The first is only until there is another; the rest are kept.
      bool passing = m.Width < GlobePlan.Coarse;
      // The library's own choice of threads, or half as many.
      uint threads = m.Ahead ? (uint)Math.Max(1, Math.Min(4, Environment.ProcessorCount / 4)) : 0u;
      View* view = nt_globe(Text(g.Name), m.Width, threads, Plain, passing ? null : Text(keep), m.Stop);
      if (view == null) {
        if (Volatile.Read(ref *m.Stop) != 0) return Outcome.GivenUp;
        Log.Error("globes: " + g.Name + "'s of " + m.Width + " pixels could not be made");
        return Outcome.Failed;
      }
      Taking made;
      try {
        made = new Taking(this, g, view);
      } catch {
        nt_globe_free(view);
        throw;
      }
      // Before Update can take it: if Unity refuses it, the plan is told that
      // it is not had after all.
      lock (plans) {
        if (!passing && nt_globe_kept(Text(g.Name), m.Width, Plain, Text(keep))) g.Plan.Kept |= m.Width;
        g.Plan.Have = Math.Max(g.Plan.Have, m.Width);
      }
      lock (ready) ready.Enqueue(made);
      return Outcome.Made;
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
      public Globe Globe => globe;
      // Whether the next step is one Unity takes long over, whatever it is
      // given at a time: a large map's room, and sending it.
      public bool Long => View->MapBytes > PieceBytes && (step == 0 || step == 2 || step == 3 || step == 5);
      // The mesh as Unity takes it, made on the bake's thread.
      readonly Vector3[] at, up;
      readonly Vector4[] tangent;
      readonly Vector2[] uv;
      readonly int[] indices;
      Texture2D colour, normal;
      Mesh mesh;
      int step, steps;
      long copied;
      double total, worst;
      string worstAt = "";

      public Taking(Globes owner, Globe globe, View* view) {
        this.owner = owner; this.globe = globe; View = view;
        int n = (int)view->VertexCount;
        at = new Vector3[n]; up = new Vector3[n]; tangent = new Vector4[n]; uv = new Vector2[n];
        for (int i = 0; i < n; i++) {
          Vertex v = view->Vertices[i];
          at[i] = v.Position * globe.Size; up[i] = v.Normal; tangent[i] = v.Tangent; uv[i] = StockUv(v.Uv);
        }
        indices = new int[view->IndexCount];
        for (int i = 0; i < indices.Length; i++) indices[i] = view->Indices[i];
      }

      // Whether there is more to do.
      public bool Step() {
        // A finer one was made meanwhile.
        if (step == 0 && View->Width <= globe.Worn) return false;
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
          case 6: what = "mesh's places"; mesh = new Mesh { name = "Nova's " + globe.Name, indexFormat = IndexFormat.UInt16 }; mesh.vertices = at; break;
          case 7: what = "mesh's normals"; mesh.normals = up; mesh.uv = uv; break;
          case 8: what = "mesh's tangents"; mesh.tangents = tangent; break;
          case 9: what = "mesh's triangles"; mesh.triangles = indices; mesh.RecalculateBounds(); break;
          case 10: what = "worn"; Wear(); break;
        }
        if (done) step++;
        double ms = clock.Elapsed.TotalMilliseconds;
        steps++;
        total += ms;
        if (ms > worst) { worst = ms; worstAt = what; }
        if (step < 11) return true;
        globe.Made = View->Width + " pixels, " + (View->Kept != 0 ? "read" : "made") + " in " + (View->Ms / 1e3).ToString("F2") + " s, " + (2 * View->MapBytes / 1e6).ToString("F0") + " MB, taken in " + total.ToString("F0") + " ms over " + steps + " steps, the longest " + worst.ToString("F0") + " ms (" + worstAt + ")";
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

      void Wear() {
        Texture2D oldColour = globe.Colour, oldNormal = globe.Normal;
        Mesh oldMesh = globe.Mesh;
        globe.Colour = colour; globe.Normal = normal; globe.Mesh = mesh; globe.Worn = View->Width;
        // The globe's from here on.
        colour = normal = null; mesh = null;
        try {
          if (owner.shown) Dress(globe);
        } finally {
          if (oldColour != null) { Destroy(oldColour); Destroy(oldNormal); Destroy(oldMesh); }
        }
      }

      // Frees what was made of it, when it is not to be worn.
      public void Drop() {
        if (colour != null) Destroy(colour);
        if (normal != null) Destroy(normal);
        if (mesh != null) Destroy(mesh);
        colour = normal = null; mesh = null;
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
      lock (plans) {
        quitting = true;
        foreach (Maker m in makers) if (m.Stop != null) Volatile.Write(ref *m.Stop, 1);
        Monitor.PulseAll(plans);
      }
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
      foreach (Globe g in instance.globes.Values) answer[g.Name] = g.Made + "; its disc " + g.Plan.Disc.ToString("F0") + " pixels";
      return answer;
    }
  }
}
