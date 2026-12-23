using System.Collections.Generic;

namespace Nova.Client {

  // What a press of the SAS, RCS or gear key, or a click on the speed display,
  // asks for (proto/nova_control.proto, SetSas, SetLegs): the state the player wants. That is the opposite of what the
  // player last asked for while the server has not answered, and of what the
  // server last said otherwise, which is what the lamp shows: two quick
  // presses are on and off again however long the link is, and a press that
  // comes late or twice asks for the same thing. Per vessel and switch.
  // Plain C#, no Unity: checked by plugins/Nova.ViewerCases. Main thread
  // only.
  sealed class Switches {
    // OrbitFrame: the speed display, on for orbit and off for surface (CTL-25).
    public enum Which { Sas, Rcs, Legs, OrbitFrame }

    struct Asked {
      public uint Command;
      public bool On;
    }

    // The newest command for each switch, until it is answered.
    readonly Dictionary<(uint Vessel, Which Which), Asked> asked = new Dictionary<(uint, Which), Asked>();

    // The state the switch is in, or will be when the server has done what
    // it was asked; `served` is what the server last said.
    public bool Expected(uint vessel, Which which, bool served) =>
      asked.TryGetValue((vessel, which), out Asked a) ? a.On : served;

    public void Ask(uint vessel, Which which, bool on, uint command) =>
      asked[(vessel, which)] = new Asked { Command = command, On = on };

    // The server answered `command` (done or refused): from here what it
    // says of the switch is the truth, unless a newer press waits.
    public void Answered(uint vessel, Which which, uint command) {
      if (asked.TryGetValue((vessel, which), out Asked a) && a.Command == command) asked.Remove((vessel, which));
    }

    // Nothing asked before means anything now (another timeline, another
    // server).
    public void Clear() => asked.Clear();
  }
}
