using System;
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
  // The public fields are configuration, filled on the prefab from what the
  // server says of the part when the stock modules are taken off it
  // (Install.TakeOver); Unity copies them to every instance.
  public class NovaPartModule : PartModule, IPartMassModifier {
    public string thrustTransformName = "";
    public bool command;
    // A panel that unfolds: the clip that unfolds it (Install.Solar).
    public string deployAnimation = "";

    Animation deployAnim;

    Transform[] thrustTransforms;

    // Loaded parts by server id, for the client and the test hooks.
    public static readonly Dictionary<uint, NovaPartModule> Loaded = new Dictionary<uint, NovaPartModule>();
    uint registeredId;

    // Newtons applied in the last physics frame.
    public double AppliedThrust { get; private set; }

    public override void OnStart(StartState state) {
      if (!string.IsNullOrEmpty(deployAnimation)) {
        Animation[] found = part.FindModelAnimators(deployAnimation);
        deployAnim = found != null && found.Length > 0 ? found[0] : null;
        // In the editor a panel that unfolds is shown extended (power.md
        // POW-69 has it folded when placed: issue #119); in flight it is
        // posed from the server.
        Pose(HighLogic.LoadedSceneIsEditor ? 1f : 0f);
      }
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

    // The deploy animation held at `fraction` of its length. Sampled, not
    // played: the position is the server's, read every frame.
    float posed = -1f;
    // For the test hooks: the fraction the deploy animation is held at, or
    // -1 for a part with none.
    public double DeployPosed => deployAnim == null ? -1.0 : posed;
    void Pose(float fraction) {
      if (deployAnim == null || fraction == posed) return;
      AnimationState s = deployAnim[deployAnimation];
      if (s == null) return;
      s.enabled = true;
      s.weight = 1f;
      s.speed = 0f;
      s.normalizedTime = fraction;
      deployAnim.Sample();
      s.enabled = false;
      posed = fraction;
    }

    void Update() {
      if (deployAnim == null || !HighLogic.LoadedSceneIsFlight || part == null) return;
      P.PartOutput output = NovaClient.Output(part.persistentId);
      if (output == null || output.Deploy == null) return;
      P.Ramp r = output.Deploy;
      double at = r.Value + r.Rate * Math.Max(0.0, Planetarium.GetUniversalTime() - r.Ut);
      Pose((float)Math.Min(1.0, Math.Max(0.0, at)));
    }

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
