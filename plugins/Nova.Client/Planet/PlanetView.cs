using System;
using System.Collections.Generic;
using System.Diagnostics;
using Nova.Client.Viewer;
using UnityEngine;

namespace Nova.Client.Planet {

  // Draws the ground of the body the camera is at, as the quadtree of patches
  // PatchTree chooses. What is held is the patches drawn, all their
  // ancestors, and those not used for a while.
  // The six roots of every body are built as soon as KSP has its bodies, and
  // a body once drawn keeps its coarsest patches: whatever scene is entered,
  // there is ground to draw in its first frame.
  //
  // Every patch is an object under one root, placed about a reference point
  // near the camera. Each frame only the root is placed, from doubles about
  // the floating origin, as Puppet.PlaceAt places vessels: the difference
  // of two large numbers is never taken in single precision.
  //
  // It runs after everything else of a frame (the floating origin, the
  // flight camera, both in LateUpdate).
  [DefaultExecutionOrder(10000)]
  sealed partial class PlanetView : MonoBehaviour {
    // Of a frame, on making meshes, ms.
    const double UploadBudgetMs = 2.0;
    // A patch not wanted for this long is let go, s.
    const float KeepS = 4f;
    // Patches to this level are never let go (12 MB a body at most), nor any
    // of a body left less than this long ago, s, unless another is drawn: a
    // new scene is mostly entered where the last was left.
    const uint KeptLevel = 2;
    const float LeftS = 60f;
    // Farther than this nothing is drawn, whatever stock's altitudes for the
    // globe say: a little inside the far plane of KSP's cameras (750 km).
    const double FarthestM = 700000.0;

    sealed class Node : PatchNode {
      public Patch Patch;
    }

    sealed class Globe {
      public NovaTerrain.Ground Ground;
      public PatchTree Tree;
      public Material Material;
      // A patch's materials: the ground and its depth, and its depth alone
      // once it has faded but still hides the sea beneath it.
      public Material[] Drawing, Hiding;
      public readonly Dictionary<PatchKey, Node> Asked = new Dictionary<PatchKey, Node>();
      public float LeftAt;
      public bool Trimmed = true;
      // Between these altitudes the globe in scaled space takes over, m.
      public double FadeFrom, FadeTo;
      // Up to here stock's sea, a whole ball, is drawn over the globe, land
      // and all: our ground, no longer seen, keeps it under the land, as
      // stock's own does.
      public double HideTo;
    }

    static PlanetView instance;

    readonly List<Globe> globes = new List<Globe>();
    // The one drawn, or null.
    Globe globe;
    NovaTerrain.Ground ground => globe?.Ground;
    PatchNode[] roots => globe != null ? globe.Tree.Roots : none;
    static readonly PatchNode[] none = new PatchNode[0];
    Transform root;
    Vector3d reference;
    readonly List<PatchKey> stale = new List<PatchKey>();
    List<Patch> shown = new List<Patch>(), before = new List<Patch>();
    bool covered;
    float opacity;
    // KSP's settings, as they were last followed.
    int detail = -1, shaders = -1;

    Vector3d eye;
    float now;
    int frame, waitingFor;

    // For the test hooks.
    internal sealed class Figures {
      public int Frames, Uploads, Built, Released, Failed;
      public int Judged;
      public double HideMs, WorstHideMs;
      public double Ms, WorstMs, UploadMs, WorstUploadMs, SelectMs, BuildMs, WorstBuildMs;
      public long Garbage;
      public readonly float[] Samples = new float[4096];
      public long HeightCalls = NovaTerrain.HeightCalls, HeightTicks = NovaTerrain.HeightTicks;
      public long QuadHeightCalls = NovaTerrain.QuadHeightCalls, QuadHeightTicks = NovaTerrain.QuadHeightTicks;
      public int Coarser, MostDrawn, MostHeld;
      public float Since, FirstViewS = -1f, OpenedAt;
    }
    internal Figures figures = new Figures();
    readonly Stopwatch clock = new Stopwatch();

    // Of tree.Drawn, in its order: which are behind nearer ground, for the eye
    // they were judged from.
    readonly List<PatchNode> judged = new List<PatchNode>();
    IntPtr[] outlines = new IntPtr[0];
    byte[] hidden = new byte[0];
    Vector3d judgedFrom;
    int hiddenCount;
    // For the test hooks.
    internal static bool DrawHidden;
    // The camera of a craft that stands trembles by millimetres: a judgement
    // holds for as long as the eye is within this of where it was made, m.
    internal static double AboutM = 0.1;

