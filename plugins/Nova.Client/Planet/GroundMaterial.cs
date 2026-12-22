using UnityEngine;

namespace Nova.Client.Planet {

  // What the ground is drawn with. For now a shader stock has, which mixes
  // nothing but the vertices' colours.
  static class GroundMaterial {
    // In order of preference.
    static readonly string[] Shaders = { "KSP/Diffuse", "Legacy Shaders/VertexLit" };

    public static Material Make() {
      foreach (string name in Shaders) {
        Shader s = Shader.Find(name);
        if (s == null) continue;
        Log.Info("terrain: drawn with " + name);
        return new Material(s) { name = "Nova ground" };
      }
      Log.Error("terrain: none of the shaders it can be drawn with is loaded");
      return new Material(Shader.Find("Standard"));
    }
  }
}
