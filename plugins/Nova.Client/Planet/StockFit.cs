using System;

namespace Nova.Client.Planet {

  // Two measures of stock's that Nova's planets are fitted to: how large a
  // globe in scaled space is, and how high a model of stock's stands. No type
  // of KSP's or Unity's here.
  static class StockFit {
    // The radius of the globes the library makes (MESH_RADIUS,
    // nova-terrain-ffi's globe.rs).
    public const double GlobeRadius = 1000.0;
    // A model whose ground differs by less than this, m, is left: the ground
    // was made to its height (Bop's, under the Kraken), or is stock's (the
    // space centre's).
    public const double LeastM = 10.0;

    // What the library's globe is multiplied by to be as large as the body, on
    // an object of stock's with this scale. Stock's own globes have a radius of
    // 1000 for some bodies and about 100 for others (Vall, Bop, Gilly, Pol),
    // and their objects' scale makes up for it. `perMetre` is scaled space's
    // units in a metre.
    public static double GlobeSize(double bodyRadius, double perMetre, double objectScale) => bodyRadius * perMetre / (GlobeRadius * objectScale);

    // How far up a model at a height of its own is moved, m, to stand over
    // Nova's ground as it stood over stock's. 0 too where either height is not
    // a number.
    public static double ModelShift(double stockGround, double novaGround) {
      double shift = novaGround - stockGround;
      return Math.Abs(shift) >= LeastM ? shift : 0.0;
    }
  }
}
