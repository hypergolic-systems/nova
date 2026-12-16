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
  // The model of the PART config is a stand-in KSP needs to load the part
  // at all; once a shape is known its renderers are hidden and its
  // colliders replaced by the shape's. Until then (a part picked up, before
  // the server has given it an id) the stand-in shows.
  //
  // Both parts have their origin at their one attach node (the Payload's
  // bottom face, its body along +Y; the Adapter's top face, its ring along
  // -Y), so a change of dimensions moves no node and no other part.
  public class NovaShapeModule : PartModule {
    // The ring of the adapter: drawn only, not a dimension.
    const float AdapterThickness = 0.05f;
    const float AdapterWall = 0.08f;  // of the radius
    const int Segments = 24;          // a convex collider takes 255 triangles

    GameObject drawn;
    Mesh mesh;
    P.PartShape drawnShape;
    uint drawnFor;

    public override void OnStart(StartState state) {
      Shapes.Changed += Refresh;
      Refresh();
    }

    void OnDestroy() {
      Shapes.Changed -= Refresh;
      if (mesh != null) Destroy(mesh);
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
      bool translucent;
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
          translucent = true;
          break;
        }
        case "adapter": {
          float r = Dim(shape, "diameter_m") / 2f;
          profile.Add(new Vector2(r, -AdapterThickness));
          profile.Add(new Vector2(r, 0f));
          translucent = false;
          break;
        }
        default:
          Log.Warn("part " + part.partInfo?.name + " has a shape of kind '" + shape.Kind + "', which the client cannot draw");
          return;
      }
      if (profile.TrueForAll(p => p.x <= 0f)) return;

      Transform model = part.transform.Find("model") ?? part.transform;
      if (drawn == null) {
        // The stand-in model goes: its renderers hidden, its colliders
        // replaced. The new collider is set up as the stand-in's was (a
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
        renderer.sharedMaterial = Material(translucent);
        var collider = drawn.AddComponent<MeshCollider>();
        collider.convex = true;
        collider.isTrigger = trigger;
        part.collider = collider;
      }

      Mesh old = mesh;
      mesh = Lathe(profile, shape.Kind == "adapter" ? profile[0].x * (1f - AdapterWall) : 0f);
      drawn.GetComponent<MeshFilter>().sharedMesh = mesh;
      MeshCollider meshCollider = drawn.GetComponent<MeshCollider>();
      meshCollider.sharedMesh = null;
      meshCollider.sharedMesh = mesh;
      if (old != null) Destroy(old);
      part.ResetModelRenderersCache();
      part.ResetModelMeshRenderersCache();
      part.RefreshHighlighter();
    }

    static Material translucentMaterial, solidMaterial;

    static Material Material(bool translucent) {
      if (translucent) {
        if (translucentMaterial == null) {
          Shader shader = Shader.Find("KSP/Alpha/Translucent") ?? Shader.Find("Legacy Shaders/Transparent/Diffuse");
          translucentMaterial = shader != null ? new Material(shader) : new Material(Shader.Find("Diffuse"));
          translucentMaterial.color = new Color(0.55f, 0.85f, 0.8f, 0.35f);
        }
        return translucentMaterial;
      }
      if (solidMaterial == null) {
        Shader shader = Shader.Find("KSP/Diffuse") ?? Shader.Find("Diffuse");
        solidMaterial = new Material(shader);
        solidMaterial.color = new Color(0.75f, 0.75f, 0.72f, 1f);
      }
      return solidMaterial;
    }

    // A solid of revolution about +Y: one band per pair of neighbouring
    // profile points, each with its own vertices (a hard edge between
    // bands), and a cap at each end. With `inner` > 0, the two-point
    // profile is a ring of that inner radius: its wall, the inner wall and
    // two annular faces.
    static Mesh Lathe(List<Vector2> profile, float inner) {
      var vertices = new List<Vector3>();
      var triangles = new List<int>();
      Vector3 At(float radius, float y, int i) {
        float a = 2f * Mathf.PI * i / Segments;
        return new Vector3(radius * Mathf.Cos(a), y, radius * Mathf.Sin(a));
      }
      // A band between two circles, facing outward (or inward).
      void Band(Vector2 lower, Vector2 upper, bool inward) {
        int start = vertices.Count;
        for (int i = 0; i <= Segments; i++) {
          vertices.Add(At(lower.x, lower.y, i));
          vertices.Add(At(upper.x, upper.y, i));
        }
        for (int i = 0; i < Segments; i++) {
          int a = start + 2 * i, b = a + 1, c = a + 2, d = a + 3;
          if (inward) triangles.AddRange(new[] { a, c, b, b, c, d });
          else triangles.AddRange(new[] { a, b, c, b, d, c });
        }
      }
      // A flat face at height y between two radii, facing up or down.
      void Face(float y, float outer, float hole, bool up) {
        if (outer <= 0f) return;
        int start = vertices.Count;
        if (hole <= 0f) {
          vertices.Add(new Vector3(0f, y, 0f));
          for (int i = 0; i <= Segments; i++) vertices.Add(At(outer, y, i));
          for (int i = 0; i < Segments; i++) {
            int a = start + 1 + i, b = a + 1;
            if (up) triangles.AddRange(new[] { start, b, a });
            else triangles.AddRange(new[] { start, a, b });
          }
          return;
        }
        for (int i = 0; i <= Segments; i++) {
          vertices.Add(At(hole, y, i));
          vertices.Add(At(outer, y, i));
        }
        for (int i = 0; i < Segments; i++) {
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
      mesh.SetTriangles(triangles, 0);
      mesh.RecalculateNormals();
      mesh.RecalculateBounds();
      return mesh;
    }
  }
}
