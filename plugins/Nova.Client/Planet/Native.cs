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
    public const uint Version = 2;

    [StructLayout(LayoutKind.Sequential)]
    public struct Key : IEquatable<Key> {
      public uint Face, Level, X, Y;
      public bool Equals(Key o) => Face == o.Face && Level == o.Level && X == o.X && Y == o.Y;
      public override bool Equals(object o) => o is Key k && Equals(k);
      public override int GetHashCode() => (int)(((X * 73856093u) ^ (Y * 19349663u) ^ (Level * 83492791u)) * 6u + Face);
      public override string ToString() => Face + "/" + Level + "/" + X + "/" + Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Info {
      public double Radius, MaxRelief;
      public uint MaxLevel, Sea;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MeshView {
      public ulong MeshId;
      public Key Key;
      public double CentreX, CentreY, CentreZ;
      public Vertex* Vertices;
      public ushort* Indices;
      public uint VertexCount, IndexCount;
      public UnityEngine.Vector3 BoundsMin, BoundsMax;
      public float ErrorM, BuildMs;
    }

    // nova_terrain_ffi::Vertex; PatchPool.Layout is the same to Unity.
    [StructLayout(LayoutKind.Sequential)]
    public struct Vertex {
      public UnityEngine.Vector3 Position, Normal;
      public uint Colour, Material0To3, Material4To7;
      public UnityEngine.Vector3 Morph;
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
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_request(IntPtr h, Key key, float priority);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_cancel(IntPtr h, Key key);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_poll(IntPtr h, out MeshView mesh);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_release(IntPtr h, ulong mesh);
    [DllImport(Lib)] [return: MarshalAs(UnmanagedType.I1)] public static extern bool nt_stats(IntPtr h, out Stats stats);
    [DllImport(Lib)] static extern double nt_height(IntPtr h, double* dir);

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
  }
}
