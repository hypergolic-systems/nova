using System;
using System.Collections.Generic;
using System.Reflection;
using Nova.Client.Viewer;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // Stock's terrain quads, built as stock builds them (specs/architecture.md
  // §5.10, D33; the steps are Viewer/QuadLattice.cs's), anywhere on a body,
  // whether or not the camera has built them:
  //
  // - the body's lattice: its PQS's deepest subdivision, by stock's own rule
  //   from the terrain detail preset (PQS.StartSphere), and its six root
  //   quads' rotations (PQS.CreateQuads, PQ.SetupQuad: FromToRotation(up,
  //   axis), single precision; the live roots' when the sphere has them,
  //   found by their axis);
  // - a quad's place on the cube, added up from its root as PQ.Subdivide
  //   adds it (QuaternionD · Vector3d, the same sums in the same order),
  //   and its matrix, Matrix4x4.TRS of that place, the root's rotation and
  //   its scale (PQ.SetupQuad), in single precision as stock's is;
  // - each vertex: the matrix applied to the cache's vertex (PQS.cacheVerts),
  //   its direction (Vector3d.normalized), and its height from the PQS's
  //   mods as PQS.BuildQuad runs them: OnQuadPreBuild for the quad first
  //   (some mods, the flattened areas and decals round the space centre,
  //   act only on the quads near them), then OnVertexBuildHeight for each
  //   vertex, from the PQS's radius, with no scatter.
  //
  // What stock then keeps is the same vertex in single precision about the
  // quad's own origin: a quad built here is stock's to that precision
  // (0.5 mm to 6.5 cm on Kerbin's radius, varying from build to build;
  // TestHooks's terrain_quads measures it against the quads stock has
  // built). Where stock has built a quad, what is sent is where stock
  // draws its stored vertices instead (owner, 2026-12-18; #227; Drawn):
  // the ground the server collides with is then what is drawn there, at
  // the price of depending on what the camera has built. The server keeps
  // the first version of a quad it is sent and does not ask again.
  //
  // Body-fixed axes are the protocol's: the PQS's own with Y and Z swapped.
  public static class StockQuads {
    // What a PQS's lattice is, worked out once per sphere.
    sealed class Lattice {
      public int MaxLevel;
      public QuaternionD[] Rotations = new QuaternionD[6];
      public Vec3[] AxisX = new Vec3[6], AxisZ = new Vec3[6];
      public Action<PQS.VertexBuildData, bool> VertexHeight;
      public Action<PQ> PreBuild;
    }
    static readonly Dictionary<PQS, Lattice> lattices = new Dictionary<PQS, Lattice>();
    static PQ scratch;

    static readonly MethodInfo VertexHeightMethod = typeof(PQS).GetMethod("Mod_OnVertexBuildHeight", BindingFlags.NonPublic | BindingFlags.Instance);
    static readonly MethodInfo PreBuildMethod = typeof(PQS).GetMethod("Mod_OnQuadPreBuild", BindingFlags.NonPublic | BindingFlags.Instance);

    // The deepest subdivision of a PQS, as PQS.StartSphere sets it: the
    // terrain detail preset's, with stock's bounds on it.
    public static int MaxLevel(PQS pqs) {
      int min = pqs.minLevel, max = pqs.maxLevel;
      if (PQSCache.PresetList != null) {
        PQSCache.PQSSpherePreset preset = PQSCache.PresetList.GetPreset(pqs.gameObject.name);
        if (preset != null) {
          min = preset.minSubdivision;
          max = preset.maxSubdivision;
        }
      }
      min = Math.Min(min, max - 1);
      min = Math.Max(min, 2);
      return Math.Max(max, min + 1);
    }

    static Lattice Of(PQS pqs) {
      if (lattices.TryGetValue(pqs, out Lattice l)) return l;
      l = new Lattice { MaxLevel = MaxLevel(pqs) };
      for (int f = 0; f < 6; f++) {
        Vector3d axis = new Vector3d(QuadLattice.RootAxes[f].X, QuadLattice.RootAxes[f].Y, QuadLattice.RootAxes[f].Z);
        // The sphere's own root on this axis (its quads array is not in
        // stock's order of axes once the sphere has run).
        PQ root = null;
        if (pqs.quads != null) foreach (PQ r in pqs.quads) if (r != null && FaceOf(r) == f) root = r;
        l.Rotations[f] = root != null ? root.planeRotation : (QuaternionD)Quaternion.FromToRotation(Vector3.up, axis.normalized);
        l.AxisX[f] = V(l.Rotations[f] * Vector3d.right);
        l.AxisZ[f] = V(l.Rotations[f] * Vector3d.forward);
      }
      if (VertexHeightMethod != null) l.VertexHeight = (Action<PQS.VertexBuildData, bool>)Delegate.CreateDelegate(typeof(Action<PQS.VertexBuildData, bool>), pqs, VertexHeightMethod, false);
      if (PreBuildMethod != null) l.PreBuild = (Action<PQ>)Delegate.CreateDelegate(typeof(Action<PQ>), pqs, PreBuildMethod, false);
      lattices[pqs] = l;
      return l;
    }

    // Which of stock's six axes a root quad is on; −1 for none.
    public static int FaceOf(PQ root) {
      for (int f = 0; f < 6; f++) if ((root.positionPlanePosition - D(QuadLattice.RootAxes[f])).magnitude < 1e-9) return f;
      return -1;
    }

    static Vec3 V(Vector3d v) => new Vec3(v.x, v.y, v.z);
    static Vector3d D(Vec3 v) => new Vector3d(v.X, v.Y, v.Z);
    static P.Vec3d Swap(Vec3 v) => new P.Vec3d { X = v.X, Y = v.Z, Z = v.Y };

    // The body's lattice for the install report (BodyDef.lattice), in the
    // protocol's body-fixed axes; null for a body with no terrain.
    public static P.QuadLattice LatticeOf(CelestialBody body) {
      PQS pqs = body.pqsController;
      if (pqs == null) return null;
      Lattice l = Of(pqs);
      var out_ = new P.QuadLattice { MaxLevel = (uint)l.MaxLevel };
      for (int f = 0; f < 6; f++) out_.Faces.Add(new P.LatticeFace { Centre = Swap(QuadLattice.RootAxes[f]), AxisX = Swap(l.AxisX[f]), AxisZ = Swap(l.AxisZ[f]) });
      return out_;
    }

    // The finest quad a body-fixed direction is in.
    public static bool KeyOf(CelestialBody body, Vec3 bodyFixed, out QuadKey key) {
      key = default(QuadKey);
      PQS pqs = body.pqsController;
      if (pqs == null) return false;
      Lattice l = Of(pqs);
      return QuadLattice.QuadOf(new Vec3(bodyFixed.X, bodyFixed.Z, bodyFixed.Y), l.AxisX, l.AxisZ, l.MaxLevel, out key);
    }

    // The quad's place on the cube and its matrix, as stock's PQ has them.
    public static bool Place(PQS pqs, QuadKey key, out Vector3d planePosition, out Matrix4x4 matrix) {
      Lattice l = Of(pqs);
      QuaternionD rot = l.Rotations[key.Face % 6];
      Vector3d root = D(QuadLattice.RootAxes[key.Face % 6]).normalized;
      planePosition = D(QuadLattice.PlanePosition(V(root), v => V(rot * D(v)), key));
      Vector3d scale = Vector3d.one * QuadLattice.Scale(key.Level);
      matrix = Matrix4x4.TRS(planePosition, rot, scale);
      return QuadLattice.IsFinest(key, l.MaxLevel);
    }

    // The quad's vertices in the PQS's own frame, m from the centre; null
    // (with why) for a key not of the finest level, or a vertex that is not
    // a number.
    public static Vector3d[] VerticesOf(PQS pqs, QuadKey key, out string why) {
      why = null;
      Lattice l = Of(pqs);
      if (l.VertexHeight == null || l.PreBuild == null) { why = "stock's PQS has no Mod_OnVertexBuildHeight or Mod_OnQuadPreBuild"; return null; }
      if (!Place(pqs, key, out Vector3d planePosition, out Matrix4x4 matrix)) { why = "not a quad of the finest level, " + l.MaxLevel; return null; }
      if (scratch == null) {
        var go = new GameObject("Nova terrain quad");
        UnityEngine.Object.DontDestroyOnLoad(go);
        go.SetActive(false);
        scratch = go.AddComponent<PQ>();
      }
      scratch.sphereRoot = pqs;
      scratch.subdivision = (int)key.Level;
      scratch.positionPlanePosition = planePosition;
      scratch.positionPlanetRelative = planePosition.normalized;
      scratch.plane = (PQS.QuadPlane)(key.Face % 6);
      l.PreBuild(scratch);
      int n = PQS.cacheSideVertCount;
      Vector3[] cache = PQS.cacheVerts != null && PQS.cacheVerts.Length == n * n ? PQS.cacheVerts : null;
      var data = new PQS.VertexBuildData { buildQuad = scratch, allowScatter = false, gnomonicPlane = scratch.plane };
      var vertices = new Vector3d[n * n];
      for (int k = 0; k < n * n; k++) {
        Vector3 c;
        if (cache != null) c = cache[k];
        else {
          QuadLattice.CacheVertex(n, k, out float x, out float z);
          c = new Vector3(x, 0f, z);
        }
        data.globalV = matrix.MultiplyPoint3x4(c);
        data.directionFromCenter = data.globalV.normalized;
        data.vertHeight = pqs.radius;
        data.vertIndex = k;
        l.VertexHeight(data, false);
        Vector3d v = data.directionFromCenter * data.vertHeight;
        if (!QuadLattice.Finite(V(v))) { why = "vertex " + k + " is not a number"; return null; }
        vertices[k] = v;
      }
      return vertices;
    }

    // The quad stock has built for `key`, if it has: a finest-level quad
    // of the sphere's tree, built and not subdivided, with all its
    // vertices. Found by descending from its root, each level's child by
    // its place on the face (as the lattice numbers it).
    public static PQ BuiltQuad(PQS pqs, QuadKey key) {
      if (pqs.quads == null || !QuadLattice.IsFinest(key, Of(pqs).MaxLevel)) return null;
      PQ q = null;
      foreach (PQ r in pqs.quads) if (r != null && FaceOf(r) == (int)(key.Face % 6)) q = r;
      while (q != null && q.subdivision < (int)key.Level) {
        PQ next = null;
        if (q.subNodes != null) {
          foreach (PQ c in q.subNodes) {
            if (c == null || c.quadRoot == null) continue;
            int shift = (int)key.Level - c.subdivision;
            if (shift < 0 || !Cell(c, out uint x, out uint y)) continue;
            if (x == key.X >> shift && y == key.Y >> shift) { next = c; break; }
          }
        }
        q = next;
      }
      int n = PQS.cacheSideVertCount;
      if (q == null || q.subdivision != (int)key.Level || !q.isBuilt || q.isSubdivided || q.verts == null || q.verts.Length != n * n) return null;
      return q;
    }

    // Where stock draws a built quad's vertices, in the body-fixed frame
    // its puppets are placed in (CelestialBody.BodyFrame, double, which
    // Puppet.PlaceAt places by): each stored vertex through the quad's own
    // transform into the world (single precision, near the floating
    // origin), then from the body's centre into that frame. The quad's
    // transform sits at its stored origin rounded to single precision
    // about the planet, and the planet is drawn at a single-precision
    // rotation: so neither positionPlanet + verts nor the exact quad is
    // what is drawn against a puppet; this is. Null if a vertex is not a
    // number.
    public static Vector3d[] Drawn(CelestialBody body, PQ q) {
      var vertices = new Vector3d[q.verts.Length];
      Transform t = q.transform;
      for (int k = 0; k < vertices.Length; k++) {
        vertices[k] = body.GetRelSurfacePosition((Vector3d)t.TransformPoint(q.verts[k]));
        if (!QuadLattice.Finite(V(vertices[k]))) return null;
      }
      return vertices;
    }

    // A quad's cell on its face at its own level.
    static bool Cell(PQ q, out uint x, out uint y) {
      Vector3d ax = q.quadRoot.planeRotation * Vector3d.right, az = q.quadRoot.planeRotation * Vector3d.forward;
      double cells = 1 << q.subdivision;
      double fx = Math.Floor((Vector3d.Dot(q.positionPlanePosition, ax) + 1.0) / 2.0 * cells);
      double fy = Math.Floor((Vector3d.Dot(q.positionPlanePosition, az) + 1.0) / 2.0 * cells);
      x = (uint)Math.Max(0.0, fx);
      y = (uint)Math.Max(0.0, fy);
      return fx >= 0.0 && fy >= 0.0 && fx < cells && fy < cells;
    }

    // The quad as the server takes it (TerrainQuad), body-fixed; null (with
    // why) where it cannot be built. Where stock has built the quad, its
    // own stored vertices (single precision about the quad's origin: what
    // is drawn, and what stock's colliders are; specs/architecture.md
    // §5.10); elsewhere the quad built exactly by stock's rule.
    // `built` says which.
    public static P.TerrainQuad Build(CelestialBody body, QuadKey key, out string why) => Build(body, key, out why, out bool _);

    public static P.TerrainQuad Build(CelestialBody body, QuadKey key, out string why, out bool built) {
      why = null;
      built = false;
      PQS pqs = body.pqsController;
      if (pqs == null) { why = body.bodyName + " has no terrain"; return null; }
      Vector3d[] vertices = null;
      PQ stock = BuiltQuad(pqs, key);
      if (stock != null) vertices = Drawn(body, stock);
      built = vertices != null;
      if (vertices == null) vertices = VerticesOf(pqs, key, out why);
      if (vertices == null) return null;
      var quad = new P.TerrainQuad { Key = new P.QuadKey { Face = key.Face, Level = key.Level, X = key.X, Y = key.Y } };
      foreach (Vector3d v in vertices) quad.Vertices.Add(Swap(V(v)));
      int[] t = QuadLattice.Triangles(PQS.cacheSideVertCount);
      quad.Triangles = new uint[t.Length];
      for (int i = 0; i < t.Length; i++) quad.Triangles[i] = (uint)t[i];
      return quad;
    }
  }
}
