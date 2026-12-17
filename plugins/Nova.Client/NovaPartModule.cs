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
  // - Attitude control (specs/design/control.md §4): the gimbal posed at
  //   the server's deflection, each RCS nozzle's newtons, a reaction
  //   wheel's torque. Applied as they are sent; nothing is worked out here.
  // - Control: a command part reports itself as a control source, which is
  //   what stock derives "controllable" from.
  //
  // The public fields are configuration, filled on the prefab from what the
  // server says of the part when the stock modules are taken off it
  // (Install.TakeOver); Unity copies them to every instance.
  public class NovaPartModule : PartModule, IPartMassModifier {
    public string thrustTransformName = "";
    // RCS: the nozzles' model transform, and whether their exhaust leaves
    // along its forward axis rather than its up axis (stock's useZaxis).
    public string rcsTransformName = "";
    public bool rcsUseZ;
    // An engine's gimbal: the model transform it swings.
    public string gimbalTransformName = "";
    // A docking port's control transform; empty: the part itself is the
    // control reference.
    public string controlTransformName = "";
    public bool command;
    // A panel that unfolds: the clip that unfolds it (Install.Solar).
    public string deployAnimation = "";

    Animation deployAnim;

    Transform[] thrustTransforms;
    Transform[] rcsNozzles;
    Transform[] gimbalTransforms;
    Quaternion[] gimbalRest;

    // Whether the part carries an actuator whose pose the server reads
    // (proto/nova_control.proto VesselInput.poses): thrust, RCS or a
    // gimbal. A reaction wheel is known by the torque it is sent
    // (NovaClient.SendFrame).
    public bool HasActuator =>
      thrustTransforms != null && thrustTransforms.Length > 0 || rcsNozzles != null && rcsNozzles.Length > 0 ||
      gimbalTransforms != null && gimbalTransforms.Length > 0;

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
      // The same nozzles, in the same order, as were reported (Install).
      rcsNozzles = Install.RcsNozzles(part, rcsTransformName);
      if (!string.IsNullOrEmpty(gimbalTransformName)) {
        gimbalTransforms = part.FindModelTransforms(gimbalTransformName);
        gimbalRest = new Quaternion[gimbalTransforms.Length];
        for (int i = 0; i < gimbalTransforms.Length; i++) gimbalRest[i] = gimbalTransforms[i].localRotation;
      }
    }

    // The transform the vessel is controlled from when this part is its
    // control point: a docking port's control transform, else the part.
    public Transform ControlTransform() {
      Transform t = string.IsNullOrEmpty(controlTransformName) ? null : part.FindModelTransform(controlTransformName);
      return t != null ? t : part.transform;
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
      P.PartOutput output = NovaClient.Output(part.persistentId);
      // First the gimbal, so that the thrust below acts along the
      // deflected thrust transforms.
      PoseGimbal(output);
      // A physicsless part (PhysicsSignificance = 1, as stock's RCS block
      // is) has no rigid body of its own: stock's AddForceAtPosition and
      // AddTorque act on the body it rides on (Part.RigidBodyPart), and a
      // force at the point given, so it still turns and pushes the vessel.
      if (output == null || part.packed || part.RigidBodyPart == null) return;
      // KSP's force unit is the kilonewton (masses are tonnes).
      if (thrustTransforms != null && thrustTransforms.Length > 0 && output.Thrust > 0.0) {
        double each = output.Thrust / 1000.0 / thrustTransforms.Length;
        for (int i = 0; i < thrustTransforms.Length; i++) {
          Transform t = thrustTransforms[i];
          part.AddForceAtPosition(-t.forward * (float)each, t.position);
        }
        AppliedThrust = output.Thrust;
      }
      // RCS: each nozzle's newtons, opposite its exhaust, at the nozzle.
      double[] rcsThrust = output.RcsThrusts;
      int n = Math.Min(rcsNozzles != null ? rcsNozzles.Length : 0, rcsThrust != null ? rcsThrust.Length : 0);
      for (int i = 0; i < n; i++) {
        double newtons = rcsThrust[i];
        if (!(newtons > 0.0) || double.IsInfinity(newtons)) continue;
        Transform t = rcsNozzles[i];
        part.AddForceAtPosition(-Install.RcsExhaust(t, rcsUseZ) * (float)(newtons / 1000.0), t.position);
      }
      ApplyWheelTorque(output.WheelTorque);
    }

    // The gimbal's deflection, posed on its transforms: x and y radians,
    // right-hand turns about the transform's own x (right) and y (up) axes
    // in protocol axes (as Install reported them), x first and y about the
    // axis that turn carries round. Unity's axes are the protocol's with Y
    // and Z swapped, a reflection, which turns a right-hand turn into a
    // left-hand one: a turn of θ about an axis on the protocol's side is
    // Quaternion.AngleAxis(-θ) about the same axis on Unity's (the rule
    // behind Frames.Swap). Centred with no output.
    void PoseGimbal(P.PartOutput output) {
      if (gimbalTransforms == null) return;
      float x = 0f, y = 0f;
      if (output != null && output.Gimbal != null && IsNumber(output.Gimbal.X) && IsNumber(output.Gimbal.Y)) {
        x = (float)(output.Gimbal.X * 180.0 / Math.PI);
        y = (float)(output.Gimbal.Y * 180.0 / Math.PI);
      }
      Quaternion turn = Quaternion.AngleAxis(-x, Vector3.right) * Quaternion.AngleAxis(-y, Vector3.up);
      for (int i = 0; i < gimbalTransforms.Length; i++)
        if (gimbalTransforms[i] != null) gimbalTransforms[i].localRotation = gimbalRest[i] * turn;
    }

    // A reaction wheel's torque, N m in the root part's axes, protocol
    // convention, onto this part's rigid body in kN m. Torque is an axial
    // vector: across the reflection between the protocol's axes and
    // Unity's it changes sign as well as swapping Y and Z, as an angular
    // velocity does (Frames.Of): Unity's is -(x, z, y) in the root's axes,
    // turned by the root's rotation into the world.
    void ApplyWheelTorque(P.Vec3d torque) {
      if (torque == null || !IsNumber(torque.X) || !IsNumber(torque.Y) || !IsNumber(torque.Z)) return;
      if (torque.X == 0.0 && torque.Y == 0.0 && torque.Z == 0.0) return;
      Part root = part.vessel.rootPart;
      if (root == null) return;
      var inRoot = new Vector3d(-torque.X, -torque.Z, -torque.Y) / 1000.0;
      part.AddTorque(root.transform.rotation * (Vector3)inRoot);
    }

    static bool IsNumber(double x) => !double.IsNaN(x) && !double.IsInfinity(x);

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
