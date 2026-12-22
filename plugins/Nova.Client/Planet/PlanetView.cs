using System;
using System.Collections.Generic;
using System.Diagnostics;
using UnityEngine;

namespace Nova.Client.Planet {

  // Draws the ground of the body the camera is at, as a quadtree of patches
  // (nova-terrain's PatchKey): fine near the camera, coarse far off.
  //
  // A patch is only ever reached through its built parent, and a parent is
  // drawn until all four of its children that can be seen are built: a
  // place is drawn coarsely, never not at all. So what is held is the
  // patches drawn, all their ancestors, and those not used for a while.
  //
  // Every patch is an object under one root, placed about a reference point
  // near the camera. Each frame only the root is placed, from doubles about
  // the floating origin, as Puppet.PlaceAt places vessels: the difference
  // of two large numbers is never taken in single precision.
  //
  // It runs after everything else of a frame (the floating origin, the
  // flight camera, both in LateUpdate).
  [DefaultExecutionOrder(10000)]
  sealed class PlanetView : MonoBehaviour {
    // A patch is split when nearer than this many of its sides, and joined
    // again a little farther off.
    const double SplitAt = 1.7, JoinAt = 1.85;
    // From here to SplitAt a patch's children take their parent's shape, in
    // parent's sides.
    const double MorphFrom = 1.35;
    // Of a frame, on making meshes, ms.
    const double UploadBudgetMs = 2.0;
    // A patch not wanted for this long is let go, s.
    const float KeepS = 4f;
    // Farther than this nothing is drawn: a little inside the far plane of
    // KSP's cameras (750 km). Above it the globe is seen.
    const double FarthestM = 700000.0;

    sealed class Node {
      public Native.Key Key;
      public Node[] Children;
      public Patch Patch;
      public bool Asked, Failed;
      // Its middle at the radius until it is built, then on the ground,
      // about the planet's centre, PQS axes, m.
      public Vector3d Middle;
      public double Side;
      public float WantedAt;
      public int AskedIn;
    }

    static PlanetView instance;

    NovaTerrain.Ground ground;
    Transform root;
    Vector3d reference;
    readonly Node[] roots = new Node[6];
    readonly Dictionary<Native.Key, Node> asked = new Dictionary<Native.Key, Node>();
    readonly List<Native.Key> stale = new List<Native.Key>();
    List<Patch> shown = new List<Patch>(), before = new List<Patch>();
    Material material;
    bool covered;

    Vector3d eye;
    Vector3 forward;
    double horizon;
    float now;
    int frame, waitingFor;
    bool sweep;

    // For the test hooks.
    internal sealed class Figures {
      public int Frames, Uploads, Built, Released, Failed;
      public double Ms, WorstMs, UploadMs, WorstUploadMs, SelectMs, BuildMs, WorstBuildMs;
      public long Garbage;
      public readonly float[] Samples = new float[4096];
      public long HeightCalls = NovaTerrain.HeightCalls, HeightTicks = NovaTerrain.HeightTicks;
      public int Coarser, MostDrawn, MostHeld;
      public float Since, FirstViewS = -1f, OpenedAt;
    }
    internal Figures figures = new Figures();
    readonly Stopwatch clock = new Stopwatch();

    public static void Install(GameObject on) {
      if (NovaTerrain.On && instance == null) instance = on.AddComponent<PlanetView>();
    }
    internal static PlanetView Instance => instance;

    // Whether Nova's surface is drawn over all of `body` that can be seen.
    public static bool Covers(CelestialBody body) =>
      instance != null && instance.covered && instance.ground != null && instance.ground.Body == body && !MapView.MapIsEnabled;

    static Camera Eye() {
      if (HighLogic.LoadedSceneIsFlight) return FlightCamera.fetch != null ? FlightCamera.fetch.mainCamera : null;
      return HighLogic.LoadedScene == GameScenes.SPACECENTER ? Camera.main : null;
    }

