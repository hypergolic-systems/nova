using UnityEngine;

namespace Nova.Client.Planet {

  // How a gas giant is painted: the shader's figures by name
  // (tools/gas-giant, GasGiant.cginc). Colours are linear, heights in the
  // planet's radii. No type of KSP's here: the shader's pictures use it too.
  public sealed class GasGiantLook {
    // The deck's top, the haze's scale height, the mist's over the deck, the
    // thin cloud's height over it.
    public Vector4 Heights = new Vector4(0.00833f, 0.0042f, 0.0006f, 0.0020f);
    public Color Dark = new Color(0.039f, 0.098f, 0.022f, 1f);
    public Color Middle = new Color(0.106f, 0.218f, 0.042f, 1f);
    public Color Light = new Color(0.226f, 0.374f, 0.094f, 1f);
    // What a cloud of the greatest warmth is multiplied by, less one, twice over.
    public Vector4 Warm = new Vector4(0.90f, -0.08f, -0.45f, 0f);
    // What the haze takes straight down, by colour; the mist's.
    public Vector4 Haze = new Vector4(0.045f, 0.060f, 0.085f, 0.30f);
    public Color Glow = new Color(0.215f, 0.370f, 0.105f, 1f);

    public void Wear(Material m) {
      m.SetVector("_Heights", Heights);
      // As vectors: Unity takes nothing for a colour to be turned into
      // another space.
      m.SetVector("_Dark", Dark);
      m.SetVector("_Middle", Middle);
      m.SetVector("_Light", Light);
      m.SetVector("_Warm", Warm);
      m.SetVector("_Haze", Haze);
      m.SetVector("_Glow", Glow);
    }
  }
}
