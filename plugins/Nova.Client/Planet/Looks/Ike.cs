namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Ike() => new PlanetLook {
      Planet = "Ike",
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.RedDust, GroundLayer.Mare, GroundLayer.Rock, GroundLayer.Volcanic, GroundLayer.Regolith, GroundLayer.Regolith },
    };
  }
}
