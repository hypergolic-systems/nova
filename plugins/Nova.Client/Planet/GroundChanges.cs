using System;
using System.Collections.Generic;

namespace Nova.Client.Planet {

  // Edits whose meshes are swapped for the ground's as it was in one frame.
  public sealed class GroundChange {
    internal readonly List<string> Edits = new List<string>();
    internal readonly HashSet<PatchNode> Nodes = new HashSet<PatchNode>();
  }

  // Changes to a body's ground while it is drawn (nova_control.proto,
  // TerrainEdits). Every list the server sends is all the edits there are,
  // each with the tick it takes effect at. From then on every mesh is made of
  // the newest list; what an edit touches is drawn as it was until
  //   - the tick the edit takes effect at is the one being shown, and
  //   - every patch it touches that has a mesh has its new one too,
  // and then all of them change in one frame, the cave with them. A patch it
  // touches that had no mesh before (the camera came nearer) waits for the
  // same frame, its coarser parent drawn. Edits that touch one patch change
  // together, at the last one's tick. So no two patches side by side are ever
  // of different lists, and nothing is ever missing.
  //
  // No Unity here: Nova.ViewerCases checks it.
  public sealed class GroundChanges {
    readonly PatchTree tree;
    // nt_touches: 0, not there nor under it; 1, there and too small to show;
    // 2, its mesh is another.
    readonly Func<byte[], PatchKey, uint> touches;
    // The newest list: each edit's bytes, by themselves in base 64 (an id can
    // be used again after a load), and its tick.
    Dictionary<string, ulong> list = new Dictionary<string, ulong>();
    readonly Dictionary<string, byte[]> bytes = new Dictionary<string, byte[]>();
    readonly List<GroundChange> waiting = new List<GroundChange>();
    // nt_is_made: the library's ground, and not only its meshes, is of the
    // newest list.
    readonly Func<bool> made;
    // What is drawn of the whole list at once is of an older one; and a change
    // has been swapped in since.
    bool behind, swappedSince;

    public GroundChanges(PatchTree tree, Func<byte[], PatchKey, uint> touches, Func<bool> made = null) {
      this.made = made;
      this.tree = tree;
      this.touches = touches;
      tree.Added = Added;
      tree.Removed = n => n.Change?.Nodes.Remove(n);
    }

    // Changes on their way.
    public int Waiting => waiting.Count;
    // Patches they wait for that are not there yet.
    public int Missing {
      get {
        int n = 0;
        foreach (GroundChange c in waiting) foreach (PatchNode p in c.Nodes) if (Needed(p) && !p.Fresh) n++;
        return n;
      }
    }

    // A new list. `outdated` gets every node whose mesh, held or on its way,
    // is of older ground: a mesh of it still to be swapped in is worthless,
    // and those that are built, and the cave, must be asked for again. The
    // library has been given the list already (nt_edit), so whatever it hands
    // over from now on is good. False if nothing but ticks is new.
    public bool Set(IEnumerable<KeyValuePair<byte[], ulong>> edits, List<PatchNode> outdated) {
      outdated.Clear();
      var now = new Dictionary<string, ulong>();
      var change = new GroundChange();
      foreach (KeyValuePair<byte[], ulong> e in edits) {
        string key = Convert.ToBase64String(e.Key);
        now[key] = e.Value;
        bytes[key] = e.Key;
        if (!list.ContainsKey(key)) change.Edits.Add(key);
      }
      foreach (string key in list.Keys) if (!now.ContainsKey(key)) change.Edits.Add(key);
      list = now;
      if (change.Edits.Count == 0) return false;
      waiting.Add(change);
      behind = true;
      swappedSince = false;
      foreach (PatchNode n in tree.Roots) Mark(n, change, outdated);
      if (tree.Cave != null && Touches(change, tree.Cave.Key) == 2) Outdate(tree.Cave, change, outdated);
      return true;
    }

