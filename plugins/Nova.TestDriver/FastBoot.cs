using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using UnityEngine;

namespace Nova.TestDriver {

  // Test-only shortcuts through KSP's start-up, for headless runs where
  // nothing is ever drawn. All of them are OFF unless named in the
  // NOVA_TESTDRIVER_FASTBOOT environment variable (comma-separated), which
  // only the harness sets; a normally started game is never affected.
  //
  //   stub-textures     Loose textures under GameData (dds/png/jpg/tga/mbm/
  //                     truecolor) are not read or decoded. Each becomes a
  //                     4x4 placeholder with the right name and normal-map
  //                     flag, so models and part prefabs still resolve their
  //                     materials. Wrong for anything that looks at pixels
  //                     (screenshots, flag/agency art, texture sizes).
  //   frame-budget=<s>  Hold LoadingScreen.minFrameTime at <s> seconds, so
  //                     the loaders do more work between frames.
  //   bg-priority       Application.backgroundLoadingPriority = High during
  //                     the loading scene (asset bundles integrate faster).
  //
  // Stock-only: no Harmony. The texture stub works because GameDatabase
  // discovers DatabaseLoader<TextureInfo> subclasses in every loaded
  // assembly; ours claims no extensions unless the switch is on, and when it
  // is on it takes the stock loaders' extensions away from them.
  public static class FastBoot {
    public const string EnvVar = "NOVA_TESTDRIVER_FASTBOOT";

    public static bool StubTextures;
    public static bool BackgroundPriority;
    public static float FrameBudget = -1f;
    public static readonly List<string> Active = new List<string>();
    public static int TexturesStubbed;

    static bool parsed;

    public static void Parse() {
      if (parsed) return;
      parsed = true;
      // The driver port doubles as the master switch: without it the game
      // was not started by the harness and nothing here may take effect.
      if (string.IsNullOrEmpty(Environment.GetEnvironmentVariable(TestDriverAddon.PortEnvVar))) return;
      string text = Environment.GetEnvironmentVariable(EnvVar);
      if (string.IsNullOrEmpty(text)) return;
      foreach (string raw in text.Split(',')) {
        string item = raw.Trim();
        if (item.Length == 0) continue;
        if (item == "stub-textures") StubTextures = true;
        else if (item == "bg-priority") BackgroundPriority = true;
        else if (item.StartsWith("frame-budget=")) FrameBudget = float.Parse(item.Substring(13), System.Globalization.CultureInfo.InvariantCulture);
        else {
          Debug.LogError("[NovaTestDriver] unknown " + EnvVar + " item '" + item + "'");
          continue;
        }
        Active.Add(item);
      }
      if (Active.Count > 0) Debug.Log("[NovaTestDriver] fast boot: " + string.Join(", ", Active.ToArray()) + " (test-only; reduced fidelity)");
    }

    // Called every frame by the driver while the loading scene is up.
    public static void LoadingFrame() {
      if (FrameBudget >= 0f) LoadingScreen.minFrameTime = FrameBudget;
      if (BackgroundPriority) Application.backgroundLoadingPriority = ThreadPriority.High;
      if (StubTextures) StubTextureLoader.TakeOver();
    }

    [Command("fast_boot", "Which test-only start-up shortcuts are active (set through " + EnvVar + ") and what they did.")]
    static object Report(Args a) {
      return new Dictionary<string, object> {
        ["active"] = Active,
        ["textures_stubbed"] = TexturesStubbed,
      };
    }
  }

  // Declared with no extensions, so on a normal start it matches no file.
  [DatabaseLoaderAttrib(new string[0])]
  public sealed class StubTextureLoader : DatabaseLoader<GameDatabase.TextureInfo> {
    static readonly string[] Extensions = { "dds", "png", "jpg", "jpeg", "tga", "mbm", "truecolor" };
    static bool tookOver;

    public StubTextureLoader() {
      FastBoot.Parse();
      if (FastBoot.StubTextures) extensions = new List<string>(Extensions);
      else if (extensions == null) extensions = new List<string>();
    }

    // Stop every other texture loader from matching any file. Their
    // extension lists are public and mutable; the loader list itself is
    // private and may be mid-enumeration, so it is left alone.
    public static void TakeOver() {
      if (tookOver || GameDatabase.Instance == null) return;
      var field = typeof(GameDatabase).GetField("loadersTexture", BindingFlags.Instance | BindingFlags.NonPublic);
      var loaders = field != null ? field.GetValue(GameDatabase.Instance) as List<DatabaseLoader<GameDatabase.TextureInfo>> : null;
      if (loaders == null) return;
      foreach (var loader in loaders) {
        if (!(loader is StubTextureLoader) && loader.extensions != null) loader.extensions.Clear();
      }
      tookOver = true;
    }

    public override IEnumerator Load(UrlDir.UrlFile urlFile, FileInfo file) {
      TakeOver();
      var texture = new Texture2D(4, 4, TextureFormat.RGBA32, false);
      // isReadable: false, always. A "readable" texture asked for as a
      // normal map is converted in place by TextureInfo.normalMap, which
      // destroys the original that other materials still point at.
      obj = new GameDatabase.TextureInfo(urlFile, texture, IsNormalMap(urlFile, file), false, false);
      successful = true;
      FastBoot.TexturesStubbed++;
      yield break;
    }

    // Same answers the stock loaders give: DDS says so in its pixel-format
    // flags, MBM in its header, everything else by the NRM file-name suffix.
    static bool IsNormalMap(UrlDir.UrlFile urlFile, FileInfo file) {
      try {
        string ext = urlFile.fileExtension;
        if (ext == "dds" || ext == "mbm") {
          var header = new byte[84];
          using (var stream = file.OpenRead()) {
            if (stream.Read(header, 0, header.Length) < header.Length) return false;
          }
          if (ext == "mbm") return BitConverter.ToInt32(header, 12) == 1;
          // DDS_PIXELFORMAT.dwFlags at offset 80: DDPF_NORMAL (0x80000000) or 0x80000.
          uint flags = BitConverter.ToUInt32(header, 80);
          return (flags & 0x80080000u) != 0;
        }
      } catch (Exception) { }
      return Path.GetFileNameWithoutExtension(file.Name).EndsWith("NRM");
    }
  }
}