    public static void Install(GameObject on) {
      if (NovaTerrain.On && instance == null) instance = on.AddComponent<PlanetView>();
    }
    internal static PlanetView Instance => instance;

    // Whether Nova's surface is drawn over all of `body` that can be seen, and
    // nothing of the globe behind it shows.
    public static bool Covers(CelestialBody body) => Opacity(body) >= 1f;
    // How much of Nova's surface covers the globe behind it, from 1 near the
    // ground to 0 above the altitude stock's globe takes over at. While it is
    // between the two the globe must be drawn whole behind it: the ground is
    // blended over it.
    public static float Opacity(CelestialBody body) =>
      instance != null && instance.covered && instance.ground != null && instance.ground.Body == body && !MapView.MapIsEnabled ? instance.opacity : 0f;

    static Camera Eye() {
      if (HighLogic.LoadedSceneIsFlight) return FlightCamera.fetch != null ? FlightCamera.fetch.mainCamera : null;
      return HighLogic.LoadedScene == GameScenes.SPACECENTER ? Camera.main : null;
    }

    void LateUpdate() {
      clock.Restart();
      long memory = GC.GetTotalMemory(false);
      Camera camera = Eye();
      NovaTerrain.Ground at = null;
      try {
        at = camera != null && FlightGlobals.fetch != null ? NovaTerrain.Of(FlightGlobals.currentMainBody) : null;
        Prepare();
        if (at != null) {
          Vector3d from = InBody(at.Body, camera.transform.position);
          double d = from.magnitude, r = at.Info.Radius;
          opacity = OpacityAt(globes.Find(g => g.Ground == at), d - r);
          if (d - r >= HideTo(at) || d * d - r * r > FarthestM * FarthestM) at = null;
          else if (at == ground) eye = from;
        }
        if (at != ground) Open(at, camera);
        foreach (Globe g in globes) if (g != globe) Idle(g);
        if (ground != null && !MapView.MapIsEnabled) Draw(camera, memory);
      } catch (Exception) {
        watch?.Threw();
        throw;
      }
      watch?.Frame(this, camera, at);
    }

    double HideTo(NovaTerrain.Ground at) => globes.Find(g => g.Ground == at)?.HideTo ?? 0.0;

    static float OpacityAt(Globe g, double altitude) =>
      g == null ? 0f : (float)Math.Max(0.0, Math.Min(1.0, (g.FadeTo - altitude) / Math.Max(1.0, g.FadeTo - g.FadeFrom)));

    void Draw(Camera camera, long memory) {
      now = Time.realtimeSinceStartup;
      frame++;
      GroundMaterial.SetOpacity(globe.Material, opacity);
      Follow();
      Place();
      Collect(globe);
      double beforeSelect = clock.Elapsed.TotalMilliseconds;
      Select(camera);
      double ms = clock.Elapsed.TotalMilliseconds;
      figures.SelectMs += ms - beforeSelect;
      figures.Samples[figures.Frames++ % figures.Samples.Length] = (float)ms;
      if (waitingFor > 0) figures.Coarser++;
      figures.MostDrawn = Math.Max(figures.MostDrawn, shown.Count);
      figures.Ms += ms;
      figures.WorstMs = Math.Max(figures.WorstMs, ms);
      long more = GC.GetTotalMemory(false) - memory;
      if (more > 0) figures.Garbage += more;
    }

    // The player's settings, which may change in flight.
    void Follow() {
      int wanted = PQSCache.PresetList != null ? PQSCache.PresetList.presetIndex : int.MaxValue;
      if (wanted == detail && GameSettings.TERRAIN_SHADER_QUALITY == shaders) return;
      detail = wanted;
      shaders = GameSettings.TERRAIN_SHADER_QUALITY;
      foreach (Globe g in globes) {
        g.Tree.Finest = PatchTree.RoughOf(detail);
        GroundMaterial.SetQuality(g.Material, shaders);
      }
    }

    void OnApplicationQuit() {
      Open(null, null);
      foreach (Globe g in globes) foreach (PatchNode n in g.Tree.Roots) Drop(g, n);
      globes.Clear();
      NovaTerrain.Close();
    }

