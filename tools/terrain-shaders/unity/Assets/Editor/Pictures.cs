using System;
using System.Globalization;
using System.IO;
using Nova.Client.Planet;
using UnityEngine;

// Draws the views build.sh exported: a line of views.txt is
//   <name> <planet> <sun's height, degrees> <sun's bearing from ahead> <morph> <air: 0 or 1> <width> <height> [<field of view>]
public static class Pictures {
  public static void All() {
    Debug.Log("NOVA drawing on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    var dir = Environment.GetEnvironmentVariable("NOVA_VIEWS");
    foreach (var line in File.ReadAllLines(Path.Combine(dir, "views.txt"))) {
      var f = line.Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
      if (f.Length == 0) continue;
      Func<int, float> n = i => float.Parse(f[i], CultureInfo.InvariantCulture);
      View(Path.Combine(dir, f[0]), f[1], n(2), n(3), n(4), n(5), (int)n(6), (int)n(7), f.Length > 8 ? n(8) : 55);
    }
  }

  static void View(string path, string planet, float high, float bearing, float morph, float air, int w, int h, float fov) {
    using (var r = new BinaryReader(File.OpenRead(path + ".bin"))) {
      Func<Vector3> v3 = () => new Vector3(r.ReadSingle(), r.ReadSingle(), r.ReadSingle());
      int count = r.ReadInt32();
      float radius = r.ReadSingle();
      Vector3 up = v3(), ahead = v3(), level = v3();
      var palette = new Vector4[8];
      for (int i = 0; i < 8; i++) palette[i] = v3();
      var look = Looks.Of(planet);
      if (look == null) throw new Exception("nothing says how " + planet + " looks (Looks.cs)");
      using (var s = new Scene(look, palette)) {
        s.ground.SetFloat("_PlanetRadius", radius);
        var relief = File.Exists(path + ".relief") ? new BinaryReader(File.OpenRead(path + ".relief")) : null;
        float nearest = 1e9f, farthest = 0, high_up = 0;
        for (int k = 0; k < count; k++) {
          Vector3 at = v3(), offset = v3(), u = v3();
          var up4 = new Vector4(u.x, u.y, u.z, r.ReadSingle());
          // The eye, from the planet's centre.
          if (k == 0) high_up = (new Vector3(u.x, u.y, u.z) * up4.w - at).magnitude;
          int n = r.ReadInt32(), m = r.ReadInt32();
          var p = new Vector3[n]; var nm = new Vector3[n]; var mo = new System.Collections.Generic.List<Vector3>(n);
          var a = new System.Collections.Generic.List<Vector4>(n); var b = new System.Collections.Generic.List<Vector4>(n);
          for (int i = 0; i < n; i++) {
            p[i] = v3(); nm[i] = v3(); mo.Add(v3());
            a.Add(new Vector4(r.ReadSingle(), r.ReadSingle(), r.ReadSingle(), r.ReadSingle()));
            b.Add(new Vector4(r.ReadSingle(), r.ReadSingle(), r.ReadSingle(), r.ReadSingle()));
            float d = (at + p[i] + mo[i] * morph).magnitude;
            nearest = Mathf.Min(nearest, d); farthest = Mathf.Max(farthest, d);
          }
          var t = new int[m];
          for (int i = 0; i < m; i++) t[i] = r.ReadInt32();
          var mesh = new Mesh { vertices = p, normals = nm };
          mesh.SetUVs(0, a); mesh.SetUVs(1, b); mesh.SetUVs(2, mo);
          mesh.triangles = t;
          var made = s.Patch(mesh, at, offset, up4, morph);
          if (relief != null) Scene.Relief(made, relief, morph);
        }
        var toSun = Quaternion.AngleAxis(bearing, up) * level * Mathf.Cos(high * Mathf.Deg2Rad) + up * Mathf.Sin(high * Mathf.Deg2Rad);
        s.sun.transform.rotation = Quaternion.LookRotation(-toSun, up);
        s.camera.transform.rotation = Quaternion.LookRotation(ahead, up * Vector3.Dot(ahead, level) - level * Vector3.Dot(ahead, up));
        s.camera.fieldOfView = fov;
        s.camera.nearClipPlane = Mathf.Max(0.3f, nearest * 0.4f);
        s.camera.farClipPlane = farthest * 1.1f;
        QualitySettings.shadowDistance = Mathf.Clamp(nearest * 60, 300, 10000);
        if (air > 0 && look.SkyTop > 0) { s.Air(planet, radius); s.Sky(up, high_up, toSun); }
        var shot = s.Shoot(w, h, 4);
        var samples = s.Samples(w, h);
        File.WriteAllBytes(path + ".png", shot.EncodeToPNG());
        Debug.Log("NOVA picture " + path + ".png, " + count + " patches; samples a pixel: mean " + samples[0].ToString("0.0") + ", most " + samples[1].ToString("0"));
      }
    }
  }
}
