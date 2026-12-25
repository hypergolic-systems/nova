using System;
using System.Collections.Generic;
using Nova.Client.Viewer;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;
using UnityEngine.Rendering;
using Object = UnityEngine.Object;

namespace Nova.Client.Planet {

  // A patch as Unity has it: an object under its view's root with a mesh.
  sealed class Patch {
    public GameObject Object;
    public Transform Transform;
    public MeshFilter Filter;
    public MeshRenderer Renderer;
    // Null where the patch has no triangle (PatchMesh.Empty): it is a patch
    // like others, and nothing of it is drawn.
    public Mesh Mesh;
    // About the planet's centre, in the PQS's axes, m.
    public Vector3d Centre;
    public uint Level;
    public int Triangles;
    // Its mesh has the indices of PatchGrid.Coarse after its own, and is
    // drawn by them now.
    public bool HasCoarse, Coarse;
    public long Bytes;
    public bool Shown;
    // The frame it was last chosen in.
    public int Kept;
    // And the frame it was last shown afresh in.
    public int ShownIn;
    public float Morph = -1f, Leaving;
    public Water Water;
    public Molten Molten;
    public Material[] Drawn;
    // A cave with hot rock (CaveGlow.cs).
    public bool Glows;
    public bool Cave;
    // Whether Unity's shadow falls on it (CraftShadow.cs).
    public bool Receives = true;
    // What the library tells hidden patches by (Native.Hidden), its own memory.
    public System.IntPtr Outline;
    // What is laid over it (Reliefs.cs), or null: its own or a coarser
    // patch's; how much of it, and by how many levels it is blurred besides.
    public Relief Relief;
    public ReliefFrame Over;
    public bool ReliefIsOwn;
    public float ReliefShare, ReliefBlur;
  }

  // Makes patches from the library's meshes and keeps their objects for the
  // next.
  static unsafe class PatchPool {
    // KSP's "Local Scenery", as stock's terrain.
    const int Layer = 15;

    // nova_terrain_ffi::Vertex, and what Nova/Terrain (tools/terrain-shaders)
    // takes: the materials' weights (TEXCOORD0: 0 to 3, TEXCOORD1: 4 to 7),
    // and the way to the parent's surface (TEXCOORD2) and normal (TEXCOORD3).
    static readonly VertexAttributeDescriptor[] Layout = {
      new VertexAttributeDescriptor(VertexAttribute.Position, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.Normal, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord0, VertexAttributeFormat.UNorm8, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord1, VertexAttributeFormat.UNorm8, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord2, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord3, VertexAttributeFormat.SNorm8, 4),
    };
    const MeshUpdateFlags Quiet = MeshUpdateFlags.DontValidateIndices | MeshUpdateFlags.DontRecalculateBounds | MeshUpdateFlags.DontNotifyMeshUsers | MeshUpdateFlags.DontResetBoneBounds;

    static readonly int MorphId = Shader.PropertyToID("_Morph"), UpId = Shader.PropertyToID("_Up"), TexOffsetId = Shader.PropertyToID("_TexOffset");
    static readonly Stack<Patch> spare = new Stack<Patch>();
    static MaterialPropertyBlock block;
    // The same for every patch.
    static NativeArray<ushort> coarse;
    // For the test hooks.
    internal static bool NeverCoarse;

    // TEST HOOKS ONLY: keep each mesh readable, to compare it with the
    // ground (op=planet_check). It doubles the meshes' memory.
    internal static readonly bool Readable = System.Environment.GetEnvironmentVariable("NOVA_TERRAIN_READABLE") == "1";

    // A mesh too large for one frame (a cave's, 5 MB) on its way into Unity,
    // a piece at a time. The library's memory is its until the last piece.
    public sealed class Coming {
      public Native.MeshView View;
      public Patch Patch;
      internal Mesh Mesh;
      internal int Vertices, Indices;
      internal bool Looked, HasCoarse;
      internal bool Copied => Vertices == View.VertexCount && Indices == View.IndexCount;
    }
    // Bytes; a patch is 90 kB.
    const int Piece = 512 * 1024;

    public static Patch Make(ref Native.MeshView view, Transform parent, Material material) {
      var c = new Coming { View = view };
      while (!Step(c, int.MaxValue, parent, material)) { }
      return c.Patch;
    }

    // The next piece of it; whether that was the last.
    public static bool Step(Coming c, Transform parent, Material material) => Step(c, Piece, parent, material);

