using System;
using System.Collections.Generic;
using P = Nova.Protocol.Control;
using UnityEngine;

namespace Nova.Client {

  // The boundary between KSP's frames and the control channel's
  // (proto/nova_control.proto): positions and velocities relative to the
  // body's centre in its inertial frame, right-handed, +Z north.
  //
  // KSP's own inertial frame is that frame already: it is what Orbit works
  // in and calls "Zup". Unity's world is left-handed with +Y north, and
  // near a body it also turns with the body. So a world vector v maps to
  //     inertial = Zup.LocalToWorld(v.xzy)
  // which is a swap of two axes (a reflection) followed by a rotation about
  // +Z by Planetarium.InverseRotAngle. A part's local axes get the same
  // swap, so in protocol terms a part's stack axis (KSP +Y) is local +Z.
  //
  // Because the swap is a reflection, rotations and angular velocities
  // change sign as well as axes: a Unity quaternion (x, y, z, w) is
  // (-x, -z, -y, w) on the other side, and an angular velocity w is -w.xzy.
  static class Frames {
    public struct Quat {
      public double X, Y, Z, W;
      public Quat(double x, double y, double z, double w) { X = x; Y = y; Z = z; W = w; }

      public static Quat AboutZ(double angle) => new Quat(0, 0, Math.Sin(angle / 2), Math.Cos(angle / 2));

      public static Quat operator *(Quat a, Quat b) => new Quat(
        a.W * b.X + a.X * b.W + a.Y * b.Z - a.Z * b.Y,
        a.W * b.Y - a.X * b.Z + a.Y * b.W + a.Z * b.X,
        a.W * b.Z + a.X * b.Y - a.Y * b.X + a.Z * b.W,
        a.W * b.W - a.X * b.X - a.Y * b.Y - a.Z * b.Z);

      public Quat Normalized() {
        double n = Math.Sqrt(X * X + Y * Y + Z * Z + W * W);
        return n > 0 ? new Quat(X / n, Y / n, Z / n, W / n) : new Quat(0, 0, 0, 1);
      }
    }

    // The same rotation seen from the other side of the axis swap. Its own
    // inverse.
    public static Quat Swap(Quat q) => new Quat(-q.X, -q.Z, -q.Y, q.W);
    public static Quat FromUnity(Quaternion q) => Swap(new Quat(q.x, q.y, q.z, q.w));
    public static Quaternion ToUnity(Quat q) {
      q = Swap(q.Normalized());
      return new Quaternion((float)q.X, (float)q.Y, (float)q.Z, (float)q.W);
    }

    public static Vector3d RotateZ(Vector3d v, double angle) {
      double c = Math.Cos(angle), s = Math.Sin(angle);
      return new Vector3d(c * v.x - s * v.y, s * v.x + c * v.y, v.z);
    }

    static double InverseRotAngle => Planetarium.InverseRotAngle * Math.PI / 180.0;

    // Angle of the body's prime meridian from inertial +X at `ut`, radians
    // (BodyDef.initial_rotation in the catalogue is this at UT 0).
    public static double MeridianAngle(CelestialBody body, double ut) {
      if (!body.rotates || body.rotationPeriod == 0.0) return body.initialRotation * Math.PI / 180.0;
      return (body.initialRotation + 360.0 * ut / body.rotationPeriod) * Math.PI / 180.0;
    }

    // Angular velocity of the body's rotation about inertial +Z, rad/s.
    public static double SpinRate(CelestialBody body) =>
      body.rotates && body.rotationPeriod != 0.0 ? 2.0 * Math.PI / body.rotationPeriod : 0.0;

    public static P.Vec3d Vec(Vector3d v) => new P.Vec3d { X = v.x, Y = v.y, Z = v.z };
    public static Vector3d Vec(P.Vec3d v) => v == null ? Vector3d.zero : new Vector3d(v.X, v.Y, v.Z);
    public static P.Quatd ToProto(Quat q) => new P.Quatd { X = q.X, Y = q.Y, Z = q.Z, W = q.W };
    public static Quat FromProto(P.Quatd q) => q == null ? new Quat(0, 0, 0, 1) : new Quat(q.X, q.Y, q.Z, q.W).Normalized();

    // ---- The live scene to the protocol ----------------------------------

    public static Vector3d DirectionToInertial(Vector3d world) => Planetarium.Zup.LocalToWorld(world.xzy);
    public static Vector3d DirectionToWorld(Vector3d inertial) => Planetarium.Zup.WorldToLocal(inertial).xzy;

