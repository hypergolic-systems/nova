using System;
using System.Collections.Generic;
using System.Globalization;
using UnityEngine;
using UnityEngine.Rendering;

namespace Nova.Client.Planet {

  // A gas giant's clouds as they are drawn: the material (Nova/GasGiant in
  // tools/gas-giant), the ball it is drawn on, and how far each wind has
  // carried its clouds at an instant. No type of KSP's here: the shader's
  // pictures are made with it too.
  //
  // Clouds do not flow, which would tear them to threads in time: the strip
  // about each jet turns as a whole, at the jet's speed, and between two jets
  // the shader goes over from one strip to the other. So the picture is a
  // function of the time alone, and as sound after a thousand years.
  public sealed class GasGiant {
    // The most the shader has room for.
    const int Jets = 16, Strips = 6, Moons = 3;
    // As in GasGiant.cginc.
    const double TileUp = 9.0;
    // The haze is not to be seen above this, in the planet's radii.
    public const float Top = 1.045f;

    struct Wind { public double Latitude, RadiansASecond; }

    // Its own after Wear.
    public Material Material { get; private set; }
    readonly List<Wind> jets = new List<Wind>(), strips = new List<Wind>();
    readonly Vector4[] jet = new Vector4[Jets], turn = new Vector4[Jets], strip = new Vector4[Strips], moon = new Vector4[Moons];
    static readonly int JetId = Shader.PropertyToID("_Jet"), TurnId = Shader.PropertyToID("_Turn"), StripId = Shader.PropertyToID("_Strip"), SunId = Shader.PropertyToID("_Sun"),
      CullId = Shader.PropertyToID("_Cull"), MoonId = Shader.PropertyToID("_Moon"), SunWideId = Shader.PropertyToID("_SunWide");
    double shownAt = double.NaN;
    CullMode cull = CullMode.Back;

    // `winds`: jool.txt, the bake's own.
    public GasGiant(Shader shader, Texture clouds, Texture storms, Texture detail, string winds, GasGiantLook look, double radiusM) {
      foreach (string line in winds.Split('\n')) {
        string[] f = line.Split('#')[0].Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
        if (f.Length < 3 || f[0] != "jet" && f[0] != "storms") continue;
        double latitude = double.Parse(f[1], CultureInfo.InvariantCulture) * Math.PI / 180.0, speed = double.Parse(f[2], CultureInfo.InvariantCulture);
        // A cap's jet blows round it at some way from the pole. A strip of
        // storms goes by its speed over the equator.
        double around = f[0] == "storms" ? 1.0 : Math.Max(Math.Cos(latitude), 0.2);
        (f[0] == "jet" ? jets : strips).Add(new Wind { Latitude = latitude, RadiansASecond = speed / (radiusM * around) });
      }
      if (jets.Count != Jets || strips.Count != Strips) throw new ArgumentException("a gas giant has " + Jets + " jets and " + Strips + " strips of storms, not " + jets.Count + " and " + strips.Count);
      Material = new Material(shader) { name = "Nova gas giant" };
      Material.SetTexture("_Base", clouds);
      Material.SetTexture("_Storms", storms);
      Material.SetTexture("_Detail", detail);
      look.Wear(Material);
      At(0.0);
    }

    // Stock's fader asks a renderer for its own material, and so makes a copy
    // of any it is given: that one is taken here, and is the one set from then on.
    public void Wear(Renderer r) {
      r.sharedMaterial = Material;
      Material = r.material;
      shownAt = double.NaN;
    }

    // `half`: half the Sun's width in the planet's sky, radians.
    public void Shaded(double half) => Material.SetFloat(SunWideId, (float)half);

    // A moon that may throw its shadow on the clouds: where it is from the
    // planet's centre, in its axes, and how big, in its radii.
    public void Moon(int i, Vector3 at, float radius) {
      if (i >= Moons) return;
      moon[i] = new Vector4(at.x, at.y, at.z, radius);
      Material.SetVectorArray(MoonId, moon);
    }

    // The clouds as they are at a time, s.
    public void At(double seconds) {
      if (seconds == shownAt) return;
      shownAt = seconds;
      for (int i = 0; i < Jets; i++) {
        double latitude = jets[i].Latitude, by = Carried(jets[i].RadiansASecond, seconds);
        // Whole tiles round the planet, and none beginning where another's does.
        jet[i] = new Vector4((float)latitude, (float)by, Mathf.Max(1f, (float)Math.Round(2.0 * Math.PI * TileUp * Math.Cos(latitude))), (float)(i * 0.618 % 1.0));
        turn[i] = new Vector4((float)Math.Cos(by), (float)Math.Sin(by), 0f, 0f);
      }
      for (int i = 0; i < Strips; i++) {
        double by = Carried(strips[i].RadiansASecond, seconds);
        strip[i] = new Vector4((float)strips[i].Latitude, (float)Math.Cos(by), (float)Math.Sin(by), 0f);
      }
      Material.SetVectorArray(JetId, jet);
      Material.SetVectorArray(TurnId, turn);
      Material.SetVectorArray(StripId, strip);
    }

    // Less than a turn, radians, worked out in double precision.
    public static double Carried(double radiansASecond, double seconds) {
      double turns = radiansASecond * seconds / (2.0 * Math.PI);
      return (turns - Math.Floor(turns)) * 2.0 * Math.PI;
    }

    // `sun`: toward it, in the planet's own axes. `eye`: the nearest camera's
    // distance from the centre, in radii.
    public void Seen(Vector3 sun, float strength, float eye) {
      Vector3 s = sun.normalized;
      Material.SetVector(SunId, new Vector4(s.x, s.y, s.z, strength));
      // Close by, the inside of the ball's far half: the near half would be
      // cut open by the camera, and then behind it.
      CullMode now = eye < 1.3f ? CullMode.Front : CullMode.Back;
      if (now != cull) Material.SetFloat(CullId, (float)(cull = now));
    }

    // A ball that holds all of `radius`, whose flat sides are outside it.
    public static Mesh Ball(float radius) {
      const int around = 96, up = 48;
      float r = radius / (Mathf.Cos(Mathf.PI / around) * Mathf.Cos(Mathf.PI / (2 * up)));
      var at = new List<Vector3>();
      var triangles = new List<int>();
      for (int j = 0; j <= up; j++) {
        float latitude = Mathf.PI * ((float)j / up - 0.5f);
        for (int i = 0; i <= around; i++) {
          float longitude = 2f * Mathf.PI * i / around;
          at.Add(new Vector3(Mathf.Cos(latitude) * Mathf.Cos(longitude), Mathf.Sin(latitude), Mathf.Cos(latitude) * Mathf.Sin(longitude)) * r);
        }
      }
      for (int j = 0; j < up; j++) for (int i = 0; i < around; i++) {
        int a = j * (around + 1) + i, b = a + 1, c = a + around + 1, d = c + 1;
        triangles.AddRange(new[] { a, c, b, b, c, d });
      }
      var mesh = new Mesh { name = "Nova gas giant" };
      mesh.SetVertices(at);
      mesh.SetTriangles(triangles, 0);
      mesh.RecalculateBounds();
      return mesh;
    }
  }
}
