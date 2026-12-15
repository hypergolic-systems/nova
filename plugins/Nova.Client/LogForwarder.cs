using System;
using System.Collections.Generic;
using System.IO;
using HarmonyLib;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // KSP's log, streamed to nova-server (KspLog on the control channel),
  // which writes it to ksp.log in its data directory: the one place KSP's
  // log is kept, whether the server runs here or on another machine.
  //
  // Every message Unity logs, on any thread, is queued from the moment the
  // mod loads. The queue is drained into one batch per frame once the
  // server has welcomed the mod. Up to Capacity lines wait for that; past
  // it the oldest go, and the next batch says how many.
  static class LogForwarder {
    const int Capacity = 4000;
    // One batch stays well under the control channel's 16 MiB.
    const int BatchLines = 1000;
    const int BatchChars = 1 << 20;
    const int FieldChars = 16 * 1024;

    static readonly object gate = new object();
    static readonly Queue<P.KspLogLine> queue = new Queue<P.KspLogLine>();
    static uint dropped;
    static bool hooked;
    // Set while this thread is inside the hook: anything logged from in
    // here (nothing should be) does not come back round.
    [ThreadStatic] static bool inside;

    public static void Start() {
      lock (gate) {
        if (hooked) return;
        hooked = true;
      }
      Application.logMessageReceivedThreaded += OnMessage;
    }

    static void OnMessage(string message, string stackTrace, LogType type) {
      if (inside) return;
      inside = true;
      try {
        bool traced = type == LogType.Error || type == LogType.Assert || type == LogType.Exception;
        var line = new P.KspLogLine {
          UnixMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(),
          Kind = KindOf(type),
          Text = Clip(message),
          StackTrace = traced ? Clip(stackTrace) : "",
        };
        lock (gate) {
          if (queue.Count >= Capacity) {
            queue.Dequeue();
            dropped++;
          }
          queue.Enqueue(line);
        }
      } catch (Exception) {
        // A line that cannot be queued is lost; logging why would come
        // straight back here.
      } finally {
        inside = false;
      }
    }

    static P.KspLogKind KindOf(LogType type) {
      switch (type) {
        case LogType.Warning: return P.KspLogKind.KspLogKindWarning;
        case LogType.Error: return P.KspLogKind.KspLogKindError;
        case LogType.Assert: return P.KspLogKind.KspLogKindAssert;
        case LogType.Exception: return P.KspLogKind.KspLogKindException;
        default: return P.KspLogKind.KspLogKindLog;
      }
    }

    static string Clip(string s) {
      if (string.IsNullOrEmpty(s)) return "";
      return s.Length <= FieldChars ? s : s.Substring(0, FieldChars) + " [... " + (s.Length - FieldChars) + " more characters]";
    }

    // The next batch, or null if nothing is waiting.
    public static P.KspLog Take() {
      lock (gate) {
        if (queue.Count == 0 && dropped == 0) return null;
        var batch = new P.KspLog { Dropped = dropped };
        dropped = 0;
        int chars = 0;
        while (queue.Count > 0 && batch.Lines.Count < BatchLines && chars < BatchChars) {
          P.KspLogLine line = queue.Dequeue();
          chars += line.Text.Length + line.StackTrace.Length;
          batch.Lines.Add(line);
        }
        return batch;
      }
    }

    // Stock's KSP.log, off: KSPLog writes every message to it from a
    // callback of its own. The callback comes off its list and the file is
    // closed; what KSP logged before this stays in it. KSPLog starts before
    // any mod loads, so this normally succeeds at once; if it has not yet
    // opened its file this says false and is asked again.
    public static bool TurnOffKspLog(string whereItGoes) {
      KSPLog stock = KSPLog.Instance;
      if (stock == null) return false;
      var field = AccessTools.Field(typeof(KSPLog), "fileStream");
      if (!(field?.GetValue(stock) is StreamWriter file) || ReferenceEquals(file, StreamWriter.Null)) return false;
      // Said first, so that it is KSP.log's last line.
      Log.Info("KSP.log is off from here on: KSP's log is streamed to nova-server, which writes it to " + whereItGoes);
      // Stock's LastError and LastStackTrace (read by its ConsoleCommands) are set in LogToFile and stop updating here.
      KSPLog.RemoveLogCallback((Application.LogCallback)Delegate.CreateDelegate(typeof(Application.LogCallback), stock, "LogToFile"));
      // A null stream that stock's OnDestroy may flush and close, and that a
      // message already on its way on another thread writes to harmlessly.
      field.SetValue(stock, StreamWriter.Null);
      try {
        file.Flush();
        file.Close();
      } catch (Exception) {
        // Closed already, or a write racing this one: the file is done with.
      }
      return true;
    }
  }
}
