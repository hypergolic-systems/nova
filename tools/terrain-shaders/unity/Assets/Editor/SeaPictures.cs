using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using Nova.Client.Planet;
using UnityEngine;

// Draws the coasts build.sh exported (sea-views.sh), ground and sea. A line
// of sea-views.txt is as Pictures.cs's, then the sea's instants, s: one
// picture each.
public static class SeaPictures {
  public static void All() {
    Debug.Log("NOVA drawing on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    var dir = Environment.GetEnvironmentVariable("NOVA_VIEWS");
    foreach (var line in File.ReadAllLines(Path.Combine(dir, "sea-views.txt"))) {
      var f = line.Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
      if (f.Length > 0) View(Path.Combine(dir, f[0]), f[1], Array.ConvertAll(f, x => { float v; return float.TryParse(x, NumberStyles.Float, CultureInfo.InvariantCulture, out v) ? v : 0; }));
    }
  }

  static void View(string path, string planet, float[] a) {
    float high = a[2], bearing = a[3], air = a[5];
    using (var r = new BinaryReader(File.OpenRead(path + ".bin"))) {
      Func<Vector3> v3 = () => new Vector3(r.ReadSingle(), r.ReadSingle(), r.ReadSingle());
      int count = r.ReadInt32();
      float radius = r.ReadSingle();
      Vector3 up = v3(), ahead = v3(), level = v3();
      var palette = new Vector4[8];
      for (int i = 0; i < 8; i++) palette[i] = v3();
      using (var s = new Scene(Looks.Of(planet), palette)) {
        s.ground.SetFloat("_PlanetRadius", radius);
        if (air > 0) s.Air(planet, radius);
        using (var sea = new SeaScene(s)) {
          if (Looks.Of(planet).Sea != null) Looks.Of(planet).Sea.Wear(sea.ocean);
          float nearest = 1e9f, farthest = 0;
          var all = new List<KeyValuePair<Mesh, object[]>>();
          for (int k = 0; k < count; k++) {
            Vector3 at = v3(), offset = v3(), u = v3();
            var up4 = new Vector4(u.x, u.y, u.z, r.ReadSingle());
            // The sea is there though its bed is far down.
            nearest = Mathf.Min(nearest, Mathf.Max((at - u * up4.w).magnitude - radius, 1));
            int n = r.ReadInt32(), m = r.ReadInt32();
            var p = new Vector3[n]; var nm = new Vector3[n]; var mo = new List<Vector3>(n); var w0 = new List<Vector4>(n); var w1 = new List<Vector4>(n);
            for (int i = 0; i < n; i++) {
              p[i] = v3(); nm[i] = v3(); mo.Add(v3());
              w0.Add(new Vector4(r.ReadSingle(), r.ReadSingle(), r.ReadSingle(), r.ReadSingle()));
              w1.Add(new Vector4(r.ReadSingle(), r.ReadSingle(), r.ReadSingle(), r.ReadSingle()));
              float d = (at + p[i]).magnitude;
              nearest = Mathf.Min(nearest, d); farthest = Mathf.Max(farthest, d);
            }
            var t = new int[m];
            for (int i = 0; i < m; i++) t[i] = r.ReadInt32();
            var mesh = new Mesh { vertices = p, normals = nm };
            mesh.SetUVs(0, w0); mesh.SetUVs(1, w1); mesh.SetUVs(2, mo);
            mesh.triangles = t;
            var held = mesh.bounds; held.Expand(20000); mesh.bounds = held;
            s.Patch(mesh, at, offset, up4, 0);
            all.Add(new KeyValuePair<Mesh, object[]>(mesh, new object[] { at, offset, up4 }));
          }
          foreach (var kv in all) sea.Over(kv.Key, (Vector3)kv.Value[0], (Vector3)kv.Value[1], (Vector4)kv.Value[2], r.ReadSingle(), 0);
          var toSun = Quaternion.AngleAxis(bearing, up) * level * Mathf.Cos(high * Mathf.Deg2Rad) + up * Mathf.Sin(high * Mathf.Deg2Rad);
          s.sun.transform.rotation = Quaternion.LookRotation(-toSun, up);
          s.camera.transform.rotation = Quaternion.LookRotation(ahead, up * Vector3.Dot(ahead, level) - level * Vector3.Dot(ahead, up));
          s.camera.fieldOfView = 60;
          s.camera.nearClipPlane = Mathf.Max(0.3f, nearest * 0.4f);
          s.camera.farClipPlane = farthest * 1.1f;
          s.camera.backgroundColor = new Color(0.62f, 0.76f, 0.86f) * Mathf.Clamp01(high / 15);
          s.Ambient(0.12f);
          var samples = new float[2];
          for (int i = 8; i < a.Length; i++) {
            sea.At(a[i]);
            File.WriteAllBytes(path + (a.Length > 9 ? "-" + (i - 8) : "") + ".png", s.Shoot((int)a[6], (int)a[7], 4).EncodeToPNG());
            if (i == 8) samples = sea.Samples((int)a[6], (int)a[7]);
          }
          Debug.Log("NOVA picture " + path + ".png, " + count + " patches; the sea's samples a pixel: mean " + samples[0].ToString("0.0") + ", most " + samples[1].ToString("0"));
        }
      }
    }
  }
}
