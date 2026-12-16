using System.Collections;
using System.Collections.Generic;
using System.Text;
using Dragonglass.Telemetry.Topics;
using Dragonglass.Telemetry.Util;
using UnityEngine;

namespace Nova.Client.Dragonglass {

  // `NovaPartIcons` on Dragonglass's in-game telemetry: a still picture of
  // each part the editor offers, for the parts browser's tiles. Pictures
  // are KSP's to draw; which parts are Nova's, their titles and figures are
  // nova-server's (CATALOG). This knows parts only by name.
  //
  // Wire format: ui/apps/nova/src/components/editor/parts/pictures.ts.
  //     { "<part name>": "<base64 PNG>", ... }
  // `{}` until the first picture, and always on the null graphics device.
  //
  // The pictures are taken on entering the editor, of every part the editor
  // offers (NovaClient.DefinedParts) that has none yet, and kept for the
  // KSP process. They are taken a few a frame in a coroutine, not all at
  // once: a render, a read-back and a PNG encoding each, two hundred and
  // more of them would stall the frame the editor opens on. The topic is
  // marked dirty as they arrive, at most once a second and once at the end:
  // every frame carries all the pictures so far (megabytes in all), so
  // marking it at each step would send the growing set again at
  // Dragonglass's 10 Hz.
  //
  // UNTESTED in the game: Dragonglass does not run headless.
  public sealed class PartIconsTopic : Topic {
    public override string Name => "NovaPartIcons";

    const int PartsPerFrame = 4;
    const float SendInterval = 1f;

    static readonly Dictionary<string, string> pictures = new Dictionary<string, string>();
    // Parts tried and given no picture (no icon model, a capture that
    // failed): not tried again.
    static readonly HashSet<string> failed = new HashSet<string>();
    Coroutine capturing;

    protected override void OnEnable() {
      base.OnEnable();
      GameEvents.onEditorStarted.Add(OnEditorStarted);
      MarkDirty();
    }

    protected override void OnDisable() {
      GameEvents.onEditorStarted.Remove(OnEditorStarted);
      if (capturing != null) StopCoroutine(capturing);
      capturing = null;
      base.OnDisable();
    }

    void OnEditorStarted() {
      if (!PartIconCapture.Possible || capturing != null) return;
      capturing = StartCoroutine(CaptureMissing());
    }

    IEnumerator CaptureMissing() {
      // A copy: the defined set is the server's and changes only when KSP
      // connects to a server, but nothing here should depend on that.
      var wanted = new List<string>(NovaClient.DefinedParts);
      float nextSend = Time.unscaledTime + SendInterval;
      bool unsent = false;
      int thisFrame = 0;
      foreach (string name in wanted) {
        // Pictures are lit by the editor's lights: leaving the editor ends
        // the run, and the next entry takes the rest.
        if (!HighLogic.LoadedSceneIsEditor) break;
        if (pictures.ContainsKey(name) || failed.Contains(name)) continue;
        string png = PartIconCapture.Capture(PartLoader.getPartInfoByName(name));
        if (png == null) failed.Add(name);
        else {
          pictures[name] = png;
          unsent = true;
        }
        if (unsent && Time.unscaledTime >= nextSend) {
          MarkDirty();
          unsent = false;
          nextSend = Time.unscaledTime + SendInterval;
        }
        if (++thisFrame >= PartsPerFrame) {
          thisFrame = 0;
          yield return null;
        }
      }
      if (unsent) MarkDirty();
      capturing = null;
    }

    public override void WriteData(StringBuilder sb) {
      sb.Append('{');
      bool first = true;
      foreach (KeyValuePair<string, string> picture in pictures) {
        if (!first) sb.Append(',');
        first = false;
        Json.WriteString(sb, picture.Key);
        sb.Append(':');
        Json.WriteString(sb, picture.Value);
      }
      sb.Append('}');
    }
  }
}
