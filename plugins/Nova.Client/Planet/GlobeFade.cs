using System;

namespace Nova.Client.Planet {

  // How a planet's ground goes over into the globe behind it, by the eye's
  // altitude. No type of KSP's or Unity's here.
  //
  // Between two altitudes the ground is blended over the globe (PlanetView).
  // The two are not alike by themselves: the ground is seen through the
  // planet's air, and stock's globe has only a rim of it; and the globe's mesh
  // is some hundred times coarser, so that here and there it stands out over
  // the ground's edge.
  static class GlobeFade {
    // How much of the planet the globe is drawn smaller by behind the ground,
    // and down to how much of the ground. No more than it takes: what is on
    // both is seen double by as much. Half as much where there is air, whose
    // haze is on both and hides what little still stands out.
    public const double Lowered = 0.001, LoweredInAir = 0.0005, LoweredTo = 0.3;
    // The globe's air is gone this much of the radius over where the ground is.
    const double Thins = 0.5;

    // How much of the ground covers the globe: all up to `from`, none from `to`.
    public static double Ground(double altitude, double from, double to) =>
      Math.Max(0.0, Math.Min(1.0, (to - altitude) / Math.Max(1.0, to - from)));

    // How much of the ground's air the globe wears: all of it while there is
    // ground over it, or the haze would go with the ground; then less and
    // less, until it is the globe of the map.
    public static double Air(double altitude, double to, double radius) =>
      Math.Max(0.0, Math.Min(1.0, 1.0 - (altitude - to) / (Thins * radius)));

    // How large the globe is drawn, `ground` of it covered. Its own size again
    // by the time the ground is gone: what stands out over ground hardly seen
    // is not seen either.
    public static double Size(double ground, bool air) => 1.0 - (air ? LoweredInAir : Lowered) * Math.Min(1.0, Math.Max(0.0, ground) / LoweredTo);
  }
}