    static bool Step(Coming c, int bytes, Transform parent, Material material) {
      ref Native.MeshView view = ref c.View;
      int vertices = (int)view.VertexCount, indices = (int)view.IndexCount;
      bool empty = PatchTree.Handed(view.VertexCount, view.IndexCount) != PatchMesh.Triangles;
      if (!c.Looked) { c.Looked = true; c.HasCoarse = HasCoarse(ref view); }
      if (c.Mesh == null && !empty) {
        c.Mesh = new Mesh();
        c.Mesh.SetVertexBufferParams(vertices, Layout);
        c.Mesh.SetIndexBufferParams(indices + (c.HasCoarse ? 3 * PatchGrid.CoarseTriangles : 0), view.IndexBytes == 2 ? IndexFormat.UInt16 : IndexFormat.UInt32);
        if (bytes != int.MaxValue) return false;
      }
      Mesh mesh = c.Mesh;
      if (!empty && !c.Copied) {
        if (c.Vertices < vertices) {
          int n = Math.Min(vertices - c.Vertices, bytes / sizeof(Native.Vertex));
          mesh.SetVertexBufferData(NativeArrayUnsafeUtility.ConvertExistingDataToNativeArray<Native.Vertex>(view.Vertices + c.Vertices, n, Allocator.None), 0, c.Vertices, n, 0, Quiet);
          c.Vertices += n;
          if (bytes != int.MaxValue) return false;
        }
        int m = Math.Min(indices - c.Indices, bytes / (int)view.IndexBytes);
        if (view.IndexBytes == 2) mesh.SetIndexBufferData(NativeArrayUnsafeUtility.ConvertExistingDataToNativeArray<ushort>((ushort*)view.Indices + c.Indices, m, Allocator.None), 0, c.Indices, m, Quiet);
        else mesh.SetIndexBufferData(NativeArrayUnsafeUtility.ConvertExistingDataToNativeArray<uint>((uint*)view.Indices + c.Indices, m, Allocator.None), 0, c.Indices, m, Quiet);
        c.Indices += m;
        if (c.Copied && c.HasCoarse) mesh.SetIndexBufferData(Coarse((ushort*)view.Indices), 0, indices, 3 * PatchGrid.CoarseTriangles, Quiet);
        if (bytes != int.MaxValue) return false;
      }
      Patch p = spare.Count > 0 ? spare.Pop() : New();
      var bounds = new Bounds();
      bounds.SetMinMax(view.BoundsMin, view.BoundsMax);
      if (!empty) {
        mesh.subMeshCount = 1;
        mesh.SetSubMesh(0, new SubMeshDescriptor(0, indices) { bounds = bounds, vertexCount = vertices }, Quiet);
        mesh.bounds = bounds;
        mesh.UploadMeshData(!Readable);
      }
      p.Mesh = mesh;
      System.Buffer.MemoryCopy(view.Outline, (void*)p.Outline, Native.OutlineBytes, Native.OutlineBytes);
      p.Filter.sharedMesh = mesh;
      p.Centre = new Vector3d(view.CentreX, view.CentreZ, view.CentreY);
      p.Triangles = indices / 3;
      p.HasCoarse = c.HasCoarse;
      p.Coarse = false;
      p.Bytes = empty ? 0 : vertices * (long)sizeof(Native.Vertex) + (indices + (p.HasCoarse ? 3 * PatchGrid.CoarseTriangles : 0)) * (long)view.IndexBytes;
      p.Level = view.Key.Level;
      p.Renderer.sharedMaterial = material;
      // The ground casts none; a cave's roof keeps the Sun off its floor.
      p.Cave = view.Key.Face == Native.CaveFace;
      p.Renderer.shadowCastingMode = p.Cave ? ShadowCastingMode.TwoSided : ShadowCastingMode.Off;
      // Of the mesh as it now is, so an edit's new mesh has its own. A cave has
      // none, nor has a patch that is all opening.
      if (!empty && view.Key.Face != Native.CaveFace) {
        Sea.Fill(p, ref view, material);
        Lava.Fill(p, ref view, material);
      }
      p.Glows = !empty && view.Key.Face == Native.CaveFace && CaveGlow.Has(view.Vertices);
      p.Drawn = null;
      p.Transform.SetParent(parent, false);
      p.Morph = -1f;
      SetMorph(p, 0f, 0f);
      c.Patch = p;
      return true;
    }

