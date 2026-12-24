using UnityEngine;

namespace Nova.Client.Planet {

  // What a planet is drawn with that is no part of its ground (its palette is
  // the recipe's, server/nova-terrain/src/planets): one to a planet, in a file
  // of its own beside this. No type of KSP's here: the shaders' pictures and
  // tests are drawn with it too (tools/terrain-shaders).
  public sealed class PlanetLook {
    // KSP's bodyName, which is the recipe's too.
    public string Planet;
    // The texture of each of the recipe's eight materials. The palette gives
    // its colour: a texture has only what is lighter and darker, and its hue
    // about a mean of grey.
    public GroundLayer[] Layers;
    // How strongly steep rock shows lighter and darker beds, 0 to 1: where
    // water or wind laid the rock down.
    public float Beds;
    // How much of the ground lies in patches where materials 0 to 3 meet, 0 to
    // 1: for what grows, or for sand and dust.
    public float Patches;
    // The recipe's `dark_rock`.
    public bool DarkRock;
    // How much of the air near by is drawn (Air.cginc). More is thicker haze
    // on the ground; stock's sky does not change.
    public float NearAir = 0.55f;
    // Stock's sky's own figures (AtmosphereFromGround: waveLength,
    // scaleToApply), for the pictures made without KSP. In KSP they are read
    // from the sky itself. A top of 0: no air.
    public Color SkyWave = new Color(0.65f, 0.57f, 0.475f);
    public float SkyTop;
    // Null: the recipe has no sea.
    public SeaLook Sea;

    static readonly int LayerOfId = Shader.PropertyToID("_LayerOf"), BedsId = Shader.PropertyToID("_Beds"), PatchesId = Shader.PropertyToID("_Patches"), DarkRockId = Shader.PropertyToID("_DarkRock");

    // On the ground's material (Terrain.shader).
    public void Wear(Material ground) {
      ground.SetFloatArray(LayerOfId, Numbers());
      ground.SetFloat(BedsId, Beds);
      ground.SetFloat(PatchesId, Patches);
      ground.SetFloat(DarkRockId, DarkRock ? 1f : 0f);
    }
    public float[] Numbers() => System.Array.ConvertAll(Layers, l => (float)(int)l);
  }

  // A sea's colours, as seen (gamma), in full sun. The first two are the
  // recipe's `Sea`, which has them linear: the globe is drawn with those, and
  // if they differ the sea changes colour where the globe takes over.
  public sealed class SeaLook {
    public Color Deep, Shallows;
    // Clear water close to, over a shallow bed.
    public Color Clear;
    // The bed under it: the recipe's strand (material 6), as seen.
    public Color Sand = new Color(0.50f, 0.46f, 0.38f);
    // The sky it mirrors, against Kerbin's, which is white here.
    public Color Sky = Color.white;

    static readonly int DeepId = Shader.PropertyToID("_Deep"), ShallowId = Shader.PropertyToID("_Shallow"), ClearId = Shader.PropertyToID("_Clear"), SandId = Shader.PropertyToID("_Sand"), SkyId = Shader.PropertyToID("_Sky");

    // On the sea's material (Sea.shader).
    public void Wear(Material sea) {
      sea.SetColor(DeepId, Deep);
      sea.SetColor(ShallowId, Shallows);
      sea.SetColor(ClearId, Clear);
      sea.SetColor(SandId, Sand);
      sea.SetColor(SkyId, Sky);
    }
  }
}
