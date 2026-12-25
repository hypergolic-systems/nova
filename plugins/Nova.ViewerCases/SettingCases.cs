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
        Check(nova == (value != "ksp"), "NOVA_TERRAIN=" + value + " is Nova's terrain unless it asks for KSP's");
        Check(GroundSetting.Unread(value) == null, "NOVA_TERRAIN=" + value + " can be read");
        foreach (string[] made in new[] { new string[0], new[] { "Kerbin", "Mun" } }) {
          GroundSetting.Refusal refusal = GroundSetting.Mismatch(value, made, "10.0.0.1:47600");
          bool same = nova == made.Length > 0;
          Check(same == (refusal == null), "NOVA_TERRAIN=" + value + " with a server making the ground of " + made.Length + " bodies");
          if (refusal == null) continue;
          // Both settings, and what to do on each side for either ground.
          Says(refusal.Why, "NOVA_TERRAIN", "--terrain " + (nova ? "ksp" : "nova"), "10.0.0.1:47600");
          Check(refusal.Why.Contains("not set") == string.IsNullOrEmpty(value), "it says whether KSP's is set: " + refusal.Why);
          Says(refusal.Fix, "NOVA_TERRAIN=ksp", "--terrain ksp", "without", "nova-server", "restart");
        }
      }
      return null;
    }

    // A word that is neither is an error, not a guess.
    public static string Words() {
      foreach (string value in new[] { "stock", "KSP", "Nova", " ksp", "0" }) {
        GroundSetting.Refusal refusal = GroundSetting.Unread(value);
        Check(refusal != null, "NOVA_TERRAIN=" + value + " is refused");
        Says(refusal.Why, "NOVA_TERRAIN", "\"" + value + "\"");
        Says(refusal.Fix, "NOVA_TERRAIN=ksp", "restart KSP");
      }
      return null;
    }

    // Without what draws Nova's ground the player is told what is missing,
    // how to get it, and how to play on stock's, wherever KSP runs.
    public static string Missing() {
      foreach (bool windows in new[] { false, true })
        foreach (string server in new[] { null, "10.0.0.1:47600" }) {
          GroundSetting.Refusal refusal = GroundSetting.Missing("Nova's sea (nova-sea) is missing.", windows, server);
          Says(refusal.Why, "Nova's sea (nova-sea) is missing.");
          Says(refusal.Fix, "NOVA_TERRAIN=ksp", "stock's ground", "restart KSP");
          // There is nothing to install on Windows, and it does not say so.
          Check(refusal.Fix.Contains("Windows") == windows && refusal.Fix.Contains("Install") != windows, "what can be done there: " + refusal.Fix);
          // A server KSP does not start has a setting of its own.
          Check(refusal.Fix.Contains("--terrain ksp") == (server != null) && (server == null || refusal.Fix.Contains(server)), "whose setting: " + refusal.Fix);
        }
      return null;
    }

    static void Says(string text, params string[] parts) {
      foreach (string part in parts) Check(text.Contains(part), "it says " + part + ": " + text);
    }

    static void Check(bool ok, string what) {
      if (!ok) throw new Exception(what);
    }
  }
}
