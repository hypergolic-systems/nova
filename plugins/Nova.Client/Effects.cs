using System;
using UnityEngine;
using P = Nova.Protocol.Control;
using R = Nova.Protocol.Realtime;

namespace Nova.Client {

  // What an engine's or a thruster's effects are drawn from, for
  // Nova.Client.Waterfall and Sounds.cs (specs/architecture.md §5.12): the server's latest
  // output for the part (PartOutput) and the newest snapshot of its vessel
  // (VesselMotion's air). Stock's engine, RCS and gimbal modules are gone
  // from every simulated part, and KSP's own air is not kept for a puppet,
  // so nothing here reads KSP. Everything is 0 for a part or vessel the
  // server has said nothing of (the editor, a part not yet sent).
  public static class Effects {
    static float Unit(double x) => double.IsNaN(x) || double.IsInfinity(x) ? 0f : (float)Math.Max(0.0, Math.Min(1.0, x));

    // An engine's share of its full thrust, 0..1, as the server's physics
    // applies it.
    public static float ThrustFraction(Part part) =>
      ThrustFraction(part != null ? NovaClient.Output(part.persistentId) : null);
    public static float ThrustFraction(P.PartOutput o) => o != null ? Unit(o.ThrustFraction) : 0f;

    // What an engine is doing (engines.md ENG-20).
    public static P.EngineState State(P.PartOutput o) => o != null ? o.EngineState : P.EngineState.EngineStateUnspecified;

    // The hardest any nozzle of an RCS part fires, 0..1.
    public static float RcsPeak(P.PartOutput o) {
      double peak = 0.0;
      if (o != null && o.RcsThrottles != null) foreach (double t in o.RcsThrottles) peak = Math.Max(peak, t);
      return Unit(peak);
    }

    // How many nozzles an RCS part has (Install.RcsNozzles, the one rule):
    // 0 for a part with none.
    public static int RcsNozzleCount(Part part) {
      NovaPartModule m = part != null ? part.FindModuleImplementing<NovaPartModule>() : null;
      return m != null ? Install.RcsNozzles(part, m.rcsTransformName).Length : 0;
    }

    // Whether the server draws this part (it has Nova's module): only such
    // parts' effects are fed from here.
    public static bool Drawn(Part part) => part != null && part.FindModuleImplementing<NovaPartModule>() != null;

    // An RCS part's nozzle `i`, in the order of its model's thruster
    // transforms (ReportPartGeometry's): its throttle, 0..1.
    public static float RcsThrottle(Part part, int i) {
      P.PartOutput o = part != null ? NovaClient.Output(part.persistentId) : null;
      return o != null && i >= 0 && o.RcsThrottles != null && i < o.RcsThrottles.Length ? Unit(o.RcsThrottles[i]) : 0f;
    }

    // The gimbal's deflection about the gimbal transform's own x (axis 0)
    // or y (axis 1), as a share of its range, -1..1.
    public static float GimbalShare(Part part, int axis) {
      P.PartOutput o = part != null ? NovaClient.Output(part.persistentId) : null;
      NovaPartModule m = part != null ? part.FindModuleImplementing<NovaPartModule>() : null;
      if (o == null || o.Gimbal == null || m == null || !(m.gimbalRangeDeg > 0f)) return 0f;
      double radians = axis == 0 ? o.Gimbal.X : axis == 1 ? o.Gimbal.Y : 0.0;
      double share = radians * 180.0 / Math.PI / m.gimbalRangeDeg;
      return double.IsNaN(share) || double.IsInfinity(share) ? 0f : (float)Math.Max(-1.0, Math.Min(1.0, share));
    }

    // The air the vessel flies through, from the server's newest snapshot:
    // density kg/m³ and Mach number; false (and 0) when the snapshot has
    // no motion for it.
    public static bool Air(Vessel vessel, out float density, out float mach) {
      density = 0f;
      mach = 0f;
      R.VesselMotion m = vessel != null && NovaClient.Instance != null ? NovaClient.Instance.NewestMotion(vessel.persistentId) : null;
      if (m == null) return false;
      density = float.IsNaN(m.AirDensity) || float.IsInfinity(m.AirDensity) ? 0f : Mathf.Max(0f, m.AirDensity);
      mach = float.IsNaN(m.Mach) || float.IsInfinity(m.Mach) ? 0f : Mathf.Max(0f, m.Mach);
      return true;
    }
  }
}
