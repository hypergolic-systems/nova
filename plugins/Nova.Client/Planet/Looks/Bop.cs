namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Bop() => new PlanetLook {
      Planet = "Bop",
      // What fell to the bottom of its faces is stones and dust.
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Regolith, GroundLayer.RedDust, GroundLayer.Rock, GroundLayer.Mare, GroundLayer.Rock, GroundLayer.Mare },
    };
  }
}
