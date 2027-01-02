using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The one module on a part Nova drives. It holds no gameplay state and
  // applies no force (the vessel is a puppet the server's physics moves,
  // D31): what it shows comes from the server's latest output for the part
  // (NovaClient.Output), looked up by Part.persistentId, which is the
  // server's part id (decision D18).
  //
  // - Mass: KSP asks every IPartMassModifier for the part's mass; the
  //   answer is the server's mass ramp at the current UT (for stock's
  //   displays only: nothing of KSP's moves a puppet).
  // - Thrust: the server's newtons, as an engine's effects are drawn from.
  // - Attitude control (specs/design/control.md §4): the gimbal posed at
  //   the server's deflection.
  // - Sounds: an engine's and its thrusters', from the thrust and the state
  //   the server gives (Sounds.cs).
  // - Control: a command part reports itself as a control source, which is
  //   what stock derives "controllable" from.
  // - A landing leg: its deploy animation, its strut as far in as the
  //   server's physics has it, its foot flat on the ground (Legs.cs).
  // - A panel's deploy animation and a parachute's canopy, drawn from the
  //   server's ramps and state.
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
    // Its range, degrees each way (0: none).
    public float gimbalRangeDeg;
    // A docking port's control transform; empty: the part itself is the
    // control reference.
    public string controlTransformName = "";
    public bool command;
    // A panel that unfolds: the clip that unfolds it (Install.Solar).
    public string deployAnimation = "";
    // A parachute (Install): the clips posed semi-deployed and fully
    // deployed, the model's canopy object, hidden on the prefab and shown
    // only while the canopy is out, and the pack's cap, gone from then on.
    public string semiAnimation = "";
    public string fullAnimation = "";
    public string canopyTransform = "";
    public string capTransform = "";
    // The share of its full drag it makes semi-deployed.
    public double semiShare;

    // A landing leg's strut and foot (Install, from Legs.Rig); empty
    // strut: none.
    public bool leg;
    public string strutTransform = "", footTransform = "";
    public Vector3 strutAxis, footHinge, footUp, footPoint;
    public float footMinPitch, footMaxPitch, footPitchRate, footSole;

    LegPose legPose;
    // For the test hooks.
    public LegPose Leg => legPose;

    Animation deployAnim;
    Animation semiAnim, fullAnim;
    Transform canopy, cap;

    Transform[] gimbalTransforms;
    Quaternion[] gimbalRest;

    // Loaded parts by server id, for the client and the test hooks.
    public static readonly Dictionary<uint, NovaPartModule> Loaded = new Dictionary<uint, NovaPartModule>();
    uint registeredId;

    // The server's newtons at the last frame drawn: what an engine's
    // effects show.
    public double DrawnThrust { get; private set; }

    // The part's sounds in flight; null for a part with none.
    public PartSounds Sound { get; private set; }

    public override void OnStart(StartState state) {
      if (!string.IsNullOrEmpty(deployAnimation)) {
        Animation[] found = part.FindModelAnimators(deployAnimation);
        deployAnim = found != null && found.Length > 0 ? found[0] : null;
        Transform strut = string.IsNullOrEmpty(strutTransform) ? null : part.FindModelTransform(strutTransform);
        if (strut != null)
          legPose = new LegPose(part, strut, string.IsNullOrEmpty(footTransform) ? null : part.FindModelTransform(footTransform),
            strutAxis, footHinge, footUp, footMinPitch, footMaxPitch, footPitchRate, footSole, footPoint);
        // In the editor a panel that unfolds is shown extended (power.md
        // POW-69 has it folded when placed: issue #119); in flight it is
        // posed from the server.
        Pose(HighLogic.LoadedSceneIsEditor ? 1f : 0f);
      }
      if (!string.IsNullOrEmpty(canopyTransform)) canopy = part.FindModelTransform(canopyTransform);
      if (!string.IsNullOrEmpty(capTransform)) cap = part.FindModelTransform(capTransform);
      semiAnim = Animator(semiAnimation);
      fullAnim = Animator(fullAnimation);
      if (!HighLogic.LoadedSceneIsFlight) return;
      Register();
      Sound = Sounds.For(part);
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
      legPose?.Release();
      deployAnim.Sample();
      legPose?.Sampled();
      s.enabled = false;
      posed = fraction;
    }

    Animation Animator(string clip) {
      if (string.IsNullOrEmpty(clip)) return null;
      Animation[] found = part.FindModelAnimators(clip);
      return found != null && found.Length > 0 ? found[0] : null;
    }

    // A leg and a canopy are drawn where the drawn pose of their vessel has
    // them, which NovaClient.Update places: after it.
    void LateUpdate() {
      TurnCanopy();
      if (!leg || deployAnim == null || part == null) return;
      if (HighLogic.LoadedSceneIsEditor) {
        // As it is set to launch (EDIT-38).
        P.PartShape shape = Shapes.Of(part.persistentId);
        if (shape != null && shape.Dims.TryGetValue("extended", out double extended)) Pose((float)extended);
        return;
      }
      if (!HighLogic.LoadedSceneIsFlight || !NovaClient.LegDrawn(part, out float position, out float pressed)) return;
      Pose(Mathf.Clamp01(position));
      legPose?.Draw(posed, pressed);
    }

    void Update() {
      if (!HighLogic.LoadedSceneIsFlight || part == null) return;
      Register();
      if (command) part.isControlSource = Vessel.ControlLevel.FULL;
      P.PartOutput output = NovaClient.Output(part.persistentId);
      DrawnThrust = output != null && IsNumber(output.Thrust) ? output.Thrust : 0.0;
      PoseGimbal(output);
      DrawCanopy(output);
      Sound?.Update(output);
      if (leg || deployAnim == null || output == null || output.Deploy == null) return;
      P.Ramp r = output.Deploy;
      double at = r.Value + r.Rate * Math.Max(0.0, Planetarium.GetUniversalTime() - r.Ut);
      Pose((float)Math.Min(1.0, Math.Max(0.0, at)));
    }

    // The share of its canopy's full drag a parachute makes at `ut`, from
    // the ramp the server sent (PartOutput.chute): it ends at the
    // semi-deployed share until the chute deploys fully.
    public double ChuteShare(P.PartOutput output, double ut) {
      if (output == null || output.Chute == null) return 0.0;
      P.Ramp r = output.Chute;
      double end = output.ChuteState == P.ChuteState.ChuteStateSemi ? semiShare : 1.0;
      return Math.Min(end, Math.Max(0.0, r.Value + r.Rate * Math.Max(0.0, ut - r.Ut)));
    }

    // A parachute's canopy (aero plan Decision 14), from the server's
    // state and share: hidden stowed and armed; out, the semi clip sampled
    // at how far the share is from 0 to the semi-deployed share, and past
    // that the full clip at how far it is from there to 1. Picture only.
    float drawnSemi = -1f, drawnFull = -1f;
    void DrawCanopy(P.PartOutput output) {
      if (canopy == null && semiAnim == null && fullAnim == null) return;
      P.ChuteState state = output != null ? output.ChuteState : P.ChuteState.ChuteStateUnspecified;
      bool out_ = state == P.ChuteState.ChuteStateSemi || state == P.ChuteState.ChuteStateFull;
      if (canopy != null && canopy.gameObject.activeSelf != out_) canopy.gameObject.SetActive(out_);
      if (cap != null && cap.gameObject.activeSelf == out_) cap.gameObject.SetActive(!out_);
      if (!out_) {
        drawnSemi = drawnFull = -1f;
        return;
      }
      double share = ChuteShare(output, Planetarium.GetUniversalTime());
      float semi = semiShare > 0.0 ? (float)Math.Min(1.0, share / semiShare) : 1f;
      float full = semiShare < 1.0 ? (float)Math.Max(0.0, (share - semiShare) / (1.0 - semiShare)) : 0f;
      if (semi == drawnSemi && full == drawnFull) return;
      // The two clips move the same canopy: the one it is in is sampled last.
      if (full > 0f) {
        if (semi != drawnSemi) Sample(semiAnim, semiAnimation, semi);
        Sample(fullAnim, fullAnimation, full);
      } else {
        if (drawnFull > 0f) Sample(fullAnim, fullAnimation, 0f);
        Sample(semiAnim, semiAnimation, semi);
      }
      drawnSemi = semi;
      drawnFull = full;
    }

    // A canopy that is out trails behind the craft in the air, as stock's
    // ModuleParachute draws it: its forward axis turned against the motion
    // through the air, no faster than CanopyTurnDps, swaying a little, and
    // several on one craft spread apart. Picture only. In air too still to
    // say which way (a craft that has landed) it stays as it was.
    const float CanopyTurnDps = 90f, CanopySwayDeg = 5f;
    const float CanopySpreadDeg = 7f, CanopySpreadMostDeg = 45f;
    const double StillAir = 0.5;
    Quaternion canopyTurn;
    bool canopyTurned;
    void TurnCanopy() {
      if (canopy == null || !HighLogic.LoadedSceneIsFlight || part == null || part.vessel == null) return;
      if (!canopy.gameObject.activeSelf) {
        canopyTurned = false;
        return;
      }
      if (NovaClient.ThroughAir(part.vessel, out Vector3d motion) && motion.magnitude > StillAir) {
        Vector3 back = -(Vector3)motion.normalized;
        Quaternion to = Quaternion.LookRotation(back, part.transform.forward);
        // Away from the craft's middle, by how many canopies are out.
        int others = 0;
        foreach (Part p in part.vessel.parts)
          if (p != part && p.FindModuleImplementing<NovaPartModule>() is NovaPartModule m && m.canopy != null && m.canopy.gameObject.activeSelf) others++;
        Vector3 aside = Vector3.ProjectOnPlane(part.transform.position - part.vessel.CoM, back);
        if (others > 0 && aside.magnitude > 0.1f) {
          float spread = Mathf.Min(CanopySpreadDeg * (others + 1), CanopySpreadMostDeg) * Mathf.Lerp(1f / 3f, 1f, Mathf.Max(0f, drawnFull));
          to = Quaternion.AngleAxis(spread, Vector3.Cross(back, aside.normalized)) * to;
        }
        float at = Time.time + part.persistentId % 32;
        to *= Quaternion.Euler(
          CanopySwayDeg * (2f * Mathf.PerlinNoise(at, 0f) - 1f),
          CanopySwayDeg * (2f * Mathf.PerlinNoise(at, 8f) - 1f),
          CanopySwayDeg * (2f * Mathf.PerlinNoise(at, 16f) - 1f));
        canopyTurn = canopyTurned ? Quaternion.RotateTowards(canopyTurn, to, CanopyTurnDps * Time.deltaTime) : to;
        canopyTurned = true;
      }
      if (canopyTurned) canopy.rotation = canopyTurn;
    }

    // A clip held at `fraction` of its length, as Pose holds the deploy clip.
    static void Sample(Animation animation, string clip, float fraction) {
      if (animation == null) return;
      AnimationState s = animation[clip];
      if (s == null) return;
      s.enabled = true;
      s.weight = 1f;
      s.speed = 0f;
      s.normalizedTime = fraction;
      animation.Sample();
      s.enabled = false;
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
