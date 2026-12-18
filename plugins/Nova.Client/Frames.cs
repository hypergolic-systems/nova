using System;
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

    // Where KSP draws a vessel (for the test hooks): its root part's
    // position and attitude, and the velocity of the orbit it was placed
    // on, at KSP's UT. A puppet's spin is not KSP's to know: zero.
    public static P.Kinematics Drawn(Vessel vessel) {
      CelestialBody body = vessel.mainBody;
      Part root = vessel.rootPart;
      Transform t = root != null ? root.transform : vessel.transform;
      Vector3d velocity = Vector3d.zero;
      if (vessel.orbit != null && vessel.orbit.referenceBody == body)
        OrbitState(vessel.orbit, Planetarium.GetUniversalTime(), out Vector3d _, out velocity);
      return new P.Kinematics {
        Body = (uint)body.flightGlobalsIndex,
        Position = Vec(DirectionToInertial((Vector3d)t.position - body.position)),
        Velocity = Vec(velocity),
        Rotation = ToProto(RotationToInertial(t.rotation)),
        AngularVelocity = Vec(Vector3d.zero),
        Situation = Situation(vessel.situation),
      };
    }

    // Where a stock orbit is at `ut`, in the protocol's frame. Orbit's own
    // vectors are in the frame that turns with the planetarium, axes
    // swapped: the same conversion as for a world vector.
    public static void OrbitState(Orbit orbit, double ut, out Vector3d position, out Vector3d velocity) {
      position = DirectionToInertial(orbit.getRelativePositionAtUT(ut).xzy);
      velocity = DirectionToInertial(orbit.getOrbitalVelocityAtUT(ut).xzy);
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
