using System;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Nova.Client.Dragonglass {

  // One still picture of a part's icon model (AvailablePart.iconPrefab), as
  // a base64 PNG, for the parts browser's tiles (PartIconsTopic).
  //
  // Copied from Dragonglass's PartIconCapture
  // (mod/Dragonglass.Telemetry/src/Topics/PartIconCapture.cs), which is
  // internal to Dragonglass, as KAD copied it (KadPartIconCapture.cs).
  // Changed from it: 128 px (the browser's tiles; Dragonglass's 64 is for a
  // 48 px row, KAD's 256 for a large hotbar), no cache of its own (the
  // topic keeps the pictures), and nothing is captured on the null graphics
  // device.
  //
  // The camera is stock's tooltip camera
  // (PartListTooltipMasterController.CreateThumbnailCamera): orthographic,
  // size 34, at (0, -2000, -300) looking down +Z, far clip 295, culling only
  // the UIAdditional layer, the layer stock draws its own part icons on, so
  // the player's cameras never see the model. The model is parented to the
  // camera at local (0, 0, 50), scale 50, as stock's tooltip places it: a
  // model left at world Z = 0 would be 300 units away, beyond the far
  // plane, and every picture would come out empty. Stock lights it with the
  // editor's directional lights, which reach the off-world camera too, so
  // capture only in the editor for pictures lit as stock's are.
  static class PartIconCapture {
    public const int Size = 128;
    const int Depth = 24;

    const float OrthoSize = 34f;
    static readonly Vector3 CameraPosition = new Vector3(0f, -2000f, -300f);
    const float FarClip = 295f;
    const float ModelScale = 50f;
    const float ModelDistance = 50f;

    static Camera camera;
    static RenderTexture target;
    static Texture2D readback;
    static int layer = -1;

    // Whether pictures can be made at all: not on the null graphics device
    // (headless KSP), where rendering and reading back would fail or give
    // nothing.
    public static bool Possible => SystemInfo.graphicsDeviceType != UnityEngine.Rendering.GraphicsDeviceType.Null;

    // The part's picture as base64 PNG; null when it has no icon model or
    // the capture failed. Synchronous: one render and one read-back.
    public static string Capture(AvailablePart part) {
      if (part == null || part.iconPrefab == null || !Possible || !EnsureCamera()) return null;
      GameObject model = null;
      try {
        model = Object.Instantiate(part.iconPrefab);
        SetLayer(model, layer);
        model.transform.SetParent(camera.transform, worldPositionStays: false);
        model.transform.localPosition = new Vector3(0f, 0f, ModelDistance);
        model.transform.localScale = Vector3.one * ModelScale;
        // Stock's three-quarter view: the model turned -30 degrees about its
        // own vertical axis, then tilted 15 degrees toward the camera.
        model.transform.rotation = Quaternion.Euler(-15f, 0f, 0f) * Quaternion.Euler(0f, -30f, 0f);
        // Active last, so that anything on the model that wakes up does so
        // already in its pose, as in stock's tooltip.
        model.SetActive(true);

        RenderTexture previous = RenderTexture.active;
        try {
          camera.Render();
          RenderTexture.active = target;
          readback.ReadPixels(new Rect(0, 0, Size, Size), 0, 0);
          readback.Apply();
        } finally {
          RenderTexture.active = previous;
        }
        byte[] png = ImageConversion.EncodeToPNG(readback);
        return png != null ? Convert.ToBase64String(png) : null;
      } catch (Exception e) {
        Debug.LogWarning("[Nova] no picture of part '" + part.name + "': " + e.Message);
        return null;
      } finally {
        // At once, not at the end of the frame: the next capture renders
        // through the same camera, and a model still under it would be in
        // that picture too.
        if (model != null) Object.DestroyImmediate(model);
      }
    }

    static bool EnsureCamera() {
      if (camera != null) return true;
      layer = LayerMask.NameToLayer("UIAdditional");
      if (layer < 0) layer = LayerMask.NameToLayer("UI");
      if (layer < 0) {
        Debug.LogWarning("[Nova] neither the UIAdditional nor the UI layer exists; parts have no pictures");
        return false;
      }
      target = new RenderTexture(Size, Size, Depth, RenderTextureFormat.ARGB32);
      target.Create();
      readback = new Texture2D(Size, Size, TextureFormat.ARGB32, false);

      // Kept for the KSP process, like the pictures: it is made once, on the
      // first picture, and costs nothing while it does not render.
      var host = new GameObject("Nova.PartIconCamera");
      Object.DontDestroyOnLoad(host);
      camera = host.AddComponent<Camera>();
      camera.orthographic = true;
      camera.orthographicSize = OrthoSize;
      camera.cullingMask = 1 << layer;
      camera.clearFlags = CameraClearFlags.Color;
      // Transparent: the PNG's alpha lets the UI draw the tile behind it.
      camera.backgroundColor = new Color(0f, 0f, 0f, 0f);
      camera.transform.position = CameraPosition;
      camera.transform.rotation = Quaternion.identity;
      camera.nearClipPlane = 0.1f;
      camera.farClipPlane = FarClip;
      camera.enabled = false;  // rendered by hand only
      camera.targetTexture = target;
      camera.allowHDR = false;
      return true;
    }

    public static void SetLayer(GameObject go, int layer) {
      go.layer = layer;
      for (int i = 0; i < go.transform.childCount; i++) SetLayer(go.transform.GetChild(i).gameObject, layer);
    }
  }
}
