using System.Collections.Generic;

namespace Nova.Client.Planet {

  // Whose terrain a session is on, KSP's or Nova's own: the environment's
  // NOVA_TERRAIN, which the server the mod starts is given with it. A server
  // it did not start has a setting of its own, and what stands on the ground
  // of the one would be in the air over the other's, or under it. Plain C#
  // (Nova.ViewerCases).
  static class GroundSetting {
    public const string Env = "NOVA_TERRAIN";

    public static bool Nova(string value) => value == "nova";

    public sealed class Refusal { public string Why, Fix; }

    // What the player is told if KSP's setting is not that of the server at
    // `address`, which makes the ground of the bodies `made`; else null.
    public static Refusal Mismatch(string value, ICollection<string> made, string address) {
      bool nova = Nova(value);
      if (nova == made.Count > 0) return null;
      string here = nova ? "Nova's own terrain (" + Env + "=nova)" : "its own terrain (" + Env + " is " + (string.IsNullOrEmpty(value) ? "not set" : value) + ")";
      string there = nova ? "KSP's (--terrain ksp)" : "Nova's (--terrain nova)";
      return new Refusal {
        Why = "KSP is set to draw " + here + ", and nova-server at " + address + " runs on " + there + ". Craft would not stand on the ground you see.",
        Fix = "For Nova's terrain, start KSP with " + Env + "=nova in its environment and nova-server with --terrain nova; for KSP's, start both without. Then restart KSP.",
      };
    }
  }
}
