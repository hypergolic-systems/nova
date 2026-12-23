using System;
using System.Collections.Generic;
using System.Linq;
using Nova.Client.Planet;
using Nova.Client.Viewer;
using UnityEngine;
using UnityEngine.Rendering;

// What the lava's shaders promise, on a made-up flow: straight along z, 80 m
// wide, on level ground, 5 km down from its lake.
public static class LavaTests {
  const int W = 256;
  // The ground's distance from the planet's centre, and the sea's.
  const double R = 600000, Sea = R - 200;
  const float Half = 40;
  // For the lava's own axes: not a pole, where they are undefined.
  static readonly Vector3 Up = new Vector3(0.001f, 1, 0).normalized;
  static readonly List<string> failures = new List<string>();
  static void Check(string name, bool ok, string measured) {
    Debug.Log("NOVA " + (ok ? "ok     " : "FAILED ") + name + ": " + measured);
    if (!ok) failures.Add(name);
  }

  public static void All() {
    Debug.Log("NOVA testing the lava on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    There_is_none_outside_its_edge();
    The_parents_shape_is_a_full_morph();
    Its_skin_is_whole_where_streams_meet();
    A_skirt_is_the_surface_over_it();
    The_line_takes_over_unseen();
    The_line_takes_over_unseen_from_low_down();
    The_line_is_as_wide_as_the_lava_that_falls();
    A_thin_line_keeps_to_its_stream();
    The_lake_is_taken_over_unseen();
    The_lake_hides_the_ground_from_any_height();
    Coarse_ground_does_not_cut_the_lake();
    Coarse_ground_does_not_cut_a_stream();
    Its_seams_keep_their_light_from_any_height();
    What_is_left_of_the_lake_is_seen_from_afar();
    The_ground_under_it_is_not_drawn();
    The_ground_is_drawn_wherever_it_shows();
    Its_light_is_the_same_near_and_far();
    The_line_is_whole_from_any_height();
    Night_is_night_with_the_Sun_put_out();
    A_moved_origin_changes_nothing();
    Two_cameras_see_what_one_does();
    It_flows_without_a_jump();
    It_shines_at_night_and_dies_at_the_sea();
    Samples_are_as_many_as_said();
    if (failures.Count > 0) throw new Exception(failures.Count + " failed: " + string.Join(", ", failures.ToArray()));
  }

  static Scene Lit(bool day) {
    var s = new Scene(Scene.Kerbin, Enumerable.Repeat(new Vector4(0.5f, 0, 0, 0), 8).ToArray());
    s.ground.SetFloat("_PlanetRadius", (float)Sea);
    s.sun.transform.rotation = Quaternion.Euler(day ? 50 : -50, 30, 0);
    s.sun.shadows = LightShadows.None;
    s.Ambient(day ? 0.12f : 0.02f);
    return s;
  }
  static void Look(Scene s, float high, float down = 90, float fov = 40) {
    s.camera.transform.position = s.root.transform.position + Vector3.up * high;
    s.camera.transform.rotation = Quaternion.AngleAxis(down, Vector3.right);
    s.camera.fieldOfView = fov;
    s.camera.nearClipPlane = Mathf.Max(0.3f, high * 0.05f);
    s.camera.farClipPlane = 700000;
  }

  // A patch of the ground, `edge` metres within the lava at each x.
  static Renderer Ground(LavaScene l, Func<float, float> edge, Func<float, float> parents = null, float morph = 0, float above = 200, float half = 640, bool arms = false) {
    const int n = 129;
    var p = new LavaMeshes.OnGround[n * n];
    var t = new List<int>();
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
      float x = (i / 64f - 1) * half, z = (j / 64f - 1) * half, e = edge(x), pe = parents == null ? e : parents(x);
      p[j * n + i] = new LavaMeshes.OnGround { Position = new Vector3(x, 0, z), Normal = Vector3.up, Way = new Vector4(0, 0, 1, 0), Flow = arms && x > 0 ? new Vector4(5030 + z, x - 60, 3, 0.45f) : new Vector4(5330 + z, x, 3, 0.45f), Edge = new Vector4(e, 1, pe, 1) };
      if (i < n - 1 && j < n - 1) { int k = j * n + i; t.AddRange(new[] { k, k + n, k + 1, k + 1, k + n, k + n + 1 }); }
    }
    l.LakeM(330);
    return l.Over(p, t.ToArray(), Vector3.zero, new Vector3(0, 0, 5000), new Vector4(0, 1, 0, (float)R), above, morph);
  }
  static float Straight(float x) { return Half - Mathf.Abs(x); }

  static NtLavaNode Node(double z, float half, uint stream, float along) {
    double w = Math.Sqrt(R * R + z * z);
    return new NtLavaNode { DirectionX = 0, DirectionY = z / w, DirectionZ = R / w, LevelM = w - Sea, HalfWidthM = half, SpeedMS = 3, Crust = 0.45f, AlongM = along, Stream = stream, Marks = stream == 0 ? LavaRibbon.IsLake : 0 };
  }
  static Renderer Line(LavaScene l, bool alone, bool flows = true) {
    var nodes = new List<NtLavaNode> { Node(-5030, 330, 0, 330), Node(-4970, 330, 0, 331) };
    for (int z = -4600; flows && z <= 4000; z += 100) nodes.Add(Node(z, Half, 1, 5330 + z));
    var r = LavaRibbon.Of(nodes.ToArray(), Sea);
    l.ribbon.SetFloat("_Alone", alone ? 1 : 0);
    // Level, whatever the planet's curve: LevelM only lifts it onto the plane.
    return l.Far(r, new Vector3((float)r.Middle.X, (float)(r.Middle.Y - R), (float)r.Middle.Z), false);
  }

