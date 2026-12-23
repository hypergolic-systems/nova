namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Mun() => new PlanetLook {
      Planet = "Mun",
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Rock, GroundLayer.Regolith, GroundLayer.Regolith, GroundLayer.Regolith },
    };
  }
}