    public static Quat RotationToInertial(Quaternion world) => (Quat.AboutZ(InverseRotAngle) * FromUnity(world)).Normalized();
    public static Quaternion RotationToWorld(Quat inertial) => ToUnity(Quat.AboutZ(-InverseRotAngle) * inertial);

    // What the world frame itself is doing at `worldPosition`, seen from the
    // inertial frame: its velocity there, in world axes.
    static Vector3d FrameVelocity(CelestialBody body, Vector3d worldPosition) {
      Vector3d v = Krakensbane.GetFrameVelocity();
      if (body.inverseRotation) v += body.getRFrmVel(worldPosition);
      return v;
    }

    // Centre of mass of a vessel's rigid bodies and its velocity in the
    // world frame. False if it has none (unloaded, or packed before its
    // parts have bodies).
    public static bool CentreOfMass(Vessel vessel, out Vector3d centre, out Vector3d velocity) {
      double mass = 0;
      centre = Vector3d.zero;
      velocity = Vector3d.zero;
      if (vessel.loaded) {
        List<Part> parts = vessel.parts;
        for (int i = 0; i < parts.Count; i++) {
          Rigidbody rb = parts[i].rb;
          if (rb == null) continue;
          mass += rb.mass;
          // From the transform, not Rigidbody.worldCenterOfMass: a body that
          // has just been moved by its transform still reports where it was.
          centre += (Vector3d)parts[i].transform.TransformPoint(rb.centerOfMass) * rb.mass;
          velocity += (Vector3d)rb.velocity * rb.mass;
        }
      }
      if (mass <= 0) return false;
      centre /= mass;
      velocity /= mass;
      return true;
    }

    // Kinematics of a vessel: position and attitude of its root part,
    // velocity of its centre of mass, rotation rate of its root part.
    //
    // The velocity is the centre of mass's and not the root part's because a
    // vessel is restored rigid: a stack under thrust rings, and at any one
    // instant its root part can be moving a metre a second faster or slower
    // than the vessel as a whole. Restoring every part at the root's
    // velocity would change the vessel's momentum by that much.
    //
    // `afterFrameMotion`: the call is made at the end of a physics frame.
    // Stock carries a fast vessel's velocity in the motion of the world
    // frame itself (Krakensbane; "fast" is above 5 m/s), and applies one
    // step of that motion to the world during the frame's FixedUpdates,
    // ahead of the physics step that applies the rest. Read then, a
    // vessel's position is already most of a step ahead of its velocity and
    // of UT; that part is taken off again, so that what is reported is one
    // state at one time.
    public static P.Kinematics Of(Vessel vessel, bool afterFrameMotion = false) {
      CelestialBody body = vessel.mainBody;
      Part root = vessel.rootPart;
      Transform t = root != null ? root.transform : vessel.transform;
      Vector3d position = t.position;
      if (afterFrameMotion && vessel.loaded && !vessel.packed && !vessel.LandedOrSplashed)
        position -= Krakensbane.GetFrameVelocity() * Time.fixedDeltaTime;
      Vector3d velocity;
      Vector3d spin = Vector3d.zero;
      if (root != null && root.rb != null && !vessel.packed && CentreOfMass(vessel, out Vector3d centre, out Vector3d moving)) {
        velocity = moving + FrameVelocity(body, centre);
        spin = root.rb.angularVelocity;
      } else {
        // On rails: the orbit's velocity, or the ground's.
        velocity = vessel.LandedOrSplashed ? body.getRFrmVel(position) : vessel.obt_velocity;
      }
      Vector3d inertialSpin = -DirectionToInertial(spin);
      if (body.inverseRotation || vessel.packed && vessel.LandedOrSplashed) inertialSpin.z += SpinRate(body);
      return new P.Kinematics {
        Body = (uint)body.flightGlobalsIndex,
        Position = Vec(DirectionToInertial(position - body.position)),
        Velocity = Vec(DirectionToInertial(velocity)),
        Rotation = ToProto(RotationToInertial(t.rotation)),
        AngularVelocity = Vec(inertialSpin),
        Situation = Situation(vessel.situation),
      };
    }

    // The state vector that follows a vessel's orbit: its centre of mass,
    // as KSP's own orbit for it has it at this UT (which KSP derived from
    // its rigid bodies up to the moment it went on rails).
    public static void OrbitState(Vessel vessel, P.OnRails into) {
      double ut = Planetarium.GetUniversalTime();
      OrbitState(vessel.orbit, ut, out Vector3d position, out Vector3d velocity);
      into.OrbitPosition = Vec(position);
      into.OrbitVelocity = Vec(velocity);
    }

