namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Eeloo() => new PlanetLook {
      Planet = "Eeloo",
      Layers = new[] { GroundLayer.Snow, GroundLayer.Regolith, GroundLayer.Snow, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.Regolith, GroundLayer.Snow, GroundLayer.Snow },
    };
  }
}
