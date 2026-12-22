using System.Collections.Generic;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // A patch as Unity has it: an object under its view's root with a mesh.
  sealed class Patch {
    public GameObject Object;
    public Transform Transform;
    public MeshFilter Filter;
    public MeshRenderer Renderer;
    public Mesh Mesh;
    // About the planet's centre, in the PQS's axes, m.
    public Vector3d Centre;
    public uint Level;
    public int Triangles;
    public long Bytes;
    public bool Shown;
    // The frame it was last chosen in.
    public int Kept;
    public float Morph = -1f;
    public Material[] Drawn;
    // What the library tells hidden patches by (Native.Hidden), its own memory.
    public System.IntPtr Outline;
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

    // TEST HOOKS ONLY: keep each mesh readable, to compare it with the
    // ground (op=planet_check). It doubles the meshes' memory.
    internal static readonly bool Readable = System.Environment.GetEnvironmentVariable("NOVA_TERRAIN_READABLE") == "1";

    public static Patch Make(ref Native.MeshView view, Transform parent, Material material) {
      Patch p = spare.Count > 0 ? spare.Pop() : New();
      var mesh = new Mesh();
      int vertices = (int)view.VertexCount, indices = (int)view.IndexCount;
      mesh.SetVertexBufferParams(vertices, Layout);
      mesh.SetVertexBufferData(NativeArrayUnsafeUtility.ConvertExistingDataToNativeArray<Native.Vertex>(view.Vertices, vertices, Allocator.None), 0, 0, vertices, 0, Quiet);
      mesh.SetIndexBufferParams(indices, IndexFormat.UInt16);
      mesh.SetIndexBufferData(NativeArrayUnsafeUtility.ConvertExistingDataToNativeArray<ushort>(view.Indices, indices, Allocator.None), 0, 0, indices, Quiet);
      var bounds = new Bounds();
      bounds.SetMinMax(view.BoundsMin, view.BoundsMax);
      mesh.subMeshCount = 1;
      mesh.SetSubMesh(0, new SubMeshDescriptor(0, indices) { bounds = bounds, vertexCount = vertices }, Quiet);
      mesh.bounds = bounds;
      mesh.UploadMeshData(!Readable);
      p.Mesh = mesh;
      System.Buffer.MemoryCopy(view.Outline, (void*)p.Outline, Native.OutlineBytes, Native.OutlineBytes);
      p.Filter.sharedMesh = mesh;
      p.Centre = new Vector3d(view.CentreX, view.CentreZ, view.CentreY);
      p.Triangles = indices / 3;
      p.Bytes = vertices * (long)sizeof(Native.Vertex) + indices * 2L;
      p.Level = view.Key.Level;
      p.Renderer.sharedMaterial = material;
      p.Drawn = null;
      p.Transform.SetParent(parent, false);
      p.Morph = -1f;
      SetMorph(p, 0f);
      return p;
    }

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

    // 0: the patch's own shape; 1: its parent's.
    public static void SetMorph(Patch p, float morph) {
      if (Mathf.Abs(morph - p.Morph) < 1f / 256f && (morph > 0f) == (p.Morph > 0f) && (morph < 1f) == (p.Morph < 1f)) return;
      p.Morph = morph;
      if (block == null) block = new MaterialPropertyBlock();
      double r = p.Centre.magnitude;
      block.SetFloat(MorphId, morph);
      block.SetVector(UpId, new Vector4((float)(p.Centre.x / r), (float)(p.Centre.y / r), (float)(p.Centre.z / r), (float)r));
      block.SetVector(TexOffsetId, new Vector4(PatchTree.Wrap(p.Centre.x), PatchTree.Wrap(p.Centre.y), PatchTree.Wrap(p.Centre.z), 0f));
      p.Renderer.SetPropertyBlock(block);
    }

    public static void Draw(Patch p, Material[] materials) {
      if (p.Drawn == materials) return;
      p.Drawn = materials;
      p.Renderer.sharedMaterials = materials;
    }

    public static void Show(Patch p, bool shown) {
      if (p.Shown == shown) return;
      p.Shown = shown;
      p.Renderer.enabled = shown;
    }

    public static void Free(Patch p) {
      // Unity destroys objects with a scene only if they were not kept.
      if (p.Object == null) return;
      Show(p, false);
      p.Filter.sharedMesh = null;
      Object.Destroy(p.Mesh);
      p.Mesh = null;
      spare.Push(p);
    }
  }
}
