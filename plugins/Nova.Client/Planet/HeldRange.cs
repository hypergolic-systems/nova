namespace Nova.Client.Planet {

  // How far from KSP's world origin, which is at the vessel, a picture can be
  // taken (HeldCamera). Plain .NET: Nova.ViewerCases checks it.
  //
  // KSP draws a flight with two cameras: one to 300 or 400 m, one from 3 m
  // before that on. A place is single precision about the origin, and with a
  // near plane of 0.21 m an error of a hundredth of a metre moves the first
  // camera's end by ten: farther off there are places neither draws, seen as
  // black specks or as ground without its sea.
  //
  // A player's camera is mostly well within this. Stock zooms out to 150 km
  // from the vessel, but the camera rises as it goes, so nearly all ground is
  // then beyond both cameras' meeting: only a mountainside far higher than
  // the vessel, 10 km or more from it and close to the camera, could show
  // such holes.
  public static class HeldRange {
    public const double MostM = 10000.0;

    // Whether such holes can be in a picture `away` from the origin and
    // `above` the ground, m: where all ground is beyond both there are none.
    public static bool TooFar(double away, double above) => away > MostM + 2.0 * System.Math.Max(above, 0.0);
  }
}
