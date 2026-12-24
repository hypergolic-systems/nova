namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Moho() => new PlanetLook {
      Planet = "Moho",
      Layers = new[] { GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Regolith, GroundLayer.Mare, GroundLayer.Rock, GroundLayer.RedDust, GroundLayer.Regolith, GroundLayer.Regolith },
    };
  }
}
