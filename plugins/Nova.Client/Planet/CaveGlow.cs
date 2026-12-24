using System.IO;
using System.Linq;
using System.Reflection;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // The light of hot rock in a cave that has some (nova_terrain's
  // PatchMesh::glow): glowing cracks, and their light on the rock around,
  // drawn over the cave's own mesh. It lights the cave alone, not a craft.
  static unsafe class CaveGlow {
    // Beside Nova.Client.dll, from tools/terrain-shaders/build.sh.
    const string File = "nova-cave";
    // nova_terrain_ffi::mesh::GLOWS, the last byte of Lean.
    const uint Glows = 127;

    static Shader shader;

    // Loads its shader; why it cannot be drawn, or null.
    public static string Problem() {
      if (SystemInfo.graphicsDeviceType == GraphicsDeviceType.Null) return null;
      string path = Path.Combine(Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location), File);
      if (!System.IO.File.Exists(path)) return "Nova's light in caves (" + File + ", beside Nova.Client.dll in GameData/Nova) is missing.";
      AssetBundle bundle = AssetBundle.LoadFromFile(path);
      if (bundle == null) return "Nova's light in caves (" + File + ") cannot be loaded: it is damaged, or not for this version of Unity.";
      shader = bundle.LoadAsset<Shader>("CaveGlow");
      bundle.Unload(false);
      if (shader == null) return "Nova's light in caves (" + File + ") is not whole.";
      return shader.isSupported ? null : "Nova's light in caves (" + File + ") cannot be used here: it is for another platform, or the graphics device (" + SystemInfo.graphicsDeviceType + ", " + SystemInfo.graphicsDeviceName + ") cannot run it.";
    }

    // Whether these are the vertices of a cave with hot rock.
    public static bool Has(Native.Vertex* vertices) => vertices[0].Lean >> 24 == Glows;

    // What such a cave is drawn with: as `ground`, and its light over that.
    public static Material[] Drawing(Material[] ground) {
      if (shader == null) return ground;
      var glow = new Material(shader) { name = ground[0].name + ", its hot rock" };
      glow.SetTexture("_Noise", ground[0].GetTexture("_Noise"));
      return ground.Concat(new[] { glow }).ToArray();
    }
  }
}
