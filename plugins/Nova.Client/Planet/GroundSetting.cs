using System.Collections.Generic;

namespace Nova.Client.Planet {

  // Whose terrain a session is on, Nova's own or KSP's: the environment's
  // NOVA_TERRAIN, Nova's unless it is "ksp", which the server the mod starts
  // is given with it. A server it did not start has a setting of its own, and
  // what stands on the ground of the one would be in the air over the
  // other's, or under it. Never one where the other was meant: what cannot be
  // had is refused. Plain C# (Nova.ViewerCases).
  static class GroundSetting {
    public const string Env = "NOVA_TERRAIN";

    public static bool Nova(string value) => value != "ksp";

    public sealed class Refusal { public string Why, Fix; }

    // What the player is told if the setting is neither word, as nova-server
    // has it; else null.
    public static Refusal Unread(string value) {
      if (string.IsNullOrEmpty(value) || value == "ksp" || value == "nova") return null;
      return new Refusal {
        Why = Env + " is \"" + value + "\", which is neither ground: it is ksp or nova.",
        Fix = "Start KSP with " + Env + "=ksp in its environment for stock's ground, or without " + Env + " for Nova's: change it, and restart KSP.",
      };
    }

    // And if KSP's setting is not that of the server at `address`, which
    // makes the ground of the bodies `made`; else null.
    public static Refusal Mismatch(string value, ICollection<string> made, string address) {
      bool nova = Nova(value);
      if (nova == made.Count > 0) return null;
      string here = (nova ? "Nova's own terrain (" : "its own terrain (") + Env + (string.IsNullOrEmpty(value) ? " is not set" : "=" + value) + ")";
      string there = nova ? "KSP's (--terrain ksp)" : "Nova's (--terrain nova)";
      return new Refusal {
        Why = "KSP is set to draw " + here + ", and nova-server at " + address + " runs on " + there + ". Craft would not stand on the ground you see.",
        Fix = "For Nova's terrain, start both without " + Env + " and --terrain; for KSP's, start KSP with " + Env + "=ksp in its environment and nova-server with --terrain ksp. Then restart KSP.",
      };
    }

    // And if Nova's ground is wanted and cannot be drawn, for `problem`; the
    // server is KSP's own, or the one at `address`.
    public static Refusal Missing(string problem, bool windows, string address) => new Refusal {
      Why = problem,
      Fix = (windows
          ? "Nova's ground is not made for Windows yet."
          : "Install the whole of Nova again (if you built it yourself, `just client-install` names what is not built and how to build it), and restart KSP.") +
        " To play on stock's ground instead, start KSP with " + Env + "=ksp in its environment" +
        (address != null ? " and nova-server at " + address + " with --terrain ksp" : "") + (windows ? ", and restart KSP." : ".") +
        " A game is only ever opened on the ground it was made on.",
    };
  }
}
