using System;
using Nova.Client.Planet;

namespace Nova.ViewerCases {

  // Whose terrain KSP draws and whose the server stands craft on must be
  // the same (GroundSetting).
  static class SettingCases {
    // What is wrong, or null.
    public static string Agree() {
      foreach (string value in new[] { null, "", "ksp", "nova" }) {
        bool nova = GroundSetting.Nova(value);
        Check(nova == (value == "nova"), "NOVA_TERRAIN=" + value + " is Nova's terrain only if it says so");
        foreach (string[] made in new[] { new string[0], new[] { "Kerbin", "Mun" } }) {
          GroundSetting.Refusal refusal = GroundSetting.Mismatch(value, made, "10.0.0.1:47600");
          bool same = nova == made.Length > 0;
          Check(same == (refusal == null), "NOVA_TERRAIN=" + value + " with a server making the ground of " + made.Length + " bodies");
          if (refusal == null) continue;
          // Both settings, and what to do on each side.
          foreach (string part in new[] { "NOVA_TERRAIN", "--terrain " + (nova ? "ksp" : "nova"), "10.0.0.1:47600" })
            Check(refusal.Why.Contains(part), "it names " + part + ": " + refusal.Why);
          foreach (string part in new[] { "NOVA_TERRAIN=nova", "nova-server", "restart" })
            Check(refusal.Fix.Contains(part), "it says what to do, " + part + ": " + refusal.Fix);
        }
      }
      return null;
    }

    static void Check(bool ok, string what) {
      if (!ok) throw new Exception(what);
    }
  }
}
