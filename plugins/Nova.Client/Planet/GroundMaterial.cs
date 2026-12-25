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
      string shadow = CraftShadow.Problem(bundle);
      bundle.Unload(false);
      if (shader == null || depth == null || albedo == null || normal == null || noise == null || shadow != null) return "Nova's terrain shader (" + File + ") is not whole.";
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
      PlanetLook look = Looks.Of(name);
      if (look == null) {
        Log.Error("terrain: nothing says how " + name + " looks (Looks.cs)");
        look = Looks.Of("Mun");
      }
      look.Wear(m);
      if (System.Array.Exists(look.Layers, l => (int)l >= albedo.depth)) Log.Error("terrain: " + File + " has " + albedo.depth + " textures, fewer than " + name + " asks for: it is older than Nova.Client.dll beside it");
      // Stock's lawns round the space centre, measured beside our grass in
      // KSP at noon.
      if (ground.Body.isHomeWorld) {
        Vector3 site = ground.Body.GetRelSurfaceNVector(-0.0972, -74.5577) * (ground.Info.Radius + 65.0);
        m.SetVector("_LawnAt", new Vector4(site.x, site.y, site.z, 2500f));
        m.SetVector("_Lawn", new Vector4(1.35f, 1.20f, 1.25f, 0f));
      }
      m.SetFloat("_PlanetRadius", (float)info.Radius);
      SetAir(m, ground);
      SetOpacity(m, 1f);
      return m;
    }

    // The air a body is seen through; whether it has any. Stock's own sky says
    // what it is.
    public static bool SetAir(Material m, NovaTerrain.Ground ground) {
      AtmosphereFromGround sky = SkyOf(ground);
      if (sky == null) return false;
      Air.Set(m, ground.Info.Radius, sky.waveLength, sky.scaleToApply > 0f ? sky.scaleToApply : 1.025f, (Looks.Of(ground.Body.bodyName) ?? Looks.Of("Mun")).NearAir);
      return true;
    }

    public static bool HasAir(NovaTerrain.Ground ground) => SkyOf(ground) != null;
    static AtmosphereFromGround SkyOf(NovaTerrain.Ground ground) =>
      ground.Body.scaledBody != null ? ground.Body.scaledBody.GetComponentInChildren<AtmosphereFromGround>(true) : null;

    // The plain ground is for a weak graphics card whose player has not asked
    // for more. KSP's setting "Terrain shaders" does not say it alone: 0 is
    // what every install has until somebody moves it. An Apple chip shares the
    // computer's memory, and what it says of its own is no measure of it.
    const int WeakMemoryMb = 2000;
    public static void SetQuality(Material m, int quality) {
      bool weak = SystemInfo.graphicsMemorySize < WeakMemoryMb && !SystemInfo.graphicsDeviceName.StartsWith("Apple");
      if (quality < 2 && weak) m.EnableKeyword("NOVA_PLAIN"); else m.DisableKeyword("NOVA_PLAIN");
    }

    // Whether Unity finds the ground when it draws what casts and takes its
    // shadows (Terrain.shader's two SubShaders; -1 is no limit, as it is loaded). No property of a material is
    // lost by it.
    public static void Cast(bool casts) { if (shader != null) shader.maximumLOD = casts ? -1 : 300; }

    public static int Lod => shader != null ? shader.maximumLOD : 0;

    public static void SetOpacity(Material m, float opacity) => m.SetFloat(OpacityId, opacity);
  }
}
