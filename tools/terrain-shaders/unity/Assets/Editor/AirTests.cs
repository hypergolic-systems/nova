using System;
using System.Linq;
using Nova.Client.Planet;
using UnityEditor;
using UnityEngine;

// What the air before a planet's globe promises (GlobeAir.shader): `build.sh
// air-test`.
public static class AirTests {
  const int W = 256;
  static int failed;

  public static void All() {
    try {
      foreach (string planet in new[] { "Eve", "Kerbin", "Duna", "Laythe" }) Planet(planet);
      if (failed > 0) throw new Exception(failed + " failed");
      Debug.Log("NOVA finished");
    } catch (Exception e) {
      Debug.Log("NOVA failed: " + e);
      EditorApplication.Exit(1);
    }
  }

  static void Planet(string planet) {
    PlanetLook look = Looks.Of(planet);
    const float radius = 600000, unit = 6000;
    var once = new Material(AssetDatabase.LoadAssetAtPath<Shader>("Assets/Editor/AirAtOnce.shader"));
    var air = new Material(AssetDatabase.LoadAssetAtPath<Shader>("Assets/Nova/GlobeAir.shader"));
    Vector3 sun = new Vector3(0.5f, 0.6f, -0.4f).normalized;
    foreach (var m in new[] { once, air }) Nova.Client.Planet.Air.Set(m, radius, look.SkyWave, look.SkyTop, look.NearAir);
    once.SetColor("_Colour", new Color(0.5f, 0.35f, 0.2f)); once.SetVector("_Toward", sun); once.SetFloat("_Metres", unit);
    air.SetVector("_AirSun", sun); air.SetFloat("_AirScale", unit);

    var root = GameObject.CreatePrimitive(PrimitiveType.Sphere);
    // Unity's ball has a radius of a half.
    root.transform.localScale = Vector3.one * (2 * radius / unit);
    var camera = new GameObject("camera").AddComponent<Camera>();
    camera.enabled = false; camera.allowHDR = false; camera.clearFlags = CameraClearFlags.SolidColor; camera.backgroundColor = Color.black;
    camera.nearClipPlane = 0.5f; camera.farClipPlane = 1000;
    try {
      // The last with the planet turned and away from the middle of the world,
      // where KSP has it; the air is the same.
      foreach (var (high, away) in new[] { (60e3f, false), (200e3f, false), (900e3f, false), (200e3f, true) }) {
        Vector3 middle = away ? new Vector3(140, -90, 210) : Vector3.zero;
        root.transform.SetPositionAndRotation(middle, away ? Quaternion.Euler(40, 70, 15) : Quaternion.identity);
        once.SetVector("_Middle", middle);
        camera.transform.position = middle + new Vector3(0, (radius + high) / unit, 0);
        // The planet's edge and what is before it.
        camera.transform.rotation = Quaternion.Euler(Mathf.Acos(radius / (radius + high)) * Mathf.Rad2Deg + 15, 0, 0);
        var r = root.GetComponent<Renderer>();
        r.sharedMaterials = new[] { once };
        once.SetFloat("_Bare", 0);
        var want = Shoot(camera);
        once.SetFloat("_Bare", 1);
        var bare = Shoot(camera);
        r.sharedMaterials = new[] { once, air };
        air.SetFloat("_AirMuch", 1);
        var got = Shoot(camera);
        air.SetFloat("_AirMuch", 0.5f);
        var half = Shoot(camera);
        var halfway = bare.Zip(want, (x, y) => Color32.Lerp(x, y, 0.5f)).ToArray();
        air.SetFloat("_AirMuch", 0);
        var none = Shoot(camera);
        string where = " before " + planet + " from " + high / 1000 + " km" + (away ? ", turned and elsewhere" : "");
        Check("the air" + where + " is the ground's", Worst(got, want) <= 2 && Worst(bare, want) > 20, "off by " + Worst(got, want) + " of 255, " + got.Zip(want, (x, y) => Math.Abs(x.r - y.r) + Math.Abs(x.g - y.g) + Math.Abs(x.b - y.b)).Count(d => d > 6) + " pixels by more than 2; without it by " + Worst(bare, want));
        Check("half of the air" + where + " is halfway to it", Worst(half, halfway) <= 2, "off by " + Worst(half, halfway) + " of 255");
        Check("none of the air" + where + " changes nothing", Worst(none, bare) == 0, "off by " + Worst(none, bare));
      }
    } finally {
      UnityEngine.Object.DestroyImmediate(root);
      UnityEngine.Object.DestroyImmediate(camera.gameObject);
    }
  }

  static Color32[] Shoot(Camera camera) {
    var rt = new RenderTexture(W, W, 24, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Linear);
    camera.targetTexture = rt;
    camera.Render();
    RenderTexture.active = rt;
    var t = new Texture2D(W, W, TextureFormat.RGBA32, false, true);
    t.ReadPixels(new Rect(0, 0, W, W), 0, 0);
    RenderTexture.active = null;
    camera.targetTexture = null;
    return t.GetPixels32();
  }
  static int Worst(Color32[] a, Color32[] b) {
    return a.Zip(b, (x, y) => Math.Max(Math.Abs(x.r - y.r), Math.Max(Math.Abs(x.g - y.g), Math.Abs(x.b - y.b)))).Max();
  }
  static void Check(string name, bool ok, string measured) {
    Debug.Log("NOVA " + (ok ? "ok     " : "FAILED ") + name + ": " + measured);
    if (!ok) failed++;
  }
}
