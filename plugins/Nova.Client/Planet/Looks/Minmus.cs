namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Minmus() => new PlanetLook {
      Planet = "Minmus",
      Layers = new[] { GroundLayer.Snow, GroundLayer.Mare, GroundLayer.Snow, GroundLayer.Mare, GroundLayer.Rock, GroundLayer.Snow, GroundLayer.Regolith, GroundLayer.Snow },
    };
  }
}
