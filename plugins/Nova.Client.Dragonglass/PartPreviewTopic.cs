using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.CompilerServices;
using System.Text;
using Dragonglass.Telemetry.Topics;
using Dragonglass.Telemetry.Util;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Nova.Client.Dragonglass {

  // `NovaPartPreview` on Dragonglass's in-game telemetry: the part card's
  // turning part. The UI says which part its card shows; this renders that
  // part's icon model, turning, and pushes the frames to Dragonglass's HUD
  // as the punch-through stream `nova-part-preview`, which the card shows
  // under `<PunchThrough id="nova-part-preview">`. Nothing goes through
  // nova-server: a picture is KSP's to draw, and the plugin knows the part
  // only by name.
  //
  // Wire format: ui/apps/nova/src/components/editor/parts/pictures.ts.
  //     "<part name>" | null     the part the stream shows
  // Op `show` [name] starts the stream or turns it to another part; [""]
  // stops it. Only in the editor; ignored on the null graphics device or
  // without Dragonglass's HUD, where the data stays null.
  //
  // The data names a part only once a frame of that part has been pushed:
  // the UI mounts its PunchThrough when the name is its card's part, and
  // a rect mounted before the stream holds that part would show the part
  // before it, or nothing.
  //
  // Ported from the old mod's turning part
  // (legacy/Nova/Telemetry/NovaPartPreviewCapture.cs): the camera, framing
  // and push are its, with these changes. It turns about the part's own
  // vertical axis (the old one tilted the part first and then turned it
  // about the camera's vertical, so the part's axis went round a cone). It
  // pushes 30 frames a second, not one a frame. It stops with the stream
  // removed (shortly after, see Stop) when the card closes or a frame
  // cannot be made, and at once at the end of the scene; a show sent while
  // the scene is changing is ignored.
  // It lives on Dragonglass's telemetry host for the KSP process rather
  // than as an editor addon, so the op always has a topic to reach.
  //
  // UNTESTED in the game: Dragonglass does not run headless.
  public sealed class PartPreviewTopic : Topic {
    public override string Name => "NovaPartPreview";

    public const string StreamId = "nova-part-preview";
    const int Size = 256;
    const float FrameInterval = 1f / 30f;
    // One turn every eight seconds: slow enough to read, quick enough to
    // be seen to turn at once.
    const float DegreesPerSecond = 45f;
    // See Stop.
    const float RemoveDelay = 0.5f;

    static readonly uint StreamHash = Fnv1a32(StreamId);

    Camera camera;
    RenderTexture target;
    Texture2D readback;
    int layer = -1;

    GameObject model;
    string modelPart;     // the part the model is of
    string shown;         // the part the stream holds a frame of; the topic's data
    float yaw;
    float nextFrame;
    bool streamExists;    // pushed to since it was last removed
    float removeAt = -1f; // when a stopped stream is removed; < 0: none due
    bool leavingScene;    // a scene change is under way: shows are ignored
    bool warned;          // a frame has failed this scene, and said so

    protected override void OnEnable() {
      base.OnEnable();
      GameEvents.onGameSceneLoadRequested.Add(OnSceneLoadRequested);
      GameEvents.onLevelWasLoaded.Add(OnSceneLoaded);
      MarkDirty();
    }

    protected override void OnDisable() {
      GameEvents.onGameSceneLoadRequested.Remove(OnSceneLoadRequested);
      GameEvents.onLevelWasLoaded.Remove(OnSceneLoaded);
      Release();
      base.OnDisable();
    }

    void OnDestroy() => Release();

    public override void WriteData(StringBuilder sb) {
      if (shown == null) Json.WriteNull(sb);
      else Json.WriteString(sb, shown);
    }

    public override void HandleOp(string op, List<object> args) {
      if (op != "show") {
        base.HandleOp(op, args);
        return;
      }
      string name = args != null && args.Count > 0 ? args[0] as string : null;
      if (name == null) {
        Debug.LogWarning("[Nova] NovaPartPreview: show wants a part name, or \"\" to stop");
        return;
      }
      if (name.Length == 0) Stop();
      else Show(name);
    }

    // ---- Lifecycle ---------------------------------------------------------

    void Show(string name) {
      if (name == modelPart) return;
      // The old scene's UI is still up until the new scene loads, and a
      // show it sends then would build a model and a camera that outlive
      // the scene.
      if (leavingScene) return;
      if (!HighLogic.LoadedSceneIsEditor || !PartIconCapture.Possible || !HudStream.Available) return;
      AvailablePart part = PartLoader.getPartInfoByName(name);
      if (part == null || part.iconPrefab == null) {
        Debug.LogWarning("[Nova] NovaPartPreview: no part '" + name + "' with an icon model");
        Stop();
        return;
      }
      if (!EnsureCamera()) return;
      DestroyModel();
      model = Object.Instantiate(part.iconPrefab);
      model.name = "Nova.PartPreview." + part.name;
      PartIconCapture.SetLayer(model, layer);
      model.transform.SetParent(camera.transform, worldPositionStays: false);
      model.transform.localPosition = new Vector3(0f, 0f, 50f);
      model.transform.localScale = Vector3.one * 50f;
      modelPart = name;
      yaw = 0f;
      Pose();
      model.SetActive(true);
      nextFrame = 0f;   // the first frame on the next Update
      removeAt = -1f;
      // The stream still holds the last part's frame until this one's first
      // is pushed: the data says none until then.
      SetShown(null);
    }

    // The card has closed, or a frame failed (Push). The model goes at
    // once; the stream is removed half a second later. Removing it at once
    // would race the UI taking its PunchThrough rect down (the op and the
    // rect travel separately): a rect left with no stream behind it is
    // drawn as the chroma fill, a flash of magenta. The old mod never removed it until the scene ended
    // for that reason; half a second covers the UI's unmount and keeps no
    // stream alive with no card. A show before then keeps the stream.
    void Stop() {
      DestroyModel();
      modelPart = null;
      SetShown(null);
      if (streamExists) removeAt = Time.unscaledTime + RemoveDelay;
    }

    // Leaving the scene: the UI's scene goes with it, so the stream is
    // removed at once, and the camera and its textures are released until
    // the next show, which waits for the next scene.
    void OnSceneLoadRequested(GameScenes scene) {
      leavingScene = true;
      warned = false;
      Release();
    }

    void OnSceneLoaded(GameScenes scene) => leavingScene = false;

    void Release() {
      DestroyModel();
      modelPart = null;
      SetShown(null);
      RemoveStream();
      if (target != null) {
        target.Release();
        Object.Destroy(target);
        target = null;
      }
      if (readback != null) {
        Object.Destroy(readback);
        readback = null;
      }
      if (camera != null) {
        Object.Destroy(camera.gameObject);
        camera = null;
      }
    }

    void RemoveStream() {
      removeAt = -1f;
      if (!streamExists) return;
      streamExists = false;
      HudStream.Remove(StreamHash);
    }

    void SetShown(string name) {
      if (name == shown) return;
      shown = name;
      MarkDirty();
    }

    // ---- Frames ------------------------------------------------------------

    void Update() {
      if (removeAt >= 0f && Time.unscaledTime >= removeAt) RemoveStream();
      if (model == null || camera == null) return;
      // Unscaled: the part turns at the same pace whatever the game's clock
      // does.
      yaw = (yaw + Time.unscaledDeltaTime * DegreesPerSecond) % 360f;
      if (Time.unscaledTime < nextFrame) return;
      nextFrame = Time.unscaledTime + FrameInterval;
      Pose();
      if (Push()) SetShown(modelPart);
      else Stop();
    }

    // Stock's three-quarter view, as the still pictures have it
    // (PartIconCapture), turned about the part's own vertical axis: the
    // turn is applied to the model first, the tilt toward the camera after.
    void Pose() {
      model.transform.localRotation = Quaternion.Euler(-15f, 0f, 0f) * Quaternion.Euler(0f, -30f + yaw, 0f);
    }

    // Renders a frame and pushes it. False when any of that failed (the
    // render, the readback, the HUD's native plugin): the caller stops the
    // turning part, so the data says none and the stream goes, and the
    // failure is logged once a scene rather than every frame.
    bool Push() {
      RenderTexture previous = RenderTexture.active;
      try {
        camera.Render();
        RenderTexture.active = target;
        readback.ReadPixels(new Rect(0, 0, Size, Size), 0, 0);
        readback.Apply(updateMipmaps: false);
        // The texture's own bytes, no copy: the native plugin copies them
        // before the call returns.
        NativeArray<byte> raw = readback.GetRawTextureData<byte>();
        IntPtr bytes;
        unsafe { bytes = (IntPtr)NativeArrayUnsafeUtility.GetUnsafeReadOnlyPtr(raw); }
        HudStream.Push(StreamHash, Size, Size, bytes);
        streamExists = true;
        return true;
      } catch (Exception e) {
        if (!warned) {
          warned = true;
          Debug.LogWarning("[Nova] NovaPartPreview: a frame could not be made (" + e.GetType().Name + ": " + e.Message + "); the turning part is off until the next show");
        }
        return false;
      } finally {
        RenderTexture.active = previous;
      }
    }

    bool EnsureCamera() {
      if (camera != null) return true;
      layer = LayerMask.NameToLayer("UIAdditional");
      if (layer < 0) layer = LayerMask.NameToLayer("UI");
      if (layer < 0) {
        Debug.LogWarning("[Nova] NovaPartPreview: neither the UIAdditional nor the UI layer exists");
        return false;
      }
      // Stock's tooltip camera, as for the still pictures (PartIconCapture),
      // on a host of its own. It is not parented to the telemetry host, which
      // lives across scenes: Release destroys it with the scene.
      var host = new GameObject("Nova.PartPreviewCamera");
      host.transform.position = new Vector3(0f, -2000f, -300f);
      camera = host.AddComponent<Camera>();
      camera.orthographic = true;
      camera.orthographicSize = 34f;
      camera.nearClipPlane = 0.1f;
      camera.farClipPlane = 295f;
      camera.cullingMask = 1 << layer;
      camera.clearFlags = CameraClearFlags.Color;
      // Opaque, the card's own panel colour (--bg-panel-solid in
      // theme/nova-overrides.css): the stream is composited over the game
      // where the PunchThrough is, and a transparent ground would let the
      // game show through around the part.
      camera.backgroundColor = new Color(12f / 255f, 20f / 255f, 32f / 255f, 1f);
      camera.allowHDR = false;
      camera.enabled = false;  // rendered by hand only
      target = new RenderTexture(Size, Size, 24, RenderTextureFormat.ARGB32);
      target.Create();
      camera.targetTexture = target;
      // RGBA32: the byte order the native plugin's PushStreamFrame takes.
      readback = new Texture2D(Size, Size, TextureFormat.RGBA32, mipChain: false, linear: false);
      return true;
    }

    void DestroyModel() {
      // At once, not at the end of the frame: a model still under the camera
      // would be in the next part's first frame too.
      if (model != null) Object.DestroyImmediate(model);
      model = null;
    }

    // FNV-1a, 32 bits, of the UTF-8 bytes: how Dragonglass's native plugin,
    // its sidecar and its PunchThrough name a stream (PortraitCapture.cs).
    static uint Fnv1a32(string s) {
      uint h = 0x811C9DC5u;
      byte[] bytes = Encoding.UTF8.GetBytes(s);
      for (int i = 0; i < bytes.Length; i++) {
        h ^= bytes[i];
        h *= 0x01000193u;
      }
      return h;
    }
  }

  // Dragonglass's HUD, which composites the stream, is a separate mod from
  // its telemetry and may not be installed. Every use of Dragonglass.Hud is
  // in this class, behind a check that the assembly is loaded: Mono resolves
  // a method's references when the method is first compiled, so the methods
  // that touch NativeBridge are kept out of line and are never compiled
  // without it. NativeBridge itself does nothing while the HUD is inactive.
  static class HudStream {
    static bool? loaded;

    public static bool Available {
      get {
        if (loaded == null)
          loaded = AppDomain.CurrentDomain.GetAssemblies().Any(a => a.GetName().Name == "Dragonglass.Hud");
        return loaded.Value && Active();
      }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    static bool Active() => global::Dragonglass.Hud.HudRuntime.Active;

    [MethodImpl(MethodImplOptions.NoInlining)]
    public static void Push(uint id, int width, int height, IntPtr rgba) =>
      global::Dragonglass.Hud.NativeBridge.DgHudNative_PushStreamFrame(id, width, height, rgba);

    public static void Remove(uint id) {
      if (loaded != true) return;
      try {
        RemoveNative(id);
      } catch (Exception) {
        // The plugin may already be gone at the end of the game.
      }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    static void RemoveNative(uint id) => global::Dragonglass.Hud.NativeBridge.DgHudNative_RemoveStream(id);
  }
}
