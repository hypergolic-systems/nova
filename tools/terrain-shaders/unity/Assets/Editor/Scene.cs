using System;
using System.IO;
using Nova.Client.Planet;
using Nova.Client.Viewer;
using UnityEngine;
using UnityEngine.Rendering;

// A scene made in code, with what it is drawn with taken from this system's
// bundle, as KSP takes it.
public class Scene : IDisposable {
  static AssetBundle bundle;
  public static readonly float[] Kerbin = Looks.Of("Kerbin").Numbers();

  public readonly GameObject root = new GameObject("scene");
  public readonly Material ground, depth;
  public readonly Shader craftShadow, screenShadow;
  public readonly Camera camera;
  public readonly Light sun;

  // As the client draws the planet.
  public Scene(PlanetLook look, Vector4[] palette) : this(look.Numbers(), palette) { look.Wear(ground); }
  public Scene(float[] layers, Vector4[] palette) {
    if (bundle == null) bundle = AssetBundle.LoadFromFile("Bundles/linux/nova-terrain");
    var shader = bundle.LoadAsset<Shader>("Terrain");
    if (!shader.isSupported) throw new Exception("the shader is not supported on " + SystemInfo.graphicsDeviceVersion);
    ground = new Material(shader);
    depth = new Material(bundle.LoadAsset<Shader>("TerrainDepth"));
    craftShadow = bundle.LoadAsset<Shader>("CraftShadow");
    screenShadow = bundle.LoadAsset<Shader>("ScreenShadow");
    ground.SetTexture("_Albedo", bundle.LoadAsset<Texture2DArray>("Albedo"));
    ground.SetTexture("_Normal", bundle.LoadAsset<Texture2DArray>("Normal"));
    ground.SetTexture("_Noise", bundle.LoadAsset<Texture3D>("Noise"));
    ground.SetFloatArray("_LayerOf", layers);
    ground.SetVectorArray("_Palette", palette);
    camera = Child("camera").AddComponent<Camera>();
    camera.enabled = false;
    camera.renderingPath = RenderingPath.Forward;
    camera.clearFlags = CameraClearFlags.SolidColor;
    camera.backgroundColor = Color.black;
    camera.allowHDR = false;
    sun = Child("sun").AddComponent<Light>();
    sun.type = LightType.Directional;
    sun.shadows = LightShadows.Soft;
    sun.intensity = 1;
    RenderSettings.ambientMode = AmbientMode.Flat;
    RenderSettings.skybox = null;
    Ambient(0.1f);
    QualitySettings.SetQualityLevel(QualitySettings.names.Length - 1);
    QualitySettings.anisotropicFiltering = AnisotropicFiltering.ForceEnable;
    QualitySettings.shadowCascades = 4;
    QualitySettings.shadowDistance = 2000;
    QualitySettings.pixelLightCount = 8;
  }

  // The air as the client sets it, and stock's sky behind the ground.
  public void Air(string planet, float radius) {
    var look = Looks.Of(planet);
    if (look.SkyTop > 0) Nova.Client.Planet.Air.Set(ground, radius, look.SkyWave, look.SkyTop, look.NearAir);
  }
  public void Sky(Vector3 up, float from_centre, Vector3 sun) {
    var g = GameObject.CreatePrimitive(PrimitiveType.Sphere);
    g.transform.SetParent(root.transform, false);
    g.transform.position = camera.transform.position;
    g.transform.localScale = Vector3.one * camera.nearClipPlane * 20;
    var m = new Material(UnityEditor.AssetDatabase.LoadAssetAtPath<Shader>("Assets/Editor/Sky.shader"));
    Nova.Client.Planet.Air.Copy(ground, m);
    m.SetVector("_Up", new Vector4(up.x, up.y, up.z, from_centre));
    m.SetVector("_Sun", sun);
    g.GetComponent<Renderer>().sharedMaterial = m;
  }

  public void Ambient(float grey) {
    RenderSettings.ambientLight = new Color(grey, grey, grey);
    // What Unity derives from it when a scene is lit normally.
    var sh = new SphericalHarmonicsL2();
    sh.AddAmbientLight(RenderSettings.ambientLight);
    RenderSettings.ambientProbe = sh;
  }

  public GameObject Child(string name) {
    var g = new GameObject(name);
    g.transform.SetParent(root.transform, false);
    return g;
  }

  public Renderer Patch(Mesh mesh, Vector3 at, Vector3 offset, Vector4 up, float morph) {
    var g = Child("patch");
    g.transform.localPosition = at;
    g.AddComponent<MeshFilter>().sharedMesh = mesh;
    var r = g.AddComponent<MeshRenderer>();
    r.sharedMaterial = ground;
    r.shadowCastingMode = ShadowCastingMode.TwoSided;
    var p = new MaterialPropertyBlock();
    p.SetVector("_TexOffset", offset);
    p.SetVector("_Up", up);
    p.SetFloat("_Morph", morph);
    r.SetPropertyBlock(p);
    return r;
  }

