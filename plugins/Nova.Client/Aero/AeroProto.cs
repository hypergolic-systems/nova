using P = Nova.Protocol.Control;

namespace Nova.Client.Aero {

  // A part's model from the control channel (PartAero; Reconcile, Separate,
  // SetAeroModel) as AeroEval's types, as the server's
  // aero::model_from_proto reads it: null for a missing body, a curve of
  // other than one value per Mach knot, exposed faces of neither none nor
  // six values, or any number that is not finite. Never throws, whatever
  // the message holds. The rest pose (position, rotation) is not the
  // part's coefficients and is read where the part is placed.
  static class AeroProto {
    public static PartModel FromProto(P.PartAero p) {
      if (p == null) return null;
      var m = new PartModel { Id = p.Part, WettedM2 = p.WettedM2, Shielded = p.Shielded };
      if (!Vec3d.Finite(m.WettedM2)) return null;
      double[] faces = p.ExposedFacesM2s;
      int count = faces == null ? 0 : faces.Length;
      if (count == 6) {
        for (int i = 0; i < 6; i++) {
          if (!Vec3d.Finite(faces[i])) return null;
          m.ExposedFacesM2[i] = faces[i];
        }
      } else if (count != 0) {
        return null;
      }
      if ((m.Body = Body(p.Body)) == null || (m.Alone = Body(p.Alone)) == null) return null;
      if (p.Wing != null && (m.Wing = Wing(p.Wing)) == null) return null;
      if (p.Canopy != null && (m.Canopy = CanopyFrom(p.Canopy)) == null) return null;
      return m;
    }

    static bool Finite(double x, out double y) {
      y = x;
      return Vec3d.Finite(x);
    }

    static bool V3(P.Vec3d v, out Vec3d o) {
      o = default(Vec3d);
      if (v == null) return false;
      o = new Vec3d(v.X, v.Y, v.Z);
      return o.IsFinite;
    }

    static bool Curve(double[] values, out MachCurve c) {
      c = null;
      if (values == null || values.Length != MachCurve.Knots.Length) return false;
      var copy = new double[values.Length];
      for (int i = 0; i < values.Length; i++) {
        if (!Vec3d.Finite(values[i])) return false;
        copy[i] = values[i];
      }
      c = new MachCurve(copy);
      return true;
    }

    static BodyCoeffs Body(P.BodyAero b) {
      if (b == null) return null;
      var o = new BodyCoeffs();
      bool ok = V3(b.Axis, out o.Axis) && V3(b.FlatNormal, out o.FlatNormal)
        && Finite(b.Flatness, out o.Flatness) && Finite(b.ReferenceLengthM, out o.ReferenceLengthM)
        && Curve(b.SkinM2s, out o.SkinM2) && Curve(b.AxialForwardM2s, out o.AxialForwardM2)
        && Curve(b.AxialBackwardM2s, out o.AxialBackwardM2) && Curve(b.BaseM2s, out o.BaseM2)
        && V3(b.AxialPoint, out o.AxialPoint)
        && Finite(b.PotentialForwardM2, out o.PotentialForwardM2) && V3(b.PotentialForwardPoint, out o.PotentialForwardPoint)
        && Finite(b.PotentialBackwardM2, out o.PotentialBackwardM2) && V3(b.PotentialBackwardPoint, out o.PotentialBackwardPoint)
        && Finite(b.CrossflowM2, out o.CrossflowM2) && V3(b.CrossflowPoint, out o.CrossflowPoint)
        && Finite(b.CrossflowDiameterM, out o.CrossflowDiameterM)
        && Curve(b.MomentForwardM3s, out o.MomentForwardM3) && Curve(b.MomentBackwardM3s, out o.MomentBackwardM3)
        && Finite(b.RollDampingM, out o.RollDampingM);
      return ok ? o : null;
    }

    static WingCoeffs Wing(P.WingAero w) {
      var o = new WingCoeffs();
      bool ok = V3(w.Normal, out o.Normal) && V3(w.Chord, out o.Chord) && V3(w.Span, out o.Span)
        && Finite(w.AreaM2, out o.AreaM2) && Finite(w.MacM, out o.MacM) && Finite(w.AspectRatio, out o.AspectRatio)
        && Finite(w.DownwashFactor, out o.DownwashFactor) && Finite(w.Exposure, out o.Exposure)
        && Curve(w.LiftSlopePerRads, out o.LiftSlopePerRad) && Curve(w.StallAngleRads, out o.StallAngleRad)
        && Curve(w.WaveDrags, out o.WaveDrag) && Curve(w.InducedFactors, out o.InducedFactor) && Curve(w.KLes, out o.KLe)
        && V3(w.AcSubsonic, out o.AcSubsonic) && V3(w.AcSupersonic, out o.AcSupersonic);
      return ok ? o : null;
    }

    // The load limit is no reason to refuse a model: a value that is not a
    // number above 0 is no load check (AERO-17), never an exception.
    static Canopy CanopyFrom(P.Canopy c) {
      var o = new Canopy();
      if (!(Finite(c.AreaM2, out o.AreaM2) && Finite(c.DragCoefficient, out o.DragCoefficient) && V3(c.Point, out o.Point)))
        return null;
      double q = c.MaxDeployQPa;
      o.MaxDeployQPa = q > 0.0 && Vec3d.Finite(q) ? q : 0.0;
      return o;
    }
  }
}
