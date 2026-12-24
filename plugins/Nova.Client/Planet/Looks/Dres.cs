namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Dres() => new PlanetLook {
      Planet = "Dres",
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Snow, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.Rock, GroundLayer.Regolith, GroundLayer.Regolith },
      // Ice and clay, laid down in turns.
      Beds = 0.5f,
    };
  }
}
