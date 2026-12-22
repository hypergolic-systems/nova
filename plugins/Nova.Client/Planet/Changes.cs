using System;
using System.Collections.Generic;
using Nova.Client.Viewer;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client.Planet {

  // The changes to the ground the server sends (TerrainEdits), and the
  // planet's cave, as PlanetView draws them. What is swapped when is
  // GroundChanges'.
  sealed partial class PlanetView {
    // Every edit there is, by body, as the server last said. Kept apart from
    // the globes: the first list comes before KSP has its bodies.
    static readonly Dictionary<uint, List<KeyValuePair<byte[], ulong>>> edits = new Dictionary<uint, List<KeyValuePair<byte[], ulong>>>();
    static readonly List<KeyValuePair<byte[], ulong>> nothing = new List<KeyValuePair<byte[], ulong>>();
    // Above all a view asks for but its roots.
    const float ChangePriority = 1e7f;

    readonly List<PatchNode> outdated = new List<PatchNode>(), swapped = new List<PatchNode>();

    // A list replaces the one before, whatever its revision: they come in
    // order, and are compared by what is in them.
    public static void OnEdits(P.TerrainEdits list) {
      if (!NovaTerrain.On) return;
      edits.Clear();
      foreach (P.GroundChange e in list.Edits) {
        if (e.Edit == null || e.Edit.Length != Native.EditBytes) { Log.Error("terrain: a change to the ground of " + (e.Edit?.Length ?? 0) + " bytes is not one"); continue; }
        if (!edits.TryGetValue(e.Body, out var of)) edits[e.Body] = of = new List<KeyValuePair<byte[], ulong>>();
        of.Add(new KeyValuePair<byte[], ulong>(e.Edit, e.Tick));
      }
      if (instance != null) foreach (Globe g in instance.globes) instance.Change(g);
    }

    // What taking in new lists took since the last frame was drawn, ms: it is
    // done as messages come, before LateUpdate, in the same frame.
    double listMs;
    readonly System.Diagnostics.Stopwatch listClock = new System.Diagnostics.Stopwatch();

    void Change(Globe g) {
      listClock.Restart();
      int entries = record?.Count ?? 0;
      TakeIn(g);
      double ms = listClock.Elapsed.TotalMilliseconds;
      listMs += ms;
      if (record != null && record.Count > entries) record[entries].List = ms;
    }

    void TakeIn(Globe g) {
      if (!edits.TryGetValue((uint)g.Ground.Body.flightGlobalsIndex, out var list)) list = nothing;
      var bytes = new byte[list.Count * Native.EditBytes];
      for (int i = 0; i < list.Count; i++) Buffer.BlockCopy(list[i].Key, 0, bytes, i * Native.EditBytes, Native.EditBytes);
      if (!Native.Edit(g.Ground.Handle, bytes)) {
        Log.Error("terrain: the changes to " + g.Ground.Body.bodyName + "'s ground were refused by Nova's terrain library; it is drawn without them");
        return;
      }
      g.Ground.Forget();
      if (Stop(g)) Request(g, (Node)g.Tree.Cave, ChangePriority);
      if (!g.Changes.Set(list, outdated)) return;
      foreach (Node n in outdated) {
        if (n.Next != null) PatchPool.Free(n.Next);
        n.Next = null;
        if (n.Built || n == g.Tree.Cave) Request(g, n, ChangePriority);
      }
      if (record != null) record.Add(new Entry { Body = g.Ground.Body.bodyName, From = record.CommandAt, Listed = Time.realtimeSinceStartup, Patches = g.Changes.Missing, Tick = Latest(list) });
    }

    static ulong Latest(List<KeyValuePair<byte[], ulong>> list) {
      ulong t = 0;
      foreach (var e in list) t = Math.Max(t, e.Value);
      return t;
    }

    // Whether a mesh of it is on its way for a change, so that nobody looks
    // whether the view wants it.
    static bool Changing(Globe g, PatchNode n) => n.Change != null && (n.Built || n == g.Tree.Cave);

    // The changes that are ready and due in this frame are drawn in it.
    void Swap(Globe g) {
      if (g.Changes.Waiting == 0) return;
      // The tick the vessels are drawn at. With no stream there is no vessel.
      double tick = NovaClient.Instance.ShownTick;
      record?.Look(g.Changes.Missing);
      int before = g.Changes.Waiting;
      g.Changes.Swap(tick, swapped);
      foreach (Node n in swapped) Take(g, n);
      if (g.Changes.Waiting < before) {
        g.Ground.Forget();
        record?.Drawn(swapped.Count, tick);
      }
    }

    // `n`'s new mesh for its old.
    static void Take(Globe g, Node n) {
      // It could not be built: what there was stays.
      if (n.Next == null) return;
      if (n.Patch != null) PatchPool.Free(n.Patch);
      n.Patch = n.Next;
      n.Next = null;
      n.Middle = V(n.Patch.Centre);
      n.ErrorM = n.NextErrorM;
      n.Deep = Sea.IsDeep(n.Patch);
      n.Built = true;
      if (n != g.Tree.Cave) return;
      g.Openings = g.NextOpenings;
      g.NextOpenings = null;
      g.Tree.SetOpenings(g.Openings, null);
    }

    static void FindCave(Globe g) {
      if (Native.nt_volumes(g.Ground.Handle, out Native.Volume cave, 1) == 0) return;
      g.Tree.Cave = new Node { Key = new PatchKey(Native.CaveFace, 0, 0, 0) };
      var mouth = new Vector3d(cave.OpeningX, cave.OpeningZ, cave.OpeningY);
      g.Tree.Mouth = V(mouth * g.Ground.Radius(mouth));
      g.Openings = Native.Openings(g.Ground.Handle);
      g.Tree.SetOpenings(g.Openings, null);
    }

    // Metres the camera keeps off a cave's rock.
    const double CameraClear = 0.6;

    // Stock's camera knows of no roof or walls: looking at a vessel in a cave
    // it comes in as far as it can see it from. Stock moves it out again from
    // where it is, a little each frame.
    static void KeepInCave(Globe g) {
      if (g == null || !g.Tree.Opened || HeldCamera.On || !HighLogic.LoadedSceneIsFlight) return;
      Transform at = FlightCamera.fetch.transform, pivot = at.parent;
      if (pivot == null) return;
      Vector3d from = InBody(g.Ground.Body, pivot.position), to = InBody(g.Ground.Body, at.position);
      double way = Native.OpenWay(g.Ground.Handle, from, to, CameraClear);
      if (way < 1.0) at.position = Vector3.Lerp(pivot.position, at.position, (float)way);
    }

    // ---- TEST HOOKS ONLY (op=terrain_edit, op=terrain_changes) ----------------

    sealed class Entry {
      public string Body;
      // When the command was sent (0: not from here), the list came, the last
      // patch was made and it was drawn, s; the longest frame between the
      // first and the last, the most of our own work in one, and how much of
      // that was taking in the list, ms.
      public float From, Listed, Ready, Drawn, Frame;
      public double Own, List, ShownTick;
      public int Patches, Swapped, Frames;
      public ulong Tick;
    }
    sealed class Record : List<Entry> {
      public float CommandAt;
      public void Look(int missing) {
        foreach (Entry c in this) if (c.Drawn == 0f && c.Ready == 0f && missing == 0) c.Ready = Time.realtimeSinceStartup;
      }
      public void Frame(double own) {
        foreach (Entry c in this) if (c.Drawn == 0f) { c.Frame = Mathf.Max(c.Frame, Time.unscaledDeltaTime); c.Own = Math.Max(c.Own, own); c.Frames++; }
      }
      public void Drawn(int patches, double tick) {
        foreach (Entry c in this) if (c.Drawn == 0f) { c.Drawn = Time.realtimeSinceStartup; c.Swapped = patches; c.ShownTick = tick; }
      }
    }
    static Record record;

    public static object HookChanges() {
      if (record == null) record = new Record();
      var all = new List<object>();
      foreach (Entry c in record) {
        float from = c.From > 0f ? c.From : c.Listed;
        all.Add(new Dictionary<string, object> {
          ["body"] = c.Body, ["tick"] = c.Tick, ["shown_tick"] = c.ShownTick, ["patches"] = c.Patches, ["swapped"] = c.Swapped,
          ["list_ms"] = (c.Listed - from) * 1e3, ["ready_ms"] = c.Ready == 0f ? -1 : (c.Ready - from) * 1e3, ["drawn_ms"] = c.Drawn == 0f ? -1 : (c.Drawn - from) * 1e3,
          ["frames"] = c.Frames, ["longest_frame_ms"] = c.Frame * 1e3, ["most_own_ms"] = c.Own, ["take_in_ms"] = c.List,
        });
      }
      record.Clear();
      record.CommandAt = 0f;
      return all;
    }
    // A change is asked of the server now.
    public static void HookAsked() {
      HookChanges();
      record.CommandAt = Time.realtimeSinceStartup;
    }

    // How far each corner of the vessel's colliders is above the ground as it
    // is drawn under it: the least, m, and what it stands on there.
    public static object HookStand(Vessel vessel) {
      PlanetView v = instance;
      if (v == null || v.ground == null || vessel == null) return null;
      if (!PatchPool.Readable) throw new InvalidOperationException("the meshes cannot be read back: start KSP with NOVA_TERRAIN_READABLE=1");
      Vector3d centre = v.ground.Body.position, up = ((Vector3d)vessel.transform.position - centre).normalized;
      Vector3d x = Vector3d.Cross(up, Math.Abs(up.y) < 0.9 ? Vector3d.up : Vector3d.right).normalized, y = Vector3d.Cross(up, x), at = vessel.transform.position;
      // In metres from the vessel: along two level ways and up.
      Vector3d Level(Vector3d p) { p -= at; return new Vector3d(Vector3d.Dot(p, x), Vector3d.Dot(p, y), Vector3d.Dot(p, up)); }
      var corners = new List<Vector3d>();
      foreach (Part part in vessel.parts)
        foreach (Collider c in part.GetComponentsInChildren<Collider>()) {
          if (c.isTrigger || !c.enabled) continue;
          if (c is MeshCollider m && m.sharedMesh != null && m.sharedMesh.isReadable) foreach (Vector3 p in m.sharedMesh.vertices) corners.Add(Level(c.transform.TransformPoint(p)));
          else if (c is BoxCollider b) for (int i = 0; i < 8; i++) corners.Add(Level(c.transform.TransformPoint(b.center + Vector3.Scale(b.size * 0.5f, new Vector3((i & 1) * 2 - 1, (i >> 1 & 1) * 2 - 1, (i >> 2) * 2 - 1)))));
          else if (c is CapsuleCollider || c is SphereCollider) { Vector3 low = c.ClosestPoint(c.bounds.center - (Vector3)up * 100f); corners.Add(Level(low)); }
        }
      double least = double.MaxValue;
      string on = "nothing";
      int over = 0;
      double wide = 0;
      foreach (Vector3d c in corners) wide = Math.Max(wide, Math.Sqrt(c.x * c.x + c.y * c.y));
      foreach (Patch p in v.shown) {
        if (p.Mesh == null || Vector3.Distance(p.Renderer.bounds.ClosestPoint(at), at) > wide + 30) continue;
        Vector3[] vertices = p.Mesh.vertices;
        int[] t = p.Mesh.triangles;
        bool cave = p.Triangles > 100000 || p.Level == 0;
        Matrix4x4 m = p.Transform.localToWorldMatrix;
        var level = new Vector3d[vertices.Length];
        for (int i = 0; i < level.Length; i++) level[i] = Level(m.MultiplyPoint3x4(vertices[i]));
        for (int k = 0; k < t.Length; k += 3) {
          if (!cave && Math.Max(t[k], Math.Max(t[k + 1], t[k + 2])) >= 33 * 33) continue;
          Vector3d A = level[t[k]], B = level[t[k + 1]], C = level[t[k + 2]];
          if (Math.Min(A.x, Math.Min(B.x, C.x)) > wide || Math.Max(A.x, Math.Max(B.x, C.x)) < -wide || Math.Min(A.y, Math.Min(B.y, C.y)) > wide || Math.Max(A.y, Math.Max(B.y, C.y)) < -wide) continue;
          double det = (B.x - A.x) * (C.y - A.y) - (B.y - A.y) * (C.x - A.x);
          if (Math.Abs(det) < 1e-9) continue;
          foreach (Vector3d c in corners) {
            double s = ((c.x - A.x) * (C.y - A.y) - (c.y - A.y) * (C.x - A.x)) / det, u = ((B.x - A.x) * (c.y - A.y) - (B.y - A.y) * (c.x - A.x)) / det;
            if (s < 0 || u < 0 || s + u > 1) continue;
            double off = c.z - (A.z * (1 - s - u) + B.z * s + C.z * u);
            // A roof, or a floor far under.
            if (off < -2.0) continue;
            over++;
            if (off < least) { least = off; on = cave ? "the cave" : "level " + p.Level; }
          }
        }
      }
      return new Dictionary<string, object> { ["gap_m"] = over > 0 ? least : double.NaN, ["on"] = on, ["corners"] = corners.Count, ["corners_over_ground"] = over };
    }
  }
}
