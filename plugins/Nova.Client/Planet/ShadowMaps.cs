using System.Collections.Generic;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // The craft's shadow maps as Unity has them: a camera for each, that looks
  // along the Sun's light, and one texture for all (CraftShadow.cginc says what
  // the shaders are told). CraftShadow.cs says what of, and when. No KSP here:
  // the shaders' tests draw with it (tools/terrain-shaders).
  public sealed class ShadowMaps {
    public const int Most = 3;
    // A map's side, texels: more where one is wider than this, m. A texel is
    // then 2 cm on small craft, and a shadow's edge five of them.
    const int Fine = 2048, Plain = 1024;
    const double Wide = 15;
    // A larger texture than is needed is kept this long, s: a craft that comes
    // and goes does not have it made each time.
    const float Kept = 5f;

    static readonly int MapId = Shader.PropertyToID("_NovaShadowMap"), ToId = Shader.PropertyToID("_NovaShadowTo"), TileId = Shader.PropertyToID("_NovaShadowTile"),
      ReachId = Shader.PropertyToID("_NovaShadowReach"), ShadowId = Shader.PropertyToID("_NovaShadow"), EndId = Shader.PropertyToID("_NovaShadowEnd");

    readonly Transform parent;
    readonly Shader caster;
    readonly Camera[] eyes = new Camera[Most];
    readonly Matrix4x4[] to = new Matrix4x4[Most];
    readonly Vector4[] tiles = new Vector4[Most], reaches = new Vector4[Most];
    readonly bool[] drawn = new bool[Most];
    RenderTexture texture;
    int texels;
    float needed;

    // To be filled, then `Make`.
    public readonly List<ShadowFit.Map> Maps = new List<ShadowFit.Map>();
    // The camera drawn first: the last moment for `Aim` is before it is. None
    // if no map is drawn.
    public Camera First { get; private set; }
    public Camera Eye(int i) => eyes[i];
    public bool Has(Camera c) => c == eyes[0] || c == eyes[1] || c == eyes[2];

    public ShadowMaps(Transform parent, Shader caster) { this.parent = parent; this.caster = caster; }

    // Whether the maps draw it: by the RenderType its shader has there
    // (CraftShadow.shader), no other. An engine's plume mostly has none.
    public static bool Draws(Material m) {
      string kind = m != null ? m.GetTag("RenderType", false) : null;
      return kind == "Opaque" || kind == "TransparentCutout";
    }

    // A camera for each of `Maps`, that draws what is on `layers`, and room. One
    // that is not `seen` is not drawn, and is passed over by the shaders; null:
    // all are.
    public void Make(int layers, bool[] seen = null) {
      int wide = Maps.Count > 1 ? 2 : 1, high = Maps.Count > 2 ? 2 : 1;
      int side = Plain;
      foreach (ShadowFit.Map m in Maps) if (m.Width > Wide) side = Fine;
      float now = Time.realtimeSinceStartup;
      if (texture != null) {
        int wider = texture.width / texels, higher = texture.height / texels;
        if (wide >= wider && high >= higher && side >= texels) needed = now;
        else if (now - needed < Kept) { wide = Mathf.Max(wide, wider); high = Mathf.Max(high, higher); side = Mathf.Max(side, texels); }
      }
      texels = side;
      if (texture == null || texture.width != wide * texels || texture.height != high * texels) {
        Free();
        // 16 bits: a map is a craft deep. 24 cost a weak card 2 ms more.
        texture = new RenderTexture(wide * texels, high * texels, 16, RenderTextureFormat.Shadowmap) { name = "Nova's shadows of craft", filterMode = FilterMode.Bilinear, wrapMode = TextureWrapMode.Clamp };
        texture.Create();
        needed = now;
        Shader.SetGlobalTexture(MapId, texture);
      }
      First = null;
      for (int i = 0; i < Most; i++) {
        Camera c = eyes[i];
        if (i >= Maps.Count) { if (c != null) c.enabled = false; continue; }
        if (c == null) c = eyes[i] = New(i);
        drawn[i] = c.enabled = seen == null || seen[i];
        if (c.enabled && First == null) First = c;
        c.cullingMask = layers;
        c.targetTexture = texture;
        var tile = new Rect(i % 2 / (float)wide, i / 2 / (float)high, 1f / wide, 1f / high);
        c.rect = tile;
        tiles[i] = new Vector4(tile.x, tile.y, tile.width, tile.height);
      }
      Shader.SetGlobalVectorArray(TileId, tiles);
      // No camera of ours is drawn, and `Aim` is not called.
      if (First == null) Shader.SetGlobalVector(ShadowId, Vector4.zero);
    }

    Camera New(int i) {
      var o = new GameObject("Nova shadow of craft " + i);
      o.transform.SetParent(parent, false);
      Camera c = o.AddComponent<Camera>();
      c.orthographic = true;
      c.aspect = 1f;
      c.clearFlags = CameraClearFlags.Depth;
      c.renderingPath = RenderingPath.Forward;
      c.allowHDR = c.allowMSAA = false;
      c.useOcclusionCulling = false;
      c.depthTextureMode = DepthTextureMode.None;
      // Before all of KSP's.
      c.depth = -100 + i;
      c.SetReplacementShader(caster, "RenderType");
      return c;
    }

    // Everything is where it will be drawn. `axis` holds the maps' own turn
    // about the light: not the camera's, or they would turn with it. From
    // `far` m of the camera there is no shadow; `share`: how much there is of
    // the Sun's own dark, 0 to 1.
    public void Aim(Light sun, Vector3 axis, bool soft, float far, float share) {
      Vector3 along = sun.transform.forward;
      if (Mathf.Abs(Vector3.Dot(axis, along)) > 0.99f) axis = Mathf.Abs(along.x) < 0.9f ? Vector3.right : Vector3.up;
      Quaternion turned = Quaternion.LookRotation(along, axis);
      var half = new Vector3(0.5f, 0.5f, 0.5f);
      for (int i = 0; i < Maps.Count; i++) {
        ShadowFit.Map m = Maps[i];
        float w = (float)m.Width, reach = Mathf.Min((float)(m.Reach * ShadowFit.Room) / (2f * w), 0.5f - 4f / texels);
        reaches[i] = new Vector4(drawn[i] ? reach * reach : 0f, 0f, 0f, 0f);
        Camera eye = eyes[i];
        eye.orthographicSize = w;
        eye.nearClipPlane = 0f;
        eye.farClipPlane = 2f * w;
        eye.transform.SetPositionAndRotation(new Vector3((float)m.At.X, (float)m.At.Y, (float)m.At.Z) - along * w, turned);
        to[i] = Matrix4x4.TRS(half, Quaternion.identity, half) * eye.projectionMatrix * eye.worldToCameraMatrix;
      }
      Shader.SetGlobalMatrixArray(ToId, to);
      Shader.SetGlobalVectorArray(ReachId, reaches);
      Shader.SetGlobalVector(ShadowId, new Vector4(Maps.Count, share * sun.shadowStrength, 1f / texels, soft ? 1f : 0f));
      Shader.SetGlobalVector(EndId, new Vector4(0.8f * far, far, 0f, 0f));
    }

    // Nothing is drawn, until `Make`.
    public void Rest() {
      First = null;
      Shader.SetGlobalVector(ShadowId, Vector4.zero);
      foreach (Camera c in eyes) if (c != null) c.enabled = false;
    }

    public void Stop() {
      Maps.Clear();
      Rest();
      Free();
    }

    // The shaders always have a texture of the kind there, if there is no map
    // an empty one: without, a driver makes the ground's shader ready anew,
    // which took half a second in the middle of a flight.
    static RenderTexture empty;
    public static void Empty() {
      if (empty == null) empty = new RenderTexture(16, 16, 16, RenderTextureFormat.Shadowmap) { name = "Nova's shadows of craft, none", hideFlags = HideFlags.HideAndDontSave };
      if (!empty.IsCreated()) empty.Create();
      Shader.SetGlobalTexture(MapId, empty);
    }

    void Free() {
      if (texture == null) return;
      Empty();
      foreach (Camera c in eyes) if (c != null) c.targetTexture = null;
      texture.Release();
      Object.DestroyImmediate(texture);
      texture = null;
    }
  }
}
