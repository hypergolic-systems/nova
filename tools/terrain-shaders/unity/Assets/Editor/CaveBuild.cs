using System;
using System.IO;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

// What build.sh runs in the editor for the light in caves: a bundle of its
// own, nova-cave, with "CaveGlow". So a cave's light can be changed without
// making the ground's bundle again.
public static class CaveBuild {
  const string ShaderPath = "Assets/Nova/CaveGlow.shader";

  public static void Bundles() {
    try {
      if (PlayerSettings.colorSpace != ColorSpace.Gamma) throw new Exception("the project is not in gamma space, as KSP is");
      Bundle(BuildTarget.StandaloneLinux64, "linux", GraphicsDeviceType.OpenGLCore);
      Bundle(BuildTarget.StandaloneOSX, "macos", GraphicsDeviceType.Metal, GraphicsDeviceType.OpenGLCore);
      Bundle(BuildTarget.StandaloneWindows64, "windows", GraphicsDeviceType.Direct3D11);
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
    var output = Path.Combine("Bundles", "cave-" + dir);
    Directory.CreateDirectory(output);
    var one = new AssetBundleBuild { assetBundleName = "nova-cave", assetNames = new[] { ShaderPath }, addressableNames = new[] { "CaveGlow" } };
    if (BuildPipeline.BuildAssetBundles(output, new[] { one }, BuildAssetBundleOptions.ForceRebuildAssetBundle | BuildAssetBundleOptions.StrictMode | BuildAssetBundleOptions.ChunkBasedCompression, target) == null) throw new Exception("no bundle for " + target);
    foreach (var m in ShaderUtil.GetShaderMessages(AssetDatabase.LoadAssetAtPath<Shader>(ShaderPath))) {
      Debug.Log("NOVA message [" + m.platform + "] " + m.severity + ": " + m.message + " (" + m.file + ":" + m.line + ")");
      if (m.severity == ShaderCompilerMessageSeverity.Error) throw new Exception(ShaderPath + " does not compile");
    }
    Debug.Log("NOVA bundle " + target + ": " + new FileInfo(Path.Combine(output, "nova-cave")).Length / 1024 + " KiB");
  }
}
