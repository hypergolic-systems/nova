using System.Collections.Generic;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // For how long it is known which of the patches drawn are hidden behind
  // others (PlanetView.Judge): while the eye is about where it was, and the
  // same patches are drawn with the same meshes. No Unity here:
  // Nova.ViewerCases checks it.
  public sealed class Judgement {
    readonly List<KeyValuePair<PatchNode, int>> drawn = new List<KeyValuePair<PatchNode, int>>();
    Vec3 from;

    public void Make(Vec3 eye, List<PatchNode> of) {
      from = eye;
      drawn.Clear();
      foreach (PatchNode n in of) drawn.Add(new KeyValuePair<PatchNode, int>(n, n.Meshes));
    }

    // Whether it is still so for `eye`, within `about` m of where it was made.
    public bool Holds(Vec3 eye, double about, List<PatchNode> now) {
      if ((eye - from).Length > about || now.Count != drawn.Count) return false;
      for (int i = 0; i < now.Count; i++) if (drawn[i].Key != now[i] || drawn[i].Value != now[i].Meshes) return false;
      return true;
    }

    public void Forget() => drawn.Clear();
  }
}
