using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // What CraftShadow changes of Unity's own shadow of the Sun, and gives back
  // as it was: KSP and other mods have their own settings there. No KSP here:
  // the shaders' tests hold it to that (tools/terrain-shaders).
  public sealed class SunShadow {
    bool taken;
    // What collected the screen's shadow before.
    BuiltinShaderMode mode;
    Shader shader;
    // The light that is changed now, and what it had.
    Light light;
    LightShadows shadows;
    int resolution;

    // The screen's shadow is collected by `screen`, until `Give`.
    public void Take(Shader screen) {
      if (taken) return;
      mode = GraphicsSettings.GetShaderMode(BuiltinShaderType.ScreenSpaceShadows);
      shader = GraphicsSettings.GetCustomShader(BuiltinShaderType.ScreenSpaceShadows);
      taken = true;
      GraphicsSettings.SetCustomShader(BuiltinShaderType.ScreenSpaceShadows, screen);
      GraphicsSettings.SetShaderMode(BuiltinShaderType.ScreenSpaceShadows, BuiltinShaderMode.UseCustom);
    }

    public void Give() {
      Back();
      if (!taken) return;
      taken = false;
      GraphicsSettings.SetCustomShader(BuiltinShaderType.ScreenSpaceShadows, shader);
      GraphicsSettings.SetShaderMode(BuiltinShaderType.ScreenSpaceShadows, mode);
    }

    // For the camera that is drawn next, before it is culled: the light's
    // shadow, and the side of Unity's map of it, texels. Outside of a camera's
    // drawing the light is always as others have set it.
    public void Change(Light sun, LightShadows to, int texels) {
      Back();
      light = sun;
      shadows = sun.shadows;
      resolution = sun.shadowCustomResolution;
      sun.shadows = to;
      sun.shadowCustomResolution = texels;
    }

    public void Back() {
      if (light != null) {
        light.shadows = shadows;
        light.shadowCustomResolution = resolution;
      }
      light = null;
    }
  }
}
