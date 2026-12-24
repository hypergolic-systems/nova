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
    public const uint Version = 14;
    // nova_terrain_ffi::VOLUME: the face of a key that is a cave's.
    public const uint CaveFace = 6;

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
      // Of IndexBytes each: 2, or 4 where there are too many vertices.
      public void* Indices;
      // OutlineBytes of them, to keep for Hidden.
      public byte* Outline;
      public uint VertexCount, IndexCount, IndexBytes;
      public UnityEngine.Vector3 BoundsMin, BoundsMax;
      public float ErrorM, BuildMs;
    }

    // nova_terrain_ffi::ReliefView: ReliefFrame.Bytes of BC3 and of BC5, or
    // null.
    [StructLayout(LayoutKind.Sequential)]
    public struct ReliefView {
      public ulong Id;
      public PatchKey Key;
      public IntPtr Colour, Lean;
      public uint Bytes;
      public float BuildMs;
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
    public struct Volume {
      public double CentreX, CentreY, CentreZ, Half;
      public double OpeningX, OpeningY, OpeningZ, OpeningM;
    }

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
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_request_relief(IntPtr h, PatchKey key, float priority);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_cancel_relief(IntPtr h, PatchKey key);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_poll_relief(IntPtr h, out ReliefView relief);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_release(IntPtr h, ulong mesh);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_stats(IntPtr h, out Stats stats);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] static extern bool nt_edit(IntPtr h, byte[] edits, UIntPtr length);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_is_made(IntPtr h);
    [DllImport(Lib)] public static extern uint nt_touches(IntPtr h, byte[] edit, PatchKey key);
    [DllImport(Lib)] public static extern uint nt_volumes(IntPtr h, out Volume first, uint room);
    [DllImport(Lib)] static extern uint nt_openings(IntPtr h, [Out] PatchKey[] keys, uint room);
    [DllImport(Lib)] static extern double nt_open_way(IntPtr h, double* from, double* to, double margin);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] static extern bool nt_in_cave(IntPtr h, double* at);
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

    // nova_terrain::Edit::BYTES.
    public const int EditBytes = 49;
    // Every edit of a planet, end to end; false if one is no edit.
    public static bool Edit(IntPtr h, byte[] edits) => nt_edit(h, edits, (UIntPtr)(uint)edits.Length);

    // The finest patches a cave may be open to the sky within.
    public static PatchKey[] Openings(IntPtr h) {
      var keys = new PatchKey[nt_openings(h, null, 0)];
      uint n = nt_openings(h, keys, (uint)keys.Length);
      if (n < keys.Length) Array.Resize(ref keys, (int)n);
      return keys;
    }

    // How far of the way from one place to another (the PQS's axes, m) a
    // camera may go that looks at the first in a cave: 0 to 1.
    public static double OpenWay(IntPtr h, Vector3d from, Vector3d to, double margin) {
      double* p = stackalloc double[6];
      p[0] = from.x; p[1] = from.z; p[2] = from.y;
      p[3] = to.x; p[4] = to.z; p[5] = to.y;
      return nt_open_way(h, p, p + 3, margin);
    }

    // Whether a place (the PQS's axes, m) is in a cave's air.
    public static bool InCave(IntPtr h, Vector3d at) {
      double* p = stackalloc double[3];
      p[0] = at.x; p[1] = at.z; p[2] = at.y;
      return nt_in_cave(h, p);
    }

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
