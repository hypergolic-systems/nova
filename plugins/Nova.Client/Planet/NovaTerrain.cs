using System;
using System.Collections.Generic;
using UnityEngine;

namespace Nova.Client.Planet {

  // Nova's own planets in KSP: whether they are on, which bodies have one,
  // and the ground's height. Off, nothing here runs and no library is
  // loaded.
  static class NovaTerrain {
    // Whether the server's planets are Nova's.
    // TODO(terrain): Welcome's word for it, once the server gives one.
    static readonly bool wanted = Environment.GetEnvironmentVariable("NOVA_TERRAIN") == "nova";
    // Why they cannot be drawn though they are wanted, or null: Nova then
    // refuses to run (NovaClient.ReportInstall), and nothing here is on.
    public static readonly string Problem = wanted ? Native.Problem() : null;
    public static readonly bool On = wanted && Problem == null;

    public sealed class Ground {
      public CelestialBody Body;
      public IntPtr Handle;
      public Native.Info Info;
      // The finest ground's distance from the centre along a direction in
      // the PQS's axes (+Y north), m.
      public double Radius(Vector3d dir) => Info.Radius + Native.Height(Handle, dir.x, dir.z, dir.y);
    }

    static readonly Dictionary<PQS, Ground> grounds = new Dictionary<PQS, Ground>();
    static bool opened;

    // Every body the library has a recipe for, opened once KSP has its
    // bodies.
    public static Dictionary<PQS, Ground> Grounds {
      get {
        if (On && !opened && FlightGlobals.Bodies != null && FlightGlobals.Bodies.Count > 0) {
          opened = true;
          uint.TryParse(Environment.GetEnvironmentVariable("NOVA_TERRAIN_THREADS"), out uint threads);
          foreach (CelestialBody body in FlightGlobals.Bodies) {
            if (body.pqsController == null) continue;
            IntPtr h = Native.Open(body.bodyName, threads);
            if (h == IntPtr.Zero || !Native.nt_info(h, out Native.Info info)) continue;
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
