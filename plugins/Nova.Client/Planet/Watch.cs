using System;
using System.Collections.Generic;
using UnityEngine;

namespace Nova.Client.Planet {

  // TEST HOOKS ONLY (op=planet_watch). While on, judges every frame in which
  // the ground of a body of Nova's ought to be drawn: whether some of it is
  // not, whether the camera is under what is drawn, and how many levels
  // apart neighbours are. It goes on across scenes and bodies.
  sealed partial class PlanetView {
    sealed class Watch {
      // Frames in which the ground ought to be drawn; of these, those the
      // loading screen covers.
      public int Due, DueBehindLoading;
      // Some of it that can be seen is not drawn.
      public int Holes, HolesBehindLoading, LongestHole;
      public double HoleS;
      // The camera beneath the drawn ground, which has no underside: the sky.
      public int Under, UnderBehindLoading;
      // Drawn whole, but coarser than wanted.
      public int Coarse;
      // Flight or the space centre with a camera and no body yet.
      public int NoBody;
      // Frames by the largest step in level between neighbours, all built
      // and while building.
      public readonly int[] StepsDone = new int[16], StepsBuilding = new int[16];
      public string Events = "";
      int hole;
      LoadingBufferMask mask;

      public void Frame(PlanetView v, Camera camera, NovaTerrain.Ground at) {
        if (camera == null || !camera.enabled || MapView.MapIsEnabled) { hole = 0; return; }
        if (at == null) {
          if (FlightGlobals.fetch == null || FlightGlobals.currentMainBody == null) NoBody++;
          hole = 0;
          return;
        }
        if (mask == null) mask = FindObjectOfType<LoadingBufferMask>();
        bool loading = mask != null && mask.camera != null && mask.camera.enabled;
        Due++;
        if (loading) DueBehindLoading++;
        bool whole = v.ground == at && v.covered;
        foreach (Patch p in v.shown) whole &= p.Object != null && p.Object.activeInHierarchy && p.Renderer.enabled && p.Mesh != null;
        if (!whole) {
          Holes++;
          if (loading) HolesBehindLoading++;
          HoleS += Time.unscaledDeltaTime;
          LongestHole = Math.Max(LongestHole, ++hole);
          if (hole == 1) Note("hole", loading);
          return;
        }
        hole = 0;
        if (v.waitingFor > 0) Coarse++;
        Node under = v.Drawn(v.eye.normalized);
        if (under != null && Readable(under.Patch) && v.eye.magnitude < v.DrawnRadius(under, v.eye.normalized)) {
          Under++;
          if (loading) UnderBehindLoading++;
          if (Under <= 3) Note("under level " + under.Key.Level, loading);
        }
        int step = 0;
        foreach (Node n in v.roots) step = Math.Max(step, v.Steps(n));
        (v.waitingFor > 0 ? StepsBuilding : StepsDone)[step]++;
      }

      static bool Readable(Patch p) => p.Mesh.isReadable;

      void Note(string what, bool loading) {
        if (Events.Length < 2000) Events += what + (loading ? " (loading screen)" : "") + " in " + HighLogic.LoadedScene + " at frame " + Time.frameCount + "; ";
      }

      public Dictionary<string, object> Answer() => new Dictionary<string, object> {
        ["due"] = Due, ["due_behind_loading"] = DueBehindLoading, ["holes"] = Holes, ["holes_behind_loading"] = HolesBehindLoading,
        ["longest_hole_frames"] = LongestHole, ["hole_s"] = HoleS, ["under"] = Under, ["under_behind_loading"] = UnderBehindLoading,
        ["coarser_than_wanted"] = Coarse, ["no_body"] = NoBody,
        ["steps_done"] = string.Join(" ", StepsDone), ["steps_building"] = string.Join(" ", StepsBuilding), ["events"] = Events,
      };
    }

    static Watch watch;
    internal static object HookWatch(bool on, bool reset) {
      object answer = watch?.Answer();
      if (!on) watch = null;
      else if (watch == null || reset) watch = new Watch();
      return answer;
    }

    // The place of a direction on the cube.
    static int FaceOf(Vector3d dir, out double u, out double v) {
      int face = 0;
      double most = double.MinValue;
      for (int f = 0; f < 6; f++) {
        double d = Vector3d.Dot(dir, FaceCentre[f]);
        if (d > most) { most = d; face = f; }
      }
      u = Vector3d.Dot(dir, FaceX[face]) / most;
      v = Vector3d.Dot(dir, FaceY[face]) / most;
      return face;
    }

    // The patch drawn there, or null.
    Node Drawn(Vector3d dir) {
      Node n = roots[FaceOf(dir, out double u, out double v)];
      while (n != null) {
        if (n.Patch != null && n.Patch.Shown) return n;
        if (n.Children == null) return null;
        double cells = 2u << (int)n.Key.Level;
        int x = (int)Math.Floor((u + 1.0) / 2.0 * cells) - 2 * (int)n.Key.X, y = (int)Math.Floor((v + 1.0) / 2.0 * cells) - 2 * (int)n.Key.Y;
        n = n.Children[Mathf.Clamp(x, 0, 1) + 2 * Mathf.Clamp(y, 0, 1)];
      }
      return null;
    }

    // Of the drawn ground there, between its vertices, m from the centre.
    double DrawnRadius(Node n, Vector3d dir) {
      FaceOf(dir, out double u, out double v);
      double cells = 32.0 * (1u << (int)n.Key.Level);
      double x = (u + 1.0) / 2.0 * cells - 32.0 * n.Key.X, y = (v + 1.0) / 2.0 * cells - 32.0 * n.Key.Y;
      int i = Mathf.Clamp((int)x, 0, 31), j = Mathf.Clamp((int)y, 0, 31);
      x -= i; y -= j;
      Vector3[] all = n.Patch.Mesh.vertices;
      // On the plane of each vertex triple a direction meets a radius that is
      // near enough the mean of theirs; the planet's bulge is the difference.
      Vector3d P(int a, int b) => n.Patch.Centre + (Vector3d)all[(j + b) * 33 + i + a];
      Vector3d on = (P(0, 0) * (1 - x) + P(1, 0) * x) * (1 - y) + (P(0, 1) * (1 - x) + P(1, 1) * x) * y;
      return Vector3d.Dot(on, dir);
    }

    // The most levels a patch drawn under `n` is finer than a neighbour.
    int Steps(Node n) {
      if (n == null) return 0;
      int most = 0;
      if (n.Patch != null && n.Patch.Shown) {
        double half = 1.0 / (1u << (int)n.Key.Level), out_ = half * 1.001;
        double u = (2.0 * n.Key.X + 1.0) * half - 1.0, v = (2.0 * n.Key.Y + 1.0) * half - 1.0;
        int f = (int)n.Key.Face;
        for (int side = 0; side < 4; side++) {
          double a = u + (side == 0 ? out_ : side == 1 ? -out_ : 0.0), b = v + (side == 2 ? out_ : side == 3 ? -out_ : 0.0);
          Node other = Drawn((FaceCentre[f] + FaceX[f] * a + FaceY[f] * b).normalized);
          if (other != null) most = Math.Max(most, (int)n.Key.Level - (int)other.Key.Level);
        }
        return most;
      }
      if (n.Children != null) foreach (Node c in n.Children) most = Math.Max(most, Steps(c));
      return most;
    }
  }
}