    void Mark(PatchNode n, GroundChange change, List<PatchNode> outdated) {
      uint t = Touches(change, n.Key);
      if (t == 0) return;
      // Under deep water nothing was said to be left out, and now something
      // may be that rises out of it.
      if (t == 2 || n.Deep) Outdate(n, change, outdated);
      if (n.Children != null) foreach (PatchNode c in n.Children) Mark(c, change, outdated);
    }

    void Outdate(PatchNode n, GroundChange change, List<PatchNode> outdated) {
      Join(n, change);
      n.Fresh = n.Failed = false;
      outdated.Add(n);
    }

    // A mesh of `n` has come, of the newest list; `deep`, as PatchNode.Deep.
    // Whether it waits for a change, or is to be drawn at once.
    public static bool Arrived(PatchNode n, bool deep) {
      // Before it is drawn, too: another edit may come while it waits.
      n.Deep |= deep;
      if (n.Change == null) return false;
      n.Fresh = true;
      return true;
    }

    uint Touches(GroundChange c, PatchKey key) {
      uint most = 0;
      foreach (string e in c.Edits) {
        most = Math.Max(most, touches(bytes[e], key));
        if (most == 2) break;
      }
      return most;
    }

    // A place new in the tree: what is on its way there it waits for.
    void Added(PatchNode n) {
      for (int i = waiting.Count - 1; i >= 0; i--)
        if (i < waiting.Count && Touches(waiting[i], n.Key) == 2) Join(n, waiting[i]);
    }

    // `n` changes with `c`, and so does all it was to change with before.
    void Join(PatchNode n, GroundChange c) {
      GroundChange was = n.Change;
      if (was == c) return;
      if (was != null) {
        foreach (string e in was.Edits) if (!c.Edits.Contains(e)) c.Edits.Add(e);
        foreach (PatchNode o in was.Nodes) { o.Change = c; c.Nodes.Add(o); }
        waiting.Remove(was);
      }
      n.Change = c;
      c.Nodes.Add(n);
    }

    // The cave is made of the changed ground whether it is wanted or not: with
    // it comes which patches have the hole.
    bool Needed(PatchNode n) => n.Built || n == tree.Cave;

    // The changes due when `tick` is shown and ready are over: `swapped` gets
    // the nodes whose new mesh is to be drawn from this frame on.
    public void Swap(double tick, List<PatchNode> swapped) {
      swapped.Clear();
      for (int i = waiting.Count - 1; i >= 0; i--) {
        GroundChange c = waiting[i];
        if (!Due(c, tick) || !Ready(c)) continue;
        waiting.RemoveAt(i);
        swappedSince = true;
        foreach (PatchNode n in c.Nodes) {
          n.Change = null;
          if (n.Fresh) swapped.Add(n);
          n.Fresh = false;
        }
      }
      if (waiting.Count > 0) return;
      // Edits long gone.
      var gone = new List<string>();
      foreach (string e in bytes.Keys) if (!list.ContainsKey(e)) gone.Add(e);
      foreach (string e in gone) bytes.Remove(e);
    }

    // Whether what is drawn of the whole list at once, and of no patch (the
    // lava from afar), is to be made again in this frame: once for each list,
    // with the first change swapped in since it came, so that it is as the
    // ground beside it. It then has the list's other changes too, a moment
    // early. Where the ground is not drawn (`drawn`; in the map) nothing is
    // swapped, and it waits only for the library.
    public bool Renews(bool drawn) {
      if (!behind || drawn && !swappedSince || !made()) return false;
      behind = false;
      return true;
    }

    bool Due(GroundChange c, double tick) {
      foreach (string e in c.Edits) if (list.TryGetValue(e, out ulong at) && at > tick) return false;
      return true;
    }

    bool Ready(GroundChange c) {
      foreach (PatchNode n in c.Nodes) if (Needed(n) && !n.Fresh) return false;
      return tree.Cave == null || tree.Cave.Change != c || tree.OpeningReady(c);
    }
  }
}
