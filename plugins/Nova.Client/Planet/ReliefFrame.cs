using System;
using Nova.Client.Viewer;

namespace Nova.Client.Planet {

  // How a patch's relief (nova_terrain's relief.rs) lies over ground: over the
  // patch it is of, or over a finer one within it whose own is not made yet.
  // No Unity here.
  public struct ReliefFrame {
    // nova_terrain::{TEXELS, BORDER}.
    public const int Texels = 128, Border = 4;
    // nova_terrain_ffi::relief::BYTES, of each of the two.
    public const int Bytes = 21872;

    // Of a place `p` about the centre the frame was made for, m: the picture's
    // coordinates are (U·p + Uw, V·p + Vw) / (W·p + 1).
    public Vec3 U, V, W;
    public double Uw, Vw;
    // The axes its normals lean along; what is up is Y crossed with X in
    // body-fixed axes, and X with Y in these.
    public Vec3 X, Y;

    // `centre` is about the planet's, m, in the PQS's axes, as Cube's.
    public ReliefFrame(PatchKey of, Vec3 centre) {
      Vec3 c = Cube.Centre[of.Face], x = Cube.X[of.Face], y = Cube.Y[of.Face];
      double n = 1u << (int)of.Level, d = centre.Dot(c);
      double border = Border / (double)Texels, inner = 1.0 - 2.0 * border;
      // How far along the patch a place is, 0 to 1, is
      // ((place·x / place·c + 1) n / 2 - X).
      Vec3 along(Vec3 a, double k) => (a + c * (1.0 - 2.0 * k / n)) * (inner * n / 2.0 / d) + c * (border / d);
      U = along(x, of.X);
      V = along(y, of.Y);
      Uw = U.Dot(centre);
      Vw = V.Dot(centre);
      W = c * (1.0 / d);
      Vec3 up = Cube.Direction(of);
      X = x + up * -x.Dot(up);
      X = X * (1.0 / X.Length);
      Y = up.Cross(X);
    }
  }
}
