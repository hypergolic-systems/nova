using UnityEngine;

namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Eve() => new PlanetLook {
      Planet = "Eve",
      Layers = new[] { GroundLayer.RedDust, GroundLayer.Mare, GroundLayer.Sand, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.Snow, GroundLayer.Beach, GroundLayer.Volcanic },
      // Flow over flow of lava.
      Beds = 0.7f,
      Patches = 0.6f,
      NearAir = 0.6f,
      SkyWave = new Color(0.450f, 0.515f, 0.347f),
      SkyTop = 1.025f,
      Sea = new SeaLook {
        Deep = new Color(0.461f, 0.407f, 0.500f),
        Shallows = new Color(0.519f, 0.459f, 0.551f),
        Clear = new Color(0.40f, 0.30f, 0.52f),
        Sand = new Color(0.407f, 0.321f, 0.439f),
        // Violet, and white at the horizon.
        Sky = new Color(1.15f, 0.82f, 1.12f),
      },
    };
  }
}
