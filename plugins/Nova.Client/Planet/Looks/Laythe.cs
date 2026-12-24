using UnityEngine;

namespace Nova.Client.Planet {
  public static partial class Looks {
    static PlanetLook Laythe() => new PlanetLook {
      Planet = "Laythe",
      Layers = new[] { GroundLayer.Sand, GroundLayer.Volcanic, GroundLayer.RedDust, GroundLayer.Regolith, GroundLayer.Rock, GroundLayer.Snow, GroundLayer.Beach, GroundLayer.Volcanic },
      // Flow over flow of lava.
      Beds = 0.6f,
      Patches = 0.6f,
      SkyWave = new Color(0.843f, 0.668f, 0.498f),
      SkyTop = 1.025f,
      Sea = new SeaLook {
        Deep = new Color(0.056f, 0.160f, 0.262f),
        Shallows = new Color(0.147f, 0.341f, 0.403f),
        Clear = new Color(0.17f, 0.50f, 0.53f),
        Sand = new Color(0.644f, 0.585f, 0.479f),
        Sky = new Color(0.62f, 0.80f, 1.05f),
      },
    };
  }
}
