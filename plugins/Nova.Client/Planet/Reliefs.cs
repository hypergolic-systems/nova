using System;
using System.Collections.Generic;
using Nova.Client.Viewer;
using UnityEngine;
using UnityEngine.Rendering;
using Object = UnityEngine.Object;

namespace Nova.Client.Planet {

  // A patch's relief as Unity has it: the ground's slopes and colour finer
  // than the patch's triangles (nova_terrain's relief.rs), which the shader
  // lays over it (Relief.cginc).
  sealed class Relief {
    public readonly PatchKey Key;
    readonly Texture2D colour, lean;
    // How many there are, of every body.
    public static int Held { get; private set; }

    static readonly int ColourId = Shader.PropertyToID("_ReliefColour"), LeanId = Shader.PropertyToID("_ReliefLean"),
      UId = Shader.PropertyToID("_ReliefU"), VId = Shader.PropertyToID("_ReliefV"), WId = Shader.PropertyToID("_ReliefW"),
      XId = Shader.PropertyToID("_ReliefX"), YId = Shader.PropertyToID("_ReliefY");

    public Relief(ref Native.ReliefView view) {
      Key = view.Key;
      colour = Texture(TextureFormat.DXT5, view.Colour);
      lean = Texture(TextureFormat.BC5, view.Lean);
      Held++;
    }

    static Texture2D Texture(TextureFormat format, IntPtr data) {
      var t = new Texture2D(ReliefFrame.Texels, ReliefFrame.Texels, format, true, true) {
        name = "Nova relief", wrapMode = TextureWrapMode.Clamp, filterMode = FilterMode.Trilinear, anisoLevel = 4,
      };
      t.LoadRawTextureData(data, ReliefFrame.Bytes);
      // None is kept in main memory.
      t.Apply(false, true);
      return t;
    }

    public void Destroy() {
      Object.Destroy(colour);
      Object.Destroy(lean);
      Held--;
    }

    static Vector4 V(Vec3 v, double w) => new Vector4((float)v.X, (float)v.Y, (float)v.Z, (float)w);

    // What the shader wants of a patch's relief, or that it has none.
    public static void Lay(MaterialPropertyBlock block, Patch p, float leaving) {
      if (p.Relief == null) { block.SetVector(XId, Vector4.zero); return; }
      block.SetTexture(ColourId, p.Relief.colour);
      block.SetTexture(LeanId, p.Relief.lean);
      block.SetVector(UId, V(p.Over.U, p.Over.Uw));
      block.SetVector(VId, V(p.Over.V, p.Over.Vw));
      block.SetVector(WId, V(p.Over.W, 1.0));
      block.SetVector(XId, V(p.Over.X, p.ReliefShare));
      // Its parent's, about, by the time it is drawn in its parent's shape.
      block.SetVector(YId, V(p.Over.Y, Mathf.Max(p.ReliefIsOwn ? leaving : 0f, p.ReliefBlur)));
    }
  }

  // Reliefs are asked for once a patch is drawn that is to stay, and
  // made after every mesh that is wanted. Until a patch has its own it
  // wears that of a coarser patch which is no coarser than its own mesh, so
  // that ground come closer to is not plainer than it was (ReliefChoice).
  sealed partial class PlanetView {
    // Of a frame, on making textures, ms; one at least.
    const double ReliefBudgetMs = 1.0;
    // How long a relief takes to come out, s.
    const float ReliefFadeS = 0.6f;
    // For the test hooks.
    internal static bool ReliefsOff;

    readonly List<PatchKey> unwanted = new List<PatchKey>();
    static readonly Func<PatchNode, bool> hasRelief = n => ((Node)n).Relief != null;
    // The patches drawn that are not yet as they are to be: with their own
    // relief, and all of it.
    int reliefsDue;

    void CollectReliefs(Globe of) {
      double start = clock.Elapsed.TotalMilliseconds, spent = 0.0;
      while (spent < ReliefBudgetMs && Native.nt_poll_relief(of.Ground.Handle, out Native.ReliefView view)) {
        if (of.Reliefs.TryGetValue(view.Key, out Node n)) {
          of.Reliefs.Remove(view.Key);
          n.ReliefAsked = false;
          // One that could not be made is not asked for again: the patch is
          // drawn without.
          if (view.Bytes == ReliefFrame.Bytes) {
            n.Relief?.Destroy();
            n.Relief = new Relief(ref view);
          }
          figures.Reliefs++;
          figures.ReliefBuildMs += view.BuildMs;
        }
        Native.nt_release(of.Ground.Handle, view.Id);
        spent = clock.Elapsed.TotalMilliseconds - start;
      }
      figures.ReliefUploadMs += spent;
    }

