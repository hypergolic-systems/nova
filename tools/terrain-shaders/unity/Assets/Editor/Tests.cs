using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Nova.Client.Planet;
using Nova.Client.Viewer;
using UnityEngine;

// What the shader promises, on made-up ground.
public static class Tests {
  const int W = 256, LAYERS = 14;
  const double R = 600000, PERIOD = 12500;
  static readonly List<string> failures = new List<string>();

  // Distinct colours, linear.
  static Vector4[] Palette() {
    return Enumerable.Range(0, 8).Select(i => new Vector4(0.10f + 0.05f * i, 0.45f - 0.05f * i, 0.15f + 0.04f * (i % 3), 0)).ToArray();
  }

  // A square of ground about `centre` metres along x and z from a place far
  // from the planet's centre. `height` is of the place, not of the mesh.
  static Mesh Ground(double cx, double cz, float half, Func<double, double, double> height, Func<double, double, int> material, Func<double, double, double> parent = null) {
    const int n = 33;
    var p = new Vector3[n * n]; var normals = new Vector3[n * n]; var t = new List<int>();
    List<Vector4> a = new List<Vector4>(), b = new List<Vector4>(); var m = new List<Vector3>(); var lean = new List<Vector3>();
    Func<Func<double, double, double>, double, double, Vector3> normal = (f, x, z) => {
      double e = half / 16.0;
      return new Vector3((float)(-(f(x + e, z) - f(x - e, z)) / (2 * e)), 1, (float)(-(f(x, z + e) - f(x, z - e)) / (2 * e))).normalized;
    };
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
      double x = (i / 16.0 - 1) * half, z = (j / 16.0 - 1) * half, h = height(cx + x, cz + z);
      p[j * n + i] = new Vector3((float)x, (float)h, (float)z);
      normals[j * n + i] = normal(height, cx + x, cz + z);
      lean.Add(parent == null ? Vector3.zero : (normal(parent, cx + x, cz + z) - normals[j * n + i]) / 2);
      int k = material(cx + x, cz + z);
      a.Add(new Vector4(k == 0 ? 1 : 0, k == 1 ? 1 : 0, k == 2 ? 1 : 0, k == 3 ? 1 : 0));
      b.Add(new Vector4(k == 4 ? 1 : 0, k == 5 ? 1 : 0, k == 6 ? 1 : 0, k == 7 ? 1 : 0));
      m.Add(new Vector3(0, parent == null ? 0 : (float)(parent(cx + x, cz + z) - h), 0));
      if (i < n - 1 && j < n - 1) { int v = j * n + i; t.AddRange(new[] { v, v + n, v + 1, v + 1, v + n, v + n + 1 }); }
    }
    var mesh = new Mesh { vertices = p, normals = normals };
    mesh.SetUVs(0, a); mesh.SetUVs(1, b); mesh.SetUVs(2, m); mesh.SetUVs(3, lean); mesh.SetTriangles(t, 0);
    return mesh;
  }

  static float Wrap(double x) { return (float)(x - PERIOD * Math.Floor(x / PERIOD)); }
  // Where the test ground is on the planet: far along every axis.
  static readonly double[] Place = { 346410.7, 346410.3, 346409.9 };
  static Vector3 Offset(double cx, double cz) { return new Vector3(Wrap(Place[0] + cx), Wrap(Place[1]), Wrap(Place[2] + cz)); }
  static readonly Vector4 Up = new Vector4(0, 1, 0, (float)R);

  // Ground is lighter and darker by the patch, and one view holds few patches:
  // its colour is its mean over places far apart.
  const int PLACES = 24;
  static Color OverPlaces(Scene s, Mesh mesh, Vector3 up, int size = W, bool light = false) {
    Color sum = Color.clear;
    for (int k = 0; k < PLACES; k++) {
      float far = (float)R + k * 61717;
      var g = s.Patch(mesh, Vector3.zero, Offset(k * 1370, k * 2110), new Vector4(up.x, up.y, up.z, far), 0);
      sum += Mean(s.Shoot(size, size), light);
      UnityEngine.Object.DestroyImmediate(g.gameObject);
    }
    return sum / PLACES;
  }

  static Scene Lit() {
    var s = new Scene(Scene.Kerbin, Palette());
    s.sun.transform.rotation = Quaternion.Euler(35, 30, 0);
    return s;
  }
  static void Look(Scene s, Vector3 from, Vector3 at) {
    s.camera.transform.position = from;
    s.camera.transform.rotation = Quaternion.LookRotation(at - from, Vector3.up);
    s.camera.nearClipPlane = 0.3f;
    s.camera.farClipPlane = 500000;
  }

  // The mean and the worst difference of two pictures, in steps of 255.
  static float[] Apart(Texture2D x, Texture2D y) {
    Color32[] a = x.GetPixels32(), b = y.GetPixels32();
    double sum = 0; int worst = 0;
    for (int i = 0; i < a.Length; i++) {
      int d = Math.Max(Math.Abs(a[i].r - b[i].r), Math.Max(Math.Abs(a[i].g - b[i].g), Math.Abs(a[i].b - b[i].b)));
      sum += d; worst = Math.Max(worst, d);
    }
    return new[] { (float)(sum / a.Length), worst };
  }
  // `light`: of the light, as an eye far off takes it, not of its gamma.
  static Color Mean(Texture2D t, bool light = false) {
    var p = t.GetPixels();
    if (light) p = p.Select(c => c.linear).ToArray();
    return new Color(p.Average(c => c.r), p.Average(c => c.g), p.Average(c => c.b));
  }
  static double Spread(Texture2D t) {
    var p = t.GetPixels(); double m = p.Average(c => c.g);
    return Math.Sqrt(p.Average(c => (c.g - m) * (c.g - m)));
  }
  static void Check(string name, bool ok, string measured) {
    Debug.Log("NOVA " + (ok ? "ok     " : "FAILED ") + name + ": " + measured);
    if (!ok) failures.Add(name);
  }

  static double Hills(double x, double z) { return 1.5 * Math.Sin(x / 7) + 1.2 * Math.Cos(z / 9); }
  static int Mixed(double x, double z) { return x + 0.3 * z < 2 ? 0 : 3; }

  public static void All() {
    Debug.Log("NOVA testing on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    A_moved_origin_changes_nothing();
    Patches_meet_without_a_seam();
    Far_ground_is_the_palettes_colour();
    Uneven_weights_are_shares();
    Steep_ground_is_rock();
    Steep_is_measured_from_the_planets_up();
    Bumps_are_lit_from_their_own_side();
    A_morphed_patch_is_its_parent();
    A_faded_patch_shows_what_is_behind();
    Faded_ground_hides_the_ground_behind_it();
    Ground_that_has_gone_still_hides_the_sea();
    Near_ground_hides_far_ground_from_the_far_camera();
    Plain_ground_has_the_same_colour();
    Ground_casts_and_receives_shadow();
    Craft_throw_the_shadow_unity_gives_them();
    A_craft_s_shadow_crosses_the_join_of_the_cameras();
    A_craft_s_map_is_measured_by_what_it_draws();
    A_camera_that_is_not_ksp_s_has_unity_s_shadow();
    Unity_s_settings_come_back_as_they_were();
    One_shadow_fades_into_the_other();
    Lamps_light_the_ground();
    Ground_is_dark_when_the_sun_is_down();
    A_peak_sees_the_sun_longer();
    Haze_hides_what_is_far();
    Far_ground_meets_the_sky();
    Air_adds_nothing_where_there_is_none();
    Patches_keep_the_shares();
    No_repeat_shows_at_any_distance();
    No_distance_is_blurred();
    Two_grounds_make_no_third_colour();
    if (failures.Count > 0) throw new Exception(failures.Count + " failed: " + string.Join(", ", failures.ToArray()));
  }

  static void A_moved_origin_changes_nothing() {
    using (var s = Lit()) {
      s.Patch(Ground(0, 0, 30, Hills, Mixed), Vector3.zero, Offset(0, 0), Up, 0);
      Look(s, new Vector3(0, 4, -12), new Vector3(0, 0, 0));
      var before = s.Shoot(W, W);
      // As KSP's floating origin moves everything at once.
      s.root.transform.position = new Vector3(-1536, 512, 2304);
      var d = Apart(before, s.Shoot(W, W));
      Check("a moved origin changes nothing", Spread(before) > 0.02 && d[0] < 1.5f, "mean " + d[0] + ", worst " + d[1] + " of 255");
    }
  }

  // The join is where the wrapped offsets start again on both axes along the
  // ground, near a pole, so that the ground is level there. Seen from low
  // down, with the finest tiles, up to where only the widest are drawn.
  static void Patches_meet_without_a_seam() {
    double x0 = 2 * PERIOD, z0 = 3 * PERIOD, y0 = Math.Sqrt(R * R - x0 * x0 - z0 * z0);
    foreach (float high in new[] { 3f, 60f, 1500f, 8000f, 40000f }) {
      var seen = new List<Texture2D>();
      double half = high < 10 ? 16 : high * 1.3;
      foreach (int across in new[] { 1, 2 }) {
        using (var s = Lit()) {
          s.sun.shadows = LightShadows.None;
          for (int k = 0; k < across * across; k++) {
            double x = across == 1 ? 0 : (k % 2 * 2 - 1) * half, z = across == 1 ? 0 : (k / 2 * 2 - 1) * half;
            double cx = x0 + x, cz = z0 + z, w = Math.Sqrt(cx * cx + y0 * y0 + cz * cz);
            s.Patch(Ground(x, z, (float)(half * 2 / across), (a, b) => 0, (a, b) => 0), new Vector3((float)x, 0, (float)z),
              new Vector3(Wrap(cx), Wrap(y0), Wrap(cz)), new Vector4((float)(cx / w), (float)(y0 / w), (float)(cz / w), (float)w), 0);
          }
          Look(s, new Vector3(0.1f * high, high, -0.7f * high), Vector3.zero);
          seen.Add(s.Shoot(W, W));
        }
      }
      var d = Apart(seen[0], seen[1]);
      Check("patches meet without a seam from " + high + " m", Spread(seen[0]) > 0.01 && d[0] < 1.5f, "one patch against four: mean " + d[0] + ", worst " + d[1] + " of 255; contrast " + Spread(seen[0]).ToString("0.000"));
    }
  }

  // What differs from one pixel to the next, of the picture's own light, for
  // each of Kerbin's grounds, in even light (its colours) and in the Sun.
  static void No_distance_is_blurred() {
    foreach (bool sunlit in new[] { false, true }) for (int m = 0; m < 8; m++) {
      using (var s = Lit()) {
        s.sun.enabled = sunlit;
        s.sun.shadows = LightShadows.None;
        s.Ambient(sunlit ? 0.1f : 1);
        float least = 1, at = 0;
        var all = new List<string>();
        foreach (float high in new[] { 4f, 15f, 60f, 200f, 700f, 2500f, 9000f, 25000f }) {
          Look(s, new Vector3(0, high, -high), Vector3.zero);
          int k = m;
          var g = s.Patch(Ground(0, 0, high * 3, (x, z) => 0, (x, z) => k), Vector3.zero, Offset(0, 0), Up, 0);
          float fine = Fine(s.Shoot(2 * W, 2 * W));
          UnityEngine.Object.DestroyImmediate(g.gameObject);
          all.Add(high + " m " + fine.ToString("0.000"));
          if (fine < least) { least = fine; at = high; }
        }
        // Sand and snow are smooth, but not blank.
        float limit = m == 5 ? 0.004f : m == 3 || m == 6 ? 0.008f : 0.02f;
        Check("material " + m + (sunlit ? " in the Sun" : "") + " is sharp from every distance", least > limit, "least " + least + " from " + at + " m: " + string.Join(", ", all.ToArray()));
      }
    }
  }
  // Where one ground stops and another starts there is the one or the other or
  // what they mix to: never a green more vivid than the wood's by a beach, or
  // a purple among the rocks.
  static void Two_grounds_make_no_third_colour() {
    using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(1);
      const float high = 300;
      Func<Vector4, Vector4, float[]> greens = (w0, w1) => {
        var mesh = Ground(0, 0, high * 2, (x, z) => 0, (x, z) => 0);
        mesh.SetUVs(0, Enumerable.Repeat(w0, mesh.vertexCount).ToList());
        mesh.SetUVs(1, Enumerable.Repeat(w1, mesh.vertexCount).ToList());
        Look(s, new Vector3(0, high, 0), new Vector3(0, 0, 0.001f));
        var g = s.Patch(mesh, Vector3.zero, Offset(0, 0), Up, 0);
        var p = s.Shoot(2 * W, 2 * W).GetPixels().Select(c => 2 * c.g / (c.r + c.b + 0.01f)).OrderBy(x => x).ToArray();
        UnityEngine.Object.DestroyImmediate(g.gameObject);
        return new[] { p[p.Length / 200], p[p.Length - 1 - p.Length / 200] };
      };
      Func<int, float, int, float, float[]> of = (a, x, b, y) => {
        var w = new float[8]; w[a] += x; w[b] += y;
        return greens(new Vector4(w[0], w[1], w[2], w[3]), new Vector4(w[4], w[5], w[6], w[7]));
      };
      foreach (var two in new[] { new[] { 1, 6 }, new[] { 1, 4 }, new[] { 1, 7 }, new[] { 0, 4 }, new[] { 2, 3 } }) {
        float[] one = of(two[0], 1, two[0], 0), other = of(two[1], 1, two[1], 0);
        float low = Mathf.Min(one[0], other[0]), top = Mathf.Max(one[1], other[1]);
        foreach (float share in new[] { 0.2f, 0.35f, 0.65f, 0.8f }) {
          var mix = of(two[0], share, two[1], 1 - share);
          Check("materials " + two[0] + " and " + two[1] + " at " + share + " make no third colour", mix[0] > low * 0.95f && mix[1] < top * 1.05f,
            "green against red and blue " + mix[0] + " to " + mix[1] + ", of the two " + low + " to " + top);
        }
      }
    }
  }

  static float Fine(Texture2D t) {
    var p = t.GetPixels(); int w = t.width; double sum = 0, light = 0; int n = 0;
    for (int y = w / 4; y < 3 * w / 4; y++) for (int x = w / 4; x < 3 * w / 4; x++) {
      int i = y * w + x;
      sum += Math.Abs(p[i].g - p[i + 1].g) + Math.Abs(p[i].g - p[i + w].g); light += p[i].g; n++;
    }
    return (float)(sum / (2 * light));
  }

  static void Far_ground_is_the_palettes_colour() {
    using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(1);
      for (int k = 0; k < 8; k++) {
        foreach (float high in new[] { 300f, 20000f }) {
          int m = k;
          Look(s, new Vector3(0, high, 0), new Vector3(0, 0, 0.001f));
          var c = OverPlaces(s, Ground(0, 0, high * 2, (x, z) => 0, (x, z) => m), Vector3.up);
          var want = ((Color)Palette()[k]).gamma;
          float off = Mathf.Max(Mathf.Abs(c.r - want.r), Mathf.Abs(c.g - want.g), Mathf.Abs(c.b - want.b));
          Check("material " + k + " from " + high + " m is the palette's colour", off < 0.02f, "off by " + off);
        }
      }
    }
  }

  // The higher material shows through, in patches: over many of them the mean
  // of a blend is its shares' colour. In a picture as fine as a screen's: a
  // coarse one has the heights' mean in each pixel, and the larger share wins.
  static void Uneven_weights_are_shares() {
    using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(1);
      foreach (float high in new[] { 3f, 2000f }) {
        var seen = new List<Texture2D>();
        Color mean = Color.clear;
        foreach (float sum in new[] { 1f, 0.4f, 1.6f }) {
          var mesh = Ground(0, 0, high * 2, (x, z) => 0, (x, z) => 0);
          mesh.SetUVs(0, Enumerable.Repeat(new Vector4(0.7f * sum, 0, 0, 0), mesh.vertexCount).ToList());
          mesh.SetUVs(1, Enumerable.Repeat(new Vector4(0, 0, 0.3f * sum, 0), mesh.vertexCount).ToList());
          Look(s, new Vector3(0, high, 0), new Vector3(0, 0, 0.001f));
          if (sum == 0.4f) mean = OverPlaces(s, mesh, Vector3.up, 4 * W, true).gamma;
          var g = s.Patch(mesh, Vector3.zero, Offset(0, 0), Up, 0);
          seen.Add(s.Shoot(W, W));
          UnityEngine.Object.DestroyImmediate(g.gameObject);
        }
        float less = Apart(seen[0], seen[1])[0], more = Apart(seen[0], seen[2])[0];
        Check("weights need not sum to 1, from " + high + " m", less < 0.5f && more < 0.5f, "against a sum of 1: mean " + less + " at 0.4, " + more + " at 1.6, of 255");
        if (high < 1000) continue;
        var c = mean;
        var want = ((Color)(0.7f * Palette()[0] + 0.3f * Palette()[6])).gamma;
        float off = Mathf.Max(Mathf.Abs(c.r - want.r), Mathf.Abs(c.g - want.g), Mathf.Abs(c.b - want.b));
        Check("a blend from " + high + " m is its shares' colour", off < 0.02f, "off by " + off);
      }
    }
  }

  // The shader's own defaults, as nova_terrain::bake::ROCK_SHADE.
  static Color Rock(float upright) {
    float t = Mathf.Clamp01((0.84f - upright) / (0.84f - 0.36f));
    return ((Color)Palette()[4]) * Mathf.Lerp(1, 0.42f, t * t * (3 - 2 * t));
  }

  static void Steep_ground_is_rock() {
    using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(1);
      Look(s, new Vector3(0, 400, -400), Vector3.zero);
      var c = OverPlaces(s, Ground(0, 0, 500, (x, z) => 2 * z, (x, z) => 0), Vector3.up);
      var want = Rock(1 / Mathf.Sqrt(5)).gamma;
      Check("steep ground is rock", Mathf.Abs(c.r - want.r) < 0.02f && Mathf.Abs(c.g - want.g) < 0.02f, c + " for " + want);
    }
  }

  // One slope, on two places of the planet: level at the first, steep at the
  // second.
  static void Steep_is_measured_from_the_planets_up() {
    using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(1);
      var n = new Vector3(0, 1, -2).normalized;
      var got = new List<Color>();
      foreach (var up in new[] { n, new Vector3(0, 1, 2).normalized }) {
        Look(s, n * 500, Vector3.zero);
        got.Add(OverPlaces(s, Ground(0, 0, 500, (x, z) => 2 * z, (x, z) => 0), up));
      }
      Color own = ((Color)Palette()[0]).gamma, rock = Rock(-0.6f).gamma;
      Check("steep is measured from the planet's up", Mathf.Abs(got[0].g - own.g) < 0.02f && Mathf.Abs(got[1].g - rock.g) < 0.02f, "level " + got[0].g + " for " + own.g + ", steep " + got[1].g + " for " + rock.g);
    }
  }

  // On ground that faces each way along each axis: what the texture's own
  // height says is a slope towards a light is brighter under that light.
  static void Bumps_are_lit_from_their_own_side() {
    using (var s = Lit()) {
      s.sun.shadows = LightShadows.None;
      s.ground.SetFloatArray("_LayerOf", Enumerable.Repeat(4f, 8).ToArray());
      s.ground.SetVectorArray("_Palette", Enumerable.Repeat(new Vector4(0.2f, 0.2f, 0.2f, 0), 8).ToArray());
      var real = s.ground.GetTexture("_Albedo");
      var heights = Heights("04-rock-albedo.png");
      foreach (var n in new[] { Vector3.right, Vector3.left, Vector3.up, Vector3.down, Vector3.forward, Vector3.back }) {
        var turn = Quaternion.LookRotation(-n, Mathf.Abs(n.y) > 0.5f ? Vector3.forward : Vector3.up);
        // The mesh's up, y, to n.
        var lay = turn * Quaternion.Euler(-90, 0, 0);
        var mesh = Ground(0, 0, 8, (x, z) => 0, (x, z) => 0);
        mesh.vertices = mesh.vertices.Select(v => lay * v).ToArray();
        mesh.normals = mesh.normals.Select(v => lay * v).ToArray();
        mesh.RecalculateBounds();
        var g = s.Patch(mesh, Vector3.zero, Offset(0, 0), new Vector4(n.x, n.y, n.z, (float)R), 0);
        s.camera.transform.position = n * 5;
        s.camera.transform.rotation = turn;
        s.camera.nearClipPlane = 0.3f;

        s.ground.SetTexture("_Albedo", heights);
        s.ground.SetFloat("_Detail", 1); s.ground.SetFloat("_NormalStrength", 0);
        s.sun.enabled = false; s.Ambient(1);
        var height = s.Shoot(W, W);
        s.ground.SetTexture("_Albedo", real);
        s.ground.SetFloat("_Detail", 0); s.ground.SetFloat("_NormalStrength", 1);
        s.sun.enabled = true; s.Ambient(0);
        var alike = new List<double>();
        foreach (var side in new[] { turn * Vector3.right, turn * Vector3.up }) {
          var lit = new List<Texture2D>();
          foreach (int way in new[] { 1, -1 }) {
            s.sun.transform.rotation = Quaternion.LookRotation(-(side * way + n));
            lit.Add(s.Shoot(W, W));
          }
          alike.Add(LitSlope(height, lit[0], lit[1], alike.Count == 0 ? 1 : 0));
        }
        Check("bumps on ground facing " + n + " are lit from their own side", alike.All(a => a > 0.3), "alike " + alike[0].ToString("0.00") + " across, " + alike[1].ToString("0.00") + " up");
        UnityEngine.Object.DestroyImmediate(g.gameObject);
      }
      UnityEngine.Object.DestroyImmediate(heights);
    }
  }

  // An albedo array whose every layer shows the height of one texture.
  static Texture2DArray Heights(string file) {
    var png = new Texture2D(2, 2, TextureFormat.RGBA32, false, true);
    png.LoadImage(File.ReadAllBytes(Path.Combine(Environment.GetEnvironmentVariable("NOVA_TEXTURES"), file)));
    var p = png.GetPixels32().Select(c => new Color32(c.a, c.a, c.a, c.a)).ToArray();
    var all = new Texture2DArray(png.width, png.height, LAYERS, TextureFormat.RGBA32, true, true) { wrapMode = TextureWrapMode.Repeat, filterMode = FilterMode.Trilinear };
    for (int k = 0; k < LAYERS; k++) all.SetPixels32(p, k);
    all.Apply(true);
    UnityEngine.Object.DestroyImmediate(png);
    return all;
  }

  // How alike the fall of `height` along a picture's axis and the gain from
  // being lit from that axis's far side are, from -1 to 1.
  static double LitSlope(Texture2D height, Texture2D from, Texture2D against, int alongX) {
    Color32[] h = height.GetPixels32(), a = from.GetPixels32(), b = against.GetPixels32();
    int step = alongX == 1 ? 1 : W;
    double uu = 0, vv = 0, uv = 0;
    for (int y = 1; y < W - 1; y++) for (int x = 1; x < W - 1; x++) {
      int i = y * W + x;
      double u = h[i - step].g - h[i + step].g, v = a[i].g - b[i].g;
      uu += u * u; vv += v * v; uv += u * v;
    }
    return uv / Math.Sqrt(Math.Max(uu * vv, 1e-9));
  }

  static void A_morphed_patch_is_its_parent() {
    Func<double, double, double> parent = (x, z) => 3 * Math.Sin(x / 11);
    Texture2D morphed, itself;
    using (var s = Lit()) {
      // Lit, so that a wrong normal shows as well as a wrong place.
      Look(s, new Vector3(0, 9, -25), Vector3.zero);
      var a = s.Patch(Ground(0, 0, 30, (x, z) => 0, (x, z) => 0, parent), Vector3.zero, Offset(0, 0), Up, 1);
      morphed = s.Shoot(W, W);
      UnityEngine.Object.DestroyImmediate(a.gameObject);
      var mesh = Ground(0, 0, 30, parent, (x, z) => 0);
      s.Patch(mesh, Vector3.zero, Offset(0, 0), Up, 0);
      itself = s.Shoot(W, W);
    }
    var d = Apart(morphed, itself);
    Check("a morphed patch is where its parent is, and lit as it", d[0] < 0.5f, "mean " + d[0] + ", worst " + d[1] + " of 255");
  }

  static void A_faded_patch_shows_what_is_behind() {
    using (var s = Lit()) {
      s.camera.backgroundColor = new Color(0.2f, 0.4f, 0.6f);
      Look(s, new Vector3(0, 10, 0), new Vector3(0, 0, 0.001f));
      var behind = s.Shoot(W, W);
      s.Patch(Ground(0, 0, 60, (x, z) => 0, (x, z) => 3), Vector3.zero, Offset(0, 0), Up, 0);
      var lamp = s.Child("lamp").AddComponent<Light>();
      lamp.type = LightType.Point; lamp.range = 40; lamp.renderMode = LightRenderMode.ForcePixel;
      lamp.transform.localPosition = new Vector3(0, 5, 0);
      var full = s.Shoot(W, W);
      s.ground.SetFloat("_Opacity", 0);
      var none = Apart(behind, s.Shoot(W, W));
      s.ground.SetFloat("_Opacity", 0.5f);
      Color half = Mean(s.Shoot(W, W)), mid = (Mean(full) + Mean(behind)) / 2;
      Check("a faded patch shows what is behind", none[1] <= 1 && Mathf.Abs(half.g - mid.g) < 0.02f && Apart(behind, full)[0] > 10, "at 0 worst " + none[1] + "; at a half " + half.g + " for " + mid.g);
    }
  }

  // Half faded, one patch over another is as dense as one alone, whichever is
  // drawn first: a hill before the horizon, a skirt behind an edge.
  static void Faded_ground_hides_the_ground_behind_it() {
    using (var s = Lit()) {
      s.camera.backgroundColor = new Color(0.2f, 0.4f, 0.6f);
      s.sun.shadows = LightShadows.None;
      Look(s, new Vector3(0, 60, 0), new Vector3(0, 0, 0.001f));
      s.ground.SetFloat("_Opacity", 0.5f);
      var front = s.Patch(Ground(0, 0, 60, (x, z) => 0, (x, z) => 3), Vector3.zero, Offset(0, 0), Up, 0);
      s.Fading(front);
      var alone = s.Shoot(W, W);
      var behind = s.Patch(Ground(0, 0, 90, (x, z) => 0, (x, z) => 1), new Vector3(0, -8, 0), Offset(0, 0), Up, 0);
      s.Fading(behind);
      float worst = 0;
      foreach (var last in new[] { front, behind }) {
        var usual = last.sharedMaterials;
        var later = last.sharedMaterials;
        later[0] = new Material(s.ground) { renderQueue = s.ground.renderQueue + 1 };
        later[0].SetFloatArray("_LayerOf", Scene.Kerbin);
        later[0].SetVectorArray("_Palette", Palette());
        last.sharedMaterials = later;
        worst = Mathf.Max(worst, Apart(alone, s.Shoot(W, W))[1]);
        last.sharedMaterials = usual;
      }
      Check("faded ground hides the ground behind it", worst <= 1, "worst " + worst + " of 255");
    }
  }

  static void Ground_that_has_gone_still_hides_the_sea() {
    using (var s = Lit()) {
      s.camera.backgroundColor = new Color(0.2f, 0.4f, 0.6f);
      Look(s, new Vector3(0, 60, 0), new Vector3(0, 0, 0.001f));
      var globe = s.Shoot(W, W);
      s.Patch(Ground(0, 0, 90, (x, z) => 0, (x, z) => 1), new Vector3(0, -8, 0), Offset(0, 0), Up, 0);
      var sea = s.Shoot(W, W);
      s.Hiding(s.Patch(Ground(0, 0, 90, (x, z) => 0, (x, z) => 3), Vector3.zero, Offset(0, 0), Up, 0));
      float left = Apart(globe, s.Shoot(W, W))[1];
      Check("ground that has gone still hides the sea", left <= 1 && Apart(globe, sea)[0] > 10, "worst " + left + " of 255 from the globe behind");
    }
  }

  // As KSP draws: what is beyond 400 m, then what is nearer over it. The
  // depth leaves out of the first picture only what the second covers.
  static void Near_ground_hides_far_ground_from_the_far_camera() {
    using (var s = Lit()) {
      s.sun.shadows = LightShadows.None;
      Func<double, double, double> hills = (x, z) => 60 * Math.Sin(x / 90) * Math.Cos(z / 110) + (z > 300 ? (z - 300) * 0.4 : 0);
      var near = new List<Renderer>();
      for (int x = -1; x <= 1; x++) for (int z = 0; z <= 2; z++) near.Add(s.Patch(Ground(x * 600, z * 600, 300, hills, Mixed), new Vector3(x * 600, 0, z * 600), Offset(x * 600, z * 600), Up, 0));
      Look(s, new Vector3(20, 75, -200), new Vector3(0, 60, 400));
      s.camera.backgroundColor = Color.blue;
      Texture2D far, whole, nearOnly;
      s.KspShoot(W, W, out far, out whole, out nearOnly);
      foreach (var r in near) s.Fading(r);
      Texture2D far2, whole2, nearOnly2;
      s.KspShoot(W, W, out far2, out whole2, out nearOnly2);
      Color32[] f = far.GetPixels32(), f2 = far2.GetPixels32(), n = nearOnly.GetPixels32();
      Func<Color32, bool> none = c => c.b > 250 && c.r < 5;
      int covered = 0, spared = 0;
      for (int i = 0; i < f.Length; i++) if (!none(f[i]) && !none(n[i])) { covered++; if (none(f2[i])) spared++; }
      var d = Apart(whole, whole2);
      Check("near ground hides far ground from the far camera", d[1] <= 1 && covered > 1000 && spared > 0.95 * covered,
        "worst " + d[1] + " of 255 from the picture without; of " + covered + " pixels drawn twice " + spared + " are spared");
    }
  }

  static void Plain_ground_has_the_same_colour() {
    using (var s = Lit()) {
      s.sun.shadows = LightShadows.None;
      // Straight down on ground half one, half the other: the blend, too.
      foreach (float high in new[] { 60f, 2000f }) {
        var mesh = Ground(0, 0, high * 2, (x, z) => 0, (x, z) => x < 0 ? 0 : 3);
        Look(s, new Vector3(0, high, 0), new Vector3(0, 0, 0.001f));
        Color fine = OverPlaces(s, mesh, Vector3.up);
        s.ground.EnableKeyword("NOVA_PLAIN");
        Color plain = OverPlaces(s, mesh, Vector3.up);
        s.ground.DisableKeyword("NOVA_PLAIN");
        float off = Mathf.Max(Mathf.Abs(fine.r - plain.r), Mathf.Abs(fine.g - plain.g), Mathf.Abs(fine.b - plain.b));
        Check("plain ground has the same colour from " + high + " m", off < 0.02f, "off by " + off);
      }
    }
  }

  static void Ground_casts_and_receives_shadow() {
    using (var s = Lit()) {
      s.sun.transform.rotation = Quaternion.Euler(30, 90, 0);
      Func<double, double, double> ridge = (x, z) => 8 * Math.Exp(-(x + 10) * (x + 10) / 8);
      s.Patch(Ground(0, 0, 30, ridge, (x, z) => 0), Vector3.zero, Offset(0, 0), Up, 0);
      Look(s, new Vector3(-1, 12, 0), new Vector3(-1, 0, 0.001f));
      s.camera.fieldOfView = 20;
      var shaded = Mean(s.Shoot(W, W)).g;
      s.sun.shadows = LightShadows.None;
      var open = Mean(s.Shoot(W, W)).g;
      Check("ground casts and receives shadow", shaded < 0.6f * open, shaded + " in shadow, " + open + " with shadows off");
    }
  }

  // A pillar and a ball in the air over hills, as craft, seen from `from`. Their
  // shadow is Unity's, and after `Own` that of maps of their own as the client
  // makes them (ShadowMaps.cs).
  sealed class Craft : IDisposable {
    public readonly Scene s = Lit();
    public readonly GameObject pillar, ball;
    readonly Renderer ground;
    readonly SunShadow unitys = new SunShadow();
    ShadowMaps maps;
    // Whether the camera is one of KSP's for the flight; and whether one that
    // is not has the small map of Unity's that those have.
    public bool flight = true;
    public bool small;
    // Of Unity's shadow, beside the maps'.
    public float share;

    public Craft(Quaternion sun, Vector3 from) {
      s.sun.transform.rotation = sun;
      s.sun.shadowStrength = 0.8f;
      s.sun.shadowNormalBias = 0;
      ground = s.Patch(Ground(0, 0, 60, Hills, (x, z) => 0), Vector3.zero, Offset(0, 0), Up, 0);
      ground.shadowCastingMode = UnityEngine.Rendering.ShadowCastingMode.Off;
      s.Fading(ground);
      ground.gameObject.layer = 15;
      pillar = Thing(PrimitiveType.Cylinder, new Vector3(0, 4, 0), new Vector3(2, 3, 2));
      ball = Thing(PrimitiveType.Sphere, new Vector3(9, 9, 4), new Vector3(3, 3, 3));
      Look(s, from, new Vector3(3, 2, 2));
      QualitySettings.shadowDistance = 150;
    }

    public GameObject Thing(PrimitiveType kind, Vector3 at, Vector3 size) {
      var g = GameObject.CreatePrimitive(kind);
      g.transform.SetParent(s.root.transform, false);
      g.transform.position = at; g.transform.localScale = size;
      return g;
    }

    public void Own() {
      maps = new ShadowMaps(s.root.transform, s.craftShadow);
      maps.Maps.Add(new ShadowFit.Map(new Vec3(0, 4, 0), 10, 4));
      maps.Maps.Add(new ShadowFit.Map(new Vec3(9, 9, 4), 10, 2));
      Camera.onPreCull += Before;
      Camera.onPostRender += After;
      Share(0);
      unitys.Take(s.screenShadow);
      Draw();
    }

    public void Share(float to) {
      share = to;
      ground.receiveShadows = to > 0;
      s.ground.shader.maximumLOD = to > 0 ? 600 : 300;
    }

    public void HideGround() => ground.enabled = false;

    // The maps as things now stand.
    public void Draw() {
      maps.Make(~(1 << 15));
      for (int i = 0; i < maps.Maps.Count; i++) maps.Eye(i).Render();
    }

    // As CraftShadow.cs does before each camera.
    void Before(Camera c) {
      unitys.Back();
      if (c == maps.First) maps.Aim(s.sun, Vector3.up, true, 2000, SunShadow.Maps(share));
      if (c != s.camera) return;
      if (flight || small) unitys.Flight(s.sun, share, true);
      SunShadow.Collect(s.sun, flight, share);
    }
    void After(Camera c) => unitys.Back();

    public void Dispose() {
      if (maps != null) {
        Camera.onPreCull -= Before;
        Camera.onPostRender -= After;
        unitys.Give();
        s.ground.shader.maximumLOD = 600;
        maps.Stop();
      }
      QualitySettings.shadowDistance = 2000;
      s.Dispose();
    }
  }

  // A mod's camera on a craft, say: one craft's shadow on another.
  static void A_camera_that_is_not_ksp_s_has_unity_s_shadow() {
    using (var craft = new Craft(Quaternion.Euler(30, 100, 0), new Vector3(-6, 14, -22))) {
      craft.HideGround();
      craft.ball.transform.position = craft.pillar.transform.position + 5 * craft.s.sun.transform.forward;
      craft.ball.transform.localScale = 6 * Vector3.one;
      Texture2D unitys = craft.s.Shoot(W, W);
      craft.Own();
      craft.flight = false;
      Texture2D other = craft.s.Shoot(W, W);
      craft.small = true;
      float small = Apart(craft.s.Shoot(W, W), unitys)[0];
      var d = Apart(other, unitys);
      Check("a camera that is not KSP's has Unity's shadow whole", d[1] <= 1 && small > 0.1f, "apart by " + d[1] + " of 255 at worst; from the map KSP's have, by " + small + " in the mean");
    }
  }

  // From the maps to Unity's shadow: the craft's is there throughout, and that
  // of what has no map comes little by little. So goes what only the maps
  // have: Unity's is thinner than a craft, by its bias.
  static void One_shadow_fades_into_the_other() {
    var pictures = new List<Color32[]>();
    Color32[] none;
    using (var craft = new Craft(Quaternion.Euler(40, 100, 0), new Vector3(-6, 24, -32))) {
      // A building: on KSP's layer for them, which the maps do not draw.
      GameObject house = craft.Thing(PrimitiveType.Cube, new Vector3(-4, 4, 12), new Vector3(4, 8, 4));
      house.layer = 15;
      Scene s = craft.s;
      s.sun.shadowNormalBias = 2;
      Color32[] last = s.Shoot(2 * W, 2 * W).GetPixels32();
      s.sun.shadows = LightShadows.None;
      none = s.Shoot(2 * W, 2 * W).GetPixels32();
      s.sun.shadows = LightShadows.Soft;
      craft.Own();
      for (int k = 0; k < 8; k++) {
        craft.Share(k / 8f);
        craft.Draw();
        Texture2D t = s.Shoot(2 * W, 2 * W);
        if (Environment.GetEnvironmentVariable("NOVA_VIEWS") != null && k % 2 == 0) {
          Directory.CreateDirectory(Environment.GetEnvironmentVariable("NOVA_VIEWS"));
          File.WriteAllBytes(Environment.GetEnvironmentVariable("NOVA_VIEWS") + "/craft-shadow-fade-" + k + ".png", t.EncodeToPNG());
        }
        pictures.Add(t.GetPixels32());
      }
      pictures.Add(last);
    }
    Color32[] first = pictures[0], end = pictures[pictures.Count - 1];
    int craft_s = 0, blinks = 0, others = 0, back = 0, leaps = 0, open = 0, touched = 0, only = 0, jumps = 0;
    for (int i = 0; i < none.Length; i++) {
      if (none[i].g <= 40) continue;
      bool a = first[i].g < 0.7f * none[i].g, b = end[i].g < 0.7f * none[i].g;
      if (a && b) {
        craft_s++;
        if (pictures.Exists(p => p[i].g > Math.Max(first[i].g, end[i].g) + 2)) blinks++;
      } else if (b && first[i].g >= none[i].g - 1) {
        others++;
        for (int k = 1; k < pictures.Count; k++) {
          int step = pictures[k - 1][i].g - pictures[k][i].g;
          if (step < -2) back++;
          if (step > 0.35f * (none[i].g - end[i].g) + 2) leaps++;
        }
      } else if (a && end[i].g >= none[i].g - 1) {
        only++;
        for (int k = 1; k < pictures.Count; k++) {
          int step = pictures[k][i].g - pictures[k - 1][i].g;
          if (step < -2 || step > 0.35f * (none[i].g - first[i].g) + 2) jumps++;
        }
      } else if (first[i].g >= none[i].g - 1 && end[i].g >= none[i].g - 1) {
        open++;
        if (pictures.Exists(p => p[i].g < none[i].g - 2)) touched++;
      }
    }
    Check("one shadow fades into the other", craft_s > 200 && others > 500 && only > 100 && open > 5000 && jumps == 0 && blinks == 0 && back == 0 && leaps == 0 && touched == 0,
      craft_s + " pixels in the craft's, " + blinks + " blink; " + others + " in the other's, " + back + " steps back, " + leaps + " leaps; " + only + " in the maps' alone, " + jumps + " jumps; " + open + " in neither, " + touched + " touched");
  }

  // Whatever is done, and in whatever order.
  static void Unity_s_settings_come_back_as_they_were() {
    var screen = UnityEngine.Rendering.BuiltinShaderType.ScreenSpaceShadows;
    using (var s = Lit()) {
      Func<string> light = () => s.sun.shadows + ", " + s.sun.shadowStrength + ", " + s.sun.shadowCustomResolution;
      Func<string> all = () => light() + ", " + UnityEngine.Rendering.GraphicsSettings.GetShaderMode(screen) + ", " + UnityEngine.Rendering.GraphicsSettings.GetCustomShader(screen);
      var random = new System.Random(5);
      string wrong = null;
      try {
        foreach (var mode in new[] { UnityEngine.Rendering.BuiltinShaderMode.UseCustom, UnityEngine.Rendering.BuiltinShaderMode.UseBuiltin }) {
          // As KSP has it: a shader of its own there. And a mod's light.
          UnityEngine.Rendering.GraphicsSettings.SetCustomShader(screen, s.craftShadow);
          UnityEngine.Rendering.GraphicsSettings.SetShaderMode(screen, mode);
          s.sun.shadows = LightShadows.Hard; s.sun.shadowStrength = 0.7f; s.sun.shadowCustomResolution = 4096;
          string before = all(), lit = light();
          var unitys = new SunShadow();
          for (int k = 0; k < 500 && wrong == null; k++) {
            string did = "";
            for (int n = random.Next(8); n > 0; n--) switch (random.Next(4)) {
              case 0: unitys.Take(s.screenShadow); did += "take "; break;
              case 1: if (random.Next(2) == 0) unitys.Map(s.sun); else unitys.Flight(s.sun, random.Next(3) / 3f, random.Next(2) == 0); did += "change "; break;
              case 2: unitys.Give(); did += "give "; if (all() != before) wrong = did + "left " + all(); break;
              default: unitys.Back(); did += "back "; if (light() != lit) wrong = did + "left " + light(); break;
            }
            unitys.Give();
            if (all() != before) wrong = did + "left " + all() + ", not " + before;
          }
        }
      } finally {
        UnityEngine.Rendering.GraphicsSettings.SetCustomShader(screen, null);
        UnityEngine.Rendering.GraphicsSettings.SetShaderMode(screen, UnityEngine.Rendering.BuiltinShaderMode.UseBuiltin);
      }
      Check("Unity's settings come back as they were", wrong == null, wrong ?? "after 1000 orders of what is done to them");
    }
  }

  // An engine's plume, whose shader says nothing of its RenderType, must not
  // widen the map of its craft.
  static void A_craft_s_map_is_measured_by_what_it_draws() {
    using (var craft = new Craft(Quaternion.Euler(60, 100, 0), new Vector3(-6, 14, -22))) {
      craft.Own();
      craft.ball.SetActive(false);
      craft.Draw();
      Texture2D without = craft.s.Shoot(W, W);
      craft.ball.SetActive(true);
      var ball = craft.ball.GetComponent<Renderer>();
      foreach (string tags in new[] { "\"RenderType\"=\"Opaque\"", "\"RenderType\"=\"TransparentCutout\"", "\"RenderType\"=\"Transparent\" \"Queue\"=\"Transparent\"", "\"Queue\"=\"Transparent\" \"IgnoreProjector\"=\"True\"", "\"Queue\"=\"Geometry\"" }) {
        // Drawn as nothing, so that only its shadow tells.
        var shader = UnityEditor.ShaderUtil.CreateShaderAsset("Shader \"Hidden/Kind\" { Properties { _MainTex (\"\", 2D) = \"white\" {} _Cutoff (\"\", Float) = 0.5 } SubShader { Tags { " + tags + " } Pass { ColorMask 0 ZWrite Off } } }");
        ball.sharedMaterial = new Material(shader);
        craft.Draw();
        bool drawn = Apart(craft.s.Shoot(W, W), without)[1] > 20;
        Check("a map draws what it is measured by, of " + tags, drawn == ShadowMaps.Draws(ball.sharedMaterial), (drawn ? "drawn" : "not drawn") + ", " + (ShadowMaps.Draws(ball.sharedMaterial) ? "measured" : "not measured"));
      }
    }
  }

  static void Craft_throw_the_shadow_unity_gives_them() {
    foreach (float height in new[] { 60f, 25f, 6f }) {
      Texture2D unitys = null, none = null, own = null;
      using (var craft = new Craft(Quaternion.Euler(height, 100, 0), new Vector3(-6, 14, -22))) {
        Scene s = craft.s;
        unitys = s.Shoot(2 * W, 2 * W);
        s.sun.shadows = LightShadows.None;
        none = s.Shoot(2 * W, 2 * W);
        s.sun.shadows = LightShadows.Soft;
        craft.Own();
        own = s.Shoot(2 * W, 2 * W);
      }
      if (Environment.GetEnvironmentVariable("NOVA_VIEWS") != null) {
        Directory.CreateDirectory(Environment.GetEnvironmentVariable("NOVA_VIEWS"));
        File.WriteAllBytes(Environment.GetEnvironmentVariable("NOVA_VIEWS") + "/craft-shadow-" + height + "-unity.png", unitys.EncodeToPNG());
        File.WriteAllBytes(Environment.GetEnvironmentVariable("NOVA_VIEWS") + "/craft-shadow-" + height + "-own.png", own.EncodeToPNG());
      }
      Color32[] a = unitys.GetPixels32(), b = own.GetPixels32(), c = none.GetPixels32();
      int both = 0, one = 0;
      for (int i = 0; i < a.Length; i++) {
        bool inA = c[i].g > 40 && a[i].g < 0.7f * c[i].g, inB = c[i].g > 40 && b[i].g < 0.7f * c[i].g;
        if (inA && inB) both++; else if (inA != inB) one++;
      }
      Check("craft throw the shadow Unity gives them, the Sun " + height + " degrees up", both > 1000 && one < 0.12f * both, both + " pixels in both shadows, " + one + " in one of them");
    }
  }

  // KSP's two cameras: the shadow goes on from the one's picture to the other's.
  static void A_craft_s_shadow_crosses_the_join_of_the_cameras() {
    using (var craft = new Craft(Quaternion.Euler(25, 100, 0), new Vector3(-250, 160, -270))) {
      Scene s = craft.s;
      s.camera.fieldOfView = 5;
      s.sun.shadows = LightShadows.None;
      Texture2D none = s.Shoot(W, W), far, whole, near;
      s.sun.shadows = LightShadows.Soft;
      craft.Own();
      s.KspShoot(W, W, out far, out whole, out near);
      var d = Apart(whole, s.Shoot(W, W));
      Color32[] a = whole.GetPixels32(), b = none.GetPixels32();
      int dark = Enumerable.Range(0, a.Length).Count(i => b[i].g > 40 && a[i].g < 0.7f * b[i].g);
      Check("a craft's shadow is the same through KSP's two cameras as through one", d[0] < 0.2f && dark > 200, "apart by " + d[0] + " of 255 in the mean, " + d[1] + " at worst; " + dark + " pixels in shadow");
    }
  }

  static void Lamps_light_the_ground() {
    using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(0);
      s.Patch(Ground(0, 0, 30, (x, z) => 0, (x, z) => 0), Vector3.zero, Offset(0, 0), Up, 0);
      Look(s, new Vector3(0, 8, 0), new Vector3(0, 0, 0.001f));
      float dark = Mean(s.Shoot(W, W)).g;
      var lamp = s.Child("lamp").AddComponent<Light>();
      lamp.type = LightType.Point; lamp.range = 25;
      lamp.transform.localPosition = new Vector3(0, 4, 0);
      var got = new List<float>();
      foreach (var mode in new[] { LightRenderMode.ForcePixel, LightRenderMode.ForceVertex }) {
        lamp.renderMode = mode;
        got.Add(Mean(s.Shoot(W, W)).g);
      }
      Check("lamps light the ground", dark < 0.01f && got.All(g => g > 0.05f), "dark " + dark + ", by pixel " + got[0] + ", by vertex " + got[1]);
    }
  }

  static void Ground_is_dark_when_the_sun_is_down() {
    using (var s = Lit()) {
      s.Ambient(0);
      // A slope that faces a Sun ten degrees below the horizon.
      s.sun.shadows = LightShadows.None;
      s.sun.transform.rotation = Quaternion.Euler(-10, 180, 0);
      s.Patch(Ground(0, 0, 30, (x, z) => -0.5 * z, (x, z) => 0), Vector3.zero, Offset(0, 0), Up, 0);
      Look(s, new Vector3(0, 8, 0), new Vector3(0, 0, 0.001f));
      float down = Mean(s.Shoot(W, W)).g;
      s.sun.transform.rotation = Quaternion.Euler(10, 180, 0);
      float up = Mean(s.Shoot(W, W)).g;
      Check("ground is dark when the Sun is down", down < 0.005f && up > 0.1f, down + " below, " + up + " above");
    }
  }

  // From 5 km up on a planet of 600 km the horizon is 7.4 degrees down.
  static void A_peak_sees_the_sun_longer() {
    using (var s = Lit()) {
      s.Ambient(0);
      s.sun.shadows = LightShadows.None;
      s.ground.SetFloat("_PlanetRadius", (float)R);
      // A slope that faces the Sun.
      var mesh = Ground(0, 0, 30, (x, z) => -0.5 * z, (x, z) => 0);
      Look(s, new Vector3(0, 8, 0), new Vector3(0, 0, 0.001f));
      Func<float, float, float> seen = (up, below) => {
        s.sun.transform.rotation = Quaternion.Euler(-below, 180, 0);
        var g = s.Patch(mesh, Vector3.zero, Offset(0, 0), new Vector4(0, 1, 0, (float)R + up), 0);
        float c = Mean(s.Shoot(W, W)).g;
        UnityEngine.Object.DestroyImmediate(g.gameObject);
        return c;
      };
      float peak = seen(5000, 5), shore = seen(0, 5), night = seen(5000, 12);
      Check("a peak sees the Sun longer", peak > 0.1f && shore < 0.005f && night < 0.005f, "Sun 5 degrees down: " + peak + " at 5 km, " + shore + " at the shore; 12 degrees down: " + night + " at 5 km");
    }
  }

  static void Haze_hides_what_is_far() {
    using (var s = Lit()) {
      s.sun.transform.rotation = Quaternion.Euler(90, 0, 0);
      s.ground.SetFloat("_PlanetRadius", (float)R);
      s.Patch(Ground(0, 0, 40000, (x, z) => 0, (x, z) => 1), Vector3.zero, Offset(0, 0), Up, 0);
      // Ground only, no sky.
      Look(s, new Vector3(0, 500, -30000), new Vector3(0, 0, 0));
      s.camera.fieldOfView = 0.5f;
      var clear = Mean(s.Shoot(W, W));
      s.ground.SetFloat("_HazeDensity", 1e-3f);
      Color thick = Mean(s.Shoot(W, W)), haze = s.ground.GetColor("_HazeColour");
      Check("haze hides what is far", Mathf.Abs(thick.b - haze.b) < 0.03f && Mathf.Abs(clear.b - haze.b) > 0.1f, "clear " + clear + ", hazy " + thick);
    }
  }

  // From high up black ground at the horizon is the sky just over it, at any
  // hour and toward the Sun and away; and the nearer the ground, the less of
  // it is air.
  static void Far_ground_meets_the_sky() {
    foreach (float high in new[] { 60f, 12f, 1f }) foreach (float turn in new[] { 0f, 90f, 180f }) {
      using (var s = Lit()) {
        var toSun = Quaternion.AngleAxis(turn, Vector3.up) * Quaternion.AngleAxis(-high, Vector3.right) * Vector3.forward;
        s.sun.transform.rotation = Quaternion.LookRotation(-toSun);
        s.ground.SetVectorArray("_Palette", new Vector4[8]);
        s.ground.SetFloat("_PlanetRadius", (float)R);
        s.Air("Kerbin", (float)R);
        // As round as the planet.
        s.Patch(Ground(0, 0, 400000, (x, z) => Math.Sqrt(R * R - x * x - z * z) - R, (x, z) => 0), Vector3.zero, Offset(0, 0), Up, 0);
        const float eye = 12000;
        s.camera.farClipPlane = 1e6f;
        s.camera.nearClipPlane = 100;
        float dip = Mathf.Acos((float)(R / (R + eye))) * Mathf.Rad2Deg;
        Look(s, new Vector3(0, eye, 0), new Vector3(0, eye - Mathf.Tan(dip * Mathf.Deg2Rad) * 1000, 1000));
        s.Sky(Vector3.up, (float)R + eye, toSun);
        s.camera.fieldOfView = 1;
        var t = s.Shoot(W, W);
        Func<float, Color> row = y => t.GetPixel(W / 2, (int)(W * y));
        Color ground = row(0.44f), sky = row(0.56f), near = row(0.02f);
        float off = Mathf.Max(Mathf.Abs(ground.r - sky.r), Mathf.Abs(ground.g - sky.g), Mathf.Abs(ground.b - sky.b));
        Check("ground from 12 km is near the colour of the sky at the horizon, Sun " + high + " up and " + turn + " aside", off < 0.2f && sky.g > 0.2f && near.r <= ground.r + 0.01f, "ground " + ground + ", sky " + sky + ", nearer " + near);
      }
    }
  }

  static void Air_adds_nothing_where_there_is_none() {
    using (var s = Lit()) {
      s.ground.SetFloat("_PlanetRadius", (float)R);
      s.ground.SetVectorArray("_Palette", new Vector4[8]);
      s.Patch(Ground(0, 0, 40000, (x, z) => 0, (x, z) => 1), Vector3.zero, Offset(0, 0), Up, 0);
      Look(s, new Vector3(0, 500, -30000), Vector3.zero);
      s.camera.fieldOfView = 0.5f;
      float without = Mean(s.Shoot(W, W)).b;
      s.Air("Kerbin", (float)R);
      float with = Mean(s.Shoot(W, W)).b;
      Check("air shows only where there is some", without < 0.01f && with > 0.1f, "blue " + without + " without, " + with + " with");
    }
  }

  // Grass and woods in patches are as much of each as blended, so that far
  // ground and the globe are the same in the mean, and no washed out ones.
  static void Patches_keep_the_shares() {
    foreach (float share in new[] { 0.2f, 0.5f, 0.8f }) using (var s = Lit()) {
      s.sun.enabled = false;
      s.Ambient(1);
      var mesh = Ground(0, 0, 5000, (x, z) => 0, (x, z) => 0);
      mesh.SetUVs(0, Enumerable.Repeat(new Vector4(1 - share, share, 0, 0), mesh.vertexCount).ToList());
      Look(s, new Vector3(0, 2500, 0), new Vector3(0, 0, 0.001f));
      // One is light, the other dark.
      var two = new Vector4[8];
      two[0] = Vector4.one * 0.5f;
      s.ground.SetVectorArray("_Palette", two);
      s.Patch(mesh, Vector3.zero, Offset(0, 0), Up, 0);
      Func<double[]> seen = () => {
        var c = s.Shoot(W, W).GetPixels();
        double mean = c.Average(p => (double)p.linear.g), spread = Math.Sqrt(c.Average(p => (p.linear.g - mean) * (p.linear.g - mean)));
        return new[] { mean, spread };
      };
      // Only the shader for weak cards draws them.
      s.ground.EnableKeyword("NOVA_PLAIN");
      var blended = seen();
      s.ground.SetFloat("_Patches", 1);
      var patched = seen();
      Check("patches of " + share + " woods are " + share + " woods", Math.Abs(patched[0] - blended[0]) < 0.04 && patched[1] > blended[1], "light " + patched[0] + " for " + blended[0] + ", spread " + patched[1] + " for " + blended[1]);
    }
  }

  // Seen from straight above, the ground moved by any tile it might repeat by
  // is not the same picture.
  static void No_repeat_shows_at_any_distance() {
    using (var s = Lit()) {
      s.sun.shadows = LightShadows.None;
      foreach (float high in new[] { 2f, 9f, 40f, 200f, 1000f, 5000f, 20000f, 50000f }) {
        var g = s.Patch(Ground(0, 0, high * 2, (x, z) => 0, (x, z) => 0), Vector3.zero, Offset(0, 0), Up, 0);
        Look(s, new Vector3(0, high, 0), new Vector3(0, 0, 0.001f));
        s.camera.fieldOfView = 55;
        var t = s.Shoot(W, W);
        double worst = Likeness(t);
        Check("no repeat shows from " + high + " m", worst < 0.6, "at most " + worst.ToString("0.00") + " alike when moved; contrast " + Spread(t).ToString("0.000"));
        UnityEngine.Object.DestroyImmediate(g.gameObject);
      }
    }
  }

  // The most a picture agrees with itself moved by 24 to 160 pixels: 1 is a
  // perfect repeat. On a quarter of the pixels.
  static double Likeness(Texture2D t) {
    var p = t.GetPixels32().Select(c => (double)c.g).ToArray();
    double best = 0;
    for (int dy = -160; dy <= 160; dy += 1) for (int dx = 0; dx <= 160; dx += 1) {
      if (dx * dx + dy * dy < 24 * 24) continue;
      double a = 0, b = 0, aa = 0, bb = 0, ab = 0; int n = 0;
      for (int y = Math.Max(0, -dy); y < Math.Min(W, W - dy); y += 5) for (int x = 0; x < W - dx; x += 5) {
        double u = p[y * W + x], v = p[(y + dy) * W + x + dx];
        a += u; b += v; aa += u * u; bb += v * v; ab += u * v; n++;
      }
      double c = (ab - a * b / n) / Math.Sqrt(Math.Max((aa - a * a / n) * (bb - b * b / n), 1e-9));
      if (n > 200) best = Math.Max(best, c);
    }
    return best;
  }
}
