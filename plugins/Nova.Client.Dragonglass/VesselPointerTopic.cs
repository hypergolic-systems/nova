using System.Collections;
using System.Text;
using Dragonglass.Telemetry.Topics;
using UnityEngine;

namespace Nova.Client.Dragonglass {

  // `NovaVesselPointer` on Dragonglass's in-game telemetry: which vessel the
  // player is pointing at in KSP's own UI (the tracking station, and the map
  // view in flight). Nova's UI draws nothing from it at present; it is kept
  // for a vessel view over stock's own.
  //
  // The data is Nova.Client's (Pointer.cs); this is only the Dragonglass
  // topic around it, in an assembly of its own so that Nova.Client does not
  // refer to Dragonglass and runs without it. It is installed only where
  // Dragonglass is (`just client-install`).
  //
  // Wire format, positional JSON like every other in-game topic:
  //
  //   [hovered, selected, keepOut]
  //
  //   hovered   [vessel, source, x, y, w, h] | null
  //     vessel  uint32  the server's vessel id (= Vessel.persistentId, D18).
  //                     A ghost vessel with no parts has one like any other.
  //                     Anything the server does not own: null.
  //     source  0 = map icon (MapNode hover)
  //             1 = list row (TrackingStationWidget.OnMouseEnter)
  //     x,y,w,h the anchor AT THE MOMENT THE HOVER STARTED, never updated
  //             while the same vessel stays hovered (Nova's UI never tracks
  //             a moving 3D position: the page trails the camera by a frame
  //             or more):
  //               source 0: the cursor position, as a rectangle around it
  //                         big enough to hold the icon and the stock
  //                         caption label that hover shows. [cursorX,
  //                         cursorY, 0, 0] is acceptable; a reader then
  //                         assumes 48 x 32.
  //               source 1: the row's rect, clipped to the visible part of
  //                         the list's scroll viewport.
  //             Units: CSS pixels of the Dragonglass page, origin top-left,
  //             y down:  css = unityScreenPx / devicePixelRatio, y flipped
  //             (Unity's origin is bottom-left).
  //   selected  uint32  the vessel selected in the stock UI
  //                     (SpaceTracking.SelectedVessel; in flight map view
  //                     the vessel whose map node is pinned or targeted);
  //                     0 for none.
  //   keepOut   [x, y, w, h][]  stock widgets on screen that a panel must
  //                     not cover, same units. Static per layout: in the
  //                     tracking station the vessel list with its filter row
  //                     and tabs, the Fly / Terminate / Recover / Track
  //                     buttons, the time-warp and clock widget, LeaveBtn,
  //                     the application launcher, the KnowledgeBase tabs and
  //                     any open KnowledgeBase panel; in flight map view
  //                     whatever stock chrome is visible.
  //
  // Event-driven, never per frame: a frame is written when Pointer.Changed
  // is raised (hover starts, moves to another vessel or ends; the selection
  // changes; keepOut changes) and at no other time. The icon moving under
  // the cursor is not a change. Leaving the scene or closing the map sends
  // [null, 0, []]. Names, types, orbits and vessel state are not in it: a
  // reader takes them from nova-server by the id.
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

  // Puts Nova's topics (this one, ServerTopic, EditorStateTopic,
  // SpaceCentreTopic and the parts browser's PartIconsTopic and
  // PartPreviewTopic) on Dragonglass's telemetry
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
          if (host.GetComponent<PartIconsTopic>() == null) host.AddComponent<PartIconsTopic>();
          if (host.GetComponent<PartPreviewTopic>() == null) host.AddComponent<PartPreviewTopic>();
          if (host.GetComponent<SpaceCentreTopic>() == null) host.AddComponent<SpaceCentreTopic>();
          Debug.Log("[Nova] NovaVesselPointer, NovaServer, NovaEditorState, NovaPartIcons, NovaPartPreview and NovaSpaceCentre topics attached to Dragonglass's telemetry host");
          yield break;
        }
        yield return null;
      }
      Debug.LogWarning("[Nova] Dragonglass's telemetry host was not found; Nova's topics are not published");
    }
  }
}
