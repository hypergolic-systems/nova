using System;
using System.Collections.Generic;
using UnityEngine;

namespace Nova.Client.Planet {

  // Nova's own planets in KSP: whether they are on, which bodies have one,
  // and the ground's height. Off (the player asked for KSP's), nothing here
  // runs and no library is loaded.
  static class NovaTerrain {
    // Whether the planets are to be Nova's. The server must be of the same
    // mind (GroundSetting.Mismatch, asked at its Welcome).
    public static readonly string Setting = Environment.GetEnvironmentVariable(GroundSetting.Env);
    static readonly bool wanted = GroundSetting.Nova(Setting);
    // Why they cannot be drawn though they are wanted, or null: Nova then
    // refuses to run (NovaClient.ReportInstall), and nothing here is on. Never
    // KSP's instead: games would be made on ground nobody asked for.
    public static readonly string Problem = wanted ? Native.Problem() ?? GroundMaterial.Problem() ?? Sea.Problem() ?? Lava.Problem() ?? CaveGlow.Problem() ?? GlobeAir.Problem() : null;
    public static readonly bool On = wanted && Problem == null;

    // For the test hooks: the heights asked for on the main thread.
    public static long HeightCalls, HeightTicks;
    // Of these, for the quads a server is sent (NovaClient.TerrainUpdate).
    public static long QuadHeightCalls, QuadHeightTicks;

    public sealed class Ground {
      public CelestialBody Body;
      public IntPtr Handle;
      public Native.Info Info;
      // The finest ground's distance from the centre along a direction in
      // the PQS's axes (+Y north), m.
      // Stock asks some ten times a physics step, mostly for the same
      // vessel's: the last few answers are kept.
      public double Radius(Vector3d dir) {
        for (int i = 0; i < Kept; i++)
          if (lastDir[i].x == dir.x && lastDir[i].y == dir.y && lastDir[i].z == dir.z) return lastRadius[i];
        long start = System.Diagnostics.Stopwatch.GetTimestamp();
        double r = Info.Radius + Native.Height(Handle, dir.x, dir.z, dir.y);
        HeightTicks += System.Diagnostics.Stopwatch.GetTimestamp() - start;
        HeightCalls++;
        next = (next + 1) % Kept;
        lastDir[next] = dir;
        lastRadius[next] = r;
        return r;
      }
      // The ground has changed.
      public void Forget() { for (int i = 0; i < Kept; i++) lastDir[i] = Vector3d.zero; }
      const int Kept = 16;
      readonly Vector3d[] lastDir = new Vector3d[Kept];
      readonly double[] lastRadius = new double[Kept];
      int next;
    }

    static readonly Dictionary<PQS, Ground> grounds = new Dictionary<PQS, Ground>();
    static bool opened;

    // Every body the library has a recipe for, opened once Nova is in charge:
    // if it never is, a game started all the same is plain stock, ground and
    // all.
    public static Dictionary<PQS, Ground> Grounds {
      get {
        if (On && !opened && NovaClient.Instance != null && NovaClient.Instance.Active && FlightGlobals.fetch != null && FlightGlobals.Bodies != null && FlightGlobals.Bodies.Count > 0) {
          opened = true;
          uint.TryParse(Environment.GetEnvironmentVariable("NOVA_TERRAIN_THREADS"), out uint threads);
          foreach (CelestialBody body in FlightGlobals.Bodies) {
            if (body.pqsController == null) continue;
            IntPtr h = Native.Open(body.bodyName, threads);
            if (h == IntPtr.Zero) continue;
            if (!Native.nt_info(h, out Native.Info info)) { Native.nt_close(h); continue; }
            if (Math.Abs(info.Radius - body.Radius) > 1e-6) {
              Log.Error("terrain: " + body.bodyName + "'s radius is " + body.Radius + " m in KSP and " + info.Radius + " m in Nova's recipe; stock's terrain is kept");
              Native.nt_close(h);
              continue;
            }
            grounds[body.pqsController] = new Ground { Body = body, Handle = h, Info = info };
            Log.Info("terrain: " + body.bodyName + " is Nova's, to level " + info.MaxLevel);
          }
        }
        return grounds;
      }
    }

    public static Ground Of(PQS pqs) => On && pqs != null && Grounds.TryGetValue(pqs, out Ground g) ? g : null;
    public static Ground Of(CelestialBody body) => body != null ? Of(body.pqsController) : null;

    public static void Close() {
      foreach (Ground g in grounds.Values) Native.nt_close(g.Handle);
      grounds.Clear();
    }
  }
}