    // A world position about the body's centre in its turning axes, as the
    // PQS has them (+Y north), m.
    static Vector3d InBody(CelestialBody body, Vector3d world) => body.BodyFrame.WorldToLocal((world - body.position).xzy).xzy;
    static Vector3d InWorld(CelestialBody body, Vector3d local) => body.BodyFrame.LocalToWorld(local.xzy).xzy + body.position;

    static Vec3 V(Vector3d v) => new Vec3(v.x, v.y, v.z);
    static Vector3d V(Vec3 v) => new Vector3d(v.X, v.Y, v.Z);

    // Every body's roots, asked for once.
    void Prepare() {
      if (globes.Count > 0 || NovaTerrain.Grounds.Count == 0) return;
      root = new GameObject("Nova terrain").transform;
      DontDestroyOnLoad(root.gameObject);
      foreach (NovaTerrain.Ground g in NovaTerrain.Grounds.Values) {
        var made = new Globe {
          Ground = g, Material = GroundMaterial.Make(g),
          Tree = new PatchTree(g.Info.Radius, g.Info.MaxRelief, g.Info.MaxLevel, () => new Node()),
        };
        made.Drawing = GroundMaterial.Drawing(made.Material);
        made.Hiding = made.Drawing.Length > 1 ? new[] { made.Drawing[1] } : made.Drawing;
        Fades(made);
        foreach (PatchNode n in made.Tree.Roots) Request(made, (Node)n, 1e9f);
        globes.Add(made);
      }
    }

    // The altitudes stock fades its own ground out between
    // (PQSMod_CelestialBodyTransform.planetFade). Its globe is whole behind it
    // before then or soon after: ScaledSpaceFader's altitudes are lower.
    static void Fades(Globe g) {
      g.FadeFrom = g.FadeTo = g.HideTo = double.MaxValue;
      CelestialBody body = g.Ground.Body;
      PQSMod_CelestialBodyTransform stock = null;
      if (body.pqsController != null)
        foreach (PQSMod_CelestialBodyTransform t in body.pqsController.GetComponentsInChildren<PQSMod_CelestialBodyTransform>(true))
          if (t.sphere == body.pqsController) stock = t;
      if (stock == null || stock.planetFade == null) { Log.Error("terrain: " + body.bodyName + "'s globe has no altitudes to take over at"); return; }
      bool fine = GameSettings.TERRAIN_SHADER_QUALITY >= 2;
      var fade = stock.planetFade;
      g.FadeFrom = fine && fade.highQualityShaderFadeStart > 0f ? fade.highQualityShaderFadeStart : fade.fadeStart;
      g.FadeTo = fine && fade.highQualityShaderFadeEnd > 0f ? fade.highQualityShaderFadeEnd : fade.fadeEnd;
      // Gone before stock's sea goes, or its bed would show.
      if (body.ocean) foreach (var sea in stock.secondaryFades) if (sea.fadeStart > g.FadeFrom) g.FadeTo = Math.Min(g.FadeTo, sea.fadeStart);
      g.HideTo = g.FadeTo;
      if (body.ocean) foreach (var sea in stock.secondaryFades) g.HideTo = Math.Max(g.HideTo, Math.Max(sea.fadeEnd, sea.highQualityShaderFadeEnd));
      Log.Info("terrain: " + body.bodyName + "'s globe takes over from " + g.FadeFrom + " to " + g.FadeTo + " m");
    }

    // A body not drawn: its roots as they come, and the rest let go in time.
    void Idle(Globe g) {
      if (g.Asked.Count > 0) Collect(g);
      if (g.Trimmed || (globe == null && Time.realtimeSinceStartup - g.LeftAt < LeftS)) return;
      g.Trimmed = true;
      foreach (PatchNode n in g.Tree.Roots) Trim(g, n);
    }

    void Trim(Globe g, PatchNode n) {
      if (n.Children == null) return;
      if (n.Key.Level >= KeptLevel) DropUnder(g, n);
      else foreach (PatchNode c in n.Children) Trim(g, c);
    }

