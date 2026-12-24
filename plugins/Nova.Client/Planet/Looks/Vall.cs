namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Vall() => new PlanetLook {
      Planet = "Vall",
      Layers = new[] { GroundLayer.Snow, GroundLayer.Mare, GroundLayer.Snow, GroundLayer.Snow, GroundLayer.Rock, GroundLayer.Regolith, GroundLayer.Snow, GroundLayer.Regolith },
    };
  }
}
