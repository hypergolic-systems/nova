using System.Collections;
using System.Text;
using Dragonglass.Telemetry.Topics;
using UnityEngine;

namespace Nova.Client.Dragonglass {

  // `NovaVesselPointer` on Dragonglass's in-game telemetry: which vessel the
  // player is pointing at in KSP's own UI, for Nova's hover cards.
  //
  // The data is Nova.Client's (Pointer.cs); this is only the Dragonglass
  // topic around it, in an assembly of its own so that Nova.Client does not
  // refer to Dragonglass and runs without it. It is installed only where
  // Dragonglass is (`just client-install`).
  //
  // Wire format: ui/apps/nova/src/design/model.ts, `VesselPointerWire`.
  //     [hovered, selected, keepOut]
  // A frame is written when Pointer.Changed is raised, and at no other
  // time.
  //
  // UNTESTED in the game: Dragonglass does not run headless.
  public sealed class VesselPointerTopic : Topic {
    public override string Name => "NovaVesselPointer";

    protected override void OnEnable() {
      base.OnEnable();
      Pointer.Changed += MarkDirty;
      MarkDirty();
    }

    protected override void OnDisable() {
      Pointer.Changed -= MarkDirty;
      base.OnDisable();
    }

    public override void WriteData(StringBuilder sb) => Pointer.WriteFrame(sb);
  }

  // Puts Nova's topics (this one, ServerTopic and EditorStateTopic) on Dragonglass's telemetry
  // host. The host is made by Dragonglass's own Instantly addon; the order
  // of two such addons is not given, so wait for it.
  [KSPAddon(KSPAddon.Startup.Instantly, true)]
  public sealed class VesselPointerInstaller : MonoBehaviour {
    const string HostName = "Dragonglass.Telemetry";

    void Start() => StartCoroutine(Attach());

    IEnumerator Attach() {
      for (int attempt = 0; attempt < 600; attempt++) {
        GameObject host = GameObject.Find(HostName);
        if (host != null) {
          if (host.GetComponent<VesselPointerTopic>() == null) host.AddComponent<VesselPointerTopic>();
          if (host.GetComponent<ServerTopic>() == null) host.AddComponent<ServerTopic>();
          if (host.GetComponent<EditorStateTopic>() == null) host.AddComponent<EditorStateTopic>();
          Debug.Log("[Nova] NovaVesselPointer, NovaServer and NovaEditorState topics attached to Dragonglass's telemetry host");
          yield break;
        }
        yield return null;
      }
      Debug.LogWarning("[Nova] Dragonglass's telemetry host was not found; the NovaVesselPointer, NovaServer and NovaEditorState topics are not published");
    }
  }
}
