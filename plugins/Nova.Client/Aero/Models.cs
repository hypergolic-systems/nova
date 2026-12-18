using System;
using System.Collections.Generic;
using P = Nova.Protocol.Control;

namespace Nova.Client.Aero {

  // The aerodynamic models the client flies on (aero.md AERO-2;
  // specs/architecture.md §5.8; proto/nova_control.proto AeroModel). A
  // model comes in a Reconcile (adopted when the world is applied), a
  // Separate (when the directive is carried out) or a SetAeroModel (on
  // arrival), so that models and structure change in the order the server
  // sent them. A model whose serial is not above the one held for its
  // vessel is ignored; a part flies on the latest model that holds it.
  static class Models {
    // A part's coefficients, with the model they came from.
    public sealed class Held {
      public PartModel Model;
      public uint Vessel;
      public ulong Serial;
      public uint Epoch;
      // The body's Reynolds length for a part in that vessel.
      public double ReferenceLengthM;
    }

    sealed class VesselModel {
      public P.AeroModel Model;
      public uint Epoch;
    }

    static readonly Dictionary<uint, Held> parts = new Dictionary<uint, Held>();
    static readonly Dictionary<uint, VesselModel> vessels = new Dictionary<uint, VesselModel>();
    // Models refused, by (vessel, serial): the server resends a vessel's
    // model with every Reconcile that holds it, and a refusal is logged once.
    static readonly HashSet<KeyValuePair<uint, ulong>> refused = new HashSet<KeyValuePair<uint, ulong>>();

    // The model `part` flies on; null for a part no model holds.
    public static Held Of(uint part) => parts.TryGetValue(part, out Held h) ? h : null;

    // A vessel's latest model as the server sent it (for the test hooks).
    public static P.AeroModel OfVessel(uint vessel) => vessels.TryGetValue(vessel, out VesselModel m) ? m.Model : null;

    // Take `model`, received on timeline `epoch`, unless the vessel holds
    // one of the same or a higher serial. A model the server's
    // aero::model_from_proto would not read (its reference length, axis,
    // nose or span; a part's coefficients, or its rest pose: a missing,
    // non-finite or non-unit rotation, a position that is not finite) is
    // not flown: it is logged and dropped whole.
    public static void Adopt(P.AeroModel model, uint epoch) {
      if (model == null) return;
      if (vessels.TryGetValue(model.Vessel, out VesselModel held) && held.Model.Serial >= model.Serial) return;
      var key = new KeyValuePair<uint, ulong>(model.Vessel, model.Serial);
      if (refused.Contains(key)) return;
      string whole = Whole(model);
      if (whole != null) {
        refused.Add(key);
        Log.Error("the aerodynamic model " + model.Serial + " of vessel " + model.Vessel + " has " + whole + "; it is not flown");
        return;
      }
      var read = new List<PartModel>(model.Parts.Count);
      foreach (P.PartAero p in model.Parts) {
        string why = RestPose(p);
        PartModel m = why == null ? AeroProto.FromProto(p) : null;
        if (m == null) {
          refused.Add(key);
          Log.Error("the aerodynamic model " + model.Serial + " of vessel " + model.Vessel + " is not flown: part " +
            (p != null ? p.Part.ToString() : "?") + " " + (why ?? "has coefficients that cannot be read"));
          return;
        }
        read.Add(m);
      }
      vessels[model.Vessel] = new VesselModel { Model = model, Epoch = epoch };
      foreach (PartModel m in read) {
        if (parts.TryGetValue(m.Id, out Held h) && h.Serial >= model.Serial) continue;
        parts[m.Id] = new Held { Model = m, Vessel = model.Vessel, Serial = model.Serial, Epoch = epoch, ReferenceLengthM = model.ReferenceLengthM };
      }
    }

    // As aero::model_from_proto reads the model's own figures: null when
    // they are good, else what is wrong.
    static string Whole(P.AeroModel model) {
      if (!Vec3d.Finite(model.ReferenceLengthM)) return "a reference length that is not a number";
      P.Vec3d a = model.Axis;
      if (a == null || !(Vec3d.Finite(a.X) && Vec3d.Finite(a.Y) && Vec3d.Finite(a.Z))) return "no axis, or one that is not a number";
      if (!Vec3d.Finite(model.NoseM)) return "a nose position that is not a number";
      if (!Vec3d.Finite(model.SpanM)) return "a span that is not a number";
      return null;
    }

    // As aero::model_from_proto reads a part's pose: null when it is good.
    const double UnitTolerance = 1e-6;

    static string RestPose(P.PartAero p) {
      if (p == null) return "is missing";
      P.Quatd q = p.Rotation;
      if (q == null) return "has no rest rotation";
      if (!(Vec3d.Finite(q.X) && Vec3d.Finite(q.Y) && Vec3d.Finite(q.Z) && Vec3d.Finite(q.W))) return "has a rest rotation that is not a number";
      double length = Math.Sqrt(q.X * q.X + q.Y * q.Y + q.Z * q.Z + q.W * q.W);
      if (!(Math.Abs(length - 1.0) <= UnitTolerance)) return "has a rest rotation that is not a unit quaternion";
      P.Vec3d v = p.Position;
      if (v == null || !(Vec3d.Finite(v.X) && Vec3d.Finite(v.Y) && Vec3d.Finite(v.Z))) return "has no rest position, or one that is not a number";
      return null;
    }

    // A new timeline: what was received on another is gone. A model
    // received since the new timeline's Reconcile (a SetAeroModel that
    // overtook its application) stays.
    public static void Timeline(uint epoch) {
      Remove(v => v.Epoch != epoch, h => h.Epoch != epoch);
    }

    // Only the vessels of `materialised` keep their models (a Reconcile's
    // vessels: the rest are torn down or ghosts).
    public static void Keep(ICollection<uint> materialised) {
      Remove(v => !materialised.Contains(v.Model.Vessel), h => !materialised.Contains(h.Vessel));
    }

    // A new connection to a server: nothing of the last one's is flown,
    // and its serials and refusals mean nothing to the next.
    public static void Clear() {
      parts.Clear();
      vessels.Clear();
      refused.Clear();
    }

    // A vessel that has ended.
    public static void Drop(uint vessel) {
      Remove(v => v.Model.Vessel == vessel, h => h.Vessel == vessel);
    }

    static void Remove(Func<VesselModel, bool> vessel, Func<Held, bool> part) {
      var goneVessels = new List<uint>();
      foreach (KeyValuePair<uint, VesselModel> kv in vessels) if (vessel(kv.Value)) goneVessels.Add(kv.Key);
      foreach (uint id in goneVessels) vessels.Remove(id);
      var goneParts = new List<uint>();
      foreach (KeyValuePair<uint, Held> kv in parts) if (part(kv.Value)) goneParts.Add(kv.Key);
      foreach (uint id in goneParts) parts.Remove(id);
    }
  }
}