    void Open(NovaTerrain.Ground to, Camera camera) {
      if (globe != null) {
        // The roots stay asked for: they are never let go.
        stale.Clear();
        foreach (Node n in globe.Asked.Values) if (n.Key.Level > 0) stale.Add(n.Key);
        foreach (PatchKey k in stale) Forget(globe, globe.Asked[k]);
        foreach (Patch p in shown) PatchPool.Show(p, false);
        shown.Clear();
        before.Clear();
        globe.LeftAt = Time.realtimeSinceStartup;
        globe.Trimmed = false;
        Log.Info("terrain: " + ground.Body.bodyName + " is no longer drawn");
      }
      globe = globes.Find(g => g.Ground == to);
      covered = false;
      if (globe == null) return;
      eye = reference = InBody(to.Body, camera.transform.position);
      foreach (PatchNode n in roots) Rebase(n);
      figures = new Figures { OpenedAt = Time.realtimeSinceStartup, Since = Time.realtimeSinceStartup };
      Log.Info("terrain: drawing " + to.Body.bodyName);
    }

    void Place() {
      // Patches about a point near the camera: near enough that a metre is
      // exact to a tenth of a millimetre where it can be seen to be.
      double above = Math.Max(0.0, eye.magnitude - ground.Info.Radius);
      if ((eye - reference).sqrMagnitude > Math.Pow(Math.Max(1000.0, above * 0.1), 2)) {
        reference = eye;
        foreach (PatchNode n in roots) Rebase(n);
      }
      Vector3 at = InWorld(ground.Body, reference);
      Quaternion turned = ground.Body.bodyTransform.rotation;
      if (root.position != at || root.rotation != turned) root.SetPositionAndRotation(at, turned);
    }

    void Rebase(PatchNode n) {
      Patch p = ((Node)n).Patch;
      if (p != null) p.Transform.localPosition = p.Centre - reference;
      if (n.Children != null) foreach (PatchNode c in n.Children) Rebase(c);
    }

    // Built meshes into Unity, as many as the budget allows, one at least.
    void Collect(Globe of) {
      double start = clock.Elapsed.TotalMilliseconds, spent = 0.0;
      while (spent < UploadBudgetMs && Native.nt_poll(of.Ground.Handle, out Native.MeshView view)) {
        if (of.Asked.TryGetValue(view.Key, out Node node)) {
          of.Asked.Remove(view.Key);
          node.Asked = false;
          if (view.VertexCount == 0) {
            node.Failed = true;
            figures.Failed++;
            Log.Error("terrain: patch " + view.Key + " of " + of.Ground.Body.bodyName + " could not be built");
          } else {
            node.Patch = PatchPool.Make(ref view, root, of.Material);
            node.Patch.Transform.localPosition = node.Patch.Centre - reference;
            node.Middle = V(node.Patch.Centre);
            node.ErrorM = view.ErrorM;
            node.Built = true;
            figures.Uploads++;
          }
        }
        figures.Built++;
        figures.BuildMs += view.BuildMs;
        figures.WorstBuildMs = Math.Max(figures.WorstBuildMs, view.BuildMs);
        Native.nt_release(of.Ground.Handle, view.MeshId);
        double t = clock.Elapsed.TotalMilliseconds - start;
        figures.WorstUploadMs = Math.Max(figures.WorstUploadMs, t - spent);
        spent = t;
      }
      figures.UploadMs += spent;
    }

    void Select(Camera camera) {
      List<Patch> last = before;
      before = shown;
      shown = last;
      shown.Clear();
      PatchTree tree = globe.Tree;
      tree.Select(V(eye), V((Vector3d)(Quaternion.Inverse(ground.Body.bodyTransform.rotation) * camera.transform.forward)), now);
      Judge(tree);
      // Shown before the old are hidden: a frame never has neither.
      for (int i = 0; i < tree.Drawn.Count; i++) {
        PatchNode n = tree.Drawn[i];
        if (hidden[i] != 0) continue;
        Patch p = ((Node)n).Patch;
        PatchPool.SetMorph(p, n.Morph);
        PatchPool.Draw(p, opacity > 0f ? globe.Drawing : globe.Hiding);
        PatchPool.Show(p, true);
        p.Kept = frame;
        shown.Add(p);
      }
      foreach (Patch p in before) if (p.Kept != frame) PatchPool.Show(p, false);
      waitingFor = tree.Settled ? 0 : Math.Max(1, tree.Wanted.Count);
      covered = tree.Whole;
      if (tree.Settled && figures.FirstViewS < 0f) figures.FirstViewS = now - figures.OpenedAt;
      // The queue is told again now and then: the camera moves.
      foreach (KeyValuePair<PatchNode, float> w in tree.Wanted) if (!w.Key.Asked || frame % 10 == 0) Request(globe, (Node)w.Key, w.Value);
      // What was asked for and is no longer wanted.
      stale.Clear();
      foreach (KeyValuePair<PatchKey, Node> kv in globe.Asked)
        if (kv.Key.Level > 0 && !tree.IsWanted(kv.Value) && Native.nt_cancel(ground.Handle, kv.Key)) stale.Add(kv.Key);
      foreach (PatchKey k in stale) { globe.Asked[k].Asked = false; globe.Asked.Remove(k); }
      if (frame % 30 == 0) foreach (PatchNode n in roots) Sweep(n);
    }

