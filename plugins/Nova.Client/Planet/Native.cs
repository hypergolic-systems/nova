using System;
using System.Runtime.InteropServices;
using System.Text;

namespace Nova.Client.Planet {

  // nova-terrain's C library (server/nova-terrain-ffi/src/lib.rs, which says
  // what each call does): the planets' ground, generated in this process by
  // the code the server runs. Mono finds it beside this assembly, by its
  // platform's name: libNovaTerrain.so, libNovaTerrain.dylib,
  // NovaTerrain.dll.
  static unsafe class Native {
    const string Lib = "NovaTerrain";
    // nova_terrain_ffi::VERSION.
    public const uint Version = 6;

    [StructLayout(LayoutKind.Sequential)]
    public struct Info {
      public double Radius, MaxRelief;
      public uint MaxLevel, Sea;
      // Eight materials, linear red, green and blue.
      public fixed float Palette[8 * 3];
      // The cosines of the slopes where rock begins and is all there is.
      public fixed float RockSlope[2];
      // And where it begins to darken and is darkest, and what is left of it
      // there.
      public fixed float RockShade[4];
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MeshView {
      public ulong MeshId;
      public PatchKey Key;
      public double CentreX, CentreY, CentreZ;
      public Vertex* Vertices;
      public ushort* Indices;
      // OutlineBytes of them, to keep for Hidden.
      public byte* Outline;
      public uint VertexCount, IndexCount;
      public UnityEngine.Vector3 BoundsMin, BoundsMax;
      public float ErrorM, BuildMs;
    }

    // nova_terrain_ffi::Vertex; PatchPool.Layout is the same to Unity.
    [StructLayout(LayoutKind.Sequential)]
    public struct Vertex {
      public UnityEngine.Vector3 Position, Normal;
      public uint Material0To3, Material4To7;
      public UnityEngine.Vector3 Morph;
      public uint Lean;
    }

    // nova_terrain_ffi::Outline.
    public const int OutlineBytes = 4 * 4 * 24;

    [StructLayout(LayoutKind.Sequential)]
    public struct Stats {
      public uint Waiting, Building, Ready, Held;
      public ulong Bytes, Built;
    }

    [DllImport(Lib)] static extern uint nt_version();
    [DllImport(Lib)] static extern IntPtr nt_open(byte[] planet, uint threads);
    [DllImport(Lib)] public static extern void nt_close(IntPtr h);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_info(IntPtr h, out Info info);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_request(IntPtr h, PatchKey key, float priority);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_cancel(IntPtr h, PatchKey key);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_poll(IntPtr h, out MeshView mesh);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_release(IntPtr h, ulong mesh);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_stats(IntPtr h, out Stats stats);
    [DllImport(Lib)] static extern double nt_height(IntPtr h, double* dir);
    [DllImport(Lib)] static extern uint nt_hidden(IntPtr h, double* eye, double about, double known, float top, IntPtr[] outlines, uint count, byte[] hidden);

    // Why the library cannot be used, or null.
    public static string Problem() {
      uint version;
      try {
        version = nt_version();
      } catch (Exception e) when (e is DllNotFoundException || e is EntryPointNotFoundException || e is BadImageFormatException) {
        return "Nova's terrain library (NovaTerrain, beside Nova.Client.dll in GameData/Nova) is missing or cannot be loaded: " + e.Message;
      }
      return version == Version ? null : "Nova's terrain library (NovaTerrain) is version " + version + ", and Nova.Client needs version " + Version + ".";
    }

    // Zero for a planet the library has no recipe for.
    public static IntPtr Open(string planet, uint threads) => nt_open(Encoding.UTF8.GetBytes(planet + "\0"), threads);

    // The finest ground above the radius along a body-fixed direction (+Z
    // north), m; NaN for no direction.
    public static double Height(IntPtr h, double x, double y, double z) {
      double* dir = stackalloc double[3];
      dir[0] = x; dir[1] = y; dir[2] = z;
      return nt_height(h, dir);
    }

    // Which of the first `count` patches are hidden behind the others from an
    // eye above the ground (body-fixed, m), and how many.
    public static int Hidden(IntPtr h, double x, double y, double z, double about, double known, float top, IntPtr[] outlines, int count, byte[] hidden) {
      double* eye = stackalloc double[3];
      eye[0] = x; eye[1] = y; eye[2] = z;
      return (int)nt_hidden(h, eye, about, known, top, outlines, (uint)count, hidden);
    }
  }
}
