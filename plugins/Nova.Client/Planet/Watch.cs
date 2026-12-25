using System;
using System.Collections.Generic;
using UnityEngine;

namespace Nova.Client.Planet {

  // TEST HOOKS ONLY (op=planet_watch). While on, judges every frame in which
  // the ground of a body of Nova's ought to be drawn: whether some of it is
  // not, whether the sea is whole, whether the camera is under what is drawn,
  // and how many levels apart neighbours are. It goes on across scenes and
  // bodies.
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
      // The sea: frames in which some of it within the horizon was not
      // drawn, or was drawn away from its place, and the most quads (of
      // stock's) or patches (of Nova's) of it.
      public int Sea, SeaBehindLoading, MostSea;
      // Frames of these in which there was none of it at all, on a body that
      // has one.
      public int NoSea;
      // The globe behind the ground was another frame's.
      public int Globe;
      // Drawn whole, but coarser than wanted.
      public int Coarse;
      // Flight or the space centre with a camera and no body yet; and with no
      // camera; and frames in which an exception ended the view's work.
      public int NoBody, NoCamera, Exceptions;
      // Frames by the largest step in level between neighbours, all built
      // and while building.
      public readonly int[] StepsDone = new int[16], StepsBuilding = new int[16];
      public string Events = "";
      int hole;
      LoadingBufferMask mask;

      public void Frame(PlanetView v, Camera camera, NovaTerrain.Ground at) {
        bool scene = HighLogic.LoadedSceneIsFlight || HighLogic.LoadedScene == GameScenes.SPACECENTER;
        if (scene && (camera == null || !camera.enabled) && !MapView.MapIsEnabled) NoCamera++;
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
        int lost = v.ground == at ? Lost(v, at) : 0;
        if (lost != 0) {
          Sea++;
          if (lost < 0) NoSea++;
          if (loading) SeaBehindLoading++;
          MostSea = Math.Max(MostSea, lost);
          if (Sea <= 3) Note(lost < 0 ? "no sea at all" : lost + " quads or patches of the sea lost", loading);
        }
        // Nothing shown is a hole, whatever the tree says of itself.
        bool whole = v.ground == at && v.covered && v.shown.Count > 0;
        foreach (Patch p in v.shown)
          whole &= p.Shown && p.Object != null && p.Object.activeInHierarchy && p.Renderer.enabled == (p.Mesh != null && !Planet.Sea.Hides(p)) && (p.Water == null || p.Water.Renderer.enabled);
        if (!whole) {
          Holes++;
          if (loading) HolesBehindLoading++;
          HoleS += Time.unscaledDeltaTime;
          LongestHole = Math.Max(LongestHole, ++hole);
          if (hole == 1) Note("hole", loading);
          return;
        }
        hole = 0;
        if (v.opacity > 0f && Globes.Astray(at.Body, v.opacity) && ++Globe <= 3) Note("another frame's globe behind " + v.opacity + " of the ground", loading);
        if (v.waitingFor > 0) Coarse++;
        Node under = (Node)v.globe.Tree.DrawnAt(V(v.eye.normalized));
        if (under != null && Readable(under.Patch) && v.eye.magnitude < DrawnRadius(under, v.eye.normalized)) {
          Under++;
          if (loading) UnderBehindLoading++;
          if (Under <= 3) Note("under level " + under.Key.Level, loading);
        }
        int step = Math.Min(StepsDone.Length - 1, v.globe.Tree.Steps());
        (v.waitingFor > 0 ? StepsBuilding : StepsDone)[step]++;
      }

      // No frame is judged after an exception: it may have left anything.
      public void Threw() {
        if (++Exceptions <= 3) Note("exception", false);
        hole = 0;
      }

      // How many quads of stock's sea within the horizon are not where they
      // should be, or how many patches lack Nova's; -1 if it has one and nothing of it is there.
      static int Lost(PlanetView v, NovaTerrain.Ground at) {
        CelestialBody body = at.Body;
        if (!body.ocean) return 0;
        PQS sea = Array.Find(body.pqsController.ChildSpheres, s => s.name == body.name + "Ocean");
        if (Planet.Sea.Replaces(body)) return Planet.Sea.Lost(at, v.globe.Tree, v.hidden);
        if (sea == null || !sea.isActive || !sea.gameObject.activeInHierarchy || sea.quads == null) return -1;
        int lost = 0, within = 0;
        void Walk(PQ q) {
          if (q == null) { lost++; return; }
          if (q.isSubdivided) { foreach (PQ child in q.subNodes) Walk(child); return; }
          if (q.gcd1 >= sea.visibleRadius) return;
          within++;
          // Places are in single precision here, metres off at the most.
          bool drawn = q.isVisible && q.meshRenderer.enabled && q.gameObject.activeInHierarchy;
          if (!drawn || ((Vector3d)sea.transform.InverseTransformPoint(q.quadTransform.position) - q.positionPlanet).magnitude > 100.0) lost++;
        }
        foreach (PQ q in sea.quads) Walk(q);
        return within + lost == 0 ? -1 : lost;
      }

      static bool Readable(Patch p) => p.Mesh != null && p.Mesh.isReadable;

      void Note(string what, bool loading) {
        if (Events.Length < 2000) Events += what + (loading ? " (loading screen)" : "") + " in " + HighLogic.LoadedScene + " at frame " + Time.frameCount + "; ";
      }

      public Dictionary<string, object> Answer() => new Dictionary<string, object> {
        ["due"] = Due, ["due_behind_loading"] = DueBehindLoading, ["holes"] = Holes, ["holes_behind_loading"] = HolesBehindLoading,
        ["longest_hole_frames"] = LongestHole, ["hole_s"] = HoleS, ["under"] = Under, ["under_behind_loading"] = UnderBehindLoading,
        ["sea_lost"] = Sea, ["sea_lost_behind_loading"] = SeaBehindLoading, ["sea_quads_lost"] = MostSea, ["sea_absent"] = NoSea,
        ["globe_astray"] = Globe, ["coarser_than_wanted"] = Coarse, ["no_body"] = NoBody, ["no_camera"] = NoCamera, ["exceptions"] = Exceptions,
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

    // Of the drawn ground there, m from the centre; NaN in a cave's opening.
    static double DrawnRadius(Node n, Vector3d dir) {
      Vector3[] all = Corners(n.Patch);
      return PatchGrid.Radius(n.Key, V(dir), n.Patch.Mesh.triangles, k => V(n.Patch.Centre + (Vector3d)all[k]));
    }

    // Where a patch's vertices are drawn, about its centre: as the shaders
    // have them, on the way to its parent's shape.
    static readonly List<Vector3> toParents = new List<Vector3>();
    static Vector3[] Corners(Patch p) {
      Vector3[] all = p.Mesh.vertices;
      p.Mesh.GetUVs(2, toParents);
      for (int i = 0; i < toParents.Count; i++) all[i] += toParents[i] * p.Morph;
      return all;
    }
  }
}
