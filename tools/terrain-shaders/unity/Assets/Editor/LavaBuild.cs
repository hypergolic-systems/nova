using System;
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

// What build.sh runs in the editor for the lava. Its shaders are a bundle of
// their own, nova-lava: "Lava", "LavaRibbon", "LavaSteam", with the skin they
// wear, "Crust" and "Relief" (LavaCrust.shader, drawn once by Skin). build.sh
// puts the client's LavaFlow.cs, LavaMeshes.cs and what it needs beside this
// first.
public static class LavaBuild {
  static readonly string[] Paths = { "Assets/Nova/Lava.shader", "Assets/Nova/LavaRibbon.shader", "Assets/Nova/LavaSteam.shader" };
  static readonly string[] Skins = { "Crust", "Relief" };

  public static void Bundles() { Run(() => {
    Linux();
    Bundle(BuildTarget.StandaloneOSX, "macos", GraphicsDeviceType.Metal, GraphicsDeviceType.OpenGLCore);
    Bundle(BuildTarget.StandaloneWindows64, "windows", GraphicsDeviceType.Direct3D11);
  }); }
  public static void Test() { Run(() => { Linux(); LavaTests.All(); }); }
  public static void Draw() { Run(() => { Linux(); LavaPictures.All(); }); }

  static string Picture(string name) { return Path.Combine(Environment.GetEnvironmentVariable("NOVA_TEXTURES"), "lava-" + name.ToLowerInvariant() + ".png"); }
  static string Asset(string name) { return "Assets/Nova/Lava" + name + ".asset"; }

  // The skin's two pictures: this alone needs a graphics device.
  public static void Skin() { Run(() => {
    var crust = new Material(AssetDatabase.LoadAssetAtPath<Shader>("Assets/Editor/LavaCrust.shader"));
    Directory.CreateDirectory(Environment.GetEnvironmentVariable("NOVA_TEXTURES"));
    for (int i = 0; i < Skins.Length; i++) {
      var drawn = new RenderTexture(1024, 1024, 0, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Linear);
      Graphics.Blit(null, drawn, crust, i);
      RenderTexture.active = drawn;
      var t = new Texture2D(drawn.width, drawn.height, TextureFormat.RGBA32, false, true);
      t.ReadPixels(new Rect(0, 0, t.width, t.height), 0, 0);
      RenderTexture.active = null;
      File.WriteAllBytes(Picture(Skins[i]), t.EncodeToPNG());
    }
  }); }
  static void Pack() {
    foreach (var name in Skins) {
      var png = new Texture2D(2, 2, TextureFormat.RGBA32, true, true);
      if (!png.LoadImage(File.ReadAllBytes(Picture(name)))) throw new Exception("not a picture: " + Picture(name));
      var t = new Texture2D(png.width, png.height, TextureFormat.RGBA32, true, true) { wrapMode = TextureWrapMode.Repeat, filterMode = FilterMode.Trilinear, anisoLevel = 8 };
      t.SetPixels32(png.GetPixels32());
      t.Apply(true);
      // The plates are not: a threshold is drawn at their numbers, and what a
      // block of four by four texels is off by would show as squares.
      if (name != "Crust") {
        EditorUtility.CompressTexture(t, TextureFormat.BC7, TextureCompressionQuality.Best);
        if (t.format != TextureFormat.BC7) throw new Exception("not compressed: " + t.format);
      }
      AssetDatabase.DeleteAsset(Asset(name));
      AssetDatabase.CreateAsset(t, Asset(name));
      var o = new SerializedObject(t);
      o.FindProperty("m_IsReadable").boolValue = false;
      o.ApplyModifiedPropertiesWithoutUndo();
    }
    AssetDatabase.SaveAssets();
  }

  static void Linux() { Pack(); Bundle(BuildTarget.StandaloneLinux64, "linux", GraphicsDeviceType.OpenGLCore); }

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

  static void Bundle(BuildTarget target, string dir, params GraphicsDeviceType[] apis) {
    PlayerSettings.SetUseDefaultGraphicsAPIs(target, false);
    PlayerSettings.SetGraphicsAPIs(target, apis);
    // Beside the ground's, not among them: Unity writes a list per folder.
    var output = Path.Combine("Bundles", "lava-" + dir);
    Directory.CreateDirectory(output);
    var one = new AssetBundleBuild { assetBundleName = "nova-lava", assetNames = Paths.Concat(Skins.Select(Asset)).ToArray(), addressableNames = new[] { "Lava", "LavaRibbon", "LavaSteam" }.Concat(Skins).ToArray() };
    if (BuildPipeline.BuildAssetBundles(output, new[] { one }, BuildAssetBundleOptions.ForceRebuildAssetBundle | BuildAssetBundleOptions.StrictMode | BuildAssetBundleOptions.ChunkBasedCompression, target) == null) throw new Exception("no bundle for " + target);
    foreach (var path in Paths) foreach (var m in ShaderUtil.GetShaderMessages(AssetDatabase.LoadAssetAtPath<Shader>(path))) {
      Debug.Log("NOVA message [" + m.platform + "] " + m.severity + ": " + m.message + " (" + m.file + ":" + m.line + ")");
      if (m.severity == ShaderCompilerMessageSeverity.Error) throw new Exception(path + " does not compile");
    }
    Debug.Log("NOVA bundle " + target + ": " + new FileInfo(Path.Combine(output, "nova-lava")).Length / 1024 + " KiB");
  }
}
