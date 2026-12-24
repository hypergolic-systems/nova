using System;
using System.Collections.Generic;
using UnityEngine;

namespace Nova.Client.Planet {

  // TEST HOOKS ONLY (op=planet_trace): what the view did in each frame, to
  // tell what a long one has that its neighbours have not.
  sealed partial class PlanetView {
    sealed class Trace {
      public static readonly string[] Columns = {
        "frame_ms", "altitude_m", "view_ms", "select_ms", "upload_ms", "hide_ms", "relief_upload_ms", "relief_lay_ms", "sea_ms",
        "uploads", "reliefs", "released", "judged", "drawn", "newly_shown", "waiting", "rebased", "gc", "heap_mb", "origin_moved_m",
      };
      public readonly List<double[]> Frames = new List<double[]>();
      double select, upload, hide, reliefUpload, reliefLay;
      int uploads, reliefs, released, judged, collected;
      Vector3d reference, origin;
      Figures of;

      public void Frame(PlanetView v) {
        Figures f = v.figures;
        int now = GC.CollectionCount(0);
        Vector3d at = v.ground != null ? v.ground.Body.position : Vector3d.zero;
        // A body opened since has figures of its own.
        if (of == f) {
          int shown = 0;
          foreach (Patch p in v.shown) if (p.ShownIn == v.frame) shown++;
          Frames.Add(new[] {
            Time.unscaledDeltaTime * 1000.0, v.ground != null ? v.eye.magnitude - v.ground.Info.Radius : 0.0, v.clock.Elapsed.TotalMilliseconds,
            f.SelectMs - select, f.UploadMs - upload, f.HideMs - hide, f.ReliefUploadMs - reliefUpload, f.ReliefLayMs - reliefLay, f.SeaMs,
            f.Uploads - uploads, f.Reliefs - reliefs, f.Released - released, f.Judged - judged, v.shown.Count, shown, v.waitingFor,
            v.reference == reference ? 0 : 1, now - collected, GC.GetTotalMemory(false) / 1e6, (at - origin).magnitude,
          });
        }
        of = f;
        select = f.SelectMs; upload = f.UploadMs; hide = f.HideMs; reliefUpload = f.ReliefUploadMs; reliefLay = f.ReliefLayMs;
        uploads = f.Uploads; reliefs = f.Reliefs; released = f.Released; judged = f.Judged; collected = now;
        reference = v.reference; origin = at;
      }
    }

    static Trace trace;
    // Begins a trace, or ends it and gives a row a frame.
    internal static object HookTrace(bool on) {
      Trace done = trace;
      trace = on ? new Trace() : null;
      if (on || done == null) return on;
      return new Dictionary<string, object> { ["columns"] = Trace.Columns, ["frames"] = done.Frames };
    }
  }
}
