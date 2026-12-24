using System;
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEditor.Rendering;
using UnityEngine;
using UnityEngine.Rendering;

// What build.sh runs in the editor. A failure of any kind ends it with 1.
public static class Build {
  public const string ShaderPath = "Assets/Nova/Terrain.shader", DepthPath = "Assets/Nova/TerrainDepth.shader", CraftPath = "Assets/Nova/CraftShadow.shader", ScreenPath = "Assets/Nova/ScreenShadow.shader";
  const string AlbedoPath = "Assets/Nova/Albedo.asset", NormalPath = "Assets/Nova/Normal.asset", NoisePath = "Assets/Nova/Noise.asset";
  const string BundleName = "nova-terrain";

  public static void Bundles() { Run(() => {
    Linux();
    Bundle(BuildTarget.StandaloneOSX, "macos", GraphicsDeviceType.Metal, GraphicsDeviceType.OpenGLCore);
    Bundle(BuildTarget.StandaloneWindows64, "windows", GraphicsDeviceType.Direct3D11);
  }); }

  // Both draw with the bundle: it is built first, so that they judge the
  // sources as they are now.
  public static void Test() { Run(() => { Linux(); Tests.All(); }); }
  public static void Draw() { Run(() => { Linux(); Pictures.All(); }); }

  static void Linux() {
    Textures();
    Bundle(BuildTarget.StandaloneLinux64, "linux", GraphicsDeviceType.OpenGLCore);
  }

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

  // The two texture arrays, from the files make_textures.py wrote.
  static void Textures() {
    var dir = Environment.GetEnvironmentVariable("NOVA_TEXTURES");
    Pack(Directory.GetFiles(dir, "*-albedo.png").OrderBy(f => f, StringComparer.Ordinal).ToArray(), TextureFormat.DXT5, false, AlbedoPath);
    Pack(Directory.GetFiles(dir, "*-normal.png").OrderBy(f => f, StringComparer.Ordinal).ToArray(), TextureFormat.BC5, true, NormalPath);
    Noise();
  }

  // The random numbers the shader's field is made of (NovaTerrain.cginc,
  // NOISE), the same in every build.
  static void Noise() {
    const int n = 50;
    var random = new System.Random(1);
    var values = new Color32[n * n * n];
    for (int i = 0; i < values.Length; i++) values[i].r = (byte)random.Next(256);
    var t = new Texture3D(n, n, n, TextureFormat.R8, false) { wrapMode = TextureWrapMode.Repeat, filterMode = FilterMode.Bilinear, anisoLevel = 0 };
    t.SetPixels32(values);
    t.Apply(false);
    AssetDatabase.DeleteAsset(NoisePath);
    AssetDatabase.CreateAsset(t, NoisePath);
    AssetDatabase.SaveAssets();
  }

  static void Pack(string[] files, TextureFormat format, bool linear, string path) {
    Texture2DArray array = null;
    for (int k = 0; k < files.Length; k++) {
      if (!Path.GetFileName(files[k]).StartsWith(k.ToString("00") + "-")) throw new Exception("layer " + k + " is missing: " + files[k]);
      var png = new Texture2D(2, 2, TextureFormat.RGBA32, true, linear);
      if (!png.LoadImage(File.ReadAllBytes(files[k]))) throw new Exception("not a picture: " + files[k]);
      // LoadImage may drop alpha or change the format: copy into our own.
      var t = new Texture2D(png.width, png.height, TextureFormat.RGBA32, true, linear);
      t.SetPixels32(png.GetPixels32());
      t.Apply(true);
      EditorUtility.CompressTexture(t, format, TextureCompressionQuality.Best);
      if (t.format != format) throw new Exception("not compressed: " + t.format);
      if (array == null) {
        array = new Texture2DArray(t.width, t.height, files.Length, format, true, linear) {
          wrapMode = TextureWrapMode.Repeat, filterMode = FilterMode.Trilinear, anisoLevel = 8
        };
      }
      for (int m = 0; m < t.mipmapCount; m++) Graphics.CopyTexture(t, 0, m, array, k, m);
      UnityEngine.Object.DestroyImmediate(png);
      UnityEngine.Object.DestroyImmediate(t);
    }
    AssetDatabase.DeleteAsset(path);
    AssetDatabase.CreateAsset(array, path);
    // No copy in main memory once KSP has loaded it.
    var s = new SerializedObject(array);
    var readable = s.FindProperty("m_IsReadable");
    if (readable != null) { readable.boolValue = false; s.ApplyModifiedPropertiesWithoutUndo(); }
    AssetDatabase.SaveAssets();
    Debug.Log("NOVA " + path + ": " + files.Length + " layers of " + array.width + ", " + array.format);
  }

  static void Bundle(BuildTarget target, string dir, params GraphicsDeviceType[] apis) {
    PlayerSettings.SetUseDefaultGraphicsAPIs(target, false);
    PlayerSettings.SetGraphicsAPIs(target, apis);
    var output = Path.Combine("Bundles", dir);
    Directory.CreateDirectory(output);
    var one = new AssetBundleBuild {
      assetBundleName = BundleName,
      assetNames = new[] { ShaderPath, DepthPath, CraftPath, ScreenPath, AlbedoPath, NormalPath, NoisePath },
      addressableNames = new[] { "Terrain", "TerrainDepth", "CraftShadow", "ScreenShadow", "Albedo", "Normal", "Noise" }
    };
    var done = BuildPipeline.BuildAssetBundles(output, new[] { one },
      BuildAssetBundleOptions.ForceRebuildAssetBundle | BuildAssetBundleOptions.StrictMode | BuildAssetBundleOptions.ChunkBasedCompression, target);
    if (done == null) throw new Exception("no bundle for " + target);
    foreach (var path in new[] { ShaderPath, DepthPath, CraftPath, ScreenPath }) foreach (var m in ShaderUtil.GetShaderMessages(AssetDatabase.LoadAssetAtPath<Shader>(path))) {
      Debug.Log("NOVA message [" + m.platform + "] " + m.severity + ": " + m.message + " (" + m.file + ":" + m.line + ")");
      if (m.severity == ShaderCompilerMessageSeverity.Error) throw new Exception("the shader does not compile");
    }
    Debug.Log("NOVA bundle " + target + " for " + string.Join(", ", apis.Select(a => a.ToString()).ToArray()) + ": " + new FileInfo(Path.Combine(output, BundleName)).Length / 1024 + " KiB");
  }
}
