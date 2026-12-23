using System;
using System.Collections.Generic;
using System.Linq;
using Nova.Client.Planet;
using UnityEngine;

// What the sea's shaders promise, on made-up ground.
public static class SeaTests {
  const int W = 256;
  const double R = 600000, PERIOD = 12500;
  static readonly List<string> failures = new List<string>();
  static void Check(string name, bool ok, string measured) {
    Debug.Log("NOVA " + (ok ? "ok     " : "FAILED ") + name + ": " + measured);
    if (!ok) failures.Add(name);
  }

  public static void All() {
    Debug.Log("NOVA testing the sea on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    Stand();
    The_tiles_are_the_clients_waves();
    Sea_is_drawn_over_sea_and_nowhere_else();
    The_shore_is_where_the_ground_meets_the_level();
    Patches_of_all_sizes_leave_no_gap();
    Patches_meet_without_a_seam();
    Nothing_jumps_where_planes_change_places();
    A_moved_origin_changes_nothing();
    Two_cameras_see_what_one_does();
    Nothing_shows_from_beyond_the_horizon();
    Fading_it_shows_the_globe_and_not_its_bed();
    Nothing_flickers_from_a_height();
    Waves_move_near_the_eye();
    No_repeat_shows();
    From_above_it_is_the_globes_sea();
    Dark_at_night();
    The_sky_is_mirrored_after_sunset();
    The_Sun_glints();
    Shallows_are_clear_and_the_deep_is_not();
    From_inside_it_is_whole();
    Samples_are_as_many_as_said();
    if (failures.Count > 0) throw new Exception(failures.Count + " failed: " + string.Join(", ", failures.ToArray()));
  }

  // ---- A made-up planet: level ground near a place some way from a pole,
  // where the wrapped offsets start again on both axes along it.

  static double X0, Y0, Z0;
  static Vector3 UpHere;
  // Where it is on the planet decides how many planes the waves are laid on:
  // one, two, and in the band where two of them change places.
  static void Stand(int planes = 1) { Stand((planes == 1 ? 2 : planes == 2 ? 34 : 28) * PERIOD, (planes == 3 ? 28 : 3) * PERIOD); }
  static void Stand(double x, double z) {
    X0 = x;
    Z0 = z;
    Y0 = Math.Sqrt(R * R - X0 * X0 - Z0 * Z0);
    UpHere = new Vector3((float)(X0 / R), (float)(Y0 / R), (float)(Z0 / R));
  }
  static float Wrap(double x) { return (float)(x - PERIOD * Math.Floor(x / PERIOD)); }

  // A patch as nova-terrain-ffi makes one: 33 by 33 vertices on the sphere,
  // then its four skirts. `bed` is the ground above the level.
  static void Patch(Scene s, SeaScene sea, double cx, double cz, double half, Func<double, double, double> bed, bool ground = false) {
    Func<double, double, double[]> on = (x, z) => {
      double gx = X0 + x, gz = Z0 + z, l = Math.Sqrt(gx * gx + Y0 * Y0 + gz * gz), k = (R + bed(x, z)) / l;
      return new[] { gx * k, Y0 * k, gz * k };
    };
    double[] c = on(cx, cz);
    double w = Math.Sqrt(c[0] * c[0] + c[1] * c[1] + c[2] * c[2]);
    var up = new Vector3((float)(c[0] / w), (float)(c[1] / w), (float)(c[2] / w));
    const int n = 33;
    var p = new List<Vector3>(); var t = new List<int>();
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
      double[] v = on(cx + (i / 16.0 - 1) * half, cz + (j / 16.0 - 1) * half);
      p.Add(new Vector3((float)(v[0] - c[0]), (float)(v[1] - c[1]), (float)(v[2] - c[2])));
      if (i < n - 1 && j < n - 1) { int k = j * n + i; t.AddRange(new[] { k, k + n, k + 1, k + 1, k + n, k + n + 1 }); }
    }
    for (int side = 0; side < 4; side++) {
      int first = p.Count;
      for (int k = 0; k < n; k++) {
        int top = side == 0 ? k * n : side == 1 ? k * n + n - 1 : side == 2 ? k : n * (n - 1) + k;
        p.Add(p[top] - up * (float)(half / 8));
        if (k == 0) continue;
        int back = side == 0 ? (k - 1) * n : side == 1 ? (k - 1) * n + n - 1 : side == 2 ? k - 1 : n * (n - 1) + k - 1;
        t.AddRange(new[] { back, top, first + k - 1, top, first + k, first + k - 1, top, back, first + k - 1, first + k, top, first + k - 1 });
      }
    }
    var mesh = new Mesh { vertices = p.ToArray(), normals = Enumerable.Repeat(up, p.Count).ToArray() };
    mesh.SetUVs(0, Enumerable.Repeat(new Vector4(1, 0, 0, 0), p.Count).ToList());
    mesh.SetUVs(1, Enumerable.Repeat(Vector4.zero, p.Count).ToList());
    mesh.SetUVs(2, Enumerable.Repeat(Vector3.zero, p.Count).ToList());
    mesh.SetTriangles(t, 0);
    // As Sea.cs has it: with the level over the ground.
    var held = mesh.bounds;
    double highest = double.MinValue;
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
      double x = cx + (i / 16.0 - 1) * half, z = cz + (j / 16.0 - 1) * half, gx = X0 + x, gz = Z0 + z, k = R / Math.Sqrt(gx * gx + Y0 * Y0 + gz * gz);
      held.Encapsulate(new Vector3((float)(gx * k - c[0]), (float)(Y0 * k - c[1]), (float)(gz * k - c[2])));
      highest = Math.Max(highest, bed(x, z));
    }
    held.Expand(4);
    mesh.bounds = held;
    var at = Place(c[0], c[1], c[2]);
    var offset = new Vector3(Wrap(c[0]), Wrap(c[1]), Wrap(c[2]));
    var up4 = new Vector4(up.x, up.y, up.z, (float)w);
    if (sea != null) sea.Over(mesh, at, offset, up4, (float)(w - R), 0, highest < -20);
    if (ground) s.Patch(mesh, at, offset, up4, 0);
  }
  // About the level place in the middle.
  static Vector3 Place(double x, double y, double z) { return new Vector3((float)(x - X0), (float)(y - Y0), (float)(z - Z0)); }

  static Scene Lit(float high = 40) {
    var s = new Scene(Scene.Kerbin, Enumerable.Repeat(new Vector4(0.5f, 0, 0, 0), 8).ToArray());
    s.ground.SetFloat("_PlanetRadius", (float)R);
    s.sun.transform.rotation = Quaternion.Euler(high, 30, 0);
    s.sun.shadows = LightShadows.None;
    s.camera.backgroundColor = Color.red;
    return s;
  }
  // From `high` metres over the middle, `down` degrees under level.
  static void Look(Scene s, float high, float down) {
    s.camera.transform.position = UpHere * high;
    s.camera.transform.rotation = Quaternion.FromToRotation(Vector3.up, UpHere) * Quaternion.AngleAxis(down, Vector3.right);
    s.camera.fieldOfView = 60;
    s.camera.nearClipPlane = Mathf.Max(0.2f, high * 0.05f);
    s.camera.farClipPlane = 700000;
  }

  static float[] Apart(Texture2D x, Texture2D y) {
    Color32[] a = x.GetPixels32(), b = y.GetPixels32();
    double sum = 0; int worst = 0;
    for (int i = 0; i < a.Length; i++) {
      int d = Math.Max(Math.Abs(a[i].r - b[i].r), Math.Max(Math.Abs(a[i].g - b[i].g), Math.Abs(a[i].b - b[i].b)));
      sum += d; worst = Math.Max(worst, d);
    }
    return new[] { (float)(sum / a.Length), worst };
  }
  static Color Mean(Texture2D t) { var p = t.GetPixels(); return new Color(p.Average(c => c.r), p.Average(c => c.g), p.Average(c => c.b)); }
  // The background, which nothing of the sea looks like.
  static bool Bare(Color32 c) { return c.r > 200 && c.g < 30 && c.b < 30; }

  // ---- The waves

  static void The_tiles_are_the_clients_waves() {
    using (var s = Lit()) using (var sea = new SeaScene(s)) foreach (double t in new[] { 0.0, 12.34, 1e9 + 0.5 }) {
      sea.At(t);
      for (int i = 0; i < 3; i++) {
        var tile = SeaWaves.Tiles[i];
        int n = tile.Pixels;
        var read = new Texture2D(n, n, TextureFormat.RGBAFloat, false, true);
        RenderTexture.active = sea.tiles[i];
        read.ReadPixels(new Rect(0, 0, n, n), 0, 0);
        RenderTexture.active = null;
        double off = 0, slope = 0, rms = 0, square = 0;
        for (int y = 3; y < n; y += n / 16) for (int x = 5; x < n; x += n / 16) {
          double su, sv, h = SeaWaves.Height(tile, (x + 0.5) / n, (y + 0.5) / n, t, out su, out sv);
          var c = read.GetPixel(x, y);
          off = Math.Max(off, Math.Abs(c.r - h)); slope = Math.Max(slope, Math.Max(Math.Abs(c.g - su), Math.Abs(c.b - sv)));
          rms = Math.Max(rms, Math.Abs(h));
        }
        foreach (var c in read.GetPixels()) square += c.a;
        square /= n * n;
        Check("tile " + i + " is the client's waves after " + t + " s", off < 0.01 * rms && slope < 0.004, "heights to " + off.ToString("G2") + " m of " + rms.ToString("0.000") + ", slopes to " + slope.ToString("G2"));
        double said = SeaWaves.MeanSquareSlope(tile);
        Check("tile " + i + "'s roughness is what is said of it", Math.Abs(square / said - 1) < 0.25, square.ToString("G3") + " for " + said.ToString("G3"));
      }
    }
  }

  // ---- Where it is

  static void Sea_is_drawn_over_sea_and_nowhere_else() {
    foreach (float high in new[] { 2f, 300f, 20000f }) {
      double half = high < 10 ? 60 : high * 2;
      foreach (double bed in new[] { -3000.0, -30, -1.5, 1, 40 }) {
        if (bed > high * 0.5) continue;
        using (var s = Lit()) using (var sea = new SeaScene(s)) {
          for (int k = 0; k < 4; k++) Patch(s, sea, (k % 2 - 0.5) * half, (k / 2 - 0.5) * half, half / 2, (x, z) => bed);
          s.camera.transform.position = UpHere * high;
          Look(s, high, 90);
          int bare = s.Shoot(W, W).GetPixels32().Count(c => c.r > 252 && c.g < 3);
          Check("from " + high + " m over ground at " + bed + " m " + (bed < 0 ? "all is sea" : "there is no sea"), bed < 0 ? bare == 0 : bare == W * W, bare + " of " + W * W + " pixels without");
        }
      }
    }
  }

  // Ground falling 1 in 12 along x: the sea begins at x = 0, but for what
  // the waves bring.
  static void The_shore_is_where_the_ground_meets_the_level() {
    foreach (float high in new[] { 60f, 3000f, 30000f }) {
      using (var s = Lit()) using (var sea = new SeaScene(s)) {
        double half = high * 0.7;
        for (int k = 0; k < 4; k++) Patch(s, sea, (k % 2 - 0.5) * half * 2, (k / 2 - 0.5) * half * 2, half, (x, z) => -x / 12);
        Look(s, high, 90);
        var worst = 0f;
        var pixels = s.Shoot(W, W).GetPixels32();
        float metres = 2 * high * Mathf.Tan(30 * Mathf.Deg2Rad) / W;
        for (int j = 0; j < W; j += 3) {
          // The last pixel with nothing at all of the sea on it.
          int i = W - 1;
          while (i >= 0 && pixels[j * W + i].r < 254) i--;
          worst = Mathf.Max(worst, Mathf.Abs((i + 1 - W / 2) * metres));
        }
        // A wave of 0.35 m reaches 4.2 m of such a beach.
        Check("from " + high + " m the shore is where the ground meets the level", worst < 4.2f + 2 * metres, "at most " + worst + " m off; a pixel is " + metres + " m");
      }
    }
  }

  // Beside each other patches two levels apart, as the client's tree allows;
  // the bed is not drawn, so any gap is red.
  static void Patches_of_all_sizes_leave_no_gap() {
    foreach (float high in new[] { 1.5f, 12f, 150f, 2500f }) {
      double fine = Math.Max(36, high * 0.6);
      using (var s = Lit()) using (var sea = new SeaScene(s)) {
        Func<double, double, double> bed = (x, z) => -200;
        // Coarse ones round a middle cut four times finer.
        for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
          double big = fine * 4;
          if (i != 0 || j != 0) { Patch(s, sea, i * big * 2, j * big * 2, big, bed); continue; }
          for (int b = 0; b < 4; b++) for (int a = 0; a < 4; a++) Patch(s, sea, (a * 2 - 3) * fine, (b * 2 - 3) * fine, fine, bed);
        }
        int bare = 0;
        for (int k = 0; k < 6; k++) {
          sea.At(k * 1.7);
          Look(s, high, 40 + 9 * k);
          s.camera.fieldOfView = 50;
          bare += s.Shoot(512, 512).GetPixels32().Count(c => c.r > 150 && c.g < 60);
        }
        Check("patches of two sizes leave no gap, from " + high + " m", bare == 0, bare + " pixels see through");
      }
    }
  }

  static void Patches_meet_without_a_seam() {
    foreach (float high in new[] { 3f, 60f, 1500f, 8000f, 40000f }) {
      var seen = new List<Texture2D>();
      // The four are cut as finely as the one is: only the join differs.
      double half = Math.Max(40, high * 1.3);
      foreach (int across in new[] { 1, 2 }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
        sea.At(5);
        for (int k = 0; k < across * across; k++)
          Patch(s, sea, across == 1 ? 0 : (k % 2 * 2 - 1) * half, across == 1 ? 0 : (k / 2 * 2 - 1) * half, half * 2 / across, (x, z) => -20 - x / half * 15);
        Look(s, high, 65);
        s.camera.fieldOfView = 40;
        seen.Add(s.Shoot(W, W));
      }
      var d = Apart(seen[0], seen[1]);
      // Near the eye the two are cut differently, and waves are what is cut.
      Check("patches meet without a seam from " + high + " m", d[0] < (high < 100 ? 6 : 1.5f), "one patch against four: mean " + d[0] + ", worst " + d[1] + " of 255");
    }
  }

  // Straight down on a line where the waves' planes change places: the shader
  // shares the waves between them by the client's rule, and one pixel's
  // shares are the next one's. (But for a few metres at the eight places
  // where all three are the same.)
  static void Nothing_jumps_where_planes_change_places() {
    double c = Math.Sqrt(1.0 / 3);
    var lines = new[] {
      new { name = "the first and the second", x = 0.70, z = Math.Sqrt(1 - 2 * 0.70 * 0.70) },
      new { name = "the second and the third", x = 0.54, z = 0.54 },
      new { name = "the second and none", x = 0.5, z = 0.3 },
      new { name = "all three", x = c + 0.01, z = c },
    };
    foreach (var line in lines) {
      Stand(line.x * R, line.z * R);
      foreach (float high in new[] { 300f, 3000f, 12000f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
        double half = high * 1.6;
        for (int k = 0; k < 4; k++) Patch(s, sea, (k % 2 - 0.5) * half, (k / 2 - 0.5) * half, half / 2, (x, z) => -300);
        Look(s, high, 90);
        s.camera.fieldOfView = 40;
        s.camera.aspect = 1;
        for (int what = 1; what <= 3; what++) {
          var shown = sea.Shown(W, W, what);
          // The second lays' begin as a root does: it is their squares, how
          // much of the waves they are, that change slowly.
          if (what == 3) for (int i = 0; i < shown.Length; i++) shown[i] *= shown[i];
          float off = 0, step = 0;
          for (int j = 0; j < W; j++) for (int i = 0; i < W; i++) {
            Color p = shown[j * W + i];
            if (i > 0) step = Mathf.Max(step, Apart(p, shown[j * W + i - 1]));
            if (j > 0) step = Mathf.Max(step, Apart(p, shown[(j - 1) * W + i]));
            Vector3 at = s.camera.ViewportPointToRay(new Vector3((i + 0.5f) / W, (j + 0.5f) / W, 0)).direction;
            at = (at * (high / Vector3.Dot(at, -UpHere)) + UpHere * (high + (float)R)).normalized;
            double[] planes = new double[3], first = new double[3], second = new double[3];
            SeaWaves.Planes(at.x, at.y, at.z, out planes[0], out planes[1], out planes[2]);
            SeaWaves.Lays(planes, first, second);
            var want = what == 1 ? planes : what == 2 ? first : second.Select(v => v * v).ToArray();
            off = Mathf.Max(off, Apart(p, new Color((float)want[0], (float)want[1], (float)want[2])));
          }
          string of = what == 1 ? "planes" : what == 2 ? "first lays" : "second lays", where = " (" + line.name + ") from " + high + " m";
          Check("the waves' " + of + " are the client's" + where, off < 0.03f, "shares to " + off.ToString("0.000"));
          Check("nothing of the " + of + " jumps where planes change places" + where, step < 0.06f, "at most " + step.ToString("0.000") + " from pixel to pixel");
        }
        // Foam and noise are of one plane, or two that sum to it.
        var lace = sea.Shown(W, W, 4);
        float jump = 0, sum = 0;
        for (int k = 0; k < lace.Length; k++) {
          if (k % W > 0) jump = Mathf.Max(jump, Apart(lace[k], lace[k - 1]));
          if (k >= W) jump = Mathf.Max(jump, Apart(lace[k], lace[k - W]));
          sum = Mathf.Max(sum, Mathf.Abs(lace[k].r + lace[k].g + lace[k].b - 1));
        }
        Check("nothing of the foam jumps where planes change places (" + line.name + ") from " + high + " m", jump < 0.3f && sum < 0.02f, "at most " + jump.ToString("0.000") + " from pixel to pixel, sums to " + sum.ToString("0.000") + " of 1");
      }
    }
    Stand();
  }
  static float Apart(Color a, Color b) { return Mathf.Max(Mathf.Abs(a.r - b.r), Mathf.Abs(a.g - b.g), Mathf.Abs(a.b - b.b)); }

  static void A_moved_origin_changes_nothing() {
    using (var s = Lit()) using (var sea = new SeaScene(s)) {
      Patch(s, sea, 0, 0, 60, (x, z) => -8 - x / 10);
      Look(s, 3, 15);
      var before = s.Shoot(W, W);
      s.root.transform.position = new Vector3(-1536, 512, 2304);
      var d = Apart(before, s.Shoot(W, W));
      Check("a moved origin changes nothing", d[0] < 1.5f, "mean " + d[0] + ", worst " + d[1] + " of 255");
    }
  }

  // KSP draws what is far with one camera and what is near over it with
  // another; they overlap by three metres.
  static void Two_cameras_see_what_one_does() {
    Two_cameras(300, 50, 1);
    Two_cameras(300, 50, 4);
    Two_cameras(12, 5, 1);
    // Low, a pixel at the join is metres deep, and its samples lie on both
    // sides of it.
    Two_cameras(12, 5, 4);
  }
  static void Two_cameras(float high, float down, int samples) {
    foreach (float deep in new[] { 1.5f, 9 }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      Patch(s, sea, 0, 0, 1500, (x, z) => -deep, true);
      Look(s, high, down);
      var seen = new Texture2D[2];
      for (int two = 0; two < 2; two++) seen[two] = Taken(s, sea, two == 1 ? 397 : 0, 5000, samples);
      var d = Apart(seen[0], seen[1]);
      Check("two cameras see what one does, from " + high + " m over " + deep + " m, samples " + samples, d[0] < 0.2f && d[1] < 12, "mean " + d[0] + ", worst " + d[1] + " of 255");
    }
  }

  // With one camera, or as KSP does with a second for what is farther than
  // `join`, m.
  static Texture2D Taken(Scene s, SeaScene sea, float join, float far, int samples) {
    var rt = new RenderTexture(W, W, 24, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Linear) { antiAliasing = samples };
    s.camera.targetTexture = rt;
    sea.ocean.SetFloat("_NearEnds", join > 0 ? join + 3 : 0);
    sea.ocean.SetFloat("_Samples", samples);
    foreach (bool near in join > 0 ? new[] { false, true } : new[] { false }) {
      s.camera.nearClipPlane = !near && join > 0 ? join : 1;
      s.camera.farClipPlane = near ? join + 3 : far;
      s.camera.clearFlags = near ? CameraClearFlags.Depth : CameraClearFlags.SolidColor;
      s.camera.Render();
    }
    RenderTexture.active = rt;
    var seen = new Texture2D(W, W, TextureFormat.RGB24, false);
    seen.ReadPixels(new Rect(0, 0, W, W), 0, 0);
    seen.Apply();
    RenderTexture.active = null;
    s.camera.targetTexture = null;
    s.camera.clearFlags = CameraClearFlags.SolidColor;
    return seen;
  }

  // The sea beyond the horizon turns its underside to the eye. Fading, it
  // would be a second layer of what is before it, in whichever patches were
  // drawn first: Unity's order is no promise.
  static void Nothing_shows_from_beyond_the_horizon() {
    foreach (float high in new[] { 25000f, 60000f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      s.camera.backgroundColor = new Color(0.03f, 0.1f, 0.2f);
      sea.ocean.SetFloat("_Opacity", 0.5f);
      sea.ocean.renderQueue = 1950;
      sea.ocean.SetFloat("_Cull", (float)UnityEngine.Rendering.CullMode.Back);
      const double half = 25000;
      double horizon = R * Math.Tan(Math.Acos(R / (R + high)));
      var beyond = new List<GameObject>();
      for (int j = -2; j < 12; j++) for (int i = -7; i <= 7; i++) {
        double x = i * 2 * half, z = j * 2 * half;
        int before = s.root.transform.childCount;
        Patch(s, sea, x, z, half, (a, b) => -300);
        if (Math.Sqrt(x * x + z * z) - 1.5 * half < horizon) continue;
        var g = s.root.transform.GetChild(before).gameObject;
        g.GetComponent<Renderer>().sortingOrder = -1;
        beyond.Add(g);
      }
      Look(s, high, Mathf.Acos((float)(R / (R + high))) * Mathf.Rad2Deg);
      var all = Taken(s, sea, 600, 1500000, 1);
      foreach (var g in beyond) g.SetActive(false);
      var d = Apart(all, Taken(s, sea, 600, 1500000, 1));
      Check("nothing but its line shows from beyond the horizon, fading, from " + high + " m", beyond.Count > 0 && d[0] < 0.002f, "mean " + d[0] + ", worst " + d[1] + " of 255");
    }
  }

  // The same whether there is ground under it or not.
  static void Fading_it_shows_the_globe_and_not_its_bed() {
    using (var s = Lit()) using (var sea = new SeaScene(s)) {
      s.camera.backgroundColor = new Color(0.03f, 0.1f, 0.2f);
      s.ground.SetFloat("_Opacity", 0.5f);
      sea.ocean.SetFloat("_Opacity", 0.5f);
      sea.ocean.renderQueue = 1950;
      var seen = new List<Texture2D>();
      foreach (bool ground in new[] { false, true }) {
        Patch(s, sea, 0, 0, 40000, (x, z) => -12, ground);
        Look(s, 30000, 60);
        seen.Add(s.Shoot(W, W));
        UnityEngine.Object.DestroyImmediate(s.root.transform.Find("sea").gameObject);
      }
      var d = Apart(seen[0], seen[1]);
      Check("fading it shows the globe and not its bed", d[1] < 2, "with ground and without: mean " + d[0] + ", worst " + d[1] + " of 255");
      // Nor where one patch meets the next.
      foreach (int across in new[] { 1, 2 }) for (int k = 0; k < across * across; k++)
        Patch(s, sea, across == 1 ? 0 : (k % 2 - 0.5) * 40000, across == 1 ? 0 : (k / 2 - 0.5) * 40000, 40000 / across, (x, z) => -300 - 100 * across);
      // Two layers of it would be darker everywhere: one, then the other.
      var both = new List<GameObject>();
      foreach (Transform c in s.root.transform) if (c.name == "sea") both.Add(c.gameObject);
      foreach (var g in both.Skip(1)) g.SetActive(false);
      var whole = s.Shoot(W, W);
      both[0].SetActive(false);
      foreach (var g in both.Skip(1)) g.SetActive(true);
      d = Apart(whole, s.Shoot(W, W));
      Check("fading its patches meet without a line", d[1] < 4, "one patch against four: mean " + d[0] + ", worst " + d[1] + " of 255");
      Check("fading it is half the globe", Mean(seen[0]).b > 0.12f, Mean(seen[0]).ToString());
    }
  }

  // ---- In time

  static void Open(Scene s, SeaScene sea, float high) {
    double half = Math.Max(80, high * 3);
    for (int k = 0; k < 16; k++) Patch(s, sea, (k % 4 - 1.5) * half / 2, (k / 4 - 1.0) * half / 2, half / 4, (x, z) => -1500);
    Look(s, high, 35);
  }

  // Neither as time goes nor as the eye moves by a part of a pixel.
  static void Nothing_flickers_from_a_height() {
    foreach (float high in new[] { 2000f, 8000f, 40000f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      Open(s, sea, high);
      Look(s, high, 62);
      s.sun.transform.rotation = Quaternion.LookRotation(new Vector3(0, -0.55f, -1));
      sea.At(10);
      var before = s.Shoot(W, W);
      sea.At(10 + 1 / 30.0);
      var d = Apart(before, s.Shoot(W, W));
      Check("a frame later nothing has flickered, from " + high + " m", d[0] < 1 && d[1] < 24, "mean " + d[0] + ", worst " + d[1] + " of 255");
      sea.At(10);
      s.camera.transform.rotation = Quaternion.AngleAxis(60f / W * 0.3f, Vector3.up) * s.camera.transform.rotation;
      d = Apart(before, s.Shoot(W, W));
      Check("a third of a pixel aside nothing has flickered, from " + high + " m", d[0] < 1.5f && d[1] < 40, "mean " + d[0] + ", worst " + d[1] + " of 255");
    }
  }

  static void Waves_move_near_the_eye() {
    using (var s = Lit()) using (var sea = new SeaScene(s)) {
      Open(s, sea, 3);
      sea.At(10);
      var before = s.Shoot(W, W);
      sea.At(10.5);
      var d = Apart(before, s.Shoot(W, W));
      Check("waves move near the eye", d[0] > 3, "mean " + d[0] + " of 255 in half a second");
      sea.At(10);
      d = Apart(before, s.Shoot(W, W));
      Check("a sea whose time stands still does not move", d[1] == 0, "worst " + d[1]);
    }
  }

  // A picture from straight above, moved over itself every way: nowhere but
  // near its own place is it like itself. A few waves are like each other by
  // chance; a repeat is there at another place too.
  static void No_repeat_shows() {
    foreach (float high in new[] { 30f, 120f, 500f, 2000f, 8000f, 30000f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      double half = high * 1.2, aside = high * 3.1;
      var seen = new List<Texture2D>();
      foreach (double x0 in new[] { 0, aside }) {
        for (int k = 0; k < 4; k++) Patch(s, sea, x0 + (k % 2 - 0.5) * half, (k / 2 - 0.5) * half, half / 2, (x, z) => -1500);
        Look(s, high, 90);
        s.camera.transform.position += Vector3.ProjectOnPlane(Vector3.right, UpHere).normalized * (float)x0;
        seen.Add(s.Shoot(W, W));
      }
      var likes = seen.ConvertAll(Likeness);
      double most = 0; string where = "";
      foreach (var k in likes[0].Keys) {
        double like = Math.Min(likes[0][k], likes[1][k]);
        if (like > most) { most = like; where = k.x + ", " + k.y; }
      }
      Check("no repeat shows from " + high + " m", most < 0.6, "at most " + most.ToString("0.00") + " like itself, moved " + where);
    }
  }
  // How like itself a picture is, for each way it is moved, where that is a
  // peak.
  static Dictionary<Vector2Int, double> Likeness(Texture2D t) {
    const int n = 128;
    var g = new float[n * n];
    var p = t.GetPixels();
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) for (int k = 0; k < 4; k++) g[j * n + i] += p[(2 * j + k / 2) * W + 2 * i + k % 2].g / 4;
    // Less what changes slowly: the glint, the light.
    var fine = new float[n * n];
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
      float sum = 0; int c = 0;
      for (int b = Math.Max(0, j - 16); b < Math.Min(n, j + 17); b += 2) for (int a = Math.Max(0, i - 16); a < Math.Min(n, i + 17); a += 2) { sum += g[b * n + a]; c++; }
      fine[j * n + i] = g[j * n + i] - sum / c;
    }
    var likes = new Dictionary<Vector2Int, double>();
    Func<int, int, double> moved = (dx, dy) => {
      double ab = 0, aa = 0, bb = 0;
      for (int j = 0; j < n - dy; j += 2) for (int i = Math.Max(0, -dx); i < Math.Min(n, n - dx); i += 2) {
        float a = fine[j * n + i], b = fine[(j + dy) * n + i + dx];
        ab += a * b; aa += a * a; bb += b * b;
      }
      return ab / Math.Sqrt(aa * bb + 1e-12);
    };
    for (int dy = 0; dy < 80; dy++) for (int dx = -80; dx < 80; dx++) {
      if (dx * dx + dy * dy < 14 * 14) continue;
      double like = moved(dx, dy);
      // Something broad is like itself all the way out; a repeat is a peak.
      likes[new Vector2Int(dx, dy)] = like > 0.3 && like > moved(dx / 2, dy / 2) ? like : 0;
    }
    return likes;
  }

  // ---- Its looks

  // nova_terrain::bake SEA and SHALLOWS, as seen: what the globe wears where
  // it takes over. The little more is the sky's.
  static void From_above_it_is_the_globes_sea() {
    using (var s = Lit()) using (var sea = new SeaScene(s)) {
      s.sun.enabled = false;
      s.Ambient(1);
      foreach (double depth in new[] { 40.0, 4000 }) {
        Patch(s, sea, 0, 0, 90000, (x, z) => -depth);
        Look(s, 70000, 90);
        var c = Mean(s.Shoot(W, W));
        float k = Mathf.Exp((float)-depth / 120);
        var want = Color.Lerp(new Color(0.0036f, 0.0130f, 0.0380f), new Color(0.0100f, 0.0480f, 0.1000f), k).gamma;
        float off = Mathf.Max(Mathf.Abs(c.r - want.r), Mathf.Abs(c.g - want.g), Mathf.Abs(c.b - want.b));
        Check("from 70 km sea " + depth + " m deep has the globe's colour", off < 0.03f, c + " for " + want);
        UnityEngine.Object.DestroyImmediate(s.root.transform.Find("sea").gameObject);
      }
    }
  }

  static void Dark_at_night() {
    using (var s = Lit(-25)) using (var sea = new SeaScene(s)) {
      s.Ambient(0);
      foreach (float high in new[] { 3f, 5000f }) {
        Open(s, sea, high);
        Look(s, high, 60);
        var c = Mean(s.Shoot(W, W));
        Check("dark at night from " + high + " m", c.maxColorComponent < 0.03f, c.ToString());
      }
    }
  }

  // KSP's sunlight is out then, and says nothing of where the Sun is.
  static void The_sky_is_mirrored_after_sunset() {
    foreach (float high in new[] { 3f, 1500f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      s.sun.enabled = false;
      s.Ambient(0);
      Open(s, sea, high);
      Look(s, high, 12);
      var seen = new List<float>();
      foreach (float set in new[] { 5f, 30f }) {
        Vector3 to = Quaternion.AngleAxis(set, Vector3.right) * Vector3.ProjectOnPlane(Vector3.forward, UpHere).normalized;
        sea.ocean.SetVector("_Sun", new Vector4(to.x, to.y, to.z, 1));
        seen.Add(Mean(s.Shoot(W, W)).g);
      }
      Check("the sky is mirrored after sunset and not at night, from " + high + " m", seen[0] > seen[1] + 0.004f && seen[1] < 0.004f, seen[0] + ", " + seen[1]);
    }
  }

  static void The_Sun_glints() {
    foreach (float high in new[] { 3f, 3000f, 40000f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      Open(s, sea, high);
      Look(s, high, 35);
      var c = new List<float>();
      foreach (float turn in new[] { 0f, 180f }) {
        s.sun.transform.rotation = Quaternion.Euler(35, 180 + turn, 0);
        c.Add(Mean(s.Shoot(W, W)).g);
      }
      Check("toward the Sun the sea is brighter, from " + high + " m", c[0] > c[1] + 0.03f, c[0] + " against " + c[1]);
    }
  }

  static void Shallows_are_clear_and_the_deep_is_not() {
    var red = new Dictionary<double, float>();
    foreach (double depth in new[] { 0.5, 3.0, 12.0, 50.0 }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
      Patch(s, sea, 0, 0, 60, (x, z) => -depth, true);
      Look(s, 12, 90);
      red[depth] = Mean(s.Shoot(W, W)).r;
    }
    Check("the bed shows less the deeper it is", red[0.5] > red[3] && red[3] > red[12] && red[12] >= red[50] - 0.002f, string.Join(", ", red.Select(kv => kv.Key + " m: " + kv.Value.ToString("0.000")).ToArray()));
    using (var s = Lit()) using (var sea = new SeaScene(s)) {
      var c = new List<Texture2D>();
      foreach (bool ground in new[] { false, true }) {
        Patch(s, sea, 0, 0, 60, (x, z) => -50, ground);
        Look(s, 12, 40);
        c.Add(s.Shoot(W, W));
      }
      var d = Apart(c[0], c[1]);
      // Sea.cs does not draw ground deeper than this.
      Check("ground 50 m down does not show", d[1] <= 1, "worst " + d[1] + " of 255");
    }
  }

  static void From_inside_it_is_whole() {
    using (var s = Lit()) using (var sea = new SeaScene(s)) {
      sea.ocean.SetFloat("_Inside", 1);
      Patch(s, sea, 0, 0, 400, (x, z) => -60);
      Look(s, -10, -60);
      int bare = s.Shoot(W, W).GetPixels32().Count(Bare);
      Check("from inside the water its surface is whole", bare == 0, bare + " pixels without");
    }
  }

  // What Sea.shader says of its cost.
  static void Samples_are_as_many_as_said() {
    for (int planes = 1; planes <= 3; planes++) {
      Stand(planes);
      float most = 0, allowed = planes == 1 ? 10 : planes == 2 ? 13 : 18; string all = "";
      foreach (bool shore in new[] { false, true }) foreach (float high in new[] { 2f, 300f, 3000f, 20000f }) using (var s = Lit()) using (var sea = new SeaScene(s)) {
        if (shore) { Patch(s, sea, 0, 0, high * 6, (x, z) => -high / 30 - x / 12); Look(s, high, 35); }
        else Open(s, sea, high);
        var n = sea.Samples(W, W);
        most = Mathf.Max(most, n[1]);
        all += (shore ? "a shore from " : "open sea from ") + high + " m: mean " + n[0].ToString("0.0") + ", most " + n[1] + "; ";
      }
      Check("at most " + allowed + " texture samples a pixel " + (planes == 1 ? "on one plane" : planes == 2 ? "on two planes" : "where two planes change places"), most > 0 && most < allowed + 0.5f, all);
    }
    Stand();
  }
}
