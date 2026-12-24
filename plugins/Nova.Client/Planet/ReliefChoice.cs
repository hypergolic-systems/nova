using System;

namespace Nova.Client.Planet {

  // Which relief a patch is drawn with, and which are to be made for it. No
  // Unity here: Nova.ViewerCases checks it.
  public static class ReliefChoice {
    // Reliefs are made to this many levels above the finest patches, and show
    // all there is by then (nova_terrain's Terrain::has_relief).
    public const uint Finest = 2;
    // A relief takes the place of the normals of a patch's mesh. That of a
    // patch this many levels up is about as fine as the mesh, and any farther
    // up coarser: the patch would be lit as slopes it has not got, a floor as
    // the wall it lies under.
    public const uint Farthest = 2;

    // The one that shows a patch as it is to be.
    public static PatchNode Own(PatchNode n, uint maxLevel) {
      while (n.Key.Level + Finest > maxLevel) n = n.Parent;
      return n;
    }

    // The one it wears meanwhile, of those there are; or null, and it is
    // drawn by its mesh alone.
    public static PatchNode Worn(PatchNode n, uint maxLevel, Func<PatchNode, bool> there) {
      for (PatchNode r = Own(n, maxLevel); r != null && r.Key.Level + Farthest >= n.Key.Level; r = r.Parent) if (there(r)) return r;
      return null;
    }

    // One to be made besides its own while it wears none: its parent's does
    // for four patches, so that all in view have one in a quarter of the time.
    // Null where that is too far up.
    public static PatchNode Meanwhile(PatchNode n, uint maxLevel) {
      PatchNode r = Own(n, maxLevel).Parent;
      return r != null && r.Key.Level + Farthest >= n.Key.Level ? r : null;
    }
  }
}
