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
    float strength;
    // Unity's own map of the Sun, while nothing is taken from it.
    const int Tiny = 64;
    static readonly int ScreenId = Shader.PropertyToID("_NovaScreen");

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
      Shader.SetGlobalVector(ScreenId, Vector4.zero);
      GraphicsSettings.SetCustomShader(BuiltinShaderType.ScreenSpaceShadows, shader);
      GraphicsSettings.SetShaderMode(BuiltinShaderType.ScreenSpaceShadows, mode);
    }

    // Before a camera is culled, what is changed for it alone: outside of a
    // camera's drawing the light is always as others have set it. For one of
    // KSP's in flight, with `share` of Unity's shadow beside that from the
    // maps, 0 to 1; `sees`: whether craft, which at 0 are all that the screen's
    // shadow is collected for.
    public void Flight(Light sun, float share, bool sees) {
      if (share > 0f) Change(sun, sun.shadows, sun.shadowCustomResolution, Mathf.Min(1f, 2f * share) * sun.shadowStrength);
      else Change(sun, sees ? sun.shadows : LightShadows.None, Tiny, sun.shadowStrength);
    }
    // The maps' part beside `share` of Unity's. Unity's shadow has the craft's
    // in it too: it comes in whole over the first half, and the maps' goes over
    // the second. So a craft's is as dark throughout, and where the two differ
    // it goes little by little.
    public static float Maps(float share) => Mathf.Clamp01(2f - 2f * share);
    // For one that draws a map: it needs no shadow of Unity's.
    public void Map(Light sun) => Change(sun, LightShadows.None, Tiny, sun.shadowStrength);

    // What the screen's shadow is collected from for the camera drawn next
    // (ScreenShadow.shader).
    public static void Collect(Light sun, bool flight, float share) {
      Vector3 way = -sun.transform.forward;
      Shader.SetGlobalVector(ScreenId, new Vector4(way.x, way.y, way.z, !flight ? 0f : share > 0f ? 2f : 1f));
    }

    void Change(Light sun, LightShadows to, int texels, float dark) {
      Back();
      light = sun;
      shadows = sun.shadows;
      resolution = sun.shadowCustomResolution;
      sun.shadows = to;
      strength = sun.shadowStrength;
      sun.shadowCustomResolution = texels;
      sun.shadowStrength = dark;
    }

    public void Back() {
      if (light != null) {
        light.shadows = shadows;
        light.shadowCustomResolution = resolution;
        light.shadowStrength = strength;
      }
      light = null;
    }
  }
}
