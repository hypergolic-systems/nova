using System.Collections.Generic;
using UnityEngine;

namespace Nova.TestDriver {

  // Counts every Unity log message and keeps the most recent errors and
  // exceptions so the client can assert "no new errors since seq N".
  public static class LogCapture {
    const int Capacity = 500;

    sealed class Entry {
      public long Seq;
      public string Type;
      public string Message;
      public string Stack;
    }

    static readonly object Gate = new object();
    static readonly Queue<Entry> Entries = new Queue<Entry>();
    static long seq;
    static long errors;
    static long exceptions;
    static long warnings;

    public static void Install() {
      Application.logMessageReceivedThreaded += OnLog;
    }

    static void OnLog(string message, string stack, LogType type) {
      lock (Gate) {
        switch (type) {
          case LogType.Warning: warnings++; return;
          case LogType.Error: case LogType.Assert: errors++; break;
          case LogType.Exception: exceptions++; break;
          default: return;
        }
        Entries.Enqueue(new Entry { Seq = ++seq, Type = type.ToString(), Message = message, Stack = stack });
        while (Entries.Count > Capacity) Entries.Dequeue();
      }
    }

    public static Dictionary<string, object> Counts() {
      lock (Gate) {
        return new Dictionary<string, object> {
          ["seq"] = seq, ["errors"] = errors, ["exceptions"] = exceptions, ["warnings"] = warnings,
        };
      }
    }

    public static List<object> Since(long since, int limit) {
      var result = new List<object>();
      lock (Gate) {
        foreach (var e in Entries) {
          if (e.Seq <= since) continue;
          if (result.Count >= limit) break;
          result.Add(new Dictionary<string, object> {
            ["seq"] = e.Seq, ["type"] = e.Type, ["message"] = e.Message, ["stack"] = e.Stack,
          });
        }
      }
      return result;
    }
  }
}
