using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // Each simulated part's mesh assembly, as KSP built it (aero.md AERO-2;
  // proto/nova_control.proto, PartMeshes): which meshes make the part, from
  // which model file and object, and where each sits in the part's axes.
  // The server reads the triangles from the model files itself; a mesh with
  // no file (made at run time by a mod, or skinned, which KSP poses) is
  // sent as triangles. Facts only: which meshes the server uses (colliders
  // or renderers) is the server's choice (meshes::choose).
  static class PartMeshes {
    // Where a mesh of KSP's model database is: the model's URL, the child
    // indices from its root object, and its index among the object's
    // components of its kind.
    sealed class Where {
      public string Url;
      public uint[] Path;
      public uint Component;
    }

    // The database's meshes by identity. A part's prefab is an instance of
    // the database's models, and `Object.Instantiate` keeps `sharedMesh`,
    // so a prefab's mesh is the database's own object.
    static readonly Dictionary<Mesh, Where> renderers = new Dictionary<Mesh, Where>();
    static readonly Dictionary<Mesh, Where> skinned = new Dictionary<Mesh, Where>();
    static readonly Dictionary<Mesh, Where> meshColliders = new Dictionary<Mesh, Where>();
    // The database's models by URL, for primitive colliders, which have no
    // mesh to find them by.
    static readonly Dictionary<string, GameObject> models = new Dictionary<string, GameObject>();
    static bool indexed;

    // What a placement's triangles are made from, to answer SendMeshes.
    sealed class Source {
      public P.MeshKind Kind;
      public Mesh Mesh;          // a renderer's or mesh collider's mesh
      public Vector3 Center;     // a box collider
      public Vector3 Size;
      public Matrix4x4 ToPart;   // the mesh's space to the part's axes
    }

    // One part's report, per state, as sent, with what each placement is.
    sealed class Entry {
      public readonly List<P.PartMeshes> States = new List<P.PartMeshes>();
      public readonly List<List<Source>> Sources = new List<List<Source>>();
      // A landing leg's sliding strut: the object it hangs from, or null.
      public string Strut;
    }

    static readonly Dictionary<string, Entry> reports = new Dictionary<string, Entry>();

    // proto/nova_control.proto, PartMeshes: the most placements a part may
    // have in one state.
    const int MaxMeshesPerPart = 256;

    // Index KSP's model database, once per KSP session: every model is a
    // `GameObject` named by its URL, its objects in the file's order.
    public static void Index() {
      if (indexed) return;
      int count = 0;
      foreach (GameObject model in GameDatabase.Instance.databaseModel) {
        if (model == null) continue;
        try {
          if (!models.ContainsKey(model.name)) models[model.name] = model;
          Walk(model.transform, model.name, new List<uint>());
          count++;
        } catch (Exception e) {
          // Its meshes are sent as triangles; the rest of the index stands.
          Log.Error("could not index the meshes of model " + model.name + ": " + e);
        }
      }
      indexed = true;
      Log.Info("indexed the meshes of " + count + " model(s): " + renderers.Count + " renderer, " + skinned.Count + " skinned, " + meshColliders.Count + " collider mesh(es)");
    }

    static void Walk(Transform t, string url, List<uint> path) {
      uint[] at = path.ToArray();
      MeshFilter filter = t.GetComponent<MeshFilter>();
      if (filter != null && filter.sharedMesh != null && !renderers.ContainsKey(filter.sharedMesh))
        renderers[filter.sharedMesh] = new Where { Url = url, Path = at, Component = 0 };
      SkinnedMeshRenderer skin = t.GetComponent<SkinnedMeshRenderer>();
      if (skin != null && skin.sharedMesh != null && !skinned.ContainsKey(skin.sharedMesh))
        skinned[skin.sharedMesh] = new Where { Url = url, Path = at, Component = 0 };
      MeshCollider[] colliders = t.GetComponents<MeshCollider>();
      for (int i = 0; i < colliders.Length; i++) {
        Mesh mesh = colliders[i].sharedMesh;
        if (mesh != null && !meshColliders.ContainsKey(mesh))
          meshColliders[mesh] = new Where { Url = url, Path = at, Component = (uint)i };
      }
      for (int i = 0; i < t.childCount; i++) {
        path.Add((uint)i);
        Walk(t.GetChild(i), url, path);
        path.RemoveAt(path.Count - 1);
      }
    }

    // The reports made so far, by part name (for the test hooks).
    public static IEnumerable<KeyValuePair<string, List<P.PartMeshes>>> Reports() {
      foreach (var entry in reports) yield return new KeyValuePair<string, List<P.PartMeshes>>(entry.Key, entry.Value.States);
    }

    public static bool Has(string part) => reports.ContainsKey(part);

    public static List<P.PartMeshes> Reported(string part) => reports.TryGetValue(part, out Entry e) ? e.States : null;

    // The prefab's mesh assembly as it is now (base variant applied,
    // shrouds off): FIXED, or for a part that deploys FOLDED at the start
    // of its animation and EXTENDED at its end (both at the rest pose if
    // the animation was not found). Kept for SendMeshes and a reconnect.
    public static List<P.PartMeshes> Report(Part prefab, string name, string variant, bool deploys, Animation animation, string clip, string strut = null) {
      Index();
      var entry = new Entry { Strut = strut };
      AnimationClip c = animation != null && !string.IsNullOrEmpty(clip) ? animation.GetClip(clip) : null;
      Transform part = prefab.transform;
      if (!deploys) {
        Describe(part, part, Matrix4x4.identity, name, variant, P.ShapeState.ShapeStateFixed, entry);
      } else if (c == null) {
        Describe(part, part, Matrix4x4.identity, name, variant, P.ShapeState.ShapeStateFolded, entry);
        Describe(part, part, Matrix4x4.identity, name, variant, P.ShapeState.ShapeStateExtended, entry);
      } else {
        Deployed(prefab, name, variant, animation, c, entry);
      }
      reports[name] = entry;
      return entry.States;
    }

    // Both ends of the deploy animation.
    static void Deployed(Part prefab, string name, string variant, Animation animation, AnimationClip clip, Entry entry) {
      bool found = Sampled(prefab, name, animation, clip, (root, part, pre, sample) => {
        sample(0f);
        Describe(root, part, pre, name, variant, P.ShapeState.ShapeStateFolded, entry);
        sample(1f);
        Describe(root, part, pre, name, variant, P.ShapeState.ShapeStateExtended, entry);
      });
      if (found) return;
      Transform rest = prefab.transform;
      Describe(rest, rest, Matrix4x4.identity, name, variant, P.ShapeState.ShapeStateFolded, entry);
      Describe(rest, rest, Matrix4x4.identity, name, variant, P.ShapeState.ShapeStateExtended, entry);
    }

    // What is read of a model with its deploy clip held at shares of its
    // length: `root` the object read from, `part` the one whose activity is
    // not tested (null for a copy), `pre` from root's space to the part's
    // axes, `sample` the clip held at a share.
    public delegate void Reading(Transform root, Transform part, Matrix4x4 pre, Action<float> sample);

    // Read a part's model along its deploy clip. Sampled on the prefab; if that
    // moves nothing (a prefab is inactive), on an active copy of its model,
    // destroyed at once. The prefab is left as it was: a clip also writes
    // what is not a transform (objects on or off, components enabled,
    // materials, blend shapes), so it is sampled at its start again, then
    // every transform, object and component is put back as it was, even if
    // reading it throws. False if the clip's object is not in the model.
    public static bool Sampled(Part prefab, string name, Animation animation, AnimationClip clip, Reading read) {
      Transform part = prefab.transform;
      Snapshot rest = Take(part);
      bool moved;
      try {
        clip.SampleAnimation(animation.gameObject, clip.length);
        moved = rest.Moved();
        if (moved) read(part, part, Matrix4x4.identity, share => clip.SampleAnimation(animation.gameObject, share * clip.length));
      } finally {
        clip.SampleAnimation(animation.gameObject, 0f);
        rest.Restore();
      }
      if (moved) return true;
      Transform model = part.Find("model");
      List<int> toAnimation = model != null ? PathTo(model, animation.transform) : null;
      if (toAnimation == null) {
        Log.Warn("the deploy animation " + clip.name + " of " + name + " is not under its model; both of its shapes are its rest pose");
        return false;
      }
    // The copy's `model` stands where the prefab's does in the part.
      Matrix4x4 partFromModel = part.worldToLocalMatrix * model.localToWorldMatrix;
      GameObject copy = UnityEngine.Object.Instantiate(model.gameObject);
      try {
        copy.SetActive(true);
        Transform at = copy.transform;
        foreach (int i in toAnimation) at = at.GetChild(i);
        Snapshot copyRest = Take(copy.transform);
        clip.SampleAnimation(at.gameObject, clip.length);
        if (!copyRest.Moved()) Log.Warn("the deploy animation " + clip.name + " of " + name + " moves nothing; both of its shapes are its rest pose");
        read(copy.transform, null, partFromModel, share => clip.SampleAnimation(at.gameObject, share * clip.length));
      } finally {
        UnityEngine.Object.DestroyImmediate(copy);
      }
      return true;
    }

    static List<int> PathTo(Transform root, Transform t) {
      var path = new List<int>();
      for (; t != null && t != root; t = t.parent) path.Insert(0, t.GetSiblingIndex());
      return t == root ? path : null;
    }

    // Everything a clip may change under a part, as it was: each
    // transform's pose, each object's own activity, each component's
    // `enabled`.
    sealed class Snapshot {
      public readonly List<(Transform t, Vector3 position, Quaternion rotation, Vector3 scale, bool active)> Objects =
        new List<(Transform, Vector3, Quaternion, Vector3, bool)>();
      public readonly List<(Component c, bool enabled)> Components = new List<(Component, bool)>();

      public bool Moved() {
        foreach (var o in Objects)
          if (o.t.localPosition != o.position || o.t.localRotation != o.rotation || o.t.localScale != o.scale || o.t.gameObject.activeSelf != o.active) return true;
        foreach (var c in Components)
          if (Enabled(c.c) != c.enabled) return true;
        return false;
      }

      public void Restore() {
        foreach (var c in Components) SetEnabled(c.c, c.enabled);
        foreach (var o in Objects) {
          o.t.localPosition = o.position;
          o.t.localRotation = o.rotation;
          o.t.localScale = o.scale;
          if (o.t.gameObject.activeSelf != o.active) o.t.gameObject.SetActive(o.active);
        }
      }
    }

    static Snapshot Take(Transform root) {
      var snapshot = new Snapshot();
      foreach (Transform t in root.GetComponentsInChildren<Transform>(true)) {
        snapshot.Objects.Add((t, t.localPosition, t.localRotation, t.localScale, t.gameObject.activeSelf));
        foreach (Component c in t.GetComponents<Component>())
          if (c is Behaviour || c is Renderer || c is Collider) snapshot.Components.Add((c, Enabled(c)));
      }
      return snapshot;
    }

    static bool Enabled(Component c) =>
      c is Behaviour b ? b.enabled : c is Renderer r ? r.enabled : c is Collider k && k.enabled;

    static void SetEnabled(Component c, bool enabled) {
      if (c is Behaviour b) { if (b.enabled != enabled) b.enabled = enabled; }
      else if (c is Renderer r) { if (r.enabled != enabled) r.enabled = enabled; }
      else if (c is Collider k) { if (k.enabled != enabled) k.enabled = enabled; }
    }

    // Every active mesh under `root` in sibling order, depth first, each
    // object's renderer, skinned renderer and colliders in component order.
    // `part`: the transform whose activity is not tested (a prefab's own
    // object is inactive), or null to test none. `pre`: from root's space
    // to the part's axes, for a copy (identity for the prefab itself).
    static void Describe(Transform root, Transform part, Matrix4x4 pre, string name, string variant, P.ShapeState state, Entry entry) {
      var report = new P.PartMeshes { Name = name, Variant = variant ?? "", State = state };
      var sources = new List<Source>();
      Matrix4x4 toPart = pre * root.worldToLocalMatrix;
      var stack = new Stack<Transform>();
      stack.Push(root);
      var all = new List<Transform>();
      while (stack.Count > 0) {
        Transform t = stack.Pop();
        if (t != part && !t.gameObject.activeSelf) continue;
        all.Add(t);
        for (int i = t.childCount - 1; i >= 0; i--) stack.Push(t.GetChild(i));
      }
      // The model roots of this part, found from the meshes the database
      // knows: a primitive collider's object is found from them.
      var roots = new Dictionary<Transform, string>();
      foreach (Transform t in all) {
        Where w = null;
        MeshFilter f = t.GetComponent<MeshFilter>();
        if (f != null && f.sharedMesh != null) renderers.TryGetValue(f.sharedMesh, out w);
        SkinnedMeshRenderer s = t.GetComponent<SkinnedMeshRenderer>();
        if (w == null && s != null && s.sharedMesh != null) skinned.TryGetValue(s.sharedMesh, out w);
        if (w == null)
          foreach (MeshCollider mc in t.GetComponents<MeshCollider>())
            if (w == null && mc.sharedMesh != null) meshColliders.TryGetValue(mc.sharedMesh, out w);
        if (w == null) continue;
        Transform r = t;
        for (int i = 0; i < w.Path.Length && r != null; i++) r = r.parent;
        if (r != null && !roots.ContainsKey(r)) roots[r] = w.Url;
      }

      foreach (Transform t in all) {
        int before = report.Meshes.Count;
        Matrix4x4 m = toPart * t.localToWorldMatrix;
        int layer = t.gameObject.layer;
        MeshRenderer renderer = t.GetComponent<MeshRenderer>();
        MeshFilter filter = t.GetComponent<MeshFilter>();
        if (renderer != null && renderer.enabled && filter != null && filter.sharedMesh != null) {
          Mesh mesh = filter.sharedMesh;
          renderers.TryGetValue(mesh, out Where w);
          Add(report, sources, P.MeshKind.MeshKindRenderer, t, w, m, layer, false, mesh, Vector3.zero, Vector3.zero);
        }
        SkinnedMeshRenderer skin = t.GetComponent<SkinnedMeshRenderer>();
        if (skin != null && skin.enabled && skin.sharedMesh != null) {
          // Always triangles: KSP poses it, the file holds its bind pose.
          // Baking applies the renderer's scale, so the baked mesh is
          // placed by its position and rotation only.
          var baked = new Mesh();
          skin.BakeMesh(baked);
          Matrix4x4 at = toPart * Matrix4x4.TRS(t.position, t.rotation, Vector3.one);
          P.MeshTriangles triangles = baked.vertexCount > 0 ? Triangles(baked, at) : Triangles(skin.sharedMesh, m);
          if (baked.vertexCount == 0) Log.Info("the skinned mesh " + t.name + " of " + name + " did not bake; sent at its bind pose");
          UnityEngine.Object.DestroyImmediate(baked);
          report.Meshes.Add(new P.MeshPlacement { Kind = P.MeshKind.MeshKindSkinned, Triangles = triangles, Layer = layer, Object = t.name });
          sources.Add(null);
        }
        var counts = new Dictionary<P.MeshKind, uint>();
        foreach (Collider collider in t.GetComponents<Collider>()) {
          P.MeshKind kind = collider is MeshCollider ? P.MeshKind.MeshKindMeshCollider
            : collider is BoxCollider ? P.MeshKind.MeshKindBoxCollider
            : collider is SphereCollider ? P.MeshKind.MeshKindSphereCollider
            : collider is CapsuleCollider ? P.MeshKind.MeshKindCapsuleCollider
            : P.MeshKind.MeshKindUnspecified;
          if (kind == P.MeshKind.MeshKindUnspecified) continue;  // wheels
          counts.TryGetValue(kind, out uint index);
          counts[kind] = index + 1;
          if (!collider.enabled) continue;
          if (collider is MeshCollider mc) {
            if (mc.sharedMesh == null) continue;
            meshColliders.TryGetValue(mc.sharedMesh, out Where w);
            Add(report, sources, kind, t, w, m, layer, collider.isTrigger, mc.sharedMesh, Vector3.zero, Vector3.zero);
            continue;
          }
          Where where = Primitive(t, roots, collider, index);
          if (collider is BoxCollider box) {
            Add(report, sources, kind, t, where, m, layer, collider.isTrigger, null, box.center, box.size);
          } else if (where != null) {
            Add(report, sources, kind, t, where, m, layer, collider.isTrigger, null, Vector3.zero, Vector3.zero);
          } else {
            Log.Info("the " + kind + " collider of " + name + "'s " + t.name + " is in no model file; it is left out of its shape");
          }
        }
        if (entry.Strut != null && report.Meshes.Count > before && Under(t, root, entry.Strut))
          for (int i = before; i < report.Meshes.Count; i++) report.Meshes[i].Strut = true;
      }
      // The server refuses the report (proto: PartMeshes' limits); said
      // here too, so that KSP's log names the part.
      if (report.Meshes.Count > MaxMeshesPerPart)
        Log.Warn("the meshes of " + name + " (" + state + ") are " + report.Meshes.Count + " placements, more than the " + MaxMeshesPerPart + " the server takes");
      entry.States.Add(report);
      entry.Sources.Add(sources);
    }

    static bool Under(Transform t, Transform root, string name) {
      for (; t != null && t != root; t = t.parent) if (t.name == name) return true;
      return false;
    }

    // A primitive collider's place in a model file: the object's path from
    // its model's root, checked against the database's model (the same
    // collider, the same numbers). Null if it is not found there.
    static Where Primitive(Transform t, Dictionary<Transform, string> roots, Collider collider, uint index) {
      var path = new List<uint>();
      Transform at = t;
      string url = null;
      while (at != null) {
        if (roots.TryGetValue(at, out url)) break;
        path.Insert(0, (uint)at.GetSiblingIndex());
        at = at.parent;
      }
      if (url == null || !models.TryGetValue(url, out GameObject model)) return null;
      Transform o = model.transform;
      foreach (uint i in path) {
        if (i >= o.childCount) return null;
        o = o.GetChild((int)i);
      }
      bool same;
      switch (collider) {
        case BoxCollider box: {
            BoxCollider[] found = o.GetComponents<BoxCollider>();
            same = index < found.Length && found[index].center == box.center && found[index].size == box.size;
            break;
          }
        case SphereCollider sphere: {
            SphereCollider[] found = o.GetComponents<SphereCollider>();
            same = index < found.Length && found[index].center == sphere.center && found[index].radius == sphere.radius;
            break;
          }
        case CapsuleCollider capsule: {
            CapsuleCollider[] found = o.GetComponents<CapsuleCollider>();
            same = index < found.Length && found[index].center == capsule.center && found[index].radius == capsule.radius &&
              found[index].height == capsule.height && found[index].direction == capsule.direction;
            break;
          }
        default:
          same = false;
          break;
      }
      return same ? new Where { Url = url, Path = path.ToArray(), Component = index } : null;
    }

    // A placement: a file reference where the database has the mesh, else
    // its triangles in the part's axes.
    static void Add(P.PartMeshes report, List<Source> sources, P.MeshKind kind, Transform t, Where w, Matrix4x4 m, int layer, bool trigger, Mesh mesh, Vector3 center, Vector3 size) {
      var source = new Source { Kind = kind, Mesh = mesh, Center = center, Size = size, ToPart = m };
      var placement = new P.MeshPlacement { Kind = kind, Layer = layer, Trigger = trigger, Object = t.name };
      if (w != null) {
        placement.Model = w.Url;
        placement.Paths = w.Path;
        placement.Component = w.Component;
        placement.ToParts = Rows(m);
      } else {
        placement.Triangles = TrianglesOf(source);
      }
      report.Meshes.Add(placement);
      sources.Add(source);
    }

    static double[] Rows(Matrix4x4 m) {
      var rows = new double[12];
      for (int r = 0; r < 3; r++)
        for (int c = 0; c < 4; c++) rows[r * 4 + c] = m[r, c];
      return rows;
    }

    static P.MeshTriangles TrianglesOf(Source s) {
      if (s.Kind == P.MeshKind.MeshKindBoxCollider) return Box(s.Center, s.Size, s.ToPart);
      if (s.Mesh != null) return Triangles(s.Mesh, s.ToPart);
      // A sphere or a capsule: the server tessellates them from the file.
      return new P.MeshTriangles();
    }

    // A mesh's triangles (every submesh of triangles) in the part's axes.
    // Empty for a mesh whose data KSP cannot read.
    static P.MeshTriangles Triangles(Mesh mesh, Matrix4x4 toPart) {
      if (!mesh.isReadable) {
        Log.Info("the mesh " + mesh.name + " cannot be read");
        return new P.MeshTriangles();
      }
      Vector3[] vertices = mesh.vertices;
      var placed = new float[vertices.Length * 3];
      for (int i = 0; i < vertices.Length; i++) {
        Vector3 p = toPart.MultiplyPoint3x4(vertices[i]);
        placed[3 * i] = p.x;
        placed[3 * i + 1] = p.y;
        placed[3 * i + 2] = p.z;
      }
      var indices = new List<uint>();
      for (int s = 0; s < mesh.subMeshCount; s++) {
        if (mesh.GetTopology(s) != MeshTopology.Triangles) continue;
        foreach (int i in mesh.GetTriangles(s)) indices.Add((uint)i);
      }
      return new P.MeshTriangles { Vertices = placed, Indices = indices.ToArray() };
    }

    // A box collider's 12 triangles, faces outward (as the server's own,
    // nova_aero::geometry::box_mesh).
    static readonly int[] BoxQuads = { 1, 3, 7, 5, 0, 4, 6, 2, 2, 6, 7, 3, 0, 1, 5, 4, 4, 5, 7, 6, 0, 2, 3, 1 };

    static P.MeshTriangles Box(Vector3 center, Vector3 size, Matrix4x4 toPart) {
      var placed = new float[24];
      for (int k = 0; k < 8; k++) {
        var corner = new Vector3(
          center.x + ((k & 1) != 0 ? 0.5f : -0.5f) * size.x,
          center.y + ((k & 2) != 0 ? 0.5f : -0.5f) * size.y,
          center.z + ((k & 4) != 0 ? 0.5f : -0.5f) * size.z);
        Vector3 p = toPart.MultiplyPoint3x4(corner);
        placed[3 * k] = p.x;
        placed[3 * k + 1] = p.y;
        placed[3 * k + 2] = p.z;
      }
      var indices = new uint[36];
      for (int q = 0; q < 6; q++) {
        int a = BoxQuads[4 * q], b = BoxQuads[4 * q + 1], c = BoxQuads[4 * q + 2], d = BoxQuads[4 * q + 3];
        int at = 6 * q;
        indices[at] = (uint)a; indices[at + 1] = (uint)b; indices[at + 2] = (uint)c;
        indices[at + 3] = (uint)a; indices[at + 4] = (uint)c; indices[at + 5] = (uint)d;
      }
      return new P.MeshTriangles { Vertices = placed, Indices = indices };
    }

    // The answer to SendMeshes: for each part and state named, its whole
    // report again, the meshes asked for as triangles from KSP's own mesh
    // (empty where KSP has none). One message per part and state.
    public static List<P.PartMeshes> Answer(P.SendMeshes request) {
      var wanted = new Dictionary<string, Dictionary<P.ShapeState, HashSet<uint>>>();
      foreach (P.MeshWanted w in request.Wanteds) {
        if (!wanted.TryGetValue(w.Part, out var states)) wanted[w.Part] = states = new Dictionary<P.ShapeState, HashSet<uint>>();
        if (!states.TryGetValue(w.State, out var meshes)) states[w.State] = meshes = new HashSet<uint>();
        meshes.Add(w.Mesh);
      }
      var answers = new List<P.PartMeshes>();
      foreach (var part in wanted) {
        if (!reports.TryGetValue(part.Key, out Entry entry)) {
          Log.Warn("the server asked for meshes of " + part.Key + ", whose meshes were not reported");
          continue;
        }
        foreach (var state in part.Value) {
          int at = entry.States.FindIndex(s => s.State == state.Key);
          if (at < 0) {
            Log.Warn("the server asked for meshes of " + part.Key + " in state " + state.Key + ", which was not reported");
            continue;
          }
          P.PartMeshes sent = entry.States[at];
          var answer = new P.PartMeshes { Name = sent.Name, Variant = sent.Variant, State = sent.State };
          for (int i = 0; i < sent.Meshes.Count; i++) {
            P.MeshPlacement m = sent.Meshes[i];
            Source source = entry.Sources[at][i];
            if (!state.Value.Contains((uint)i) || m.Triangles != null) {
              answer.Meshes.Add(m);
              continue;
            }
            P.MeshTriangles triangles = source != null ? TrianglesOf(source) : new P.MeshTriangles();
            answer.Meshes.Add(new P.MeshPlacement { Kind = m.Kind, Triangles = triangles, Strut = m.Strut, Layer = m.Layer, Trigger = m.Trigger, Object = m.Object });
          }
          answers.Add(answer);
        }
      }
      return answers;
    }

    // The report as it fits in `bytes`: its largest meshes given as
    // triangles sent as empty ones (no mesh, to the server) until it fits,
    // with a warning naming them. The report itself is not changed.
    public static P.PartMeshes Within(P.PartMeshes report, long bytes) {
      if (Size(report) <= bytes) return report;
      var fitted = new P.PartMeshes { Name = report.Name, Variant = report.Variant, State = report.State };
      fitted.Meshes.AddRange(report.Meshes);
      var order = new List<int>();
      for (int i = 0; i < fitted.Meshes.Count; i++) if (fitted.Meshes[i].Triangles != null) order.Add(i);
      order.Sort((a, b) => Size(fitted.Meshes[b]).CompareTo(Size(fitted.Meshes[a])));
      var dropped = new List<string>();
      foreach (int i in order) {
        if (Size(fitted) <= bytes) break;
        P.MeshPlacement m = fitted.Meshes[i];
        fitted.Meshes[i] = new P.MeshPlacement { Kind = m.Kind, Triangles = new P.MeshTriangles(), Strut = m.Strut, Layer = m.Layer, Trigger = m.Trigger, Object = m.Object };
        dropped.Add(m.Object);
      }
      Log.Warn("the meshes of " + report.Name + " (" + report.State + ") are too large to send; sent without " + string.Join(", ", dropped.ToArray()));
      return fitted;
    }

    static long Size(P.MeshPlacement m) =>
      160 + m.Model.Length + m.Object.Length +
      (m.Triangles != null ? 4L * (m.Triangles.Vertices?.Length ?? 0) + 5L * (m.Triangles.Indices?.Length ?? 0) : 0);

    // Roughly how many bytes a report takes on the wire.
    public static long Size(P.PartMeshes report) {
      long bytes = 64 + report.Name.Length;
      foreach (P.MeshPlacement m in report.Meshes) bytes += Size(m);
      return bytes;
    }
  }
}
