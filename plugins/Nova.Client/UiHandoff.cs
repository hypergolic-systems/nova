using System;
using System.Reflection;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // Where the UI finds the server (specs/topic-protocol.md §2): the topic
  // channel's URL and token, republished on Dragonglass's `NovaServer`
  // topic. Dragonglass is a UI layer and optional; without it there is
  // nobody to tell.
  //
  // The topic itself is in plugins/Nova.Client.Dragonglass (ServerTopic.cs),
  // which reads the properties below and listens for Changed, so that this
  // assembly has no reference to Dragonglass.
  //
  // UNTESTED in the game: Dragonglass is not installed in the headless runs.
  public static class UiHandoff {
    public static string TopicsUrl { get; private set; } = "";
    public static string TopicsToken { get; private set; } = "";
    public static string ServerInstance { get; private set; } = "";
    // Raised (main thread) when the values above are set or withdrawn.
    public static event Action Changed;

    internal static void Publish(P.Welcome welcome) {
      TopicsUrl = welcome.TopicsUrl;
      TopicsToken = welcome.TopicsToken;
      ServerInstance = welcome.Instance;
      Raise();
      bool dragonglass = false;
      foreach (AssemblyLoader.LoadedAssembly loaded in AssemblyLoader.loadedAssemblies)
        if (loaded.name.StartsWith("Dragonglass", StringComparison.Ordinal)) dragonglass = true;
      Log.Info(dragonglass
        ? "Dragonglass is installed; the topic channel is offered on Nova.Client.UiHandoff"
        : "Dragonglass is not installed; no UI to hand the topic channel to");
    }

    // The link has failed or closed: there is no server for the UI to
    // reach. Empty values are the UI's "no server".
    internal static void Withdraw() {
      if (TopicsUrl.Length == 0 && TopicsToken.Length == 0 && ServerInstance.Length == 0) return;
      TopicsUrl = "";
      TopicsToken = "";
      ServerInstance = "";
      Raise();
    }

    static void Raise() {
      try {
        Changed?.Invoke();
      } catch (Exception e) {
        Log.Warn("a listener for the server hand-off failed: " + e.Message);
      }
    }
  }
}
