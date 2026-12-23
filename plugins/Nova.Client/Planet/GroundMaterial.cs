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
      // Where grass, wood, dry grass and sand meet, they meet in patches.
      m.SetFloat("_Patches", name == "Kerbin" ? 1f : name == "Duna" ? 0.7f : 0f);
      // Stock's lawns round the space centre, measured beside our grass in
      // KSP at noon.
      if (ground.Body.isHomeWorld) {
        Vector3 site = ground.Body.GetRelSurfaceNVector(-0.0972, -74.5577) * (ground.Info.Radius + 65.0);
        m.SetVector("_LawnAt", new Vector4(site.x, site.y, site.z, 2500f));
        m.SetVector("_Lawn", new Vector4(1.35f, 1.20f, 1.25f, 0f));
      }
      // nova_terrain's Planet::dark_rock.
      m.SetFloat("_DarkRock", name == "Kerbin" ? 1f : 0f);
      if (!Layers.TryGetValue(name, out float[] layers)) {
        Log.Error("terrain: no textures are chosen for " + name + "'s materials");
        layers = Layers["Mun"];
      }
      m.SetFloatArray("_LayerOf", layers);
      m.SetFloat("_PlanetRadius", (float)info.Radius);
      // Stock's own sky says what the air is; a body without one has none.
      AtmosphereFromGround sky = ground.Body.scaledBody != null ? ground.Body.scaledBody.GetComponentInChildren<AtmosphereFromGround>(true) : null;
      if (sky != null) Air.Set(m, ground.Info.Radius, sky.waveLength, sky.scaleToApply > 0f ? sky.scaleToApply : 1.025f, Air.Near(name));
      SetOpacity(m, 1f);
      return m;
    }

    // The plain ground is for a weak graphics card whose player has not asked
    // for more. KSP's setting "Terrain shaders" does not say it alone: 0 is
    // what every install has until somebody moves it. An Apple chip shares the
    // computer's memory, and what it says of its own is no measure of it.
    const int WeakMemoryMb = 2000;
    public static void SetQuality(Material m, int quality) {
      bool weak = SystemInfo.graphicsMemorySize < WeakMemoryMb && !SystemInfo.graphicsDeviceName.StartsWith("Apple");
      if (quality < 2 && weak) m.EnableKeyword("NOVA_PLAIN"); else m.DisableKeyword("NOVA_PLAIN");
    }

    public static void SetOpacity(Material m, float opacity) => m.SetFloat(OpacityId, opacity);
  }
}
