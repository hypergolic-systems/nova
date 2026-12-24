namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Tylo() => new PlanetLook {
      Planet = "Tylo",
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Regolith, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Regolith },
    };
  }
}
