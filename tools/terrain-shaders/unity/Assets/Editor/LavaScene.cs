using System;
using System.Collections.Generic;
using System.Linq;
using Nova.Client.Planet;
using Nova.Client.Viewer;
using UnityEngine;
using UnityEngine.Rendering;

// Lava in a test scene, set up as the client's Lava.cs sets it up, from the
// bundle. Dispose of it after the scene.
public class LavaScene : IDisposable {
  static AssetBundle bundle;
  // Of a patch: what hides the ground, and what does not.
  public readonly Material solid, rest, ribbon, steam;
  readonly Texture[] skin;
  readonly Scene scene;
  public Vector3 east, north;

  public LavaScene(Scene scene, Vector3 up) {
    this.scene = scene;
    if (bundle == null) bundle = AssetBundle.LoadFromFile("Bundles/lava-linux/nova-lava");
    Func<string, Material> make = name => {
      var m = new Material(bundle.LoadAsset<Shader>(name));
      if (!m.shader.isSupported) throw new Exception(name + " is not supported on " + SystemInfo.graphicsDeviceVersion);
      return m;
    };
    solid = make("Lava"); rest = make("Lava"); ribbon = make("LavaRibbon"); steam = make("LavaSteam");
    LavaMeshes.Parts(solid, rest);
    skin = new Texture[] { bundle.LoadAsset<Texture2D>("Crust"), bundle.LoadAsset<Texture2D>("Relief") };
    LavaMeshes.Level(up, out east, out north);
    foreach (var m in new[] { solid, rest, ribbon, steam }) {
      Wear(m);
      foreach (var name in new[] { "_HazeDensity", "_HazeScaleHeight", "_PlanetRadius" }) m.SetFloat(name, scene.ground.GetFloat(name));
      m.SetColor("_HazeColour", scene.ground.GetColor("_HazeColour"));
    }
    steam.SetVector("_Wind", (east * 0.9f + north * 0.4f).normalized);
    At(0);
  }
  void Wear(Material m) {
    LavaMeshes.Wear(m, skin);
    m.SetVector("_East", east);
    m.SetVector("_North", north);
  }

  public void LakeM(float m) { foreach (var o in new[] { solid, rest, ribbon }) o.SetFloat("_LakeM", m); }

  public void At(double seconds) {
    foreach (var m in new[] { solid, rest, ribbon }) m.SetVector("_Clock", LavaMeshes.Clock(seconds));
    steam.SetFloat("_Steam", (float)LavaTime.Steam(seconds));
  }

  Renderer Draw(string name, Mesh mesh, Material material, Vector3 at) {
    var g = scene.Child(name);
    g.transform.localPosition = at;
    g.AddComponent<MeshFilter>().sharedMesh = mesh;
    var r = g.AddComponent<MeshRenderer>();
    r.sharedMaterial = material;
    r.shadowCastingMode = ShadowCastingMode.Off;
    return r;
  }

  // On a patch: `fromLake` its centre from the lake's middle, `up` w its
  // distance from the planet's.
  public Renderer Over(LavaMeshes.OnGround[] points, int[] triangles, Vector3 at, Vector3 fromLake, Vector4 up, float above, float morph) {
    var few = new List<ushort>();
    for (int i = 0; i < triangles.Length; i += 3)
      if (LavaMeshes.Drawn(points[triangles[i]].Edge) || LavaMeshes.Drawn(points[triangles[i + 1]].Edge) || LavaMeshes.Drawn(points[triangles[i + 2]].Edge))
        for (int k = 0; k < 3; k++) few.Add((ushort)triangles[i + k]);
    if (few.Count == 0) return null;
    var r = Draw("lava", LavaMeshes.Ground(points, points.Length, few.ToArray(), few.Count, new Bounds(Vector3.zero, Vector3.one * 200000)), solid, at);
    r.sharedMaterials = new[] { solid, rest };
    var p = new MaterialPropertyBlock();
    p.SetVector("_Up", up);
    p.SetFloat("_Above", above);
    p.SetFloat("_Morph", morph);
    p.SetVector("_FromLake", new Vector4(Vector3.Dot(fromLake, east), Vector3.Dot(fromLake, north), 0, 0));
    r.SetPropertyBlock(p);
    return r;
  }

  // The streams from afar and their steam, `at` the lake's middle.
  public Renderer Far(LavaRibbon r, Vector3 at, bool steams = true) {
    var up = new Vector4((float)r.Up.X, (float)r.Up.Y, (float)r.Up.Z, (float)r.Middle.Length);
    LakeM(r.LakeM);
    ribbon.SetVector("_Up", up);
    steam.SetVector("_Up", up);
    var puffs = LavaMeshes.Steam(r);
    if (steams && puffs != null) Draw("steam", puffs, steam, at);
    return Draw("ribbon", LavaMeshes.Ribbon(r), ribbon, at);
  }

  // Texture samples a pixel of lava on the ground, or of the line: the mean,
  // and the most.
  public float[] Samples(int w, int h, bool line = false) {
    var behind = scene.camera.backgroundColor;
    var count = UnityEditor.AssetDatabase.LoadAssetAtPath<Shader>("Assets/Editor/CountLava" + (line ? "Line" : "") + ".shader");
    var counted = line ? new[] { ribbon } : new[] { solid, rest };
    var hidden = scene.root.GetComponentsInChildren<Renderer>().Where(r => r.enabled && !counted.Contains(r.sharedMaterial)).ToArray();
    foreach (var r in hidden) r.enabled = false;
    var real = counted[0].shader;
    Action<Shader> wear = shader => { foreach (var m in counted) { int queue = m.renderQueue; m.shader = shader; m.renderQueue = queue; Wear(m); } };
    wear(count);
    scene.camera.backgroundColor = Color.blue;
    var n = new List<float>();
    foreach (var c in scene.Shoot(w, h).GetPixels()) if (c.b < 0.02f && c.g < 0.02f && c.r > 0) n.Add(c.r * 32);
    wear(real);
    foreach (var r in hidden) r.enabled = true;
    scene.camera.backgroundColor = behind;
    if (n.Count == 0) return new float[2];
    float sum = 0, most = 0;
    foreach (var c in n) { sum += c; most = Mathf.Max(most, c); }
    return new[] { sum / n.Count, most };
  }

  public void Dispose() {
    foreach (var m in new[] { solid, rest, ribbon, steam }) UnityEngine.Object.DestroyImmediate(m);
  }
}
