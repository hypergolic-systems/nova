using System;
using System.Globalization;
using System.Linq;
using Nova.Client.Planet;
using UnityEngine;

// What must be true of the planet however it is painted.
public static class Tests {
  static int failed;

  static void Check(bool ok, string what) {
    Debug.Log("NOVA " + (ok ? "ok      " : "FAILED  ") + what);
    if (!ok) failed++;
  }

  // latitude, longitude, altitude, heading, pitch, field, the Sun's place, time
  static float[] View(params float[] v) { return new[] { 0f }.Concat(v).ToArray(); }

  static Color32[] Seen(Stage s, params float[] v) {
    s.Look(View(v));
    Texture2D t = s.Shoot(480, 300);
    Color32[] c = t.GetPixels32();
    UnityEngine.Object.DestroyImmediate(t);
    return c;
  }

  static int Most(Color32[] a, Color32[] b) {
    int most = 0;
    for (int i = 0; i < a.Length; i++) most = Mathf.Max(most, Mathf.Abs(a[i].r - b[i].r), Mathf.Max(Mathf.Abs(a[i].g - b[i].g), Mathf.Abs(a[i].b - b[i].b)));
    return most;
  }
  static double Mean(Color32[] a) { return a.Average(c => (c.r + c.g + c.b) / 3.0); }

