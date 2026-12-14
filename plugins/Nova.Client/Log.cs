using UnityEngine;

namespace Nova.Client {

  // Everything the mod logs carries this prefix, so KSP.log can be filtered.
  static class Log {
    const string Tag = "[Nova] ";
    public static int Warnings;
    public static int Errors;

    public static void Info(string message) => Debug.Log(Tag + message);

    public static void Warn(string message) {
      Warnings++;
      Debug.LogWarning(Tag + message);
    }

    public static void Error(string message) {
      Errors++;
      Debug.LogError(Tag + message);
    }
  }
}
