using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The shapes of the editor's procedural parts, as the server last sent
  // them (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
  // §1): every dimension resolved, keyed by the server's part id. The
  // server owns the dimensions and everything derived from them; this only
  // keeps what it said, for NovaShapeModule to draw.
  //
  // Filled from SetEditorCraft (each part's shape) and EditorShapes (the
  // parts whose shape is new or changed).
  public static class Shapes {
    static readonly Dictionary<uint, P.PartShape> current = new Dictionary<uint, P.PartShape>();

    // Some part's shape is new or changed.
    public static event Action Changed;

    public static void Set(IEnumerable<P.PartShape> shapes) {
      bool any = false;
      foreach (P.PartShape shape in shapes) {
        if (shape == null || shape.Part == 0) continue;
        current[shape.Part] = shape;
        any = true;
      }
      if (any) Changed?.Invoke();
    }

    // The shape the server last sent for `part`, or null.
    public static P.PartShape Of(uint part) => part != 0 && current.TryGetValue(part, out P.PartShape s) ? s : null;

    // Leaving the editor: the ids belong to its document.
    public static void Clear() => current.Clear();
  }

  // The one module of Nova's procedural parts (the Payload, the Payload
  // Adapter): it draws the part as the server last said it is shaped. It
  // holds no state of its own and works nothing out but the mesh of what
  // it is sent.
  //
  // The model of the PART config (parts/defs/payload.py) is the part at its
  // default shape: what KSP loads the part with, its picture, and what
  // shows until a shape is known (a part picked up, before the server has
  // given it an id). Then its renderers are hidden, its colliders replaced
  // by the shape's, and the shape is drawn in its material.
  //
  // Both parts have their origin at their one attach node (the Payload's
  // bottom face, its body along +Y; the Adapter's top face, its ring along
  // -Y), so a change of dimensions moves no node and no other part.
  public class NovaShapeModule : PartModule {
    // The ring of the adapter: drawn only, not a dimension. These and the
    // size of a tile of its texture are parts/defs/payload.py's too.
    const float AdapterThickness = 0.05f;
    const float AdapterWall = 0.08f;  // of the radius
    const float TextureTile = 0.5f;   // m
    const int Segments = 64;
    const int ColliderSegments = 24;  // a convex collider takes 255 triangles

    GameObject drawn;
    Mesh mesh, hull;
    P.PartShape drawnShape;
    uint drawnFor;

    public override void OnStart(StartState state) {
      Shapes.Changed += Refresh;
      Refresh();
    }

    void OnDestroy() {
      Shapes.Changed -= Refresh;
      if (mesh != null) Destroy(mesh);
      if (hull != null) Destroy(hull);
    }

    // The server's id comes after the part is made (the report's answer):
    // looked at every frame, cheaply, until then and after a change.
    void Update() {
      if (part != null && part.persistentId != drawnFor) Refresh();
    }

    void Refresh() {
      if (part == null) return;
      drawnFor = part.persistentId;
      P.PartShape shape = Shapes.Of(part.persistentId);
      if (shape == null || Same(shape, drawnShape)) return;
      try {
        Build(shape);
        drawnShape = shape;
      } catch (Exception e) {
        Log.Error("could not draw the shape of part " + part.partInfo?.name + " (" + part.persistentId + "): " + e);
      }
    }

    static bool Same(P.PartShape a, P.PartShape b) {
      if (a == null || b == null) return a == b;
      if (a.Kind != b.Kind || a.Dims.Count != b.Dims.Count) return false;
      foreach (KeyValuePair<string, double> d in a.Dims)
        if (!b.Dims.TryGetValue(d.Key, out double v) || v != d.Value) return false;
      return true;
    }

    static float Dim(P.PartShape shape, string key) =>
      shape.Dims.TryGetValue(key, out double v) && !double.IsNaN(v) && !double.IsInfinity(v) ? (float)v : 0f;

    void Build(P.PartShape shape) {
      // The profile: (radius, height) pairs from bottom to top, each pair
      // of neighbours one band of the solid of revolution.
      var profile = new List<Vector2>();
      switch (shape.Kind) {
        case "payload": {
          float r = Dim(shape, "diameter_m") / 2f;
          float length = Dim(shape, "length_m");
          float bottom = Dim(shape, "bottom_taper_fraction") * length;
          float top = Dim(shape, "top_taper_fraction") * length;
          float bottomEnd = r * Dim(shape, "bottom_taper_end_fraction");
          float topEnd = r * Dim(shape, "top_taper_end_fraction");
          profile.Add(new Vector2(bottom > 0f ? bottomEnd : r, 0f));
          if (bottom > 0f) profile.Add(new Vector2(r, bottom));
          if (top > 0f) profile.Add(new Vector2(r, length - top));
          profile.Add(new Vector2(top > 0f ? topEnd : r, length));
          break;
        }
        case "adapter": {
          float r = Dim(shape, "diameter_m") / 2f;
          profile.Add(new Vector2(r, -AdapterThickness));
          profile.Add(new Vector2(r, 0f));
          break;
        }
        default:
          Log.Warn("part " + part.partInfo?.name + " has a shape of kind '" + shape.Kind + "', which the client cannot draw");
          return;
      }
      if (profile.TrueForAll(p => p.x <= 0f)) return;

      Transform model = part.transform.Find("model") ?? part.transform;
      if (drawn == null) {
        // The config's model goes: its renderers hidden, its colliders
        // replaced. The new collider is set up as the model's was (a
        // trigger in the editor, its layer).
        bool trigger = false;
        int layer = part.gameObject.layer;
        foreach (Collider c in model.GetComponentsInChildren<Collider>(true)) {
          trigger = c.isTrigger;
          layer = c.gameObject.layer;
          Destroy(c);
        }
        foreach (Renderer r in model.GetComponentsInChildren<Renderer>(true)) r.enabled = false;
        // A part stock copied from another (Alt-click, symmetry) comes with
        // the other's shape, which it shows until its own arrives.
        foreach (Transform child in model)
          if (child.name == "NovaShape") Destroy(child.gameObject);
        drawn = new GameObject("NovaShape");
        drawn.layer = layer;
        drawn.transform.SetParent(model, false);
        // The part's own axes: the model transform may be scaled or turned
        // (rescaleFactor), the shape is in metres in the part's axes.
        drawn.transform.position = part.transform.position;
        drawn.transform.rotation = part.transform.rotation;
        Vector3 s = model.lossyScale, ps = part.transform.lossyScale;
        drawn.transform.localScale = new Vector3(ps.x / s.x, ps.y / s.y, ps.z / s.z);
        drawn.AddComponent<MeshFilter>();
        var renderer = drawn.AddComponent<MeshRenderer>();
        renderer.sharedMaterial = ModelMaterial();
        var collider = drawn.AddComponent<MeshCollider>();
        collider.convex = true;
        collider.isTrigger = trigger;
        part.collider = collider;
      }

      Mesh old = mesh, oldHull = hull;
      mesh = Lathe(profile, shape.Kind == "adapter" ? profile[0].x * (1f - AdapterWall) : 0f, Segments);
      hull = Lathe(profile, 0f, ColliderSegments);
      drawn.GetComponent<MeshFilter>().sharedMesh = mesh;
      MeshCollider meshCollider = drawn.GetComponent<MeshCollider>();
      meshCollider.sharedMesh = null;
      meshCollider.sharedMesh = hull;
      if (old != null) Destroy(old);
      if (oldHull != null) Destroy(oldHull);
      part.ResetModelRenderersCache();
      part.ResetModelMeshRenderersCache();
      part.RefreshHighlighter();
    }

    // What the config's model is drawn in, from the prefab: stock gives a
    // part in hand materials of its own, half seen through.
    Material ModelMaterial() {
      Part prefab = part.partInfo != null ? part.partInfo.partPrefab : null;
      foreach (MeshRenderer r in (prefab != null ? prefab : part).GetComponentsInChildren<MeshRenderer>(true))
        if (r.name != "NovaShape" && r.sharedMaterial != null) return r.sharedMaterial;
      Log.Error("the model of " + part.partInfo?.name + " has no material to draw its shape in");
      return null;
    }

    // A solid of revolution about +Y: one band per pair of neighbouring
    // profile points, each with its own vertices (a hard edge between
    // bands), and a cap at each end. With `inner` > 0, the two-point
    // profile is a ring of that inner radius: its wall, the inner wall and
    // two annular faces. The texture goes round a band a whole number of
    // times, and lies flat on the faces.
    static Mesh Lathe(List<Vector2> profile, float inner, int segments) {
      var vertices = new List<Vector3>();
      var normals = new List<Vector3>();
      var uvs = new List<Vector2>();
      var triangles = new List<int>();
      Vector3 At(float radius, float y, int i) {
        float a = 2f * Mathf.PI * (i % segments) / segments;
        return new Vector3(radius * Mathf.Cos(a), y, radius * Mathf.Sin(a));
      }
      void Add(Vector3 at, Vector3 normal, Vector2 uv) {
        vertices.Add(at);
        normals.Add(normal);
        uvs.Add(uv);
      }
      // A band between two circles, facing outward (or inward).
      void Band(Vector2 lower, Vector2 upper, bool inward) {
        int start = vertices.Count;
        float slant = (upper - lower).magnitude;
        if (slant <= 0f) return;
        float around = Mathf.Max(1f, Mathf.Round(2f * Mathf.PI * Mathf.Max(lower.x, upper.x) / TextureTile));
        for (int i = 0; i <= segments; i++) {
          Vector3 normal = At((upper.y - lower.y) / slant, (lower.x - upper.x) / slant, i);
          if (inward) normal = -normal;
          float u = around * i / segments;
          Add(At(lower.x, lower.y, i), normal, new Vector2(u, 0f));
          Add(At(upper.x, upper.y, i), normal, new Vector2(u, slant / TextureTile));
        }
        for (int i = 0; i < segments; i++) {
          int a = start + 2 * i, b = a + 1, c = a + 2, d = a + 3;
          if (inward) triangles.AddRange(new[] { a, c, b, b, c, d });
          else triangles.AddRange(new[] { a, b, c, b, d, c });
        }
      }
      // A flat face at height y between two radii, facing up or down.
      void Face(float y, float outer, float hole, bool up) {
        if (outer <= 0f) return;
        int start = vertices.Count;
        Vector3 normal = up ? Vector3.up : Vector3.down;
        void Flat(Vector3 at) => Add(at, normal, new Vector2(at.x, at.z) / TextureTile);
        if (hole <= 0f) {
          Flat(new Vector3(0f, y, 0f));
          for (int i = 0; i <= segments; i++) Flat(At(outer, y, i));
          for (int i = 0; i < segments; i++) {
            int a = start + 1 + i, b = a + 1;
            if (up) triangles.AddRange(new[] { start, b, a });
            else triangles.AddRange(new[] { start, a, b });
          }
          return;
        }
        for (int i = 0; i <= segments; i++) {
          Flat(At(hole, y, i));
          Flat(At(outer, y, i));
        }
        for (int i = 0; i < segments; i++) {
          int a = start + 2 * i, b = a + 1, c = a + 2, d = a + 3;
          if (up) triangles.AddRange(new[] { a, c, b, b, c, d });
          else triangles.AddRange(new[] { a, b, c, b, d, c });
        }
      }
      for (int i = 0; i + 1 < profile.Count; i++) Band(profile[i], profile[i + 1], false);
      Vector2 first = profile[0], last = profile[profile.Count - 1];
      if (inner > 0f) Band(new Vector2(inner, first.y), new Vector2(inner, last.y), true);
      Face(first.y, first.x, inner, false);
      Face(last.y, last.x, inner, true);
      var mesh = new Mesh { name = "NovaShape" };
      mesh.SetVertices(vertices);
      mesh.SetNormals(normals);
      mesh.SetUVs(0, uvs);
      mesh.SetTriangles(triangles, 0);
      mesh.RecalculateTangents();
      mesh.RecalculateBounds();
      return mesh;
    }
  }
}
