using System;
using System.IO;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

// What build.sh runs in the editor. It puts the client's GasGiant.cs and
// GasGiantLook.cs beside this first, and jool.txt.
public static class Build {
  static readonly string[] Paths = { "Assets/Nova/GasGiant.shader", "Assets/Nova/Clouds.asset", "Assets/Nova/Storms.asset", "Assets/Nova/Detail.asset", "Assets/Nova/jool.txt" };
  static readonly string[] Names = { "GasGiant", "Clouds", "Storms", "Detail", "Winds" };

  public static void Bundles() { Run(() => {
    Textures();
    Bundle(BuildTarget.StandaloneLinux64, "linux", GraphicsDeviceType.OpenGLCore);
    Bundle(BuildTarget.StandaloneOSX, "macos", GraphicsDeviceType.Metal, GraphicsDeviceType.OpenGLCore);
    Bundle(BuildTarget.StandaloneWindows64, "windows", GraphicsDeviceType.Direct3D11);
  }); }
  public static void Draw() { Run(() => { Textures(); Pictures.All(); }); }
  public static void Test() { Run(() => { Textures(); Tests.All(); }); }

  static void Run(Action what) {
    try {
      if (PlayerSettings.colorSpace != ColorSpace.Gamma) throw new Exception("the project is not in gamma space, as KSP is");
      what();
      Debug.Log("NOVA finished");
    } catch (Exception e) {
      Debug.Log("NOVA failed: " + e);
      EditorApplication.Exit(1);
    }
  }

  // ---- The bake's raw pictures, as Unity's

  static string From(string name) { return Path.Combine(Environment.GetEnvironmentVariable("NOVA_TEXTURES"), name + ".raw"); }

  static bool Fresh(string asset, string raw) { return File.Exists(asset) && File.GetLastWriteTimeUtc(asset) > File.GetLastWriteTimeUtc(raw) && AssetDatabase.LoadMainAssetAtPath(asset) != null; }

  static void Textures() {
    foreach (var pair in new[] { new[] { "base", "Clouds" }, new[] { "storms", "Storms" } }) {
      string raw = From(pair[0]), asset = "Assets/Nova/" + pair[1] + ".asset";
      if (Fresh(asset, raw)) continue;
      byte[] all = File.ReadAllBytes(raw);
      int side = (int)Math.Round(Math.Sqrt(all.Length / 24.0)), face = side * side * 4;
      var cube = new Cubemap(side, TextureFormat.RGBA32, true) { name = pair[1] };
      for (int f = 0; f < 6; f++) cube.SetPixels(Colours(all, f * face, side * side), CubemapFace.PositiveX + f);
      cube.Apply(true);
      EditorUtility.CompressCubemapTexture(cube, TextureFormat.DXT5, UnityEditor.TextureCompressionQuality.Normal);
      cube.filterMode = FilterMode.Trilinear;
      cube.wrapMode = TextureWrapMode.Clamp;
      // The shader's own: see Level in GasGiant.cginc.
      cube.anisoLevel = 1;
      Keep(cube, asset);
    }
    string tile = From("detail"), to = "Assets/Nova/Detail.asset";
    if (Fresh(to, tile)) return;
    byte[] t = File.ReadAllBytes(tile);
    int n = (int)Math.Round(Math.Sqrt(t.Length / 4.0));
    var flat = new Texture2D(n, n, TextureFormat.RGBA32, true, true) { name = "Detail" };
    flat.SetPixels(Colours(t, 0, n * n));
    flat.Apply(true);
    EditorUtility.CompressTexture(flat, TextureFormat.DXT5, UnityEditor.TextureCompressionQuality.Best);
    flat.filterMode = FilterMode.Trilinear;
    flat.wrapMode = TextureWrapMode.Repeat;
    flat.anisoLevel = 8;
    Keep(flat, to);
  }

  static Color[] Colours(byte[] from, int at, int count) {
    var c = new Color[count];
    for (int i = 0; i < count; i++, at += 4) c[i] = new Color(from[at] / 255f, from[at + 1] / 255f, from[at + 2] / 255f, from[at + 3] / 255f);
    return c;
  }

  static void Keep(Texture t, string asset) {
    AssetDatabase.DeleteAsset(asset);
    AssetDatabase.CreateAsset(t, asset);
    // For the graphics card alone: no second copy in memory.
    var s = new SerializedObject(t);
    s.FindProperty("m_IsReadable").boolValue = false;
    s.ApplyModifiedPropertiesWithoutUndo();
    AssetDatabase.SaveAssets();
    Debug.Log("NOVA texture " + asset + ": " + t.width + ", " + new FileInfo(asset).Length / 1024 + " KiB");
  }

  static void Bundle(BuildTarget target, string dir, params GraphicsDeviceType[] apis) {
    PlayerSettings.SetUseDefaultGraphicsAPIs(target, false);
    PlayerSettings.SetGraphicsAPIs(target, apis);
    var output = Path.Combine("Bundles", dir);
    Directory.CreateDirectory(output);
    var one = new AssetBundleBuild { assetBundleName = "nova-jool", assetNames = Paths, addressableNames = Names };
    if (BuildPipeline.BuildAssetBundles(output, new[] { one }, BuildAssetBundleOptions.ForceRebuildAssetBundle | BuildAssetBundleOptions.StrictMode | BuildAssetBundleOptions.ChunkBasedCompression, target) == null) throw new Exception("no bundle for " + target);
    foreach (var m in ShaderUtil.GetShaderMessages(AssetDatabase.LoadAssetAtPath<Shader>(Paths[0]))) {
      Debug.Log("NOVA message [" + m.platform + "] " + m.severity + ": " + m.message + " (" + m.file + ":" + m.line + ")");
      if (m.severity == ShaderCompilerMessageSeverity.Error) throw new Exception(Paths[0] + " does not compile");
    }
    Debug.Log("NOVA bundle " + target + ": " + new FileInfo(Path.Combine(output, "nova-jool")).Length / 1024 + " KiB");
  }
}
