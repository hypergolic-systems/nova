namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Pol() => new PlanetLook {
      Planet = "Pol",
      // Its sulphur is dust and sand; what lies in the pans is as smooth as snow.
      Layers = new[] { GroundLayer.Sand, GroundLayer.RedDust, GroundLayer.Snow, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.RedDust, GroundLayer.Rock, GroundLayer.Mare },
    };
  }
}
