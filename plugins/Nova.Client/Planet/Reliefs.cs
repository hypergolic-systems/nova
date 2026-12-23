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

  // Reliefs are asked for once a patch is drawn, and made after every mesh
  // that is wanted. Until a patch has its own it wears that of the nearest
  // coarser patch that has one, so that ground come closer to is never plainer
  // than it was.
  sealed partial class PlanetView {
    // Of a frame, on making textures, ms; one at least.
    const double ReliefBudgetMs = 1.0;
    // How long a relief takes to come out, s.
    const float ReliefFadeS = 0.6f;
    // For the test hooks.
    internal static bool ReliefsOff;

    readonly List<PatchKey> unwanted = new List<PatchKey>();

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
      for (int i = 0; i < tree.Drawn.Count; i++) {
        if (hidden[i] != 0) continue;
        var n = (Node)tree.Drawn[i];
        Node own = n;
        while (own.Key.Level + 2 > tree.MaxLevel) own = (Node)own.Parent;
        // Water hides what is under it.
        if (!n.Deep) Ask(g, own);
        Wear(n.Patch, own, n);
      }
      if (frame % 10 == 0) CancelReliefs(g, all: false);
      figures.ReliefLayMs += clock.Elapsed.TotalMilliseconds - start;
    }

    void Ask(Globe g, Node n) {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return;
      n.ReliefWantedIn = frame;
      if (n.ReliefOf == n.Meshes || n.ReliefAsked && frame % 10 != 0) return;
      n.ReliefAsked = true;
      g.Reliefs[n.Key] = n;
      n.ReliefOf = n.Meshes;
      // Those that cover most of the picture first.
      Native.nt_request_relief(g.Ground.Handle, n.Key, (float)(n.Side / Math.Max(1.0, (V(n.Middle) - eye).magnitude)));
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

    void Wear(Patch p, Node from, Node of) {
      Node n = from;
      while (n != null && n.Relief == null) n = (Node)n.Parent;
      Relief r = ReliefsOff ? null : n?.Relief;
      if (r != p.Relief) {
        // A finer one comes out of a coarser one, one out of nothing.
        bool had = p.Relief != null;
        p.Relief = r;
        if (r != null) {
          p.Over = new ReliefFrame(r.Key, V(p.Centre));
          p.ReliefIsOwn = p.Level == r.Key.Level;
          p.ReliefShare = had ? 1f : 0f;
          p.ReliefBlur = had ? 1f : 0f;
        }
        p.Morph = -1f;
      }
      if (r != null && (p.ReliefShare < 1f || p.ReliefBlur > 0f)) {
        float step = Time.unscaledDeltaTime / ReliefFadeS;
        p.ReliefShare = Mathf.Min(1f, p.ReliefShare + step);
        p.ReliefBlur = Mathf.Max(0f, p.ReliefBlur - step);
        p.Morph = -1f;
      }
      if (p.Morph < 0f) PatchPool.SetMorph(p, of.Morph, of.Leaving);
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