    // Behind hills there is as much ground as before them, and the GPU would
    // work through its triangles all the same. The library tells only of
    // patches no line of sight reaches, in whatever shape they are.
    void Judge(PatchTree tree) {
      int count = tree.Drawn.Count;
      if ((eye - judgedFrom).magnitude <= AboutM && count == judged.Count && hidden.Length >= count) {
        int i = 0;
        while (i < count && judged[i] == tree.Drawn[i]) i++;
        if (i == count) return;
      }
      double start = clock.Elapsed.TotalMilliseconds;
      if (outlines.Length < count) { outlines = new IntPtr[count * 3 / 2]; hidden = new byte[count * 3 / 2]; }
      Array.Clear(hidden, 0, count);
      hiddenCount = 0;
      judged.Clear();
      judged.AddRange(tree.Drawn);
      judgedFrom = eye;
      // From under the ground, in a cave, all of it would be behind ground.
      if (DrawHidden || !tree.Whole || eye.magnitude < ground.Radius(eye.normalized) + 0.5) return;
      for (int i = 0; i < count; i++) outlines[i] = ((Node)tree.Drawn[i]).Patch.Outline;
      // The library's axes; and the sea stands on the patches beneath it.
      hiddenCount = Native.Hidden(ground.Handle, eye.x, eye.z, eye.y, AboutM, tree.Known, ground.Body.ocean ? 0f : float.NegativeInfinity, outlines, count, hidden);
      double took = clock.Elapsed.TotalMilliseconds - start;
      figures.HideMs += took;
      figures.WorstHideMs = Math.Max(figures.WorstHideMs, took);
      figures.Judged++;
    }

    static void Request(Globe g, Node n, float priority) {
      if (!Native.nt_request(g.Ground.Handle, n.Key, priority)) { n.Failed = true; return; }
      n.Asked = true;
      g.Asked[n.Key] = n;
    }

    // No longer asked for: a mesh of it that comes all the same is given back.
    static void Forget(Globe g, Node n) {
      if (!n.Asked) return;
      Native.nt_cancel(g.Ground.Handle, n.Key);
      n.Asked = false;
      g.Asked.Remove(n.Key);
    }

    // Lets go of children nobody wanted for a while.
    void Sweep(PatchNode n) {
      if (n.Children == null) return;
      bool wanted = false;
      foreach (PatchNode c in n.Children) { Sweep(c); wanted |= now - c.WantedAt < KeepS || c.Asked; }
      if (!wanted && n.Key.Level >= KeptLevel) DropUnder(globe, n);
    }

    void DropUnder(Globe g, PatchNode n) {
      foreach (PatchNode c in n.Children) Drop(g, c);
      g.Tree.Cut(n);
    }

    void Drop(Globe g, PatchNode n) {
      var node = (Node)n;
      Forget(g, node);
      if (n.Children != null) foreach (PatchNode c in n.Children) Drop(g, c);
      if (node.Patch == null) return;
      PatchPool.Free(node.Patch);
      node.Patch = null;
      node.Built = false;
      figures.Released++;
    }

    // ---- TEST HOOKS ONLY (op=planet, op=planet_check) -------------------------

