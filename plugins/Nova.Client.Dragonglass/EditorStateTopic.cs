using System.Text;
using Dragonglass.Telemetry.Topics;

namespace Nova.Client.Dragonglass {

  // `NovaEditorState` on Dragonglass's in-game telemetry: what stock's
  // editor shows (its tool, symmetry, angle snap, coordinate space and the
  // part it holds), so that Nova's toolbar lights the buttons that are in
  // effect. Read-only: it has no ops. What the toolbar asks of the game
  // goes to nova-server, which directs KSP (the EditorAction directive,
  // EditorActions.cs).
  //
  // The data is Nova.Client's (EditorToolState); this is only the
  // Dragonglass topic around it, as VesselPointerTopic is.
  //
  // Wire format: ui/apps/nova/src/components/editor/editor-state.ts,
  //     [tool, symmetry, mirror, snap, space, held] | null
  // A frame is written when EditorToolState.Changed is raised, and at no
  // other time.
  //
  // UNTESTED in the game: Dragonglass does not run headless (the state it
  // publishes is checked through TestHooks, editor_toolbar).
  public sealed class EditorStateTopic : Topic {
    public override string Name => "NovaEditorState";

    protected override void OnEnable() {
      base.OnEnable();
      EditorToolState.Changed += MarkDirty;
      MarkDirty();
    }

    protected override void OnDisable() {
      EditorToolState.Changed -= MarkDirty;
      base.OnDisable();
    }

    public override void WriteData(StringBuilder sb) => EditorToolState.WriteFrame(sb);
  }
}
