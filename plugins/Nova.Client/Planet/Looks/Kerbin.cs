using UnityEngine;

namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Kerbin() => new PlanetLook {
      Planet = "Kerbin",
      Layers = new[] { GroundLayer.Grass, GroundLayer.Forest, GroundLayer.Steppe, GroundLayer.Sand, GroundLayer.Rock, GroundLayer.Snow, GroundLayer.Beach, GroundLayer.Volcanic },
      // Grass, wood, dry grass and sand.
      Patches = 1f,
      DarkRock = true,
      SkyTop = 1.025f,
      Sea = new SeaLook {
        Deep = new Color(0.046f, 0.117f, 0.214f),
        Shallows = new Color(0.100f, 0.243f, 0.349f),
        Clear = new Color(0.16f, 0.50f, 0.52f),
      },
    };
  }
}
