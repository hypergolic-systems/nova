using System.Collections.Generic;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // What Unity draws lava with (Nova/Lava, Nova/LavaRibbon, Nova/LavaSteam in
  // tools/terrain-shaders, which say what they take). No KSP here: the
  // shaders' tests draw with it too.
  public static class LavaMeshes {
    // A vertex of a patch's lava: Lava.shader's.
    public struct OnGround {
      public Vector3 Position, Normal, Morph;
      // Down the flow, to the right of its middle, m/s, crust.
      public Vector4 Flow;
      // edge_m, share, and the parent's.
      public Vector4 Edge;
      // The way it flows; how far the vertex hangs below the surface, m: a
      // skirt's.
      public Vector4 Way;
    }
    static readonly VertexAttributeDescriptor[] GroundLayout = {
      new VertexAttributeDescriptor(VertexAttribute.Position, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.Normal, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord0, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord1, VertexAttributeFormat.Float32, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord2, VertexAttributeFormat.Float32, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord3, VertexAttributeFormat.Float32, 4),
    };
    static readonly VertexAttributeDescriptor[] RibbonLayout = {
      new VertexAttributeDescriptor(VertexAttribute.Position, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.Normal, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord0, VertexAttributeFormat.Float32, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord1, VertexAttributeFormat.Float32, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord2, VertexAttributeFormat.Float32, 3),
    };
    const MeshUpdateFlags Quiet = MeshUpdateFlags.DontValidateIndices | MeshUpdateFlags.DontRecalculateBounds | MeshUpdateFlags.DontNotifyMeshUsers | MeshUpdateFlags.DontResetBoneBounds;

    const int Side = 33;
    // A patch's own vertices; its skirts' follow (nova_terrain_ffi::hems).
    public const int Surface = Side * Side;
    // The vertex a skirt's hangs from.
    public static int Top(int skirt) {
      int side = (skirt - Surface) / Side, k = (skirt - Surface) % Side, back = Side - 1 - k;
      return side == 0 ? k * Side : side == 1 ? Side * (Side - 1) + k : side == 2 ? back * Side + Side - 1 : back;
    }

    // Lava farther than this from its edge gives no light the ground shows, m
    // (LavaOnGround.cginc).
    const float LitM = 44f;
    // Whether a corner of a triangle is on the lava or near enough to be lit
    // by it, in the patch's own shape or its parent's.
    public static bool Drawn(Vector4 edge) => edge.x > -LitM || edge.z > -LitM;

    // A mesh of the first `n` of `points` and `m` of `triangles`, which are
    // the caller's to use again.
    public static Mesh Ground(OnGround[] points, int n, ushort[] triangles, int m, Bounds bounds) {
      var mesh = new Mesh();
      mesh.SetVertexBufferParams(n, GroundLayout);
      mesh.SetVertexBufferData(points, 0, 0, n, 0, Quiet);
      Finish(mesh, triangles, n, m, bounds);
      return mesh;
    }

    static void Finish(Mesh mesh, ushort[] triangles, int n, int m, Bounds bounds) {
      mesh.SetIndexBufferParams(m, IndexFormat.UInt16);
      mesh.SetIndexBufferData(triangles, 0, 0, m, Quiet);
      mesh.subMeshCount = 1;
      mesh.SetSubMesh(0, new SubMeshDescriptor(0, m) { bounds = bounds, vertexCount = n }, Quiet);
      mesh.bounds = bounds;
      mesh.UploadMeshData(true);
    }

    public static Mesh Ribbon(LavaRibbon r) {
      var mesh = new Mesh { name = "Nova lava, from afar" };
      mesh.SetVertexBufferParams(r.Points.Count, RibbonLayout);
      mesh.SetVertexBufferData(r.Points.ToArray(), 0, 0, r.Points.Count, 0, Quiet);
      // It is drawn wider than it is, by as much as it is far off.
      Finish(mesh, r.Triangles.ToArray(), r.Points.Count, r.Triangles.Count, new Bounds(Vector3.zero, Vector3.one * (float)(6.0 * r.ReachM)));
      return mesh;
    }

    // Of each mouth's plume.
    const int Puffs = 22;

    // Null if none of it reaches the sea.
    public static Mesh Steam(LavaRibbon r) {
      if (r.Mouths.Count == 0) return null;
      var at = new List<Vector3>(); var up = new List<Vector3>(); var puff = new List<Vector4>(); var t = new List<int>();
      var bounds = new Bounds();
      foreach (KeyValuePair<Nova.Client.Viewer.Vec3, float> m in r.Mouths) {
        var p = new Vector3((float)m.Key.X, (float)m.Key.Y, (float)m.Key.Z);
        Nova.Client.Viewer.Vec3 u = r.Middle + m.Key;
        u *= 1.0 / u.Length;
        for (int k = 0; k < Puffs; k++) {
          int first = at.Count;
          for (int c = 0; c < 4; c++) {
            at.Add(p);
            up.Add(new Vector3((float)u.X, (float)u.Y, (float)u.Z));
            puff.Add(new Vector4(c % 2 * 2 - 1, c / 2 * 2 - 1, (k + 0.5f) / Puffs, m.Value));
          }
          t.AddRange(new[] { first, first + 2, first + 1, first + 1, first + 2, first + 3 });
        }
        if (at.Count == 4 * Puffs) bounds = new Bounds(p, Vector3.zero);
        bounds.Encapsulate(p);
      }
      bounds.Expand(400f);
      var mesh = new Mesh { name = "Nova lava, steam" };
      mesh.SetVertices(at);
      mesh.SetNormals(up);
      mesh.SetUVs(0, puff);
      mesh.SetTriangles(t, 0);
      mesh.bounds = bounds;
      mesh.UploadMeshData(true);
      return mesh;
    }

    // A patch's lava is drawn twice: before the ground what hides it, with
    // depth, so that the ground there costs nothing; after it the rest.
    public static void Parts(Material solid, Material rest) {
      solid.SetFloat("_Part", 1f);
      solid.SetFloat("_Depth", 1f);
      solid.renderQueue = (int)RenderQueue.Geometry - 10;
      rest.SetFloat("_Part", 2f);
    }
    // Draws a little with each, unseen: a graphics device makes a shader ready
    // when it is first drawn with, which takes longer than a frame has.
    public static void Warm(params Material[] all) {
      var points = new OnGround[3];
      var mesh = Ground(points, 3, new ushort[] { 0, 1, 2 }, 3, new Bounds());
      RenderTexture before = RenderTexture.active, small = RenderTexture.GetTemporary(8, 8, 24);
      RenderTexture.active = small;
      foreach (Material m in all) for (int pass = 0; pass < m.passCount; pass++) if (m.SetPass(pass)) Graphics.DrawMeshNow(mesh, Matrix4x4.identity);
      RenderTexture.active = before;
      RenderTexture.ReleaseTemporary(small);
      Object.DestroyImmediate(mesh);
    }
    public static void Wear(Material m, Texture[] skin) {
      m.SetTexture("_Crust", skin[0]);
      m.SetTexture("_Relief", skin[1]);
    }
    // What the edits left of the lake (LavaRibbon.Left), for the ribbon's
    // material; null: all of it.
    public static void Cut(Material ribbon, float[] off) {
      Texture was = ribbon.GetTexture("_Cut");
      ribbon.SetTexture("_Cut", null);
      if (was != null) Object.DestroyImmediate(was);
      ribbon.SetFloat("_Left", off == null ? 1f : LavaRibbon.Left(off));
      if (off == null) return;
      // Half precision is filtered on every device.
      var t = new Texture2D(LavaRibbon.CutSide, LavaRibbon.CutSide, TextureFormat.RHalf, false, true) { name = "Nova lava, the lake's cut", wrapMode = TextureWrapMode.Clamp, filterMode = FilterMode.Bilinear };
      var half = new ushort[off.Length];
      for (int i = 0; i < off.Length; i++) half[i] = Mathf.FloatToHalf(Mathf.Clamp(off[i], -1000f, 1000f));
      t.SetPixelData(half, 0);
      t.Apply(false, true);
      ribbon.SetTexture("_Cut", t);
    }
    // LavaLook.cginc's _Clock.
    public static Vector4 Clock(double seconds) {
      double turned = LavaTime.Lake(seconds);
      return new Vector4((float)LavaTime.Flow(seconds), Mathf.Cos((float)turned), Mathf.Sin((float)turned), 0f);
    }
    // Level at the lake, in the PQS's axes: _East and _North.
    public static void Level(Vector3 up, out Vector3 east, out Vector3 north) {
      east = Vector3.Cross(up, Vector3.up).normalized;
      north = Vector3.Cross(east, up);
    }
  }
}