    // Not a patch some of whose cells are in a cave's opening, nor a cave.
    static bool HasCoarse(ref Native.MeshView view) {
      if (view.Key.Face == Native.CaveFace || view.IndexBytes != 2 || view.IndexCount != 3 * PatchGrid.Triangles) return false;
      Native.Vertex* at = view.Vertices;
      return PatchGrid.HasCoarse(k => { Vector3 v = at[k].Position + at[k].Morph; return new Vec3(v.x, v.y, v.z); });
    }

    static NativeArray<ushort> Coarse(ushort* whole) {
      if (!coarse.IsCreated) coarse = new NativeArray<ushort>(PatchGrid.Coarse(k => whole[k]), Allocator.Persistent);
      return coarse;
    }

    // Its mesh is the same: only which of its indices are drawn changes.
    static void Cells(Patch p, bool few) {
      if (!p.HasCoarse || p.Coarse == few) return;
      p.Coarse = few;
      p.Triangles = few ? PatchGrid.CoarseTriangles : PatchGrid.Triangles;
      p.Mesh.SetSubMesh(0, new SubMeshDescriptor(few ? 3 * PatchGrid.Triangles : 0, 3 * p.Triangles) { bounds = p.Mesh.bounds, vertexCount = p.Mesh.vertexCount }, Quiet);
    }

    public static void Abandon(Coming c) { if (c.Mesh != null) Object.Destroy(c.Mesh); }

    static Patch New() {
      var p = new Patch { Object = new GameObject("Nova patch") { layer = Layer }, Outline = System.Runtime.InteropServices.Marshal.AllocHGlobal(Native.OutlineBytes) };
      p.Transform = p.Object.transform;
      p.Filter = p.Object.AddComponent<MeshFilter>();
      p.Renderer = p.Object.AddComponent<MeshRenderer>();
      p.Renderer.enabled = false;
      p.Renderer.shadowCastingMode = ShadowCastingMode.Off;
      p.Renderer.lightProbeUsage = LightProbeUsage.Off;
      p.Renderer.reflectionProbeUsage = ReflectionProbeUsage.Off;
      return p;
    }

    static bool Same(float a, float b) => Mathf.Abs(a - b) < 1f / 256f && (a > 0f) == (b > 0f) && (a < 1f) == (b < 1f);

    // 0: the patch's own shape, 1: its parent's; and the same of its relief
    // (PatchNode.Leaving).
    public static void SetMorph(Patch p, float morph, float leaving) {
      if (Same(morph, p.Morph) && Same(leaving, p.Leaving)) return;
      p.Leaving = leaving;
      p.Morph = morph;
      Cells(p, PatchTree.Few(morph) && !NeverCoarse);
      if (block == null) block = new MaterialPropertyBlock();
      double r = p.Centre.magnitude;
      block.SetFloat(MorphId, morph);
      block.SetVector(UpId, new Vector4((float)(p.Centre.x / r), (float)(p.Centre.y / r), (float)(p.Centre.z / r), (float)r));
      block.SetVector(TexOffsetId, new Vector4(PatchTree.Wrap(p.Centre.x), PatchTree.Wrap(p.Centre.y), PatchTree.Wrap(p.Centre.z), 0f));
      Relief.Lay(block, p, leaving);
      p.Renderer.SetPropertyBlock(block);
      Sea.SetMorph(p, morph);
      Lava.SetMorph(p, morph);
    }

    public static void Draw(Patch p, Material[] materials) {
      if (p.Drawn == materials) return;
      p.Drawn = materials;
      p.Renderer.sharedMaterials = materials;
    }

    public static void Receive(Patch p, bool receives) {
      if (p.Receives == receives) return;
      p.Receives = receives;
      p.Renderer.receiveShadows = receives;
    }

    public static void Show(Patch p, bool shown) {
      if (p.Shown == shown) return;
      p.Shown = shown;
      p.Renderer.enabled = shown && p.Mesh != null;
      Sea.Show(p);
      Lava.Show(p);
    }

    public static void Free(Patch p) {
      // Unity destroys objects with a scene only if they were not kept.
      if (p.Object == null) return;
      Show(p, false);
      p.Filter.sharedMesh = null;
      p.Relief = null;
      Sea.Free(p);
      Lava.Free(p);
      if (p.Mesh != null) Object.Destroy(p.Mesh);
      p.Mesh = null;
      spare.Push(p);
    }
  }
}
