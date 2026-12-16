using System;
using System.Text;

namespace Nova.Client {

  // What the player does in the space centre that Nova's UI answers: a click
  // on the launch pad opens Nova's Launch dialog in place of stock's
  // VesselSpawnDialog (Patches.cs, LaunchSiteClicked). The dialog is the
  // UI's; this only tells it that the pad was clicked, as a counter, so that
  // every click is one edge however the frames are coalesced.
  //
  // The topic is in plugins/Nova.Client.Dragonglass (SpaceCentreTopic.cs),
  // which reads WriteFrame and listens for Changed, so that this assembly
  // has no reference to Dragonglass. KSP-owned input carried to the UI, as
  // the pointer and the editor's tool state are: the UI acts on the game
  // only through the server.
  public static class SpaceCentre {
    // Clicks on the pad since KSP started.
    public static int PadClicks { get; private set; }
    // Raised (main thread) when PadClicks changes.
    public static event Action Changed;

    public static void PadClicked() {
      PadClicks++;
      Log.Info("the launch pad was clicked (" + PadClicks + "); Nova's Launch dialog opens");
      try {
        Changed?.Invoke();
      } catch (Exception e) {
        Log.Warn("a listener for the launch pad failed: " + e.Message);
      }
    }

    // Wire format (ui/apps/nova, the NovaSpaceCentre topic): [padClicks]
    public static void WriteFrame(StringBuilder sb) => sb.Append('[').Append(PadClicks).Append(']');
  }
}
