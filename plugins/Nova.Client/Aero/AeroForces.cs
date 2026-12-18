using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client.Aero {

  // One part's aerodynamics in a physics step (aero.md AERO-2, AERO-5,
  // AERO-17; specs/architecture.md §5.8): the flow at the part, the
  // server's air at its altitude, the model evaluated (AeroEval), and the
  // forces applied as NovaPartModule applies thrust. Held by the part's
  // module, with the wing's stall between steps; what the last step did is
  // kept for the test hooks.
  sealed class AeroForces {
    readonly WingState wing = new WingState();
    readonly List<AppliedForce> forces = new List<AppliedForce>();
    readonly List<Vector3> worldForces = new List<Vector3>();
    readonly List<Vector3> worldPoints = new List<Vector3>();

    // The last step, for the test hooks.
    public bool Evaluated { get; private set; }
    public uint ModelVessel { get; private set; }
    public ulong ModelSerial { get; private set; }
    public bool Alone { get; private set; }
    public double AltitudeM { get; private set; }
    public Air Air { get; private set; }
    public PartFlow Flow { get; private set; }
    public double DynamicPressurePa { get; private set; }
    public IList<AppliedForce> Forces => forces;
    public IList<Vector3> WorldForces => worldForces;
    public IList<Vector3> WorldPoints => worldPoints;

    // Whether the part broke off under its open canopy since the canopy
    // was last stowed: the break is made once (see Apply).
    bool chuteBroken;

    // Evaluate and apply. Nothing for a part no model holds, one on rails
    // (AERO-5: a packed vessel's motion is the server's) or one with no
    // body to push. True when the canopy's load broke the part off.
    public bool Apply(Part part, P.PartOutput output) {
      Evaluated = false;
      forces.Clear();
      worldForces.Clear();
      worldPoints.Clear();
      if (part.packed || part.vessel == null) return false;
      Models.Held held = Models.Of(part.persistentId);
      if (held == null) return false;
      // A physicsless part has no rigid body of its own: its flow is that
      // of the body it rides on.
      Rigidbody rb = part.Rigidbody;
      if (rb == null) return false;
      CelestialBody body = part.vessel.mainBody;
      if (body == null) return false;

      Transform t = part.transform;
      Vector3 p = t.position;
      // The air's velocity at the part, as stock's dragVector
      // (FlightIntegrator.UpdateAerodynamics): the body's velocity at the
      // point plus the frame's own motion (Krakensbane), less the
      // atmosphere's turning where KSP's frame does not turn with it.
      Vector3d v = (Vector3d)rb.GetPointVelocity(p) + Krakensbane.GetFrameVelocity();
      if (!FlightGlobals.RefFrameIsRotating) v -= body.getRFrmVel(p);
      Vector3 local = t.InverseTransformDirection((Vector3)v);
      Vector3 spin = t.InverseTransformDirection(rb.angularVelocity);

      double altitude = FlightGlobals.getAltitudeAtPos((Vector3d)p, body);
      // The server's air, never KSP's (aero plan Decision 21).
      Air air = Atmospheres.At(body, altitude);

      bool alone = part.vessel.persistentId != held.Vessel;
      double chute = 0.0;
      if (output != null && output.Chute != null) {
        P.Ramp r = output.Chute;
        double c = r.Value + r.Rate * (Planetarium.GetUniversalTime() - r.Ut);
        chute = c < 0.0 ? 0.0 : (c > 1.0 ? 1.0 : c);
        if (double.IsNaN(chute)) chute = 0.0;
      }
      double exhaust = output != null ? output.ThrustFraction : 0.0;
      var flow = new PartFlow {
        Velocity = new Vec3d(local.x, local.y, local.z),
        AngularVelocity = new Vec3d(spin.x, spin.y, spin.z),
        Exhaust = exhaust,
        Chute = chute,
        Alone = alone,
      };
      double length = alone ? held.Model.Alone.ReferenceLengthM : held.ReferenceLengthM;
      AeroEval.EvaluatePart(held.Model, air, flow, length, wing, false, forces);

      Evaluated = true;
      ModelVessel = held.Vessel;
      ModelSerial = held.Serial;
      Alone = alone;
      AltitudeM = altitude;
      Air = air;
      Flow = flow;
      double speed = Vec3d.Norm(flow.Velocity);
      DynamicPressurePa = 0.5 * air.DensityKgM3 * speed * speed;

      // Newtons in the part's axes, to kilonewtons in the world; queued on
      // the rigid body the part rides on (Part.AddForceAtPosition).
      for (int i = 0; i < forces.Count; i++) {
        AppliedForce f = forces[i];
        Vector3 force = t.TransformDirection(new Vector3((float)f.Force.X, (float)f.Force.Y, (float)f.Force.Z)) / 1000f;
        Vector3 at = t.TransformPoint(new Vector3((float)f.Point.X, (float)f.Point.Y, (float)f.Point.Z));
        worldForces.Add(force);
        worldPoints.Add(at);
        part.AddForceAtPosition(force, at);
      }

      return BreakUnderLoad(part, held.Model.Canopy, chute);
    }

    // AERO-17: a canopy that is out in dynamic pressure above its limit
    // breaks the part off. It is not a directive: the part leaves its
    // vessel in KSP, and the split is reported as any break-up
    // (FrameExchange.TrackStructure; architecture §5.5, §5.8). A chute that
    // is the root of its vessel breaks off everything attached to it. Made
    // once until the canopy is stowed again, so that the piece that broke
    // away is not broken again.
    bool BreakUnderLoad(Part part, Canopy canopy, double chute) {
      if (!(chute > 0.0)) {
        chuteBroken = false;
        return false;
      }
      if (chuteBroken || canopy == null || !(canopy.MaxDeployQPa > 0.0)) return false;
      if (!(DynamicPressurePa > canopy.MaxDeployQPa)) return false;
      chuteBroken = true;
      Log.Info("the parachute " + part.partInfo.title + " broke off at " + DynamicPressurePa.ToString("F0") + " Pa, above its limit of " +
        canopy.MaxDeployQPa.ToString("F0") + " Pa");
      if (part.parent != null) {
        part.decouple();
      } else {
        foreach (Part child in new List<Part>(part.children)) child.decouple();
      }
      return true;
    }
  }
}