  // A patch's relief, as the client lays it on: read from what terrain-export
  // wrote of it.
  public static void Relief(Renderer r, BinaryReader from, float morph) {
    Func<PatchKey> key = () => new PatchKey(from.ReadUInt32(), from.ReadUInt32(), from.ReadUInt32(), from.ReadUInt32());
    PatchKey own = key(), of = key();
    var frame = new ReliefFrame(of, new Vec3(from.ReadDouble(), from.ReadDouble(), from.ReadDouble()));
    Func<TextureFormat, Texture2D> texture = format => {
      var t = new Texture2D(ReliefFrame.Texels, ReliefFrame.Texels, format, true, true) { wrapMode = TextureWrapMode.Clamp, filterMode = FilterMode.Trilinear, anisoLevel = 4 };
      t.LoadRawTextureData(from.ReadBytes(ReliefFrame.Bytes));
      t.Apply(false, true);
      return t;
    };
    var p = new MaterialPropertyBlock();
    r.GetPropertyBlock(p);
    p.SetTexture("_ReliefColour", texture(TextureFormat.DXT5));
    p.SetTexture("_ReliefLean", texture(TextureFormat.BC5));
    Func<Vec3, double, Vector4> v = (a, w) => new Vector4((float)a.X, (float)a.Y, (float)a.Z, (float)w);
    p.SetVector("_ReliefU", v(frame.U, frame.Uw));
    p.SetVector("_ReliefV", v(frame.V, frame.Vw));
    p.SetVector("_ReliefW", v(frame.W, 1));
    p.SetVector("_ReliefX", v(frame.X, 1));
    p.SetVector("_ReliefY", v(frame.Y, own.Equals(of) ? morph : 0));
    r.SetPropertyBlock(p);
  }

  // As the client draws a patch while the ground fades.
  public void Fading(Renderer r) { r.sharedMaterials = new[] { ground, depth }; }

  // As it is above there, where it only hides the sea.
  public void Hiding(Renderer r) { r.sharedMaterials = new[] { depth }; }

  // Texture samples a pixel of ground: the mean, and the most.
  public float[] Samples(int w, int h) {
    // A change of shader loses the material's arrays.
    var real = ground.shader;
    var layers = ground.GetFloatArray("_LayerOf");
    var palette = ground.GetVectorArray("_Palette");
    var behind = camera.backgroundColor;
    ground.shader = UnityEditor.AssetDatabase.LoadAssetAtPath<Shader>("Assets/Editor/Count.shader");
    ground.SetFloatArray("_LayerOf", layers);
    ground.SetVectorArray("_Palette", palette);
    camera.backgroundColor = Color.blue;
    var seen = System.Linq.Enumerable.Where(Shoot(w, h).GetPixels(), c => c.b < 0.5f);
    var n = System.Linq.Enumerable.ToArray(System.Linq.Enumerable.Select(seen, c => c.r * 32));
    ground.shader = real;
    ground.SetFloatArray("_LayerOf", layers);
    ground.SetVectorArray("_Palette", palette);
    camera.backgroundColor = behind;
    return new[] { System.Linq.Enumerable.Average(n), System.Linq.Enumerable.Max(n) };
  }

  public Texture2D Shoot(int w, int h, int samples = 1) {
    var rt = new RenderTexture(w, h, 24, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Linear) { antiAliasing = samples };
    camera.targetTexture = rt;
    camera.Render();
    RenderTexture.active = rt;
    var t = new Texture2D(w, h, TextureFormat.RGB24, false);
    t.ReadPixels(new Rect(0, 0, w, h), 0, 0);
    t.Apply();
    RenderTexture.active = null;
    camera.targetTexture = null;
    UnityEngine.Object.DestroyImmediate(rt);
    return t;
  }

  // As KSP's two cameras draw one picture: what is beyond 397 m, what is
  // nearer than 400 m over it; and the nearer alone.
  public void KspShoot(int w, int h, out Texture2D far, out Texture2D whole, out Texture2D near) {
    float n = camera.nearClipPlane, f = camera.farClipPlane;
    var rt = new RenderTexture(w, h, 24, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Linear);
    camera.targetTexture = rt;
    System.Func<Texture2D> read = () => {
      RenderTexture.active = rt;
      var t = new Texture2D(w, h, TextureFormat.RGB24, false);
      t.ReadPixels(new Rect(0, 0, w, h), 0, 0);
      t.Apply();
      RenderTexture.active = null;
      return t;
    };
    camera.nearClipPlane = 397;
    camera.Render();
    far = read();
    camera.nearClipPlane = n;
    camera.farClipPlane = 400;
    camera.clearFlags = CameraClearFlags.Depth;
    camera.Render();
    whole = read();
    camera.clearFlags = CameraClearFlags.SolidColor;
    camera.Render();
    near = read();
    camera.farClipPlane = f;
    camera.targetTexture = null;
    UnityEngine.Object.DestroyImmediate(rt);
  }

  public void Dispose() {
    UnityEngine.Object.DestroyImmediate(root);
    UnityEngine.Object.DestroyImmediate(ground);
  }
}
