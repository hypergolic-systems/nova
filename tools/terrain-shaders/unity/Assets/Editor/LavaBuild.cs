using System;
using System.IO;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

// What build.sh runs in the editor for the lava. Its shaders are a bundle of
// their own, nova-lava: "Lava", "LavaRibbon", "LavaSteam", "LavaCrust". build.sh puts the
// client's LavaFlow.cs, LavaMeshes.cs and what it needs beside this first.
public static class LavaBuild {
  static readonly string[] Paths = { "Assets/Nova/Lava.shader", "Assets/Nova/LavaRibbon.shader", "Assets/Nova/LavaSteam.shader", "Assets/Nova/LavaCrust.shader" };

  public static void Bundles() { Run(() => {
    Linux();
    Bundle(BuildTarget.StandaloneOSX, "macos", GraphicsDeviceType.Metal, GraphicsDeviceType.OpenGLCore);
    Bundle(BuildTarget.StandaloneWindows64, "windows", GraphicsDeviceType.Direct3D11);
  }); }
  public static void Test() { Run(() => { Linux(); LavaTests.All(); }); }
  public static void Draw() { Run(() => { Linux(); LavaPictures.All(); }); }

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
    var output = Path.Combine("Bundles", "lava-" + dir);
    Directory.CreateDirectory(output);
    var one = new AssetBundleBuild { assetBundleName = "nova-lava", assetNames = Paths, addressableNames = new[] { "Lava", "LavaRibbon", "LavaSteam", "LavaCrust" } };
    if (BuildPipeline.BuildAssetBundles(output, new[] { one }, BuildAssetBundleOptions.ForceRebuildAssetBundle | BuildAssetBundleOptions.StrictMode | BuildAssetBundleOptions.ChunkBasedCompression, target) == null) throw new Exception("no bundle for " + target);
    foreach (var path in Paths) foreach (var m in ShaderUtil.GetShaderMessages(AssetDatabase.LoadAssetAtPath<Shader>(path))) {
      Debug.Log("NOVA message [" + m.platform + "] " + m.severity + ": " + m.message + " (" + m.file + ":" + m.line + ")");
      if (m.severity == ShaderCompilerMessageSeverity.Error) throw new Exception(path + " does not compile");
    }
    Debug.Log("NOVA bundle " + target + ": " + new FileInfo(Path.Combine(output, "nova-lava")).Length / 1024 + " KiB");
  }
}
