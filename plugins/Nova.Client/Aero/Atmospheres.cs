using System.Collections.Generic;
using P = Nova.Protocol.Control;

namespace Nova.Client.Aero {

  // Every body's air, as the server last sent it (SetAtmospheres; aero.md
  // AERO-2, architecture D29), by FlightGlobals.Bodies index: the index
  // each BodyDef was reported with. KSP's own air (staticPressurekPa,
  // atmDensity, GetDensity) is never read for anything Nova computes. A
  // body with no table, or no SetAtmospheres yet, has no air.
  static class Atmospheres {
    static Dictionary<uint, Atmosphere> bodies = new Dictionary<uint, Atmosphere>();

    // Whether the table is keyed by KSP's own body indices: a SetAtmospheres
    // has arrived since the server accepted this KSP's install report
    // (InstallAccepted). Until then `At` gives no air.
    public static bool Ready { get; private set; }
    static bool installAccepted;

    // The server has accepted the install report; the SetAtmospheres that
    // follows its InstallCheck is keyed by the indices reported.
    public static void InstallAccepted() => installAccepted = true;

    // A new connection (Welcome): the table that follows is keyed by the
    // server's fixture bodies again until this connection's install report
    // is accepted.
    public static void Connected() {
      installAccepted = false;
      Ready = false;
    }

    // The latest replaces the last whole. The first comes just after
    // Welcome, keyed by the ids of the server's fixture bodies, which are
    // not KSP's indices; it is right only once the server has accepted
    // this KSP's install report, after whose InstallCheck the server sends
    // the table again keyed by the indices reported. Between the two, a
    // lookup by KSP's index may find another body's air or none, so `At`
    // gives none until then (Ready).
    public static void Set(P.SetAtmospheres m) {
      var next = new Dictionary<uint, Atmosphere>();
      foreach (P.BodyAtmosphere b in m.Bodies) {
        next[b.Body] = new Atmosphere {
          DepthM = b.DepthM,
          PressurePa = Keys(b.PressurePas),
          TemperatureK = Keys(b.TemperatureKs),
          MolarMassKgPerMol = b.MolarMassKgPerMol,
          AdiabaticIndex = b.AdiabaticIndex,
        };
      }
      bodies = next;
      if (installAccepted) Ready = true;
      Log.Info("the server's air: " + next.Count + " bodies");
    }

    static CurveKey[] Keys(List<P.CurveKey> keys) {
      var out_ = new CurveKey[keys.Count];
      for (int i = 0; i < keys.Count; i++)
        out_[i] = new CurveKey(keys[i].AltitudeM, keys[i].Value, keys[i].InTangent, keys[i].OutTangent);
      return out_;
    }

    // The air at an altitude above `body`'s radius.
    public static Air At(CelestialBody body, double altitudeM) {
      if (!Ready || body == null) return Air.None;
      int index = FlightGlobals.Bodies.IndexOf(body);
      if (index < 0 || !bodies.TryGetValue((uint)index, out Atmosphere a)) return Air.None;
      return a.At(altitudeM);
    }
  }
}
