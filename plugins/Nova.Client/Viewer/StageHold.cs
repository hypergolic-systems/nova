using System.Collections.Generic;
using Nova.Protocol.Realtime;

namespace Nova.Client.Viewer {

  // The picture held while a staging is on its way to the server and back
  // (architecture §5.11). What the stage does is the server's to say, and
  // whatever the client predicts past it is of a vessel that is no longer
  // there; so from the press the Playout draws the world as it stood, and
  // goes on from there once what the stage did has arrived:
  //
  // - the command's answer. The Separate of each decoupler in the stage is
  //   sent before it on the same channel, so with the answer every one of
  //   them has been received;
  // - for what separated, a snapshot of the new structure, on the other
  //   channel, which may overtake the answer or come after it, or be lost,
  //   when the next has it; and that snapshot, or a later one, being at or
  //   past the instant the picture stands at. How two pieces go on from each
  //   other (the air parts them, they meet again and press) is in no
  //   snapshot of them just parted: drawn as far ahead of the stream as a
  //   loaded machine's lead is, one went through the other. The lead is
  //   about the round trip the answer took, so this waits a tick or two more
  //   than the answer does.
  //
  // A refused stage has done nothing, and its answer ends the hold. So does
  // Limit. Pressed again during a hold, it waits for both answers, within
  // the limits of the first press: the key held down cannot stop the game.
  //
  // It only says whether to hold; nothing waits on it. Plain .NET, one
  // thread, times on the client's wall (Clock.Now).
  public sealed class StageHold {
    // The longest the drawing stands while the stream is heard, seconds of
    // wall: several round trips to a server anywhere worth playing on, a
    // packet of the control channel sent again included (at least 0.2 s).
    // Past it the answer is not coming, and a game that goes on and jumps is
    // better than one that hangs.
    public const double Limit = 0.5;
    // While nothing is heard at all the time does not count: the server is
    // busy (it works out the aerodynamics of the pieces before it answers),
    // and there is nothing to go on to, nothing being drawn further past the
    // newest snapshot than PlayoutSettings.MaxExtrapolate. But no longer
    // than this in all: the connection is gone.
    public const double Longest = 2.0;
    // Nothing is heard: no snapshot for this long, five ticks.
    public const double Silence = 0.1;

    // Commands not yet answered.
    readonly HashSet<uint> waiting = new HashSet<uint>();
    // The structure each vessel has since, by the directives received.
    readonly Dictionary<uint, ulong> structure = new Dictionary<uint, ulong>();
    double stood, heard;

    public bool Holding { get; private set; }
    // The hold that has just ended was of a split, and all of it is here.
    internal bool Parted { get; private set; }
    // Statistics: holds begun, those the limit ended, and how long the
    // drawing stood at the last one that ended, seconds.
    public long Holds, TimedOut;
    public double LastLength = double.NaN;

    // The stage command `id` was sent.
    public void Press(uint id) {
      if (!Holding) {
        Holding = true;
        Holds++;
        stood = heard = 0;
        structure.Clear();
        waiting.Clear();
      }
      waiting.Add(id);
    }

    // The server answered command `id`, whatever it said.
    public void Answered(uint id) => waiting.Remove(id);

    // A directive said `vessel` now has structure `revision`.
    public void Restructured(uint vessel, ulong revision) {
      if (Holding) structure[vessel] = revision;
    }

    // Nothing to wait for any more: another timeline.
    public void Cancel() => Holding = false;

    // Whether this frame is still held, `dt` seconds after the last one,
    // `newest` being the newest snapshot held, which came `ago` seconds ago,
    // and `standing` the latest server time anything drawn stands at.
    internal bool Stands(double dt, double ago, Snapshot newest, double standing) {
      if (!Holding) return false;
      stood += dt;
      if (ago < Silence) heard += dt;
      bool arrived = waiting.Count == 0 && Arrived(newest) && (structure.Count == 0 || !(newest.ServerTime < standing));
      Parted = arrived && structure.Count > 0;
      if (!arrived && heard < Limit && stood < Longest) return true;
      if (!arrived) TimedOut++;
      LastLength = stood;
      Holding = false;
      return false;
    }

    // Whether `newest` is of the world after what separated: it has one of
    // the vessels at its new structure, and none at an older one (one that
    // is not in it is out of range, or gone, since).
    bool Arrived(Snapshot newest) {
      if (structure.Count == 0) return true;
      if (newest == null) return false;
      bool any = false;
      foreach (VesselMotion m in newest.Vessels) {
        if (!structure.TryGetValue(m.Vessel, out ulong revision)) continue;
        if (m.StructureRevision < revision) return false;
        any = true;
      }
      return any;
    }
  }
}