    void LayReliefs(Globe g) {
      double start = clock.Elapsed.TotalMilliseconds;
      PatchTree tree = g.Tree;
      reliefsDue = 0;
      for (int i = 0; i < tree.Drawn.Count; i++) {
        if (hidden[i] != 0) continue;
        var n = (Node)tree.Drawn[i];
        var own = (Node)ReliefChoice.Own(n, tree.MaxLevel);
        var worn = ReliefsOff ? null : (Node)ReliefChoice.Worn(n, tree.MaxLevel, hasRelief);
        // Water hides what is under it, and ground that is only drawn until
        // finer is there would be gone before its relief: the time is the
        // finer's.
        if (!n.Deep && !n.Passing) {
          Ask(g, own);
          if (worn == null && own.ReliefAsked && ReliefChoice.Meanwhile(n, tree.MaxLevel) is Node m) Ask(g, m);
        }
        bool whole = Wear(n.Patch, worn, n);
        if (!whole || !n.Deep && (n.Passing || own.ReliefAsked)) reliefsDue++;
      }
      if (frame % 10 == 0) CancelReliefs(g, all: false);
      figures.ReliefLayMs += clock.Elapsed.TotalMilliseconds - start;
    }

    void Ask(Globe g, Node n) {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return;
      n.ReliefWantedIn = frame;
      // The queue is told again now and then: the camera moves.
      if (n.ReliefAsked ? frame % 10 != 0 : n.ReliefOf == n.Meshes) return;
      n.ReliefAsked = true;
      g.Reliefs[n.Key] = n;
      n.ReliefOf = n.Meshes;
      Native.nt_request_relief(g.Ground.Handle, n.Key, g.Tree.Urgency(n));
    }

    // Those asked for that nothing drawn wants any more.
    void CancelReliefs(Globe g, bool all) {
      unwanted.Clear();
      foreach (KeyValuePair<PatchKey, Node> kv in g.Reliefs)
        if ((all || kv.Value.ReliefWantedIn < frame - 10) && Native.nt_cancel_relief(g.Ground.Handle, kv.Key)) unwanted.Add(kv.Key);
      foreach (PatchKey k in unwanted) {
        Node n = g.Reliefs[k];
        n.ReliefAsked = false;
        n.ReliefOf = -1;
        g.Reliefs.Remove(k);
      }
    }

    // Whether it has come out in full.
    bool Wear(Patch p, Node from, Node of) {
      Relief r = from?.Relief;
      if (r != p.Relief) {
        Relief had = p.Relief;
        p.Relief = r;
        if (r != null) {
          p.Over = new ReliefFrame(r.Key, V(p.Centre));
          p.ReliefIsOwn = p.Level == r.Key.Level;
          // A finer one comes out of a coarser one, one out of nothing.
          p.ReliefShare = had != null ? p.ReliefShare : 0f;
          p.ReliefBlur = had != null ? Mathf.Max(0, (int)r.Key.Level - (int)had.Key.Level) : 0f;
        }
        p.Morph = -1f;
      }
      if (r != null && p.ShownIn == frame) {
        // It takes the place of its parent, which wore the same, or of its
        // children, or it was out of sight: nobody sees it change.
        Patch over = ((Node)of.Parent)?.Patch;
        bool same = over != null && over.Relief == r && over.Kept >= frame - 1;
        p.ReliefShare = same ? over.ReliefShare : 1f;
        p.ReliefBlur = same ? over.ReliefBlur : 0f;
        p.Morph = -1f;
      }
      bool whole = r == null || p.ReliefShare >= 1f && p.ReliefBlur <= 0f;
      if (!whole) {
        float step = Time.unscaledDeltaTime / ReliefFadeS;
        p.ReliefShare = Mathf.Min(1f, p.ReliefShare + step);
        p.ReliefBlur = Mathf.Max(0f, p.ReliefBlur - step);
        p.Morph = -1f;
      }
      if (p.Morph < 0f) PatchPool.SetMorph(p, of.Morph, of.Leaving);
      return whole;
    }

    static void DropRelief(Globe g, Node n) {
      if (n.ReliefAsked) { Native.nt_cancel_relief(g.Ground.Handle, n.Key); g.Reliefs.Remove(n.Key); }
      n.ReliefAsked = false;
      n.ReliefOf = -1;
      n.Relief?.Destroy();
      n.Relief = null;
    }
  }
}
