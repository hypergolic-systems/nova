using System;
using UnityEngine;

namespace Nova.Client.Planet {

  // The air Nova's ground, sea and lava are seen through, as their shaders
  // want it (tools/terrain-shaders, Air.cginc): stock's sky's own figures, so
  // that far ground ends in the sky's colour. No type of KSP's here: the
  // shaders' pictures and tests are made with it too.
  public static class Air {
    // Stock's: AtmosphereFromGround.Start.
    const float Molecules = 0.00125f, Dust = 0.00015f, Sun = 30f;
    // Its inner radius over its outer.
    const double Inner = 0.975;
    static readonly int ShapeId = Shader.PropertyToID("_AirShape"), ScatterId = Shader.PropertyToID("_AirScatter"), LossId = Shader.PropertyToID("_AirLoss");

    // How much for a planet. Stock's air is thickest 3 km up on Duna.
    public static float Near(string planet) { return planet == "Duna" ? 0.45f : 0.55f; }

    // `wave`: the sky's wavelengths, red, green and blue, in micrometres
    // (AtmosphereFromGround.waveLength); `top`: the top of the air over the
    // planet's radius (its scaleToApply); `near`: how much of the air near by
    // is drawn (Air.cginc).
    public static void Set(Material m, double radius, Color wave, float top, float near) {
      double outer = radius * top, inner = outer * Inner;
      m.SetVector(ShapeId, new Vector4((float)(4.0 / (outer - inner)), (float)inner, (float)outer, (float)(1.0 / (outer - inner))));
      Vector4 scatter = new Vector4(0f, 0f, 0f, Dust * Sun), loss = new Vector4(0f, 0f, 0f, near);
      for (int i = 0; i < 3; i++) {
        float bent = 1f / Mathf.Pow(wave[i], 4f);
        scatter[i] = bent * Molecules * Sun;
        loss[i] = (float)((bent * Molecules + Dust) * 4.0 * Math.PI / Math.Log(2.0));
      }
      m.SetVector(ScatterId, scatter);
      m.SetVector(LossId, loss);
    }

    public static void Copy(Material from, Material to) {
      foreach (int id in new[] { ShapeId, ScatterId, LossId }) to.SetVector(id, from.GetVector(id));
    }
  }
}
