using System.Collections.Generic;
using System.IO;
using System.Reflection;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // What the ground is drawn with: the shader Nova/Terrain and its textures,
  // from the bundle built by tools/terrain-shaders/build.sh for this platform.
  // The shader's whole interface is the comment at the top of Terrain.shader.
  static class GroundMaterial {
    // Beside Nova.Client.dll.
    const string File = "nova-terrain";

    static Shader shader, depth;
    static Texture2DArray albedo, normal;
    static Texture3D noise;

    // What the recipe's eight materials (nova-terrain's recipe.rs) look like:
    // layers of the bundle's textures.
    static readonly Dictionary<string, float[]> Layers = new Dictionary<string, float[]> {
      ["Kerbin"] = new float[] { 0, 1, 2, 3, 4, 5, 6, 7 },
      ["Mun"] = new float[] { 8, 9, 8, 9, 4, 8, 8, 8 },
      ["Duna"] = new float[] { 10, 9, 3, 10, 4, 5, 4, 7 },
    };

    struct Air { public float Density, ScaleHeight; public Color Colour; }
    // The haze between the eye and the ground: how much of the light is lost
    // in a metre at altitude 0, the height it thins over, its colour in full
    // sun.
    static readonly Dictionary<string, Air> Airs = new Dictionary<string, Air> {
      ["Kerbin"] = new Air { Density = 1f / 90000f, ScaleHeight = 5600f, Colour = new Color(0.55f, 0.68f, 0.86f) },
      ["Duna"] = new Air { Density = 1f / 120000f, ScaleHeight = 5700f, Colour = new Color(0.72f, 0.50f, 0.36f) },
    };

    static readonly int OpacityId = Shader.PropertyToID("_Opacity");

    // Loads it; why the ground cannot be drawn, or null. A KSP with no
    // graphics (the harness's) draws nothing and needs none of it.
    public static string Problem() {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return null;
      string path = Path.Combine(Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location), File);
      if (!System.IO.File.Exists(path)) return "Nova's terrain shader (" + File + ", beside Nova.Client.dll in GameData/Nova) is missing.";
      AssetBundle bundle = AssetBundle.LoadFromFile(path);
      if (bundle == null) return "Nova's terrain shader (" + File + ") cannot be loaded: it is damaged, or not for this version of Unity.";
      shader = bundle.LoadAsset<Shader>("Terrain");
      depth = bundle.LoadAsset<Shader>("TerrainDepth");
      albedo = bundle.LoadAsset<Texture2DArray>("Albedo");
      normal = bundle.LoadAsset<Texture2DArray>("Normal");
      noise = bundle.LoadAsset<Texture3D>("Noise");
      bundle.Unload(false);
      if (shader == null || depth == null || albedo == null || normal == null || noise == null) return "Nova's terrain shader (" + File + ") is not whole.";
      if (!shader.isSupported) return "Nova's terrain shader (" + File + ") cannot be used here: it is for another platform, or the graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ") cannot run it.";
      foreach (Texture2DArray t in new[] { albedo, normal })
        if (!SystemInfo.SupportsTextureFormat(t.format)) return "Nova's terrain textures (" + File + ") are of a kind the graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ") cannot draw: " + t.format + ".";
      return null;
    }

    // What a patch is drawn with: the ground, and before it its depth
    // (TerrainDepth.shader).
    public static Material[] Drawing(Material ground) =>
      depth == null ? new[] { ground } : new[] { ground, new Material(depth) { name = ground.name + ", its depth" } };

    public static unsafe Material Make(NovaTerrain.Ground ground) {
      if (shader == null) return new Material(Shader.Find("Legacy Shaders/VertexLit")) { name = "Nova ground, not drawn" };
      string name = ground.Body.bodyName;
      var m = new Material(shader) { name = "Nova ground of " + name };
      m.SetTexture("_Albedo", albedo);
      m.SetTexture("_Normal", normal);
      m.SetTexture("_Noise", noise);
      var palette = new Vector4[8];
      Native.Info info = ground.Info;
      for (int i = 0; i < 8; i++) palette[i] = new Vector4(info.Palette[3 * i], info.Palette[3 * i + 1], info.Palette[3 * i + 2], 1f);
      // Not kept by Unity when a material's shader changes: set these again.
      m.SetVectorArray("_Palette", palette);
      m.SetVector("_RockSlope", new Vector4(info.RockSlope[0], info.RockSlope[1], 0f, 0f));
      m.SetVector("_RockShade", new Vector4(info.RockShade[0], info.RockShade[1], info.RockShade[2], 0f));
      // Where water or wind laid the rock down.
      m.SetFloat("_Beds", name == "Duna" ? 0.6f : 0f);
      // nova_terrain's Planet::dark_rock.
      m.SetFloat("_DarkRock", name == "Kerbin" ? 1f : 0f);
      if (!Layers.TryGetValue(name, out float[] layers)) {
        Log.Error("terrain: no textures are chosen for " + name + "'s materials");
        layers = Layers["Mun"];
      }
      m.SetFloatArray("_LayerOf", layers);
      m.SetFloat("_PlanetRadius", (float)info.Radius);
      if (Airs.TryGetValue(name, out Air air)) {
        m.SetFloat("_HazeDensity", air.Density);
        m.SetFloat("_HazeScaleHeight", air.ScaleHeight);
        m.SetColor("_HazeColour", air.Colour);
      }
      SetOpacity(m, 1f);
      return m;
    }

    // The plain ground is for a weak graphics card whose player has not asked
    // for more. KSP's setting "Terrain shaders" does not say it alone: 0 is
    // what every install has until somebody moves it.
    const int WeakMemoryMb = 2000;
    public static void SetQuality(Material m, int quality) {
      if (quality < 2 && SystemInfo.graphicsMemorySize < WeakMemoryMb) m.EnableKeyword("NOVA_PLAIN"); else m.DisableKeyword("NOVA_PLAIN");
    }

    public static void SetOpacity(Material m, float opacity) => m.SetFloat(OpacityId, opacity);
  }
}
