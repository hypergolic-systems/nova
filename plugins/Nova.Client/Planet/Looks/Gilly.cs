namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Gilly() => new PlanetLook {
      Planet = "Gilly",
      // The dust of its ponds is the finest there is.
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Regolith, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.RedDust, GroundLayer.Rock, GroundLayer.Mare },
    };
  }
}
