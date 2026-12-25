using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // Jool as Nova draws it, while Nova's own planets are on. It has no ground:
  // the globe KSP draws in scaled space, in every scene and down into its
  // clouds, is all there is of it, and wears Nova's clouds and haze
  // (GasGiant.cs) in place of stock's. Stock's sky about it is not drawn: from
  // inside, the haze is the sky.
  //
  // Only what is drawn changes. The object, its collider, when it is drawn
  // (ScaledSpaceFader) and Jool's place and turning stay stock's.
  //
  // Without its file (tools/gas-giant/build.sh) stock's Jool stays: nothing
  // but its looks goes by it.
  sealed class GasGiants : MonoBehaviour {
    // Beside Nova.Client.dll.
    const string File = "nova-jool";
    const string Name = "Jool";

    static GasGiants instance;
    CelestialBody body;
    GasGiant clouds;
    Renderer globe;
    MeshFilter filter;
    Mesh ball, stockBall;
    Material stockMaterial;
    AtmosphereFromGround sky;
    Behaviour stockClouds;
    // Those whose shadows on it are to be seen: Laythe, Vall and Tylo.
    readonly List<CelestialBody> moons = new List<CelestialBody>();
    double sunRadius;
    bool begun, shown = true;

    public static void Install(GameObject on) {
      if (NovaTerrain.On && instance == null && SystemInfo.graphicsDeviceType != GraphicsDeviceType.Null) instance = on.AddComponent<GasGiants>();
    }

    void Update() {
      // Once Nova is in charge, as the ground (NovaTerrain.Grounds).
      if (begun || NovaClient.Instance == null || !NovaClient.Instance.Active || FlightGlobals.fetch == null || FlightGlobals.Bodies == null || FlightGlobals.Bodies.Count == 0) return;
      begun = true;
      try {
        string problem = Begin();
        if (problem != null) Log.Error("gas giants: " + problem + " " + Name + " stays stock's");
      } catch (Exception e) { Log.Error("gas giants: " + e); }
    }

    string Begin() {
      body = FlightGlobals.Bodies.Find(b => b.bodyName == Name);
      globe = body != null && body.scaledBody != null ? body.scaledBody.GetComponent<Renderer>() : null;
      filter = body != null && body.scaledBody != null ? body.scaledBody.GetComponent<MeshFilter>() : null;
      if (globe == null || filter == null) return "it has no globe in scaled space.";
      string path = Path.Combine(Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location), File);
      if (!System.IO.File.Exists(path)) return File + ", beside Nova.Client.dll in GameData/Nova, is missing.";
      AssetBundle bundle = AssetBundle.LoadFromFile(path);
      if (bundle == null) return File + " cannot be loaded.";
      Shader shader = bundle.LoadAsset<Shader>("GasGiant");
      Cubemap painted = bundle.LoadAsset<Cubemap>("Clouds"), storms = bundle.LoadAsset<Cubemap>("Storms");
      Texture2D detail = bundle.LoadAsset<Texture2D>("Detail");
      TextAsset winds = bundle.LoadAsset<TextAsset>("Winds");
      bundle.Unload(false);
      if (shader == null || painted == null || storms == null || detail == null || winds == null) return File + " is not whole.";
      if (!shader.isSupported) return File + " cannot be used by this graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ").";
      var made = new GasGiant(shader, painted, storms, detail, winds.text, new GasGiantLook(), body.Radius);
      // The planet's radius in the globe's own measure.
      float size = (float)(body.Radius * ScaledSpace.InverseScaleFactor / globe.transform.lossyScale.y);
      ball = GasGiant.Ball(GasGiant.Top * size);
      made.Material.SetFloat("_Size", size);
      stockBall = filter.sharedMesh;
      stockMaterial = globe.material;
      sky = body.scaledBody.GetComponentInChildren<AtmosphereFromGround>(true);
      // It gives the globe's material its own clouds' time, each frame.
      stockClouds = body.scaledBody.GetComponent<GasGiantMaterialControls>();
      foreach (CelestialBody moon in body.orbitingBodies) if (moon.Radius > 0.02 * body.Radius) moons.Add(moon);
      sunRadius = Planetarium.fetch.Sun.Radius;
      // Last: LateUpdate draws with them from here on.
      clouds = made;
      Dress(true);
      Log.Info("gas giants: " + Name + " is Nova's");
      return null;
    }

    void Dress(bool ours) {
      shown = ours;
      filter.sharedMesh = ours ? ball : stockBall;
      if (ours) clouds.Wear(globe); else globe.sharedMaterial = stockMaterial;
      if (stockClouds != null) stockClouds.enabled = !ours;
      if (sky != null) sky.gameObject.SetActive(!ours);
    }

    // After the scaled camera and the bodies are where the frame has them.
    void LateUpdate() {
      if (clouds == null || !shown) return;
      clouds.At(Planetarium.GetUniversalTime());
      Transform t = globe.transform;
      Vector3 sun = Planetarium.fetch.Sun.scaledBody.transform.position - t.position;
      Camera camera = ScaledCamera.Instance != null ? ScaledCamera.Instance.cam : null;
      float eye = camera != null ? (camera.transform.position - t.position).magnitude * ScaledSpace.ScaleFactor / (float)body.Radius : 2f;
      Quaternion back = Quaternion.Inverse(t.rotation);
      clouds.Seen(back * sun, 1f, eye);
      float scale = ScaledSpace.ScaleFactor / (float)body.Radius;
      clouds.Shaded(sunRadius / ((double)sun.magnitude * ScaledSpace.ScaleFactor));
      for (int i = 0; i < moons.Count; i++) clouds.Moon(i, back * (moons[i].scaledBody.transform.position - t.position) * scale, (float)(moons[i].Radius / body.Radius));
    }

    // TEST HOOK ONLY (op=gas_giant): Nova's Jool shown, or stock's.
    internal static object Hook(bool? on) {
      if (instance == null || instance.clouds == null) return null;
      if (on != null) instance.Dress(on.Value);
      return new Dictionary<string, object> { ["shown"] = instance.shown, ["material"] = instance.globe.sharedMaterial.shader.name, ["ut"] = Planetarium.GetUniversalTime() };
    }
  }
}
