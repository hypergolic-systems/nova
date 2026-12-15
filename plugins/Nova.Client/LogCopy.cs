using System;
using System.IO;
using UnityEngine;

namespace Nova.Client {

  // A copy of everything Unity logs, kept in the mod's PluginData while the
  // mod is attached to a server on another machine: there the copy is
  // synced back to the machine the server runs on, which cannot read the
  // player's own KSP.log. Every line is flushed as it is written, so the
  // copy is whole up to the moment KSP stopped.
  static class LogCopy {
    static readonly object gate = new object();
    static StreamWriter writer;

    // Truncates the file. Messages come on any thread. A file that cannot
    // be opened (not writable, held by the sync tool) is a warning, and the
    // game goes on with no copy.
    public static void Start(string path) {
      lock (gate) {
        if (writer != null) return;
        try {
          Directory.CreateDirectory(Path.GetDirectoryName(path));
          writer = new StreamWriter(new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.ReadWrite)) { AutoFlush = true };
        } catch (Exception e) {
          Log.Warn("KSP's log is not copied to " + path + ": " + e.Message);
          return;
        }
      }
      Application.logMessageReceivedThreaded += Write;
    }

    static void Write(string message, string stackTrace, LogType type) {
      lock (gate) {
        if (writer == null) return;
        try {
          writer.WriteLine("[" + type + "] " + message);
          if ((type == LogType.Error || type == LogType.Exception) && !string.IsNullOrEmpty(stackTrace))
            writer.Write(stackTrace.EndsWith("\n") ? stackTrace : stackTrace + "\n");
        } catch (Exception) {
          // A copy that cannot be written is not worth breaking the game
          // for, nor worth logging (which would come straight back here).
        }
      }
    }
  }
}