  public static void All() {
    failed = 0;
    Debug.Log("NOVA testing on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    Clock();
    using (var s = new Stage(new Vector3(31f, -250f, 77f), Quaternion.Euler(0f, 57f, 0f))) {
      Time(s);
      Light(s);
      Fall(s);
      Steady(s);
      Faces(s);
      Hides(s);
    }
    if (failed > 0) throw new Exception(failed + " checks failed");
  }

  // As sound after a hundred thousand years as on the first day.
  static void Clock() {
    double worst = 0;
    foreach (double start in new[] { 0.0, 9.2e6, 9.2e8, 9.2e11 }) foreach (double speed in new[] { 104.0, -52.0, 9.0 }) {
      double rate = speed / 6e6, step = 1000.0, turn = GasGiant.Carried(rate, start + step) - GasGiant.Carried(rate, start) - rate * step;
      turn -= 2 * Math.PI * Math.Round(turn / (2 * Math.PI));
      worst = Math.Max(worst, Math.Abs(turn));
      Check(GasGiant.Carried(rate, start) >= 0 && GasGiant.Carried(rate, start) < 2 * Math.PI, "less than a turn at " + start.ToString("G3", CultureInfo.InvariantCulture) + " s, " + speed + " m/s");
    }
    // A texel of the finest tile at low orbit is some 60 m.
    Check(worst * 6e6 < 10.0, "a step in time carries the clouds as far at any date: " + (worst * 6e6).ToString("G3", CultureInfo.InvariantCulture) + " m off at most");
  }

  static void Time(Stage s) {
    float[] at = { 5, 0, 24e6f, 0, -90, 32, 3, 25, 0 };
    var first = Seen(s, at);
    at[8] = 4e6f;
    var later = Seen(s, at);
    at[8] = 0;
    Check(Most(first, Seen(s, at)) == 0, "one time gives one picture");
    Check(Most(first, later) > 10, "and another time another");
  }

  static void Light(Stage s) {
    Color32[] half = Seen(s, 0, 60, 24e6f, 0, -90, 32, 0, 150, 0);
    Func<float, float> at = x => { Color32 c = half[150 * 480 + (int)(240 + x)]; return (c.r + c.g + c.b) / 3f; };
    // The ball is some 108 pixels from its middle to its edge here.
    Check(at(60) > 40 && at(-60) < 4, "the side to the Sun is lit (" + at(60) + ") and the other is not (" + at(-60) + ")");
    Color32[] night = Seen(s, 5, 0, 60e3f, 60, -8, 60, 0, 180, 0);
    Check(Mean(night) < 3, "it is dark in the clouds at midnight: " + Mean(night));
  }

  // Down over the clouds and to the planet's own level: nothing jumps, least of all where
  // the eye goes through the deck.
  static void Fall(Stage s) {
    foreach (float pitch in new[] { -60f, -5f, 30f }) {
      double before = -1, worst = 0;
      float where = 0;
      int bad = 0;
      for (float h = 76000; h > 44000; h -= 40) {
        var c = Seen(s, 5, 0, h, 60, pitch, 60, 0, 50, 0);
        double now = Mean(c);
        if (now < 2) bad++;
        if (before >= 0 && Math.Abs(now - before) > worst) { worst = Math.Abs(now - before); where = h; }
        before = now;
      }
      Check(worst < 3.0 && bad == 0, "through the deck looking " + pitch + " degrees up, 40 m at a time, the light changes by " + worst.ToString("0.00") + " of 255 at most (at " + where + " m)");
    }
  }

  // A metre's move is no more than a metre's change: positions are good
  // enough close by, and nothing swims.
  static void Steady(Stage s) {
    foreach (float h in new[] { 210e3f, 60e3f }) {
      var a = Seen(s, 5, 0, h, 60, -30, 60, 0, 50, 0);
      var b = Seen(s, 5, 0, h + 1, 60, -30, 60, 0, 50, 0);
      Check(Most(a, b) <= 6, "a metre higher at " + h / 1000 + " km changes no pixel by more than " + Most(a, b) + " of 255");
    }
  }

  // Where two faces of the clouds' cube meet nothing shows. Its levels are each
  // painted a tone of their own here: were another taken for the pixels on the
  // edge, they would stand out.
  static void Faces(Stage s) {
    var clouds = (Cubemap)s.planet.Material.GetTexture("_Base");
    var storms = s.planet.Material.GetTexture("_Storms");
    var levels = new Cubemap(clouds.width, TextureFormat.RGBA32, true) { filterMode = clouds.filterMode, anisoLevel = clouds.anisoLevel, wrapMode = clouds.wrapMode };
    var none = new Cubemap(1, TextureFormat.RGBA32, false);
    for (int f = 0; f < 6; f++) {
      none.SetPixels(new[] { Color.clear }, CubemapFace.PositiveX + f);
      for (int m = 0; m < levels.mipmapCount; m++) levels.SetPixels(Enumerable.Repeat(new Color(0.5f, 0.5f, 0f, m / (levels.mipmapCount - 1f)), Math.Max(1, (clouds.width >> m) * (clouds.width >> m))).ToArray(), CubemapFace.PositiveX + f, m);
    }
    levels.Apply(false);
    none.Apply(false);
    try {
      s.planet.Material.SetTexture("_Base", levels);
      s.planet.Material.SetTexture("_Storms", none);
      int worst = 0;
      foreach (float latitude in new[] { 0f, 35f, 50f }) foreach (float away in new[] { 7e6f, 24e6f }) {
        Color32[] c = Seen(s, latitude, 45, away, 0, -90, away > 1e7f ? 32 : 50, 0, 45, 0);
        for (int y = 100; y < 200; y++) for (int x = 190; x < 290; x++) worst = Mathf.Max(worst, Mathf.Abs(c[y * 480 + x].g - c[y * 480 + x + 1].g), Mathf.Abs(c[y * 480 + x].g - c[y * 480 + 480 + x].g));
      }
      Check(worst <= 5, "no edge between the faces of the clouds' cube: neighbours differ by " + worst + " of 255 at most");
    } finally {
      s.planet.Material.SetTexture("_Base", clouds);
      s.planet.Material.SetTexture("_Storms", storms);
      UnityEngine.Object.DestroyImmediate(levels);
      UnityEngine.Object.DestroyImmediate(none);
    }
  }

  // The planet hides what is behind it; the haze past its edge does not.
  static void Hides(Stage s) {
    var card = GameObject.CreatePrimitive(PrimitiveType.Quad);
    var white = new Material(Shader.Find("Unlit/Color")) { color = Color.white, renderQueue = 3000 };
    card.GetComponent<Renderer>().sharedMaterial = white;
    try {
      s.Look(View(0, 60, 24e6f, 0, -90, 32, 0, 150, 0));
      Transform eye = s.camera.transform;
      card.transform.SetPositionAndRotation(eye.position + eye.forward * 9000f, eye.rotation);
      card.transform.localScale = Vector3.one * 30000f;
      Texture2D t = s.Shoot(480, 300);
      Check(t.GetPixel(300, 150).r < 0.9f && t.GetPixel(20, 20).r > 0.99f, "it hides what is drawn behind it later");
      int ring = 0;
      for (int x = 240; x < 480; x++) if (t.GetPixel(x, 150).r < 0.9f) ring = x;
      Check(ring - 240 < 113, "and its haze does not: hidden out to " + (ring - 240) + " pixels");
      UnityEngine.Object.DestroyImmediate(t);
    } finally {
      UnityEngine.Object.DestroyImmediate(card);
      UnityEngine.Object.DestroyImmediate(white);
    }
  }
}