    // At `places` directions within `within` metres of the camera's own:
    // how far the drawn triangles (each vertex through its object's matrix,
    // as the GPU takes it) are above the finest ground there, along the
    // vertical; the same of the vertices themselves; and how far a puppet
    // would be placed from there (Puppet.PlaceAt's frame rule).
    internal static object HookCheck(int places, double within) {
      PlanetView v = instance;
      if (v == null || v.ground == null) return null;
      if (!PatchPool.Readable) throw new InvalidOperationException("the meshes cannot be read back: start KSP with NOVA_TERRAIN_READABLE=1");
      CelestialBody body = v.ground.Body;
      // The hook runs in Update, after stock moved the body and before this
      // frame's LateUpdate, which is what is drawn.
      v.Place();
      Vector3d under = v.eye.normalized, east = Vector3d.Cross(under, Vector3d.up).normalized, north = Vector3d.Cross(east, under);
      var random = new System.Random(1);
      double sum = 0, worst = 0, worstVertex = 0, worstPuppet = 0;
      int found = 0, finest = 0;
      var where = "";
      for (int i = 0; i < places; i++) {
        double r = within * Math.Sqrt(random.NextDouble()), a = 2 * Math.PI * random.NextDouble();
        Vector3d dir = (under * v.ground.Info.Radius + east * r * Math.Cos(a) + north * r * Math.Sin(a)).normalized;
        double ground = v.ground.Radius(dir);
        Vector3d up = InWorld(body, dir) - body.position, x = Vector3d.Cross(up, Math.Abs(up.y) < 0.9 ? Vector3d.up : Vector3d.right).normalized, y = Vector3d.Cross(up, x);
        Vector3d fixedAxes = (dir * ground).xzy;
        Vector3d puppet = body.position + Frames.DirectionToWorld(Frames.RotateZ(fixedAxes, NovaClient.DrawnMeridian(body)));
        worstPuppet = Math.Max(worstPuppet, (puppet - InWorld(body, dir * ground)).magnitude);
        foreach (Patch p in v.shown) {
          if ((p.Centre - dir * ground).magnitude > p.Mesh.bounds.size.magnitude) continue;
          Vector3[] vertices = p.Mesh.vertices;
          int[] t = p.Mesh.triangles;
          Matrix4x4 m = p.Transform.localToWorldMatrix;
          const int surface = 32 * 32 * 6;
          for (int k = 0; k < surface; k += 3) {
            Vector3d A = (Vector3d)m.MultiplyPoint3x4(vertices[t[k]]) - body.position, B = (Vector3d)m.MultiplyPoint3x4(vertices[t[k + 1]]) - body.position, C = (Vector3d)m.MultiplyPoint3x4(vertices[t[k + 2]]) - body.position;
            double ax = Vector3d.Dot(A, x), ay = Vector3d.Dot(A, y), bx = Vector3d.Dot(B, x) - ax, by = Vector3d.Dot(B, y) - ay, cx = Vector3d.Dot(C, x) - ax, cy = Vector3d.Dot(C, y) - ay;
            double det = bx * cy - by * cx;
            if (Math.Abs(det) < 1e-9 || Vector3d.Dot(A, up) < 0) continue;
            double s = (-ax * cy + ay * cx) / det, u = (-bx * ay + by * ax) / det;
            if (s < 0 || u < 0 || s + u > 1) continue;
            double off = Vector3d.Dot(A * (1 - s - u) + B * s + C * u, up) - ground;
            found++;
            if (p.Level == v.ground.Info.MaxLevel) finest++;
            sum += Math.Abs(off);
            if (Math.Abs(off) > Math.Abs(worst)) worst = off;
            foreach (Vector3d V in new[] { A, B, C }) {
              Vector3d local = body.BodyFrame.WorldToLocal(V.xzy).xzy;
              worstVertex = Math.Max(worstVertex, Math.Abs(local.magnitude - v.ground.Radius(local.normalized)));
            }
            goto next;
          }
        }
        where += " " + r.ToString("F1") + "m";
        next:;
      }
      return new Dictionary<string, object> {
        ["places"] = places, ["found"] = found, ["on_finest_patches"] = finest, ["mean_m"] = sum / Math.Max(1, found), ["worst_m"] = worst,
        ["worst_vertex_m"] = worstVertex, ["worst_puppet_m"] = worstPuppet, ["not_found"] = where,
      };
    }

    internal static void JudgeAgain() { if (instance != null) instance.judged.Clear(); }

    static double Share(Figures f, double share) {
      int n = Math.Min(f.Frames, f.Samples.Length);
      if (n == 0) return 0.0;
      var sorted = new float[n];
      Array.Copy(f.Samples, sorted, n);
      Array.Sort(sorted);
      return sorted[Math.Min(n - 1, (int)(share * n))];
    }