    void LateUpdate() {
      clock.Restart();
      long memory = GC.GetTotalMemory(false);
      Camera camera = Eye();
      if (camera != null) HoldCamera();
      NovaTerrain.Ground at = camera != null && FlightGlobals.fetch != null ? NovaTerrain.Of(FlightGlobals.currentMainBody) : null;
      if (at != null) {
        Vector3d from = InBody(at.Body, camera.transform.position);
        double d = from.magnitude, r = at.Info.Radius;
        if (d * d - r * r > FarthestM * FarthestM) at = null;
        else if (at == ground) eye = from;
      }
      if (at != ground) Open(at, camera);
      if (ground == null || MapView.MapIsEnabled) return;
      Look(camera);
      Place();
      Collect();
      double beforeSelect = clock.Elapsed.TotalMilliseconds;
      Select();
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

    void OnApplicationQuit() {
      Open(null, null);
      NovaTerrain.Close();
    }

    // A world position about the body's centre in its turning axes, as the
    // PQS has them (+Y north), m.
    static Vector3d InBody(CelestialBody body, Vector3d world) => body.BodyFrame.WorldToLocal((world - body.position).xzy).xzy;
    static Vector3d InWorld(CelestialBody body, Vector3d local) => body.BodyFrame.LocalToWorld(local.xzy).xzy + body.position;

    void Open(NovaTerrain.Ground to, Camera camera) {
      if (ground != null) {
        foreach (Node n in asked.Values) Native.nt_cancel(ground.Handle, n.Key);
        asked.Clear();
        shown.Clear();
        before.Clear();
        for (int f = 0; f < 6; f++) { Drop(roots[f]); roots[f] = null; }
        Log.Info("terrain: " + ground.Body.bodyName + " is no longer drawn");
      }
      ground = to;
      covered = false;
      if (to == null) return;
      if (material == null) material = GroundMaterial.Make();
      if (root == null) {
        root = new GameObject("Nova terrain").transform;
        DontDestroyOnLoad(root.gameObject);
      }
      eye = reference = InBody(to.Body, camera.transform.position);
      for (uint f = 0; f < 6; f++) roots[f] = At(new Native.Key { Face = f });
      figures = new Figures { OpenedAt = Time.realtimeSinceStartup, Since = Time.realtimeSinceStartup };
      Log.Info("terrain: drawing " + to.Body.bodyName);
    }

    // nova_terrain's cube-sphere (sphere.rs, FACES), y and z swapped.
    static readonly Vector3d[] FaceCentre = { new Vector3d(1, 0, 0), new Vector3d(-1, 0, 0), new Vector3d(0, 1, 0), new Vector3d(0, -1, 0), new Vector3d(0, 0, 1), new Vector3d(0, 0, -1) };
    static readonly Vector3d[] FaceX = { new Vector3d(0, 0, 1), new Vector3d(0, 0, -1), new Vector3d(1, 0, 0), new Vector3d(-1, 0, 0), new Vector3d(0, 1, 0), new Vector3d(0, -1, 0) };
    static readonly Vector3d[] FaceY = { new Vector3d(0, -1, 0), new Vector3d(0, -1, 0), new Vector3d(0, 0, -1), new Vector3d(0, 0, -1), new Vector3d(-1, 0, 0), new Vector3d(-1, 0, 0) };

    Node At(Native.Key k) {
      double n = 1u << (int)k.Level;
      double u = (2.0 * k.X + 1.0) / n - 1.0, v = (2.0 * k.Y + 1.0) / n - 1.0;
      return new Node {
        Key = k,
        Middle = (FaceCentre[k.Face] + FaceX[k.Face] * u + FaceY[k.Face] * v).normalized * ground.Info.Radius,
        Side = 2.0 / n * ground.Info.Radius,
        WantedAt = Time.realtimeSinceStartup,
      };
    }

    void Look(Camera camera) {
      forward = Quaternion.Inverse(ground.Body.bodyTransform.rotation) * camera.transform.forward;
      double r = ground.Info.Radius, lowest = r - ground.Info.MaxRelief, highest = r + ground.Info.MaxRelief, d = eye.magnitude;
      horizon = Math.Sqrt(Math.Max(0.0, d * d - lowest * lowest)) + Math.Sqrt(highest * highest - lowest * lowest);
      now = Time.realtimeSinceStartup;
      frame++;
    }

    void Place() {
      // Patches about a point near the camera: near enough that a metre is
      // exact to a tenth of a millimetre where it can be seen to be.
      double above = Math.Max(0.0, eye.magnitude - ground.Info.Radius);
      if ((eye - reference).sqrMagnitude > Math.Pow(Math.Max(1000.0, above * 0.1), 2)) {
        reference = eye;
        foreach (Node n in roots) Rebase(n);
      }
      Vector3 at = InWorld(ground.Body, reference);
      Quaternion turned = ground.Body.bodyTransform.rotation;
      if (root.position != at || root.rotation != turned) root.SetPositionAndRotation(at, turned);
    }

    void Rebase(Node n) {
      if (n == null) return;
      if (n.Patch != null) n.Patch.Transform.localPosition = n.Patch.Centre - reference;
      if (n.Children != null) foreach (Node c in n.Children) Rebase(c);
    }

    // Built meshes into Unity, as many as the budget allows, one at least.
    void Collect() {
      double start = clock.Elapsed.TotalMilliseconds, spent = 0.0;
      while (spent < UploadBudgetMs && Native.nt_poll(ground.Handle, out Native.MeshView view)) {
        if (asked.TryGetValue(view.Key, out Node node)) {
          asked.Remove(view.Key);
          node.Asked = false;
          if (view.VertexCount == 0) {
            node.Failed = true;
            figures.Failed++;
            Log.Error("terrain: patch " + view.Key + " of " + ground.Body.bodyName + " could not be built");
          } else {
            node.Patch = PatchPool.Make(ref view, root, material);
            node.Patch.Transform.localPosition = node.Patch.Centre - reference;
            node.Middle = node.Patch.Centre;
            figures.Uploads++;
          }
        }
        figures.Built++;
        figures.BuildMs += view.BuildMs;
        figures.WorstBuildMs = Math.Max(figures.WorstBuildMs, view.BuildMs);
        Native.nt_release(ground.Handle, view.MeshId);
        double t = clock.Elapsed.TotalMilliseconds - start;
        figures.WorstUploadMs = Math.Max(figures.WorstUploadMs, t - spent);
        spent = t;
      }
      figures.UploadMs += spent;
    }

    void Select() {
      List<Patch> last = before;
      before = shown;
      shown = last;
      shown.Clear();
      waitingFor = 0;
      sweep = frame % 30 == 0;
      bool whole = true;
      foreach (Node n in roots) {
        n.WantedAt = now;
        if (Hidden(n)) continue;
        if (n.Patch == null) { Ask(n, 1e9f); whole = false; continue; }
        Visit(n, (eye - n.Middle).magnitude, 0f);
      }
      // Shown before the old are hidden: a frame never has neither.
      foreach (Patch p in shown) { PatchPool.Show(p, true); p.Kept = frame; }
      foreach (Patch p in before) if (p.Kept != frame) PatchPool.Show(p, false);
      covered = whole;
      if (waitingFor == 0 && whole && figures.FirstViewS < 0f) figures.FirstViewS = now - figures.OpenedAt;
      // What was asked for and is no longer wanted.
      stale.Clear();
      foreach (KeyValuePair<Native.Key, Node> kv in asked)
        if (kv.Value.AskedIn != frame && Native.nt_cancel(ground.Handle, kv.Key)) stale.Add(kv.Key);
      foreach (Native.Key k in stale) { asked[k].Asked = false; asked.Remove(k); }
      if (sweep) foreach (Node n in roots) Sweep(n);
    }

    // Whether all of a patch is beyond the horizon.
    bool Hidden(Node n) {
      double reach = n.Side * 0.75 + ground.Info.MaxRelief * (n.Patch == null ? 1.0 : 0.0) + (n.Key.Level < 8 ? 2000.0 : n.Side * 0.5);
      return (eye - n.Middle).magnitude - reach > horizon;
    }

    // `n` is built and can be seen; `d` from the eye. `morph`: how much of
    // its parent's shape it has.
    void Visit(Node n, double d, float morph) {
      n.WantedAt = now;
      bool split = n.Key.Level < ground.Info.MaxLevel && (n.Key.Level < 2 || d < n.Side * (n.Children != null ? JoinAt : SplitAt) + (n.Key.Level < 7 ? n.Side * 0.5 : 0.0));
      if (split) {
        if (n.Children == null) {
          uint x = n.Key.X * 2, y = n.Key.Y * 2, l = n.Key.Level + 1, f = n.Key.Face;
          n.Children = new[] {
            At(new Native.Key { Face = f, Level = l, X = x, Y = y }), At(new Native.Key { Face = f, Level = l, X = x + 1, Y = y }),
            At(new Native.Key { Face = f, Level = l, X = x, Y = y + 1 }), At(new Native.Key { Face = f, Level = l, X = x + 1, Y = y + 1 }),
          };
        }
        bool all = true;
        foreach (Node c in n.Children) {
          c.WantedAt = now;
          if (c.Patch != null || Hidden(c)) continue;
          all = false;
          if (c.Failed) continue;
          Vector3d v = c.Middle - eye;
          double away = v.magnitude;
          // The largest on the screen first, those behind the camera last.
          float p = (float)(c.Side / Math.Max(away, c.Side * 0.1));
          if (Vector3.Dot(forward, v) < 0.3 * away - c.Side) p *= 0.25f;
          Ask(c, p);
        }
        if (all) {
          double share = d / n.Side - (n.Key.Level < 7 ? 0.5 : 0.0);
          float m = (float)Math.Max(0.0, Math.Min(1.0, (share - MorphFrom) / (SplitAt - MorphFrom)));
          foreach (Node c in n.Children) if (!Hidden(c)) Visit(c, (eye - c.Middle).magnitude, m);
          return;
        }
      }
      PatchPool.SetMorph(n.Patch, morph);
      shown.Add(n.Patch);
    }

    void Ask(Node n, float priority) {
      waitingFor++;
      n.AskedIn = frame;
      // The queue is told again now and then: the camera moves.
      if (n.Asked && frame % 10 != 0) return;
      if (!Native.nt_request(ground.Handle, n.Key, priority)) { n.Failed = true; return; }
      if (n.Asked) return;
      n.Asked = true;
      asked[n.Key] = n;
    }

    // Lets go of children nobody wanted for a while.
    void Sweep(Node n) {
      if (n.Children == null) return;
      bool wanted = false;
      foreach (Node c in n.Children) { Sweep(c); wanted |= now - c.WantedAt < KeepS || c.Asked; }
      if (wanted) return;
      foreach (Node c in n.Children) Drop(c);
      n.Children = null;
    }

    void Drop(Node n) {
      if (n == null) return;
      if (n.Children != null) foreach (Node c in n.Children) Drop(c);
      n.Children = null;
      if (n.Patch == null) return;
      PatchPool.Free(n.Patch);
      n.Patch = null;
      figures.Released++;
    }

    // ---- TEST HOOKS ONLY (op=planet, op=planet_look) --------------------------

    // Holds the flight camera at a place over the ground: latitude,
    // longitude, metres above the ground, heading and pitch, degrees; then
    // falling (to 2 m) and going east at so many m/s.
    // Keep the vessel near the place: KSP's world origin is at the vessel, and
    // a camera hundreds of kilometres from it has holes in the ground some
    // 400 m away, where its near camera ends (single precision against a near
    // plane of 0.21 m). A player's camera is always beside the vessel.
    static double[] look;
    internal static object HookLook(double latitude, double longitude, double above, double heading, double pitch, double fall, double along, bool on) {
      look = on ? new[] { latitude, longitude, above, heading, pitch, fall, along } : null;
      if (on) FlightCamera.fetch.DeactivateUpdate(); else FlightCamera.fetch.ActivateUpdate();
      return true;
    }

    static void HoldCamera() {
      if (look == null || !HighLogic.LoadedSceneIsFlight) return;
      CelestialBody body = FlightGlobals.currentMainBody;
      const double rad = Math.PI / 180.0;
      look[2] = Math.Max(Math.Min(look[2], 2.0), look[2] - look[5] * Time.unscaledDeltaTime);
      look[1] += look[6] * Time.unscaledDeltaTime / body.Radius / rad;
      Vector3d up = new Vector3d(Math.Cos(look[0] * rad) * Math.Cos(look[1] * rad), Math.Sin(look[0] * rad), Math.Cos(look[0] * rad) * Math.Sin(look[1] * rad));
      double r = body.pqsController.GetSurfaceHeight(up) + look[2];
      Vector3d north = (Vector3d.up - up * up.y).normalized, east = new Vector3d(-Math.Sin(look[1] * rad), 0.0, Math.Cos(look[1] * rad));
      Vector3d ahead = (north * Math.Cos(look[3] * rad) + east * Math.Sin(look[3] * rad)) * Math.Cos(look[4] * rad) + up * Math.Sin(look[4] * rad);
      Vector3d at = InWorld(body, up * r);
      Quaternion turned = body.bodyTransform.rotation;
      FlightCamera.fetch.transform.SetPositionAndRotation(at, Quaternion.LookRotation(turned * (Vector3)ahead, turned * (Vector3)up));
    }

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

    static double Share(Figures f, double share) {
      int n = Math.Min(f.Frames, f.Samples.Length);
      if (n == 0) return 0.0;
      var sorted = new float[n];
      Array.Copy(f.Samples, sorted, n);
      Array.Sort(sorted);
      return sorted[Math.Min(n - 1, (int)(share * n))];
    }

    internal static object Hook(bool reset) {
      PlanetView v = instance;
      if (v == null) return null;
      if (v.ground == null) return new Dictionary<string, object> { ["body"] = null };
      Figures f = v.figures;
      Native.nt_stats(v.ground.Handle, out Native.Stats s);
      long triangles = 0, bytes = 0;
      int held = 0;
      int[] levels = new int[v.ground.Info.MaxLevel + 1];
      foreach (Patch p in v.shown) triangles += p.Triangles;
      void Walk(Node n) {
        if (n == null) return;
        if (n.Patch != null) { held++; bytes += n.Patch.Bytes; if (n.Patch.Shown) levels[n.Key.Level]++; }
        if (n.Children != null) foreach (Node c in n.Children) Walk(c);
      }
      foreach (Node n in v.roots) Walk(n);
      double frames = Math.Max(1, f.Frames), seconds = Math.Max(1e-3, Time.realtimeSinceStartup - f.Since);
      var answer = new Dictionary<string, object> {
        ["body"] = v.ground.Body.bodyName, ["covered"] = v.covered, ["waiting_for"] = v.waitingFor,
        ["altitude_m"] = v.eye.magnitude - v.ground.Info.Radius,
        ["drawn"] = v.shown.Count, ["held"] = held, ["triangles"] = triangles, ["mesh_mb"] = bytes / 1e6,
        ["levels"] = string.Join(" ", Array.ConvertAll(levels, l => l.ToString())),
        ["seconds"] = seconds, ["frames"] = f.Frames, ["ms_a_frame"] = f.Ms / frames, ["worst_ms"] = f.WorstMs,
        ["median_ms"] = Share(f, 0.5), ["ms_95"] = Share(f, 0.95), ["most_drawn"] = f.MostDrawn, ["frames_waiting"] = f.Coarser,
        ["height_calls_a_frame"] = (NovaTerrain.HeightCalls - f.HeightCalls) / frames,
        ["height_ms_a_frame"] = (NovaTerrain.HeightTicks - f.HeightTicks) * 1e3 / Stopwatch.Frequency / frames,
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
