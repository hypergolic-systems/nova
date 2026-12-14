using System;
using System.Reflection;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // Where the UI finds the server (specs/topic-protocol.md §2): the topic
  // channel's URL and token, republished on Dragonglass's `NovaServer`
  // topic. Dragonglass is a UI layer and optional; without it there is
  // nobody to tell.
  //
  // UNTESTED: Dragonglass is not installed in the headless runs, and it has
  // no `NovaServer` topic yet. Until it has, the hand-off is the static
  // properties below, which Dragonglass (or anything else in the process)
  // can read by reflection: Nova.Client.UiHandoff.TopicsUrl / TopicsToken.
  public static class UiHandoff {
    public static string TopicsUrl { get; private set; } = "";
    public static string TopicsToken { get; private set; } = "";
    public static string ServerInstance { get; private set; } = "";
    // Raised (main thread) when the values above are set.
    public static event Action Changed;

    internal static void Publish(P.Welcome welcome) {
      TopicsUrl = welcome.TopicsUrl;
      TopicsToken = welcome.TopicsToken;
      ServerInstance = welcome.Instance;
      try {
        Changed?.Invoke();
      } catch (Exception e) {
        Log.Warn("a listener for the server hand-off failed: " + e.Message);
      }
      bool dragonglass = false;
      foreach (AssemblyLoader.LoadedAssembly loaded in AssemblyLoader.loadedAssemblies)
        if (loaded.name.StartsWith("Dragonglass", StringComparison.Ordinal)) dragonglass = true;
      Log.Info(dragonglass
        ? "Dragonglass is installed; the topic channel is offered on Nova.Client.UiHandoff"
        : "Dragonglass is not installed; no UI to hand the topic channel to");
    }
  }
}