    // Where a stock orbit is at `ut`, in the protocol's frame. Orbit's own
    // vectors are in the frame that turns with the planetarium, axes
    // swapped: the same conversion as for a world vector.
    public static void OrbitState(Orbit orbit, double ut, out Vector3d position, out Vector3d velocity) {
      position = DirectionToInertial(orbit.getRelativePositionAtUT(ut).xzy);
      velocity = DirectionToInertial(orbit.getOrbitalVelocityAtUT(ut).xzy);
    }

    // The same thing for placing: world position, rotation, and the velocity
    // and spin to give a rigid body there.
    public struct Placement {
      public CelestialBody Body;
      public Vector3d Position;
      public Quaternion Rotation;
      // Of the centre of mass, in world axes, seen from the inertial frame.
      public Vector3d InertialVelocity;
      public Vector3d Spin;

      // The velocity to give a rigid body whose centre of mass is at
      // `centre`, when the vessel's is at `vesselCentre`.
      public Vector3d VelocityAt(Vector3d centre, Vector3d vesselCentre) =>
        InertialVelocity - FrameVelocity(Body, vesselCentre) + Vector3d.Cross(Spin, centre - vesselCentre);
    }

    public static Placement ToWorld(P.Kinematics k) {
      CelestialBody body = FlightGlobals.Bodies[(int)k.Body];
      Vector3d position = body.position + DirectionToWorld(Vec(k.Position));
      Vector3d inertialSpin = Vec(k.AngularVelocity);
      if (body.inverseRotation) inertialSpin.z -= SpinRate(body);
      return new Placement {
        Body = body,
        Position = position,
        Rotation = RotationToWorld(FromProto(k.Rotation)),
        InertialVelocity = DirectionToWorld(Vec(k.Velocity)),
        Spin = -DirectionToWorld(inertialSpin),
      };
    }

    // ---- The protocol to a stock save node, at a UT that is not now ------

    // Where an inertial position is on the body's surface at `ut`.
    public static void Surface(CelestialBody body, Vector3d inertial, double ut, out double latitude, out double longitude, out double altitude) {
      Vector3d p = RotateZ(inertial, -MeridianAngle(body, ut));
      double r = p.magnitude;
      latitude = Math.Asin(Math.Max(-1.0, Math.Min(1.0, p.z / r))) * 180.0 / Math.PI;
      longitude = Math.Atan2(p.y, p.x) * 180.0 / Math.PI;
      altitude = r - body.Radius;
    }

    // An inertial attitude at `ut` as stock's srfRelRotation: relative to
    // the body's transform.
    public static Quaternion SurfaceRelativeRotation(CelestialBody body, Quat inertial, double ut) =>
      ToUnity(Quat.AboutZ(-MeridianAngle(body, ut)) * inertial);

    public static P.Situation Situation(Vessel.Situations s) {
      switch (s) {
        case Vessel.Situations.PRELAUNCH: return P.Situation.SituationPrelaunch;
        case Vessel.Situations.LANDED: return P.Situation.SituationLanded;
        case Vessel.Situations.SPLASHED: return P.Situation.SituationSplashed;
        case Vessel.Situations.FLYING: return P.Situation.SituationFlying;
        case Vessel.Situations.SUB_ORBITAL: return P.Situation.SituationSubOrbital;
        case Vessel.Situations.ORBITING: return P.Situation.SituationOrbiting;
        case Vessel.Situations.ESCAPING: return P.Situation.SituationEscaping;
        default: return P.Situation.SituationFlying;
      }
    }

    public static Vessel.Situations Situation(P.Situation s) {
      switch (s) {
        case P.Situation.SituationPrelaunch: return Vessel.Situations.PRELAUNCH;
        case P.Situation.SituationLanded: return Vessel.Situations.LANDED;
        case P.Situation.SituationSplashed: return Vessel.Situations.SPLASHED;
        case P.Situation.SituationSubOrbital: return Vessel.Situations.SUB_ORBITAL;
        case P.Situation.SituationOrbiting: return Vessel.Situations.ORBITING;
        case P.Situation.SituationEscaping: return Vessel.Situations.ESCAPING;
        default: return Vessel.Situations.FLYING;
      }
    }
  }
}
