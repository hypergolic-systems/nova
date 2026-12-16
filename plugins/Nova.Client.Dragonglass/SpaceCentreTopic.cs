using System.Text;
using Dragonglass.Telemetry.Topics;

namespace Nova.Client.Dragonglass {

  // `NovaSpaceCentre` on Dragonglass's in-game telemetry: how many times
  // the launch pad has been clicked, so that Nova's space centre UI opens
  // its Launch dialog on each new click. Read-only: it has no ops. What the
  // dialog asks of the game (LaunchMission) goes to nova-server.
  //
  // The data is Nova.Client's (SpaceCentre); this is only the Dragonglass
  // topic around it, as EditorStateTopic is.
  //
  // Wire format: [padClicks]
  // A frame is written when SpaceCentre.Changed is raised, and at no other
  // time.
  //
  // UNTESTED in the game: Dragonglass does not run headless (the counter is
  // checked through TestHooks, pad_clicks).
  public sealed class SpaceCentreTopic : Topic {
    public override string Name => "NovaSpaceCentre";

    protected override void OnEnable() {
      base.OnEnable();
      SpaceCentre.Changed += MarkDirty;
      MarkDirty();
    }

    protected override void OnDisable() {
      SpaceCentre.Changed -= MarkDirty;
      base.OnDisable();
    }

    public override void WriteData(StringBuilder sb) => SpaceCentre.WriteFrame(sb);
  }
}