  static Texture2D Keep(string name, Texture2D t) {
    var dir = Environment.GetEnvironmentVariable("NOVA_KEEP");
    if (dir != null) System.IO.File.WriteAllBytes(dir + "/" + name + ".png", t.EncodeToPNG());
    return t;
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
  static string Said(float[] d) { return "mean " + d[0].ToString("0.00") + ", worst " + d[1].ToString("0") + " of 255"; }
  static Color Mean(IEnumerable<Color> p) { var all = p.ToArray(); return new Color(all.Average(c => c.r), all.Average(c => c.g), all.Average(c => c.b)); }

  // Where an edit cut it the library says it is outside.
  static void There_is_none_outside_its_edge() {
    foreach (bool day in new[] { true, false }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      s.camera.backgroundColor = Color.blue;
      Look(s, 300);
      Ground(l, x => x > 0 ? -20 : -61);
      var t = s.Shoot(W, W);
      int covered = 0, lit = 0, beyond = 0;
      for (int y = 0; y < W; y++) for (int x = 0; x < W; x++) {
        Color c = t.GetPixel(x, y);
        if (c.b < 0.99f) covered++;
        if (x > W / 2 + 4 && c.r > 0.004f) lit++;
        if (x < W / 2 - 4 && c.r > 0.004f) beyond++;
      }
      Check((day ? "by day" : "at night") + " ground beside it is only lit, and only near it", covered == 0 && beyond == 0 && (day || lit > W * W / 3), covered + " pixels covered, " + lit + " lit near, " + beyond + " far off");
    }
  }

  static void The_parents_shape_is_a_full_morph() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      Look(s, 300);
      var a = Ground(l, x => 30 - Mathf.Abs(x), Straight, 1);
      var one = s.Shoot(W, W);
      UnityEngine.Object.DestroyImmediate(a.gameObject);
      Ground(l, Straight);
      var d = Apart(one, s.Shoot(W, W));
      Check("wholly morphed it is its parent", d[1] <= 2, Said(d));
    }
  }

  // A vertex has the figures of the stream nearest to it, and another's are
  // counted along another way: between the two they mean nothing.
  static void Its_skin_is_whole_where_streams_meet() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      Look(s, 60);
      var one = Ground(l, Straight);
      var whole = s.Shoot(W, W);
      UnityEngine.Object.DestroyImmediate(one.gameObject);
      Ground(l, Straight, null, 0, 200, 640, true);
      var d = Apart(whole, Keep("arms", s.Shoot(W, W)));
      Check("its skin is whole where two streams meet", d[0] < 0.5f, Said(d));
    }
  }

  // Neighbours of the ground do not quite meet, and a skirt covers what is
  // between: what is seen on it is what the surface would be there.
  static void A_skirt_is_the_surface_over_it() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      s.camera.backgroundColor = Color.blue;
      Look(s, 30, 30, 30);
      s.camera.transform.position -= Vector3.forward * 40;
      var g = Ground(l, x => 100);
      var whole = Keep("skirt-none", s.Shoot(W, W));
      UnityEngine.Object.DestroyImmediate(g.gameObject);
      const int n = 65;
      var p = new LavaMeshes.OnGround[2 * n];
      var t = new List<int>();
      for (int i = 0; i < n; i++) {
        float x = (i - 32) * 2;
        for (int d = 0; d < 2; d++)
          p[i + d * n] = new LavaMeshes.OnGround { Position = new Vector3(x, -8 * d, 0), Normal = Vector3.up, Way = new Vector4(0, 0, 1, 8 * d), Flow = new Vector4(5330, x, 3, 0.45f), Edge = new Vector4(100, 1, 100, 1) };
        if (i < n - 1) t.AddRange(new[] { i, i + 1, i + n, i + 1, i + n + 1, i + n });
      }
      l.Over(p, t.ToArray(), Vector3.zero, new Vector3(0, 0, 5000), new Vector4(0, 1, 0, (float)R), 200, 0);
      Color[] a = whole.GetPixels(), b = Keep("skirt", s.Shoot(W, W)).GetPixels();
      float sum = 0; int covered = 0;
      for (int i = 0; i < a.Length; i++) if (b[i].b < 0.99f) { covered++; sum += Mathf.Abs(a[i].r - b[i].r) * 255; }
      Check("on a skirt is what the surface would be there", covered > W * W / 20 && sum / covered < 2, "mean " + (sum / Mathf.Max(covered, 1)).ToString("0.00") + " of 255 over " + covered + " pixels");
    }
  }

  // Seen from low down a pixel is as long as many plates, and they are seen
  // side by side all the same: on the line as on the patches.
  static void The_line_takes_over_unseen_from_low_down() {
    foreach (bool day in new[] { true, false }) foreach (float down in new[] { 6f, 12f, 30f }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      s.ground.SetFloat("_HazeDensity", 0);
      // A player's pixels: 60 degrees over 900 lines.
      Look(s, 0, down, 2 * Mathf.Rad2Deg * Mathf.Atan(Mathf.Tan(30 * Mathf.Deg2Rad) * W / 900));
      s.camera.transform.position -= s.camera.transform.forward * 1690;
      s.camera.nearClipPlane = 5;
      var g = Ground(l, Straight);
      Color[] near = Keep("low-near-" + down + day, s.Shoot(W, W)).GetPixels();
      UnityEngine.Object.DestroyImmediate(g.gameObject);
      Line(l, false);
      Color[] far = Keep("low-far-" + down + day, s.Shoot(W, W)).GetPixels();
      // Of what is lava in both, and not its edge.
      var on = Enumerable.Range(0, W * W).Where(i => Mathf.Abs(i % W - W / 2) < 14 && Mathf.Abs(i / W - W / 2) < 4).ToArray();
      Func<Color[], float> mean = c => on.Average(i => c[i].r), uneven = c => { float m = mean(c); return Mathf.Sqrt(on.Average(i => (c[i].r - m) * (c[i].r - m))); };
      Check((day ? "by day" : "at night") + " from " + down + " degrees up the line has the plates the patches have", uneven(near) > 0.01f && Mathf.Abs(uneven(far) / uneven(near) - 1) < 0.25f && Mathf.Abs(mean(far) - mean(near)) < 0.06f,
        "uneven by " + uneven(far).ToString("0.000") + " for " + uneven(near).ToString("0.000") + ", mean " + mean(far).ToString("0.00") + " for " + mean(near).ToString("0.00"));
    }
  }

  // A stream that winds down a slope, from an eye hardly higher than the
  // slope is steep: the line lies where the lava does.
  static void The_line_is_as_wide_as_the_lava_that_falls() {
    foreach (float falls in new[] { 0f, 4f, 8f, 12f }) foreach (float down in new[] { 5f, 10f, 40f }) using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      // Towards the eye, and never level with it.
      Func<float, Vector3> middle = z => new Vector3(90 * Mathf.Sin(z / 110), z * Mathf.Tan(falls * Mathf.Deg2Rad), z);
      var nodes = new List<NtLavaNode> { Node(-9030, 330, 0, 330), Node(-8970, 330, 0, 331) };
      var corners = new List<Vector3>();
      var t = new List<int>();
      for (float z = 600; z >= -600; z -= 30) {
        Vector3 m = middle(z), way = middle(z - 1) - middle(z + 1), right = Vector3.Cross(Vector3.up, way).normalized;
        double r = Math.Sqrt((R + m.y) * (R + m.y) + (double)m.x * m.x + (double)m.z * m.z);
        nodes.Add(new NtLavaNode { DirectionX = m.x / r, DirectionY = m.z / r, DirectionZ = (R + m.y) / r, LevelM = r - Sea, HalfWidthM = 28, SpeedMS = 3, Crust = 0.45f, AlongM = 5000 - z, Stream = 1 });
        corners.Add(m - right * 28); corners.Add(m + right * 28);
        int k = corners.Count - 4;
        if (k >= 0) t.AddRange(new[] { k, k + 2, k + 1, k + 1, k + 2, k + 3 });
      }
      var shape = LavaRibbon.Of(nodes.ToArray(), Sea);
      l.At(700);
      var line = l.Far(shape, new Vector3((float)shape.Middle.X, (float)(shape.Middle.Y - R), (float)shape.Middle.Z), false);
      Look(s, 0, down, 20);
      s.camera.transform.position -= s.camera.transform.forward * 2500;
      s.camera.nearClipPlane = 5;
      // Not of the light it spreads.
      var drawn = Keep("falls-" + falls + "-" + down, s.Shoot(512, 512)).GetPixels().Select(c => c.r > 0.2f).ToArray();
      line.enabled = false;
      var strip = s.Child("the lava itself");
      var mesh = new Mesh { vertices = corners.ToArray(), triangles = t.ToArray() };
      strip.AddComponent<MeshFilter>().sharedMesh = mesh;
      var white = new Material(Shader.Find("Hidden/Internal-Colored")) { color = Color.white };
      white.SetInt("_Cull", 0);
      strip.AddComponent<MeshRenderer>().sharedMaterial = white;
      var lava = s.Shoot(512, 512).GetPixels().Select(c => c.g > 0.5f).ToArray();
      int both = 0, either = 0, all = lava.Count(x => x);
      for (int i = 0; i < lava.Length; i++) { if (lava[i] && drawn[i]) both++; if (lava[i] || drawn[i]) either++; }
      Check("a stream that falls " + falls + " degrees is drawn where it is from " + down + " degrees up", all > 300 && both > 0.75f * either, both + " pixels of both, " + either + " of either, " + all + " of lava");
    }
  }

  // Kilometres off and from low down, down a slope that is now steeper than
  // the eye is high over it and now less: a line without a gap, and nothing
  // drawn off it.
  static void A_thin_line_keeps_to_its_stream() {
    foreach (float turn in new[] { 0f, 40f, 80f }) foreach (float away in new[] { 4000f, 7000f }) using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Quaternion q = Quaternion.Euler(0, turn, 0);
      Func<float, Vector3> middle = z => q * new Vector3(90 * Mathf.Sin(z / 110), z * 0.09f + 8 * Mathf.Sin(z / 45), z);
      var nodes = new List<NtLavaNode> { Node(-9030, 330, 0, 330), Node(-8970, 330, 0, 331) };
      for (float z = 600; z >= -600; z -= 30) {
        Vector3 m = middle(z);
        double r = Math.Sqrt((R + m.y) * (R + m.y) + (double)m.x * m.x + (double)m.z * m.z);
        nodes.Add(new NtLavaNode { DirectionX = m.x / r, DirectionY = m.z / r, DirectionZ = (R + m.y) / r, LevelM = r - Sea, HalfWidthM = 28, SpeedMS = 3, Crust = 0.45f, AlongM = 5000 - z, Stream = 1 });
      }
      var shape = LavaRibbon.Of(nodes.ToArray(), Sea);
      l.At(700);
      l.Far(shape, new Vector3((float)shape.Middle.X, (float)(shape.Middle.Y - R), (float)shape.Middle.Z), false);
      // A player's pixels.
      Look(s, 0, 5, 2 * Mathf.Rad2Deg * Mathf.Atan(Mathf.Tan(30 * Mathf.Deg2Rad) * 512 / 900));
      s.camera.transform.position -= s.camera.transform.forward * away;
      s.camera.nearClipPlane = 5;
      s.camera.aspect = 1;
      var drawn = Keep("thin-" + turn + "-" + away, s.Shoot(512, 512)).GetPixels();
      // Where the lava is on the screen, and how wide. A line has a width of
      // its own, and in a hairpin a corner.
      var line = new List<Vector3>();
      for (float z = 595; z >= -595; z -= 2) {
        Vector3 m = middle(z), way = middle(z - 1) - middle(z + 1), right = Vector3.Cross(Vector3.up, way).normalized;
        Vector3 c = s.camera.WorldToViewportPoint(m), e = s.camera.WorldToViewportPoint(m + right * 28);
        line.Add(new Vector3(c.x * 512, c.y * 512, (new Vector2(e.x - c.x, e.y - c.y) * 512).magnitude));
      }
      int gaps = 0, off = 0;
      foreach (Vector3 c in line) {
        float best = 0;
        for (int y = -2; y <= 2; y++) for (int x = -2; x <= 2; x++) best = Mathf.Max(best, drawn[((int)c.y + y) * 512 + (int)c.x + x].r);
        if (best < 0.12f) gaps++;
      }
      for (int i = 0; i < drawn.Length; i++) {
        if (drawn[i].r < 0.25f) continue;
        var at = new Vector2(i % 512 + 0.5f, i / 512 + 0.5f);
        if (line.Min(c => ((Vector2)c - at).magnitude - c.z) > 4) off++;
      }
      Check("turned " + turn + " degrees, " + away / 1000 + " km off, a thin line is whole and keeps to its stream", gaps <= 0.02f * line.Count && off == 0, gaps + " gaps in " + line.Count + ", " + off + " pixels off it");
    }
  }

  // Straight down from where both are whole.
  static void The_line_takes_over_unseen() {
    foreach (bool day in new[] { true, false }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      Look(s, 1699, 90, 3);
      s.camera.nearClipPlane = 5;
      var g = Ground(l, Straight);
      var near = s.Shoot(W, W);
      UnityEngine.Object.DestroyImmediate(g.gameObject);
      Line(l, false);
      var far = s.Shoot(W, W);
      Keep("near-" + day, near); Keep("far-" + day, far);
      var d = Apart(near, far);
      // The halo stands for the light on the ground beside.
      Color a = Mean(near.GetPixels()), b = Mean(far.GetPixels());
      Check((day ? "by day" : "at night") + " the line is the patches' lava where it takes over", d[0] < 14 && Mathf.Abs(a.r - b.r) < 0.06f, Said(d) + "; mean " + a + " and " + b);
    }
  }

  // The lake's plates lie the same way and at the same places in both: seen
  // about its middle, half way to its rim, and at the rim.
  static void The_lake_is_taken_over_unseen() {
    foreach (float off in new[] { 0f, 170f, 300f }) foreach (bool ground in new[] { false, true }) using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      l.At(700);
      var g = Lake(l);
      if (ground) Behind(s, Sunlit);
      Look(s, 1699, 90, 6);
      s.camera.transform.position += Middle + new Vector3(off, 0, 0.6f * off);
      s.camera.nearClipPlane = 5;
      var near = Keep("lake-near-" + off + ground, s.Shoot(W, W));
      UnityEngine.Object.DestroyImmediate(g.gameObject);
      Line(l, false);
      var d = Apart(near, Keep("lake-far-" + off + ground, s.Shoot(W, W)));
      Check("the line's lake is the patches' where it takes over, " + off + " m east of its middle" + (ground ? ", on sunlit ground" : ""), d[0] < 14, Said(d));
    }
    // Both, as in the game, from where the line begins to where the patches end.
    foreach (bool day in new[] { true, false }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      l.At(700);
      Lake(l);
      Line(l, false);
      Behind(s, day ? Sunlit : Sunlit * 0.03f);
      float worst = 0, at = 0, usual = 0; int steps = 0;
      Texture2D was = null;
      for (float high = 1150; high < 2400; high += 25) {
        // The same ground, whatever the height.
        Look(s, high, 90, 2 * Mathf.Rad2Deg * Mathf.Atan(200 / high));
        s.camera.transform.position += Middle;
        s.camera.nearClipPlane = 5;
        var now = s.Shoot(W, W);
        if (was != null) { float d = Apart(was, now)[0]; usual += d; steps++; if (d > worst) { worst = d; at = high; } }
        was = now;
      }
      usual /= steps;
      Check((day ? "by day" : "at night") + " there is no height at which the lake changes", worst < 2 + 2 * usual, "at most " + worst.ToString("0.00") + " of 255, at " + at + " m, and " + usual.ToString("0.00") + " as a rule, every 25 m");
    }
  }

  static readonly Color Sunlit = new Color(0.36f, 0.40f, 0.30f);
  // The lake's middle, as Line has it.
  static readonly Vector3 Middle = new Vector3(0, 0, -5000);
  // Level ground under the lava, of one colour.
  static void Behind(Scene s, Color colour, float up = -0.5f) {
    var under = GameObject.CreatePrimitive(PrimitiveType.Plane);
    under.transform.SetParent(s.root.transform, false);
    under.transform.localPosition = new Vector3(0, up, 0);
    under.transform.localScale = Vector3.one * 4000;
    var m = new Material(Shader.Find("Hidden/Internal-Colored")) { renderQueue = 2000, color = colour };
    m.SetInt("_SrcBlend", (int)BlendMode.One); m.SetInt("_DstBlend", (int)BlendMode.Zero);
    m.SetInt("_ZTest", (int)CompareFunction.LessEqual); m.SetInt("_ZWrite", 1);
    under.GetComponent<Renderer>().sharedMaterial = m;
  }
  // The lake on a patch, as the ribbon has it: round about the way between
  // two nodes.
  static Renderer Lake(LavaScene l) {
    const int n = 129;
    var p = new LavaMeshes.OnGround[n * n];
    var t = new List<int>();
    for (int j = 0; j < n; j++) for (int i = 0; i < n; i++) {
      float x = (i / 64f - 1) * 500, z = (j / 64f - 1) * 500, e = 330 - new Vector2(x, Mathf.Max(Mathf.Abs(z) - 30, 0)).magnitude;
      p[j * n + i] = new LavaMeshes.OnGround { Position = new Vector3(x, 0, z), Normal = Vector3.up, Way = new Vector4(0, 0, 1, 0), Flow = new Vector4(330, x, 0.4f, 0.45f), Edge = new Vector4(e, 1, e, 1) };
      if (i < n - 1 && j < n - 1) { int k = j * n + i; t.AddRange(new[] { k, k + n, k + 1, k + 1, k + n, k + n + 1 }); }
    }
    l.LakeM(330);
    return l.Over(p, t.ToArray(), Middle, Vector3.zero, new Vector4(0, 1, 0, (float)R), 200, 0);
  }

  // Over the lake, so many metres each way about its middle.
  static void Above(Scene s, float high, float metres) {
    Look(s, high, 90, 2 * Mathf.Rad2Deg * Mathf.Atan(metres / high));
    s.camera.transform.position += Middle;
    s.camera.nearClipPlane = 5;
  }

  // Dark crust hides sunlit ground: none of it shows in the lake. Ground of a
  // colour that no lava has.
  static void The_lake_hides_the_ground_from_any_height() {
    foreach (float high in new[] { 1500f, 1750f, 2000f, 3000f, 6000f, 9000f, 20000f, 80000f }) using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      s.ground.SetFloat("_HazeDensity", 0);
      l.At(700);
      Lake(l);
      Line(l, false);
      Behind(s, new Color(0, 0, 0.6f));
      Above(s, high, 215);
      // As many pixels as a player's screen has there.
      int lines = Mathf.Clamp((int)(1080 * 430 / (2 * high * Mathf.Tan(30 * Mathf.Deg2Rad))), 4, W);
      var c = Keep("hides-" + high, s.Shoot(lines, lines)).GetPixels();
      float most = c.Max(p => p.b - p.r);
      Check("no ground shows through the lake from " + high + " m", most < 0.08f, "at most " + most.ToString("0.00") + " of its 0.60");
    }
  }

  // Ground so far off is coarse, and stands some pixels over the lake.
  static void Coarse_ground_does_not_cut_the_lake() {
    foreach (float high in new[] { 6000f, 9000f, 20000f, 40000f }) using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Line(l, false);
      Behind(s, Color.black, 0.01f * high);
      Above(s, high, 215);
      float least = s.Shoot(16, 16).GetPixels().Min(p => p.r);
      Check("ground " + 0.01f * high + " m over the lake does not cut it from " + high + " m", least > 0.01f, "at its dimmest " + least.ToString("0.00"));
    }
  }

  // Nor the streams, which lie in beds of their own.
  static void Coarse_ground_does_not_cut_a_stream() {
    foreach (float high in new[] { 6000f, 9000f, 20000f, 40000f }) using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Line(l, false);
      Look(s, high, 90, 2 * Mathf.Rad2Deg * Mathf.Atan(1500 / high));
      float clear = s.Shoot(128, 128).GetPixels().Max(p => p.r);
      Behind(s, Color.black, 0.01f * high);
      float most = s.Shoot(128, 128).GetPixels().Max(p => p.r);
      Check("ground " + 0.01f * high + " m over a stream does not cut it from " + high + " m", clear > 0.1f && most > 0.9f * clear, "at its brightest " + most.ToString("0.00") + " of " + clear.ToString("0.00"));
    }
  }

  // Seams thinner than a pixel are dimmer, not gone.
  static void Its_seams_keep_their_light_from_any_height() {
    foreach (bool day in new[] { true, false }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      l.At(700);
      Line(l, true);
      Func<float, int, Color> mean = (high, lines) => { Above(s, high, 215); return Mean(Keep("seams-" + day + high, s.Shoot(lines, lines)).GetPixels()); };
      Color near = mean(500, 1024);
      foreach (float high in new[] { 1700f, 3000f, 4500f, 6000f, 9000f, 14000f, 20000f, 80000f }) {
        Color far = mean(high, Mathf.Clamp((int)(1080 * 430 / (2 * high * Mathf.Tan(30 * Mathf.Deg2Rad))), 4, 1024));
        float off = Mathf.Max(Mathf.Abs(near.r - far.r), Mathf.Abs(near.g - far.g));
        Check((day ? "by day" : "at night") + " the lake is as bright from " + high + " m as from beside it", off < 0.05f, far + " for " + near);
      }
    }
  }

  // An edit takes away the lake where it is, and no more: whatever is seen of
  // it from afar, and by the light of all of it when that is a point.
  static void What_is_left_of_the_lake_is_seen_from_afar() {
    const int S = LavaRibbon.CutSide;
    Vector3 east, north;
    LavaMeshes.Level(Up, out east, out north);
    // About its middle, with its middle under the edit, as wide.
    var hole = new Vector3(60, 0, -40);
    const float wide = 150;
    var off = new float[S * S];
    for (int k = 0; k < off.Length; k++) {
      Func<int, float> at = i => (2f * i / (S - 1) - 1) * (float)LavaRibbon.CutOver * 330;
      off[k] = (east * at(k % S) + north * at(k / S) - hole).magnitude - wide;
    }
    foreach (bool day in new[] { true, false }) foreach (float high in new[] { 3000f, 20000f }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      Line(l, true);
      Look(s, high, 90, 2 * Mathf.Rad2Deg * Mathf.Atan(360 / high));
      s.camera.transform.position += new Vector3(0, 0, -5000);
      s.camera.nearClipPlane = 5;
      var whole = s.Shoot(W, W);
      LavaMeshes.Cut(l.ribbon, off);
      var cut = Keep("cut-" + day + high, s.Shoot(W, W));
      float inside = 0, was = 0; int other = 0, checkedOutside = 0;
      for (int y = 0; y < W; y++) for (int x = 0; x < W; x++) {
        var p = new Vector3((x + 0.5f - W / 2) / (W / 2) * 360, 0, (y + 0.5f - W / 2) / (W / 2) * 360);
        Color a = whole.GetPixel(x, y), b = cut.GetPixel(x, y);
        float d = (p - hole).magnitude - wide;
        // Light spreads a little way over the edge, as past the lake's own.
        if (d < -75) { inside += b.maxColorComponent; was += a.maxColorComponent; }
        // A bank is black at its brink.
        if (d > 25) { checkedOutside++; if (Mathf.Abs(a.r - b.r) + Mathf.Abs(a.g - b.g) > 0.02f) other++; }
      }
      Check((day ? "by day" : "at night") + " from " + high + " m the lake is gone where an edit took it, and only there", was > 100 && inside < 0.03f * was && other == 0 && checkedOutside > W * W / 4, "inside " + inside / was + " of its light, " + other + " of " + checkedOutside + " pixels changed outside");
    }
    using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Line(l, true, false);
      Look(s, 600000, 90, 2);
      s.camera.transform.position += new Vector3(0, 0, -5000);
      s.camera.farClipPlane = 2e6f;
      Func<float> light = () => s.Shoot(W / 8, W / 8).GetPixels().Sum(c => c.r);
      float whole = light();
      LavaMeshes.Cut(l.ribbon, off);
      float left = light() / whole, want = LavaRibbon.Left(off);
      Check("a point of light is as bright as the lake left", whole > 0.05f && Mathf.Abs(left - want) < 0.12f, left + " of its light for " + want + " of the lake, " + whole);
    }
  }

  // Ground that is hidden costs as much as ground that is seen: under lava
  // that hides it none is drawn, and what is seen is the same.
  static void The_ground_under_it_is_not_drawn() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      Look(s, 60);
      Ground(l, x => 100);
      var without = s.Shoot(W, W);
      // Adds to what is there wherever it is drawn, in the ground's place.
      var under = GameObject.CreatePrimitive(PrimitiveType.Plane);
      under.transform.SetParent(s.root.transform, false);
      under.transform.localScale = Vector3.one * 100;
      var m = new Material(Shader.Find("Hidden/Internal-Colored")) { renderQueue = 2000, color = new Color(0, 0, 1, 1) };
      m.SetInt("_SrcBlend", (int)BlendMode.One); m.SetInt("_DstBlend", (int)BlendMode.Zero);
      m.SetInt("_ZTest", (int)CompareFunction.LessEqual); m.SetInt("_ZWrite", 1);
      under.GetComponent<Renderer>().sharedMaterial = m;
      Look(s, 60);
      // Lava's second drawing would hide it again: it is left out.
      l.rest.SetFloat("_Part", 3);
      var with = Keep("under", s.Shoot(W, W));
      var d = Apart(without, with);
      Check("the ground under it is not drawn", d[1] == 0, Said(d));
    }
  }

  // Where lava lets the ground through, at its edge and where it gives way to
  // the line, there is ground behind it and not a hole.
  static void The_ground_is_drawn_wherever_it_shows() {
    foreach (float high in new[] { 200f, 1690f, 1750f, 2000f, 2290f }) using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      s.camera.backgroundColor = Color.blue;
      Look(s, high, 90, 2 * Mathf.Rad2Deg * Mathf.Atan(100 / high));
      s.camera.nearClipPlane = 5;
      Ground(l, Straight);
      var under = GameObject.CreatePrimitive(PrimitiveType.Plane);
      under.transform.SetParent(s.root.transform, false);
      under.transform.localScale = Vector3.one * 100;
      var m = new Material(Shader.Find("Hidden/Internal-Colored")) { renderQueue = 2000, color = Color.black };
      m.SetInt("_SrcBlend", (int)BlendMode.One); m.SetInt("_DstBlend", (int)BlendMode.Zero);
      m.SetInt("_ZTest", (int)CompareFunction.LessEqual); m.SetInt("_ZWrite", 1);
      under.GetComponent<Renderer>().sharedMaterial = m;
      int holes = Keep("shows-" + high, s.Shoot(W, W)).GetPixels32().Count(c => c.b > c.r + 25);
      Check("the ground is drawn wherever it shows, from " + high + " m", holes == 0, holes + " pixels are holes");
    }
  }

  static void Its_light_is_the_same_near_and_far() {
    foreach (bool day in new[] { true, false }) using (var s = Lit(day)) using (var l = new LavaScene(s, Up)) {
      Line(l, true);
      // Wholly on the flow, 60 m across: over many places, then too far to
      // see a plate.
      var near = new List<Color>();
      for (int k = 0; k < 12; k++) {
        Look(s, 300, 90, 11.4f);
        s.camera.transform.position += Vector3.forward * (k * 290 - 1600);
        near.AddRange(Keep("mean-" + day + k, s.Shoot(W, W)).GetPixels());
      }
      Look(s, 30000, 90, 0.1146f);
      s.camera.nearClipPlane = 100;
      Color a = Mean(near), b = Mean(s.Shoot(2, 2).GetPixels());
      float off = Mathf.Max(Mathf.Abs(a.r - b.r), Mathf.Max(Mathf.Abs(a.g - b.g), Mathf.Abs(a.b - b.b)));
      Check((day ? "by day" : "at night") + " its mean light is the same near and far", off < 0.05f, a + " near, " + b + " far");
    }
  }

  static void The_line_is_whole_from_any_height() {
    using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Line(l, true);
      foreach (float high in new[] { 3000f, 8000f, 20000f, 80000f, 300000f }) {
        Look(s, high, 90, Mathf.Min(40, 2 * Mathf.Rad2Deg * Mathf.Atan(1500 / high)));
        // 60 degrees over 1080 lines, as a player has it.
        int lines = Mathf.Clamp((int)(1080 * s.camera.fieldOfView / 60), 16, 1024);
        var t = s.Shoot(lines, lines);
        // As far along as it is wide: plates are dark, a line is not.
        int along = Mathf.Max(1, (int)(2 * Half / high / 2 / Mathf.Tan(s.camera.fieldOfView * Mathf.Deg2Rad / 2) * lines));
        var bright = new List<float>();
        float wide = 1e9f;
        for (int y = 1; y < lines - 1; y++) {
          float most = 0; int n = 0;
          for (int x = 0; x < lines; x++) most = Mathf.Max(most, t.GetPixel(x, y).r);
          for (int x = 0; x < lines; x++) if (t.GetPixel(x, y).r > most * 0.5f) n++;
          bright.Add(most); wide = Mathf.Min(wide, n);
        }
        float least = Enumerable.Range(0, bright.Count - along + 1).Min(i => bright.Skip(i).Take(along).Average());
        Check("from " + high + " m at night it is a line without a gap", least > 0.12f && wide >= 1, "at its dimmest " + least.ToString("0.00") + ", at its narrowest " + wide + " pixels");
      }
    }
  }

  // As KSP does.
  static void Night_is_night_with_the_Sun_put_out() {
    using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Ground(l, Straight); Line(l, false);
      var plume = new GameObject("a plume");
      plume.transform.SetParent(s.root.transform, false);
      var mouth = new LavaRibbon { Middle = new Vec3(0, R, 0) };
      mouth.Mouths.Add(new KeyValuePair<Vec3, float>(new Vec3(-60, 0, 0), 15));
      l.steam.SetVector("_Up", new Vector4(0, 1, 0, (float)R));
      plume.AddComponent<MeshFilter>().sharedMesh = LavaMeshes.Steam(mouth);
      plume.AddComponent<MeshRenderer>().sharedMaterial = l.steam;
      Look(s, 250);
      var set = s.Shoot(W, W);
      s.sun.enabled = false;
      var none = Keep("sun-out", s.Shoot(W, W));
      var d = Apart(set, none);
      Check("with the Sun put out it is as with the Sun set", d[0] < 1 && Mean(set.GetPixels()).r > 0.05f, Said(d));
    }
  }

  static void A_moved_origin_changes_nothing() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      Ground(l, Straight); Line(l, false);
      Look(s, 60, 40);
      var a = s.Shoot(W, W);
      s.root.transform.position = new Vector3(4096, -1024, 2048);
      Look(s, 60, 40);
      var d = Apart(a, s.Shoot(W, W));
      Check("a moved origin changes nothing", d[0] < 0.5f, Said(d));
    }
  }

  static void Two_cameras_see_what_one_does() {
    using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Ground(l, Straight); Line(l, false);
      Look(s, 150, 35);
      s.camera.nearClipPlane = 1;
      var one = s.Shoot(W, W);
      // KSP's far camera from 285 m, the near one to 300 m over its picture.
      foreach (var m in new[] { l.solid, l.rest, l.ribbon }) m.SetFloat("_NearEnds", 300);
      s.camera.nearClipPlane = 285;
      var far = s.Shoot(W, W);
      s.camera.nearClipPlane = 1; s.camera.farClipPlane = 300;
      var near = s.Shoot(W, W);
      Color32[] a = one.GetPixels32(), b = far.GetPixels32(), c = near.GetPixels32();
      int twice = 0, gone = 0;
      for (int i = 0; i < a.Length; i++) {
        int sum = b[i].r + c[i].r;
        if (sum > a[i].r + 12) twice++;
        if (sum < a[i].r - 12) gone++;
      }
      Check("two cameras see what one does", twice + gone < W * W / 200, twice + " pixels twice, " + gone + " in neither, of " + W * W);
    }
  }

  static void It_flows_without_a_jump() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      Ground(l, Straight);
      Look(s, 60);
      double round = LavaTime.PeriodS * LavaTime.Periods;
      Func<double, Texture2D> at = t => { l.At(t); return s.Shoot(W, W); };
      // A jump would be there however short the time: what a tenth of a
      // frame changes is a tenth. Fourteen layings end in the time gone by.
      float usual = 0, jump = 0;
      for (double t = 3; t < 101; t += 3.7) {
        var now = at(t);
        float frame = Apart(now, at(t + 0.02))[0], tenth = Apart(now, at(t + 0.002))[0];
        usual = Mathf.Max(usual, frame); jump = Mathf.Max(jump, tenth / frame);
      }
      Check("in a tenth of a frame it moves a tenth", jump < 0.2f, "at most " + jump.ToString("0.00") + " of a frame's " + usual.ToString("0.0"));
      var wrap = Apart(at(round - 0.001), at(round + 0.001));
      Check("where its time wraps too", wrap[0] < 0.2f * usual, Said(wrap));
      Check("it stands in a pause", Apart(at(100), at(100))[1] == 0, "");
      var moved = Apart(Keep("flow-100", at(100)), Keep("flow-102", at(102)));
      Check("it moves", moved[0] > 4, Said(moved));
    }
  }

  static void It_shines_at_night_and_dies_at_the_sea() {
    using (var s = Lit(false)) using (var l = new LavaScene(s, Up)) {
      Look(s, 60);
      var g = Ground(l, x => 100);
      Color high = Mean(s.Shoot(W, W).GetPixels());
      UnityEngine.Object.DestroyImmediate(g.gameObject);
      Ground(l, x => 100, null, 0, 0.2f);
      Color low = Mean(s.Shoot(W, W).GetPixels());
      Check("at night it shines with no Sun", high.r > 0.2f && high.r > 1.5f * high.g && high.g > high.b, high.ToString());
      Check("where the sea takes it it is black", low.r < 0.03f, low.ToString());
    }
  }

  static void Samples_are_as_many_as_said() {
    using (var s = Lit(true)) using (var l = new LavaScene(s, Up)) {
      Look(s, 60, 40);
      Ground(l, Straight);
      var n = l.Samples(W, W);
      Check("texture samples are at most as many as said", n[1] > 0 && Mathf.Round(n[1]) <= 13, "mean " + n[0].ToString("0.0") + ", most " + n[1].ToString("0"));
      Line(l, true);
      n = l.Samples(W, W, true);
      Check("and the line's", n[1] > 0 && Mathf.Round(n[1]) <= 7, "mean " + n[0].ToString("0.0") + ", most " + n[1].ToString("0"));
    }
  }
}
