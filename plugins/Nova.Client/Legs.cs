using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // A landing leg's model (specs/design/landing-legs.md): measured once for
  // the server, which has it bear the craft, and posed every frame from what
  // the server says of it. What slides, what the foot turns about and how
  // far are KSP's facts, from the wheel modules the model was made for, so
  // that a leg another mod redrew stands on the foot it shows.
  public static class Legs {
    // How far off its axis a foot is still swinging, m.
    const float OffAxis = 0.01f;
    // The shares of its way a leg is measured at, less one.
    const int Shares = 100;
    // How near a fixed foot's lowest point its sole's vertices are, m.
    const float SoleDepth = 0.02f;

    // How a leg is posed, set on the prefab's NovaPartModule.
    public sealed class Rig {
      public string Strut = "", Foot = "";
      public Vector3 Axis;             // the way the strut slides in, part axes
      public Vector3 Hinge, FootUp;    // the foot's, in its own parent's and own axes
      public float MinPitch, MaxPitch, PitchRate;
      public float Sole;
      public Vector3 FootPoint;        // a fixed foot's sole, in the strut's space
    }

    // The object a leg's strut hangs from, by its stock suspension.
    public static string StrutOf(Part prefab) {
      var suspension = prefab.FindModuleImplementing<ModuleWheels.ModuleWheelSuspension>();
      return suspension != null && !string.IsNullOrEmpty(suspension.suspensionTransformName) && prefab.FindModelTransform(suspension.suspensionTransformName) != null
        ? suspension.suspensionTransformName : null;
    }

    // Measure a leg while stock's modules are on it. Null, with a warning,
    // if its model has no strut to be found: it is then drawn by its
    // animation alone and bears nothing by a strut.
    public static P.LegGeometry Measure(Part prefab, string name, Animation animation, string clipName, out Rig rig) {
      Rig made = null;
      P.LegGeometry geometry = null;
      rig = null;
      var wheel = prefab.FindModuleImplementing<ModuleWheelBase>();
      string strut = StrutOf(prefab);
      AnimationClip clip = animation != null && !string.IsNullOrEmpty(clipName) ? animation.GetClip(clipName) : null;
      if (wheel == null || strut == null || clip == null) {
        Log.Warn("the landing leg " + name + " has no strut, no wheel or no animation in its model; the server cannot stand a craft on it");
        return null;
      }
      var bogey = prefab.FindModuleImplementing<ModuleWheels.ModuleWheelBogey>();
      // Which way is up in the part's axes on a craft whose side it is on
      // (AttachRotation): where the sole of a fixed foot is.
      Vector3 upright = Vector3.up;
      if (prefab.srfAttachNode != null && prefab.srfAttachNode.orientation.sqrMagnitude > 0f)
        upright = Quaternion.Inverse(Quaternion.LookRotation(prefab.srfAttachNode.orientation, Vector3.up)) * Vector3.up;
      PartMeshes.Sampled(prefab, name, animation, clip, (root, part, pre, sample) => {
        Transform piston = Find(root, strut);
        Transform collider = Find(root, wheel.wheelColliderTransformName);
        Transform foot = bogey != null && !string.IsNullOrEmpty(bogey.bogeyTransformName) ? Find(root, bogey.bogeyTransformName) : null;
        if (piston == null || collider == null) return;
        Matrix4x4 ToPart(Transform t) => pre * root.worldToLocalMatrix * t.localToWorldMatrix;
        sample(1f);
        var r = new Rig { Strut = strut, Axis = ToPart(collider).MultiplyVector(Vector3.up).normalized };
        Vector3 local;  // the foot, in `carrier`'s space
        Transform carrier;
        if (foot != null) {
          carrier = foot;
          local = Vector3.zero;
          r.Foot = bogey.bogeyTransformName;
          r.Hinge = bogey.bogeyAxis;
          r.FootUp = bogey.bogeyUpAxis;
          r.MinPitch = bogey.minPitch;
          r.MaxPitch = bogey.maxPitch;
          r.PitchRate = bogey.pitchResponse;
          Vector3 pivot = ToPart(foot).MultiplyPoint3x4(local), footUp = ToPart(foot).MultiplyVector(bogey.bogeyUpAxis).normalized;
          foreach (Vector3 v in Vertices(foot, ToPart)) r.Sole = Mathf.Max(r.Sole, Vector3.Dot(pivot - v, footUp));
        } else {
          carrier = piston;
          var all = new List<Vector3>(Vertices(piston, ToPart));
          float lowest = float.MaxValue;
          foreach (Vector3 v in all) lowest = Mathf.Min(lowest, Vector3.Dot(v, upright));
          Vector3 sum = Vector3.zero;
          int count = 0;
          foreach (Vector3 v in all) {
            if (Vector3.Dot(v, upright) > lowest + SoleDepth) continue;
            sum += v;
            count++;
          }
          if (count == 0) return;
          local = r.FootPoint = ToPart(piston).inverse.MultiplyPoint3x4(sum / count);
        }
        Vector3 fully = ToPart(carrier).MultiplyPoint3x4(local);
        var drawn = new double[Shares + 1];
        for (int i = 0; i <= Shares; i++) {
          sample(i / (float)Shares);
          Vector3 off = ToPart(carrier).MultiplyPoint3x4(local) - fully;
          float along = Vector3.Dot(off, r.Axis);
          drawn[i] = (off - along * r.Axis).magnitude > OffAxis ? -1.0 : Mathf.Max(0f, along);
        }
        geometry = new P.LegGeometry {
          Foot = Vec(fully), Axis = Vec(r.Axis), Sole = r.Sole, Drawns = drawn,
        };
        made = r;
      });
      rig = made;
      if (geometry == null) Log.Warn("the strut or foot of the landing leg " + name + " was not found in its model; the server cannot stand a craft on it");
      else Log.Info("measured the landing leg " + name + ": foot " + geometry.Foot.X.ToString("F3") + ", " + geometry.Foot.Y.ToString("F3") + ", " + geometry.Foot.Z.ToString("F3") + ", sole " + geometry.Sole.ToString("F3") + " below it");
      return geometry;
    }

    static P.Vec3d Vec(Vector3 v) => new P.Vec3d { X = v.x, Y = v.y, Z = v.z };

    static Transform Find(Transform root, string name) {
      if (string.IsNullOrEmpty(name)) return null;
      foreach (Transform t in root.GetComponentsInChildren<Transform>(true)) if (t.name == name) return t;
      return null;
    }

    // The vertices shown under `t`, in the part's axes.
    static IEnumerable<Vector3> Vertices(Transform t, System.Func<Transform, Matrix4x4> toPart) {
      foreach (MeshFilter filter in t.GetComponentsInChildren<MeshFilter>(true)) {
        MeshRenderer renderer = filter.GetComponent<MeshRenderer>();
        if (renderer == null || !renderer.enabled || filter.sharedMesh == null || !filter.sharedMesh.isReadable) continue;
        Matrix4x4 m = toPart(filter.transform);
        foreach (Vector3 v in filter.sharedMesh.vertices) yield return m.MultiplyPoint3x4(v);
      }
    }
  }

  // One leg's strut and foot, posed after its deploy clip: the strut slid in
  // by what the server's physics has it pressed, the foot turned flat on the
  // ground it is on. The clip may or may not write either object, so both
  // are put back to where it had them first.
  public sealed class LegPose {
    // The layer of terrain and buildings.
    const int Ground = 1 << 15;
    // The clip's last part, over which the foot is taken from it (stock's).
    const float FootFrom = 0.8f;

    readonly Part part;
    readonly Transform strut, foot;
    readonly Vector3 axis, hinge, footUp, footPoint;
    readonly float minPitch, maxPitch, pitchRate, sole;
    Vector3 strutAt;
    Quaternion footAt;
    float pitch;

    // For the test hooks: how far the strut is drawn pressed in, and how
    // far the sole is above the ground under it (NaN: none near).
    public float Pressed { get; private set; }
    public float Gap { get; private set; } = float.NaN;

    public LegPose(Part part, Transform strut, Transform foot, Vector3 axis, Vector3 hinge, Vector3 footUp, float minPitch, float maxPitch, float pitchRate, float sole, Vector3 footPoint) {
      this.part = part;
      this.strut = strut;
      this.foot = foot;
      this.axis = axis;
      this.hinge = hinge;
      this.footUp = footUp;
      this.minPitch = minPitch;
      this.maxPitch = maxPitch;
      this.pitchRate = pitchRate;
      this.sole = sole;
      this.footPoint = footPoint;
      strutAt = strut.localPosition;
      if (foot != null) footAt = foot.localRotation;
    }

    // Before the clip is sampled, and after.
    public void Release() {
      strut.localPosition = strutAt;
      if (foot != null) foot.localRotation = footAt;
    }
    public void Sampled() {
      strutAt = strut.localPosition;
      if (foot != null) footAt = foot.localRotation;
    }

    public void Draw(float position, float pressed) {
      Pressed = pressed;
      strut.localPosition = strutAt;
      if (pressed > 0f) strut.position += part.transform.TransformDirection(axis) * pressed;
      Gap = float.NaN;
      if (foot == null) {
        Vector3 at = strut.TransformPoint(footPoint);
        if (Under(at, out RaycastHit under)) Gap = Vector3.Dot(at - under.point, under.normal);
        return;
      }
      foot.localRotation = footAt;
      float wanted = 0f;
      bool near = Under(foot.position, out RaycastHit hit);
      if (pressed > 0f && near) {
        Quaternion parent = foot.parent.rotation;
        Vector3 up = Quaternion.Inverse(parent) * Vector3.ProjectOnPlane(hit.normal, parent * hinge);
        wanted = Mathf.Clamp(Vector3.SignedAngle(footAt * footUp, up, hinge), minPitch, maxPitch);
      }
      pitch = Mathf.MoveTowards(pitch, wanted, pitchRate * Time.deltaTime);
      foot.localRotation = Quaternion.Slerp(footAt, Quaternion.AngleAxis(pitch, hinge) * footAt, Mathf.InverseLerp(FootFrom, 1f, position));
      if (near) Gap = Vector3.Dot(foot.position - hit.point, hit.normal) - sole;
    }

    static bool Under(Vector3 at, out RaycastHit hit) {
      Vector3 up = FlightGlobals.upAxis;
      return Physics.Raycast(at + up, -up, out hit, 3f, Ground, QueryTriggerInteraction.Ignore);
    }
  }
}
