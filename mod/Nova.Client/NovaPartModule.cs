using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The one module on a part Nova drives. It holds no gameplay state: what
  // it shows and applies comes from the server's latest output for the part
  // (NovaClient.Output), looked up by Part.persistentId, which is the
  // server's part id (decision D18).
  //
  // - Mass: KSP asks every IPartMassModifier for the part's mass each
  //   physics frame; the answer is the server's mass ramp at the current UT.
  // - Thrust: the server's newtons, applied along the engine's thrust
  //   transforms.
  // - Control: a command part reports itself as a control source, which is
  //   what stock derives "controllable" from.
  //
  // The public fields are configuration, filled on the prefab from the part
  // config when the stock modules are taken off it (StockMapping); Unity
  // copies them to every instance.
  public class NovaPartModule : PartModule, IPartMassModifier {
    public string thrustTransformName = "";
    public bool command;
    public bool decoupler;
    // Stock ejection force, kN, applied for one physics frame.
    public float ejectionForce;

    Transform[] thrustTransforms;

    // Loaded parts by server id, for the client and the test hooks.
    public static readonly Dictionary<uint, NovaPartModule> Loaded = new Dictionary<uint, NovaPartModule>();
    uint registeredId;

    // Newtons applied in the last physics frame.
    public double AppliedThrust { get; private set; }

    public override void OnStart(StartState state) {
      if (!HighLogic.LoadedSceneIsFlight) return;
      Register();
      if (!string.IsNullOrEmpty(thrustTransformName)) thrustTransforms = part.FindModelTransforms(thrustTransformName);
    }

    void Register() {
      if (registeredId == part.persistentId) return;
      Unregister();
      // Id 0: the part is being torn down and has given its id up.
      if (part.persistentId == 0) return;
      registeredId = part.persistentId;
      Loaded[registeredId] = this;
    }

    void Unregister() {
      if (registeredId != 0 && Loaded.TryGetValue(registeredId, out var m) && m == this) Loaded.Remove(registeredId);
      registeredId = 0;
    }

    void OnDestroy() => Unregister();

    void FixedUpdate() {
      if (!HighLogic.LoadedSceneIsFlight || part == null || part.vessel == null) return;
      Register();
      if (command) part.isControlSource = Vessel.ControlLevel.FULL;
      AppliedThrust = 0;
      if (thrustTransforms == null || thrustTransforms.Length == 0 || part.packed || part.rb == null) return;
      P.PartOutput output = NovaClient.Output(part.persistentId);
      if (output == null || output.Thrust <= 0.0) return;
      // KSP's force unit is the kilonewton (masses are tonnes).
      double each = output.Thrust / 1000.0 / thrustTransforms.Length;
      for (int i = 0; i < thrustTransforms.Length; i++) {
        Transform t = thrustTransforms[i];
        part.AddForceAtPosition(-t.forward * (float)each, t.position);
      }
      AppliedThrust = output.Thrust;
    }

    public float GetModuleMass(float defaultMass, ModifierStagingSituation sit) {
      if (!HighLogic.LoadedSceneIsFlight || part == null) return 0f;
      P.PartOutput output = NovaClient.Output(part.persistentId);
      if (output == null || output.Mass == null) return 0f;
      double kg = output.Mass.Value + output.Mass.Rate * (Planetarium.GetUniversalTime() - output.Mass.Ut);
      return (float)(kg / 1000.0) - defaultMass;
    }

    public ModifierChangeWhen GetModuleMassChangeWhen() => ModifierChangeWhen.CONSTANTLY;
  }
}