    internal static object Hook(bool reset, double rough) {
      PlanetView v = instance;
      if (v == null) return null;
      // How far off rough ground is split, sides: to measure by.
      if (rough > 0) foreach (Globe g in v.globes) g.Tree.Finest = rough;
      if (v.ground == null) return new Dictionary<string, object> { ["body"] = null };
      Figures f = v.figures;
      Native.nt_stats(v.ground.Handle, out Native.Stats s);
      long triangles = 0, bytes = 0;
      int held = 0;
      int[] levels = new int[v.ground.Info.MaxLevel + 1];
      foreach (Patch p in v.shown) triangles += p.Triangles;
      void Walk(PatchNode n) {
        Patch p = ((Node)n).Patch;
        if (p != null) { held++; bytes += p.Bytes; if (p.Shown) levels[n.Key.Level]++; }
        if (n.Children != null) foreach (PatchNode c in n.Children) Walk(c);
      }
      foreach (PatchNode n in v.roots) Walk(n);
      int kept = held;
      long drawnBytes = bytes;
      foreach (Globe g in v.globes) if (g != v.globe) foreach (PatchNode n in g.Tree.Roots) Walk(n);
      kept = held - kept;
      double frames = Math.Max(1, f.Frames), seconds = Math.Max(1e-3, Time.realtimeSinceStartup - f.Since);
      var answer = new Dictionary<string, object> {
        ["body"] = v.ground.Body.bodyName, ["covered"] = v.covered, ["opacity"] = v.opacity, ["steps"] = v.globe.Tree.Steps(), ["waiting_for"] = v.waitingFor,
        ["altitude_m"] = v.eye.magnitude - v.ground.Info.Radius,
        ["drawn"] = v.shown.Count, ["hidden"] = v.hiddenCount, ["judged"] = f.Judged, ["hide_ms"] = f.HideMs / Math.Max(1, f.Judged), ["hide_ms_a_frame"] = f.HideMs / Math.Max(1, f.Frames), ["worst_hide_ms"] = f.WorstHideMs, ["held"] = held - kept, ["triangles"] = triangles, ["mesh_mb"] = drawnBytes / 1e6,
        ["held_of_others"] = kept, ["mesh_mb_of_others"] = (bytes - drawnBytes) / 1e6,
        ["levels"] = string.Join(" ", Array.ConvertAll(levels, l => l.ToString())),
        ["seconds"] = seconds, ["frames"] = f.Frames, ["ms_a_frame"] = f.Ms / frames, ["worst_ms"] = f.WorstMs,
        ["median_ms"] = Share(f, 0.5), ["ms_95"] = Share(f, 0.95), ["most_drawn"] = f.MostDrawn, ["frames_waiting"] = f.Coarser,
        // Outside this class: heights stock's callers ask for (those the last
        // few answers do not hold), apart from those for the server's quads.
        ["height_calls_a_frame"] = (NovaTerrain.HeightCalls - f.HeightCalls - (NovaTerrain.QuadHeightCalls - f.QuadHeightCalls)) / frames,
        ["height_ms_a_frame"] = (NovaTerrain.HeightTicks - f.HeightTicks - (NovaTerrain.QuadHeightTicks - f.QuadHeightTicks)) * 1e3 / Stopwatch.Frequency / frames,
        ["select_ms_a_frame"] = f.SelectMs / frames, ["upload_ms_a_mesh"] = f.UploadMs / Math.Max(1, f.Uploads), ["worst_upload_ms"] = f.WorstUploadMs,
        ["uploads"] = f.Uploads, ["built"] = f.Built, ["released"] = f.Released, ["failed"] = f.Failed,
        ["build_ms_a_patch"] = f.BuildMs / Math.Max(1, f.Built), ["worst_build_ms"] = f.WorstBuildMs,
        ["garbage_kb_a_second"] = f.Garbage / 1e3 / seconds, ["first_view_s"] = f.FirstViewS,
        ["library_mb"] = s.Bytes / 1e6, ["queue"] = s.Waiting + s.Building + s.Ready,
      };
      if (reset) v.figures = new Figures { Since = Time.realtimeSinceStartup, OpenedAt = f.OpenedAt, FirstViewS = f.FirstViewS };
      return answer;
    }
  }
}
