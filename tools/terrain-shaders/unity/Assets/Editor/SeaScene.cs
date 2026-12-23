using System;
using System.Collections.Generic;
using Nova.Client.Planet;
using UnityEngine;
using UnityEngine.Rendering;

// The sea in a test scene, set up as the client's Sea.cs sets it up, from
// the bundle. Dispose of it after the scene.
public class SeaScene : IDisposable {
  static AssetBundle bundle;
  public readonly Material ocean, waves;
  public readonly RenderTexture[] tiles = new RenderTexture[SeaWaves.Tiles.Length];
  public readonly RenderTexture lace;
  readonly Scene scene;

  public SeaScene(Scene scene) {
    this.scene = scene;
    if (bundle == null) bundle = AssetBundle.LoadFromFile("Bundles/sea-linux/nova-sea");
    ocean = new Material(bundle.LoadAsset<Shader>("Sea"));
    waves = new Material(bundle.LoadAsset<Shader>("SeaWaves"));
    if (!ocean.shader.isSupported || !waves.shader.isSupported) throw new Exception("the sea is not supported on " + SystemInfo.graphicsDeviceVersion);
    for (int i = 0; i < tiles.Length; i++) tiles[i] = Texture(SeaWaves.Tiles[i].Pixels, RenderTextureFormat.ARGBHalf);
    lace = Texture(512, RenderTextureFormat.ARGB32);
    Graphics.Blit(null, lace, waves, 1);
    Wear(ocean);
    foreach (var name in new[] { "_HazeDensity", "_HazeScaleHeight", "_PlanetRadius" }) ocean.SetFloat(name, scene.ground.GetFloat(name));
    ocean.SetColor("_HazeColour", scene.ground.GetColor("_HazeColour"));
    At(0);
  }

  static RenderTexture Texture(int side, RenderTextureFormat format) {
    return new RenderTexture(side, side, 0, format, RenderTextureReadWrite.Linear) { useMipMap = true, autoGenerateMips = true, wrapMode = TextureWrapMode.Repeat, filterMode = FilterMode.Trilinear, anisoLevel = 4 };
  }

  void Wear(Material m) {
    m.SetTexture("_Swell", tiles[0]); m.SetTexture("_Chop", tiles[1]); m.SetTexture("_Ripple", tiles[2]); m.SetTexture("_Lace", lace);
    var lay = new Vector4[3]; var rough = new Vector4(0, 0, 0, SeaWaves.FinerThanAll);
    for (int i = 0; i < 3; i++) {
      var t = SeaWaves.Tiles[i];
      lay[i] = new Vector4(t.AX, t.AY, t.BX, t.BY);
      rough[i] = (float)SeaWaves.MeanSquareSlope(t);
    }
    m.SetVectorArray("_Lay", lay);
    m.SetVector("_Rough", rough);
  }

  // The sea as it is at an instant.
  public void At(double seconds) {
    for (int i = 0; i < tiles.Length; i++) {
      var t = SeaWaves.Tiles[i];
      var state = new Vector4[SeaWaves.MostWaves];
      for (int k = 0; k < t.Waves.Length; k++) state[k] = new Vector4(t.Waves[k].X, t.Waves[k].Y, (float)t.Waves[k].Height, (float)SeaWaves.PhaseAt(t.Waves[k], seconds));
      waves.SetVectorArray("_Wave", state);
      waves.SetFloat("_Count", t.Waves.Length);
      waves.SetFloat("_Size", (float)t.SizeM);
      waves.SetFloat("_Choppy", (float)t.Chop);
      Graphics.Blit(null, tiles[i], waves, 0);
    }
    double surf = seconds / 7;
    ocean.SetFloat("_Surf", (float)(surf - Math.Floor(surf)));
  }

  // The sea over a patch of ground.
  public Renderer Over(Mesh mesh, Vector3 at, Vector3 offset, Vector4 up, float above, float morph, bool skirts = false) {
    var g = scene.Child("sea");
    g.transform.localPosition = at;
    g.AddComponent<MeshFilter>().sharedMesh = mesh;
    var r = g.AddComponent<MeshRenderer>();
    r.sharedMaterial = ocean;
    r.shadowCastingMode = ShadowCastingMode.Off;
    var p = new MaterialPropertyBlock();
    p.SetVector("_TexOffset", offset);
    p.SetVector("_Up", up);
    p.SetFloat("_Above", above);
    p.SetFloat("_Morph", morph);
    p.SetFloat("_Skirts", skirts ? 1 : 0);
    r.SetPropertyBlock(p);
    return r;
  }

  // Texture samples a pixel of sea: the mean, and the most.
  public float[] Samples(int w, int h) {
    var n = new List<float>();
    foreach (var c in Shown(w, h)) if (c.b < 0.5f) n.Add(c.r * 32);
    if (n.Count == 0) return new float[2];
    float sum = 0, most = 0;
    foreach (var c in n) { sum += c; most = Mathf.Max(most, c); }
    return new[] { sum / n.Count, most };
  }
  // What CountSea.shader draws, over blue: the samples, or with `what` 1 the
  // waves' shares on the planes, 2 and 3 those of the first and second lays,
  // 4 the foam's.
  public Color[] Shown(int w, int h, int what = 0) {
    var real = ocean.shader;
    var behind = scene.camera.backgroundColor;
    int queue = ocean.renderQueue;
    ocean.shader = UnityEditor.AssetDatabase.LoadAssetAtPath<Shader>("Assets/Editor/CountSea.shader");
    Wear(ocean);
    ocean.SetFloat("_Show", what);
    scene.camera.backgroundColor = Color.blue;
    scene.ground.SetFloat("_Opacity", 0);
    var seen = scene.Shoot(w, h).GetPixels();
    ocean.shader = real;
    Wear(ocean);
    scene.ground.SetFloat("_Opacity", 1);
    scene.camera.backgroundColor = behind;
    return seen;
  }

  public void Dispose() {
    foreach (var t in tiles) UnityEngine.Object.DestroyImmediate(t);
    UnityEngine.Object.DestroyImmediate(lace);
    UnityEngine.Object.DestroyImmediate(ocean);
    UnityEngine.Object.DestroyImmediate(waves);
  }
}
