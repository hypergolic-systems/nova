using System;
using System.Collections;
using System.Collections.Generic;
using UnityEngine;
using UnityEngine.Rendering;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // DEVELOPMENT ONLY: what the server relays from a debug peer
  // (proto/nova_debug.proto) to KSP, answered outside the frame exchange
  // like KspLog: C# evaluation (DevEval.cs) and screenshots.
  //
  // Both are answered only when the server's Welcome said it runs with
  // development commands; otherwise each is answered with an error. Nothing
  // here runs in a frame in which no request is waiting.
  public sealed partial class NovaClient {
    readonly Queue<P.DevEval> devEvals = new Queue<P.DevEval>();
    int devScreenshotsPending;

    const string NotDev = "nova-server did not announce development commands; KSP evaluates nothing and takes no screenshots for it";

    void OnDevEval(P.DevEval request) {
      if (welcome == null || !welcome.DevCommands) {
        connection.Send(new P.ClientToServer { DevEvalResult = new P.DevEvalResult { Id = request.Id, Error = NotDev } });
        return;
      }
      // Run from Update, never inside a physics frame's drain: code that
      // changes the scene or the vessels must meet KSP between frames.
      devEvals.Enqueue(request);
    }

    // From Update. One at a time, in the order they came.
    void RunDevEvals() {
      while (devEvals.Count > 0) {
        P.DevEval request = devEvals.Dequeue();
        DevEvaluator.Outcome outcome = DevEvaluator.Run(request.Code ?? "", (int)request.Depth, (int)request.MaxBytes);
        var result = new P.DevEvalResult { Id = request.Id };
        if (outcome.Error != null) result.Error = outcome.Error;
        else result.Json = outcome.Json;
        connection?.Send(new P.ClientToServer { DevEvalResult = result });
      }
    }

    void OnDevScreenshot(P.DevScreenshot request) {
      if (welcome == null || !welcome.DevCommands) {
        connection.Send(new P.ClientToServer { DevScreenshotResult = new P.DevScreenshotResult { Id = request.Id, Error = NotDev } });
        return;
      }
      string none = NoGraphics();
      if (none != null) {
        connection.Send(new P.ClientToServer { DevScreenshotResult = new P.DevScreenshotResult { Id = request.Id, Error = none } });
        return;
      }
      devScreenshotsPending++;
      StartCoroutine(Screenshot(request.Id, (int)request.MaxWidth, png => {
        devScreenshotsPending--;
        connection?.Send(new P.ClientToServer { DevScreenshotResult = png });
      }));
    }

    static string NoGraphics() =>
      SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null || Application.isBatchMode
        ? "no graphics device: KSP runs headless (" + (Application.isBatchMode ? "-batchmode" : "null graphics device") + ") and renders nothing"
        : null;

    // What the screen shows at the end of the next rendered frame: every
    // camera and every overlay canvas, Dragonglass's web UI among them
    // (it is a full-screen RawImage on a screen-space overlay canvas,
    // OverlayCanvas.cs in Dragonglass, whose texture its native plugin
    // fills; the canvas is drawn before the end of the frame).
    // Read from the back buffer with ReadPixels, which is what
    // ScreenCapture.CaptureScreenshotAsTexture does, without the module
    // that holds that.
    IEnumerator Screenshot(uint id, int maxWidth, Action<P.DevScreenshotResult> done) {
      yield return new WaitForEndOfFrame();
      var result = new P.DevScreenshotResult { Id = id };
      Texture2D shot = null, scaled = null;
      RenderTexture target = null;
      try {
        int w = Screen.width, h = Screen.height;
        shot = new Texture2D(w, h, TextureFormat.RGB24, false);
        shot.ReadPixels(new Rect(0, 0, w, h), 0, 0, false);
        shot.Apply(false);
        Texture2D output = shot;
        if (maxWidth > 0 && maxWidth < w) {
          int sh = Math.Max(1, (int)Math.Round((double)h * maxWidth / w));
          target = RenderTexture.GetTemporary(maxWidth, sh, 0, RenderTextureFormat.ARGB32);
          Graphics.Blit(shot, target);
          RenderTexture previous = RenderTexture.active;
          RenderTexture.active = target;
          scaled = new Texture2D(maxWidth, sh, TextureFormat.RGB24, false);
          scaled.ReadPixels(new Rect(0, 0, maxWidth, sh), 0, 0, false);
          scaled.Apply(false);
          RenderTexture.active = previous;
          output = scaled;
        }
        result.Png = output.EncodeToPNG();
      } catch (Exception e) {
        result.Error = "the screenshot failed: " + e.GetType().Name + ": " + e.Message;
      } finally {
        if (target != null) RenderTexture.ReleaseTemporary(target);
        if (shot != null) Destroy(shot);
        if (scaled != null) Destroy(scaled);
      }
      done(result);
    }

    // The test hook (TestHooks: op=eval): the same evaluator, answered to
    // the harness's driver. The driver exists only in test installs.
    object HookEval(Dictionary<string, object> args) {
      int depth = args.TryGetValue("depth", out object d) ? Convert.ToInt32(d, System.Globalization.CultureInfo.InvariantCulture) : 0;
      DevEvaluator.Outcome outcome = DevEvaluator.Run(Text(args, "code", ""), depth, 0);
      return new Dictionary<string, object> { ["json"] = outcome.Json, ["error"] = outcome.Error };
    }
  }
}
