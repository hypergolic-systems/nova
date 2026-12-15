using System.Text;
using Dragonglass.Telemetry.Topics;
using Dragonglass.Telemetry.Util;

namespace Nova.Client.Dragonglass {

  // `NovaServer` on Dragonglass's in-game telemetry: where Nova's UI finds
  // nova-server's topic channel (specs/topic-protocol.md §2).
  //
  // The values are Nova.Client's (UiHandoff.cs), set from the server's
  // Welcome and withdrawn when the link fails or closes; this is only the
  // Dragonglass topic around them.
  //
  // Wire format: ui/apps/nova/src/server/connect.ts, `NovaServerTopic`.
  //     [url, token]
  // Both empty while there is no server. A frame is written when
  // UiHandoff.Changed is raised, and at no other time.
  //
  // UNTESTED in the game: Dragonglass does not run headless.
  public sealed class ServerTopic : Topic {
    public override string Name => "NovaServer";

    protected override void OnEnable() {
      base.OnEnable();
      UiHandoff.Changed += MarkDirty;
      MarkDirty();
    }

    protected override void OnDisable() {
      UiHandoff.Changed -= MarkDirty;
      base.OnDisable();
    }

    public override void WriteData(StringBuilder sb) {
      sb.Append('[');
      Json.WriteString(sb, UiHandoff.TopicsUrl ?? "");
      sb.Append(',');
      Json.WriteString(sb, UiHandoff.TopicsToken ?? "");
      sb.Append(']');
    }
  }
}
