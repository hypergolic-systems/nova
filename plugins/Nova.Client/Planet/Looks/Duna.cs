using UnityEngine;

namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Duna() => new PlanetLook {
      Planet = "Duna",
      Layers = new[] { GroundLayer.RedDust, GroundLayer.Mare, GroundLayer.Sand, GroundLayer.RedDust, GroundLayer.Rock, GroundLayer.Snow, GroundLayer.Rock, GroundLayer.Volcanic },
      Beds = 0.6f,
      // Dust and sand.
      Patches = 0.7f,
      // Stock's air is thickest 3 km up there.
      NearAir = 0.45f,
      SkyWave = new Color(0.5095f, 0.5884f, 0.6431f),
      SkyTop = 1.035f,
    };
  }
}
