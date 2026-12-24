using System;
using System.IO;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

// What build.sh runs in the editor for the sea. Its shaders are a bundle of
// their own, nova-sea: "Sea" and "SeaWaves" (Shader). build.sh puts the
// client's SeaWaves.cs and what it needs beside this first.
public static class SeaBuild {
  static readonly string[] Paths = { "Assets/Nova/Sea.shader", "Assets/Nova/SeaWaves.shader" };

  public static void Bundles() { Run(() => {
    Linux();
    Bundle(BuildTarget.StandaloneOSX, "macos", GraphicsDeviceType.Metal, GraphicsDeviceType.OpenGLCore);
    Bundle(BuildTarget.StandaloneWindows64, "windows", GraphicsDeviceType.Direct3D11);
  }); }
  public static void Test() { Run(() => { Linux(); SeaTests.All(); }); }
  public static void Draw() { Run(() => { Linux(); SeaPictures.All(); }); }

  static void Linux() { Bundle(BuildTarget.StandaloneLinux64, "linux", GraphicsDeviceType.OpenGLCore); }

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
    var output = Path.Combine("Bundles", "sea-" + dir);
    Directory.CreateDirectory(output);
    var one = new AssetBundleBuild { assetBundleName = "nova-sea", assetNames = Paths, addressableNames = new[] { "Sea", "SeaWaves" } };
    if (BuildPipeline.BuildAssetBundles(output, new[] { one }, BuildAssetBundleOptions.ForceRebuildAssetBundle | BuildAssetBundleOptions.StrictMode | BuildAssetBundleOptions.ChunkBasedCompression, target) == null) throw new Exception("no bundle for " + target);
    foreach (var path in Paths) foreach (var m in ShaderUtil.GetShaderMessages(AssetDatabase.LoadAssetAtPath<Shader>(path))) {
      Debug.Log("NOVA message [" + m.platform + "] " + m.severity + ": " + m.message + " (" + m.file + ":" + m.line + ")");
      if (m.severity == ShaderCompilerMessageSeverity.Error) throw new Exception(path + " does not compile");
    }
    Debug.Log("NOVA bundle " + target + ": " + new FileInfo(Path.Combine(output, "nova-sea")).Length / 1024 + " KiB");
  }
}
