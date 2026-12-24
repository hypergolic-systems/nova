using System.IO;
using System.Reflection;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // What stands in for a planet's globe near the planet, where the ground goes
  // over into it (GlobeFade.cs): the same mesh and the same look, a little
  // smaller, and over it the air the ground is seen through (GlobeAir.shader)
  // in place of the rim that stands for it from afar.
  // It is a child of the globe, since the globe's own transform is its sky's
  // too.
  sealed class GlobeAir {
    // Beside Nova.Client.dll, from tools/terrain-shaders/build.sh.
    const string File = "nova-air";
    static Shader shader;
    static readonly int SunId = Shader.PropertyToID("_AirSun"), MuchId = Shader.PropertyToID("_AirMuch"), RimId = Shader.PropertyToID("_rimBlend");

    // Loads its shader; why it cannot be drawn, or null.
    public static string Problem() {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return null;
      string path = Path.Combine(Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location), File);
      if (!System.IO.File.Exists(path)) return "Nova's air before a planet (" + File + ", beside Nova.Client.dll in GameData/Nova) is missing.";
      AssetBundle bundle = AssetBundle.LoadFromFile(path);
      if (bundle == null) return "Nova's air before a planet (" + File + ") cannot be loaded: it is damaged, or not for this version of Unity.";
      shader = bundle.LoadAsset<Shader>("GlobeAir");
      bundle.Unload(false);
      if (shader == null) return "Nova's air before a planet (" + File + ") is not whole.";
      return shader.isSupported ? null : "Nova's air before a planet (" + File + ") cannot be used here: it is for another platform, or the graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ") cannot run it.";
    }

    readonly Renderer globe;
    readonly MeshFilter shape, filter;
    readonly MeshRenderer renderer;
    // Null for a body without air, and where nothing is drawn (no graphics).
    readonly Material air;
    readonly Material look;
    public readonly bool HasAir;
    // TEST HOOKS ONLY (op=globe_air): the air left out, stock's rim in its place.
    internal static bool Without;
    readonly Material[] bare, aired;

    public GlobeAir(NovaTerrain.Ground ground, Renderer globe, MeshFilter shape) {
      this.globe = globe; this.shape = shape;
      var o = new GameObject("Nova globe of " + ground.Body.bodyName + ", near") { layer = globe.gameObject.layer };
      o.transform.SetParent(globe.transform, false);
      filter = o.AddComponent<MeshFilter>();
      renderer = o.AddComponent<MeshRenderer>();
      renderer.shadowCastingMode = ShadowCastingMode.Off;
      renderer.receiveShadows = false;
      renderer.enabled = false;
      look = new Material(globe.material) { name = "Nova globe of " + ground.Body.bodyName + ", near" };
      bare = new[] { look };
      HasAir = GroundMaterial.HasAir(ground);
      if (shader == null || !HasAir) return;
      air = new Material(shader) { name = "Nova air of " + ground.Body.bodyName };
      GroundMaterial.SetAir(air, ground);
      air.SetFloat("_AirScale", ScaledSpace.ScaleFactor);
      // Straight after the globe, before anything drawn over it.
      air.renderQueue = globe.material.renderQueue + 1;
      aired = new[] { look, air };
    }

    // TEST HOOKS ONLY: whether it is drawn, and how large; the globe's is 1.
    public double Drawn => renderer.enabled ? renderer.transform.localScale.x : 0.0;

    // In the globe's place, or not. `size`: the globe's is 1; `much`: how much
    // of the air, 0 to 1.
    public void Show(bool on, double size = 1.0, double much = 0.0) {
      if (renderer.enabled != on) renderer.enabled = on;
      if (!on) return;
      globe.enabled = false;
      if (filter.sharedMesh != shape.sharedMesh) filter.sharedMesh = shape.sharedMesh;
      renderer.transform.localScale = Vector3.one * (float)size;
      bool airy = air != null && much > 0.0 && !Without;
      // Whatever has been changed of the globe's: its maps, the overlay of
      // resources.
      look.CopyPropertiesFromMaterial(globe.sharedMaterial);
      if (airy && look.HasProperty(RimId)) look.SetFloat(RimId, look.GetFloat(RimId) * (1f - (float)much));
      renderer.sharedMaterials = airy ? aired : bare;
      if (!airy) return;
      Vector3 sun = (Planetarium.fetch.Sun.position - (Vector3d)ScaledSpace.ScaledToLocalSpace(globe.transform.position)).normalized;
      air.SetVector(SunId, sun);
      air.SetFloat(MuchId, (float)much);
    }
  }
}
