using System;
using System.IO;

namespace Nova.Client {

  // The setting that makes the mod a client of a server it did not start
  // (a server on another machine, for development): where its control
  // channel is and the token it requires. With none, the mod starts its own
  // server, as a player's install always does.
  //
  // First found wins: the environment (NOVA_SERVER_ATTACH=<host>:<port>,
  // NOVA_SERVER_TOKEN), else GameData/Nova/attach.txt, lines
  // `control=<host>:<port>` and `token=<token>`, blank lines and lines
  // starting # ignored. Not a .cfg: KSP would read it as a ConfigNode.
  sealed class Attach {
    public const string ControlEnv = "NOVA_SERVER_ATTACH";
    public const string TokenEnv = "NOVA_SERVER_TOKEN";
    public const string FileName = "attach.txt";

    public string Control;
    public string Token;
    // Where the setting came from, for messages.
    public string Source;

    // Null when there is no attach setting. A setting that is there and
    // wrong throws FormatException naming it: never a quiet fallback to a
    // server of the mod's own.
    public static Attach Read(string modDirectory) {
      string control = Environment.GetEnvironmentVariable(ControlEnv);
      if (!string.IsNullOrEmpty(control))
        return Checked(control, Environment.GetEnvironmentVariable(TokenEnv), "environment " + ControlEnv);

      string path = Path.Combine(modDirectory, FileName);
      if (!File.Exists(path)) return null;
      string token = null;
      int number = 0;
      foreach (string raw in File.ReadAllLines(path)) {
        number++;
        string line = raw.Trim();
        if (line.Length == 0 || line.StartsWith("#")) continue;
        int eq = line.IndexOf('=');
        string key = eq < 0 ? line : line.Substring(0, eq).Trim();
        string value = eq < 0 ? null : line.Substring(eq + 1).Trim();
        if (key == "control" && value != null) control = value;
        else if (key == "token" && value != null) token = value;
        else throw new FormatException(path + " line " + number + ": expected control=<host>:<port> or token=<token>, found '" + line + "'");
      }
      return Checked(control, token, path);
    }

    static Attach Checked(string control, string token, string source) {
      if (string.IsNullOrEmpty(control)) throw new FormatException(source + " has no control=<host>:<port>");
      int colon = control.LastIndexOf(':');
      if (colon <= 0 || !ushort.TryParse(control.Substring(colon + 1), out ushort port) || port == 0)
        throw new FormatException(source + ": control '" + control + "' is not <host>:<port>");
      return new Attach { Control = control, Token = token ?? "", Source = source };
    }
  }
}
