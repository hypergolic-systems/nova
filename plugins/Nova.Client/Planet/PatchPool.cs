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
  }

  // Makes patches from the library's meshes and keeps their objects for the
  // next.
  static unsafe class PatchPool {
    // KSP's "Local Scenery", as stock's terrain.
    const int Layer = 15;
    // The ground's textures repeat this often, m; every texture's own size
    // must divide it. A patch's vertices are small numbers about its centre;
    // where that is on the repeating texture is worked out in doubles.
    public const double TexturePeriodM = 12500.0;

    // Nova_terrain_ffi::Vertex. Colour is for stock's shaders and goes when
    // Nova's own is used, which takes the material's weights (TEXCOORD0:
    // 0 to 3, TEXCOORD1: 4 to 7) and the way to the parent's surface
    // (TEXCOORD2).
    static readonly VertexAttributeDescriptor[] Layout = {
      new VertexAttributeDescriptor(VertexAttribute.Position, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.Normal, VertexAttributeFormat.Float32, 3),
      new VertexAttributeDescriptor(VertexAttribute.Color, VertexAttributeFormat.UNorm8, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord0, VertexAttributeFormat.UNorm8, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord1, VertexAttributeFormat.UNorm8, 4),
      new VertexAttributeDescriptor(VertexAttribute.TexCoord2, VertexAttributeFormat.Float32, 3),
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
      p.Filter.sharedMesh = mesh;
      p.Centre = new Vector3d(view.CentreX, view.CentreZ, view.CentreY);
      p.Triangles = indices / 3;
      p.Bytes = vertices * (long)sizeof(Native.Vertex) + indices * 2L;
      p.Level = view.Key.Level;
      p.Renderer.sharedMaterial = material;
      p.Transform.SetParent(parent, false);
      p.Morph = -1f;
      SetMorph(p, 0f);
      return p;
    }

    static Patch New() {
      var p = new Patch { Object = new GameObject("Nova patch") { layer = Layer } };
      p.Transform = p.Object.transform;
      p.Filter = p.Object.AddComponent<MeshFilter>();
      p.Renderer = p.Object.AddComponent<MeshRenderer>();
      p.Renderer.enabled = false;
      p.Renderer.shadowCastingMode = ShadowCastingMode.Off;
      p.Renderer.lightProbeUsage = LightProbeUsage.Off;
      p.Renderer.reflectionProbeUsage = ReflectionProbeUsage.Off;
      return p;
    }

    // 0: the patch's own shape; 1: its parent's. Only Nova's shader does it.
    public static void SetMorph(Patch p, float morph) {
      if (Mathf.Abs(morph - p.Morph) < 1f / 128f && (morph > 0f) == (p.Morph > 0f)) return;
      p.Morph = morph;
      if (block == null) block = new MaterialPropertyBlock();
      block.Clear();
      block.SetFloat(MorphId, morph);
      block.SetVector(UpId, (Vector3)p.Centre.normalized);
      block.SetVector(TexOffsetId, new Vector4(Wrap(p.Centre.x), Wrap(p.Centre.y), Wrap(p.Centre.z), 0f));
      p.Renderer.SetPropertyBlock(block);
    }

    static float Wrap(double x) => (float)(x - System.Math.Floor(x / TexturePeriodM) * TexturePeriodM);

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
