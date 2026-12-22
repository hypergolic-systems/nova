using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using Nova.Client.Planet;
using UnityEngine;

// Draws the lava build.sh exported (lava-views.sh), with ground and sea. A line
// of lava-views.txt is as Pictures.cs's, then the lava's instants, s: one
// picture each.
public static class LavaPictures {
  public static void All() {
    Debug.Log("NOVA drawing on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    var dir = Environment.GetEnvironmentVariable("NOVA_VIEWS");
    foreach (var line in File.ReadAllLines(Path.Combine(dir, "lava-views.txt"))) {
      var f = line.Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
      if (f.Length > 0) View(Path.Combine(dir, f[0]), Array.ConvertAll(f, x => { float v; return float.TryParse(x, NumberStyles.Float, CultureInfo.InvariantCulture, out v) ? v : 0; }));
    }
  }

  static void View(string path, float[] a) {
    float high = a[2], bearing = a[3], haze = a[5];
    using (var r = new BinaryReader(File.OpenRead(path + ".bin"))) {
      Func<Vector3> v3 = () => new Vector3(r.ReadSingle(), r.ReadSingle(), r.ReadSingle());
      int count = r.ReadInt32();
      float radius = r.ReadSingle();
      Vector3 up = v3(), ahead = v3();
      var palette = new Vector4[8];
      for (int i = 0; i < 8; i++) palette[i] = v3();
      using (var s = new Scene(Scene.Kerbin, palette)) {
        s.ground.SetFloat("_PlanetRadius", radius);
        s.ground.SetFloat("_HazeDensity", haze / 1000);
        s.ground.SetFloat("_HazeScaleHeight", 5600);
        s.ground.SetColor("_HazeColour", new Color(0.55f, 0.68f, 0.86f));
        using (var sea = new SeaScene(s)) {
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
          var aboves = new List<float>();
          foreach (var kv in all) { aboves.Add(r.ReadSingle()); sea.Over(kv.Key, (Vector3)kv.Value[0], (Vector3)kv.Value[1], (Vector4)kv.Value[2], aboves[aboves.Count - 1], 0); }
          var eye = new Nova.Client.Viewer.Vec3(r.ReadDouble(), 0, 0);
          { double y = r.ReadDouble(), z = r.ReadDouble(); eye = new Nova.Client.Viewer.Vec3(eye.X, z, y); }
          var figures = new List<LavaMeshes.OnGround[]>();
          foreach (var kv in all) {
            if (r.ReadInt32() == 0) { figures.Add(null); continue; }
            var p = kv.Key.vertices; var nm = kv.Key.normals; var mo = new List<Vector3>(); kv.Key.GetUVs(2, mo);
            var l = new LavaMeshes.OnGround[p.Length];
            for (int i = 0; i < l.Length; i++) {
              var way = v3();
              float speed = r.ReadSingle(), along = r.ReadSingle(), travel = r.ReadSingle(), across = r.ReadSingle(), edge = r.ReadSingle(), share = r.ReadSingle(), crust = r.ReadSingle();
              l[i] = new LavaMeshes.OnGround { Position = p[i], Normal = nm[i], Morph = mo[i], Way = new Vector4(way.x, way.y, way.z, i < LavaMeshes.Surface ? 0 : Vector3.Distance(p[i], p[LavaMeshes.Top(i)])), Flow = new Vector4(along, across, speed, crust), Edge = new Vector4(edge, share, r.ReadSingle(), r.ReadSingle()) };
            }
            figures.Add(l);
          }
          var nodes = new NtLavaNode[r.ReadInt32()];
          for (int i = 0; i < nodes.Length; i++)
            nodes[i] = new NtLavaNode { DirectionX = r.ReadDouble(), DirectionY = r.ReadDouble(), DirectionZ = r.ReadDouble(), LevelM = r.ReadDouble(), HalfWidthM = r.ReadSingle(), SpeedMS = r.ReadSingle(), Crust = r.ReadSingle(), AlongM = r.ReadSingle(), TravelS = r.ReadSingle(), Stream = (uint)r.ReadInt32(), Marks = (uint)r.ReadInt32() };
          var ribbon = LavaRibbon.Of(nodes, radius);
          var toLake = ribbon.Middle - eye;
          var lake = new Vector3((float)toLake.X, (float)toLake.Y, (float)toLake.Z);
          var lava = new LavaScene(s, new Vector3((float)ribbon.Up.X, (float)ribbon.Up.Y, (float)ribbon.Up.Z));
          for (int i = 0; i < figures.Count; i++) if (figures[i] != null) {
            var at = (Vector3)all[i].Value[0];
            var u4 = (Vector4)all[i].Value[2];
            lava.Over(figures[i], all[i].Key.triangles, at, at - lake, u4, aboves[i], 0);
          }
          lava.Far(ribbon, lake);
          // As Lava.cs has it.
          var lamp = s.Child("lamp").AddComponent<Light>();
          lamp.type = LightType.Point; lamp.renderMode = LightRenderMode.ForceVertex; lamp.color = new Color(1, 0.30f, 0.07f); lamp.range = 1700;
          lamp.intensity = high < 0 ? 2.4f : 0.5f; lamp.transform.position = lake + up * 60;
          var level = Vector3.ProjectOnPlane(ahead, up).normalized;
          var toSun = Quaternion.AngleAxis(bearing, up) * level * Mathf.Cos(high * Mathf.Deg2Rad) + up * Mathf.Sin(high * Mathf.Deg2Rad);
          s.sun.transform.rotation = Quaternion.LookRotation(-toSun, up);
          s.camera.transform.rotation = Quaternion.LookRotation(ahead, up);
          s.camera.fieldOfView = 60;
          s.camera.nearClipPlane = Mathf.Max(0.3f, nearest * 0.4f);
          s.camera.farClipPlane = farthest * 1.1f;
          s.camera.backgroundColor = new Color(0.62f, 0.76f, 0.86f) * Mathf.Clamp01(high / 15);
          s.Ambient(0.12f * Mathf.Clamp01(high / 15) + 0.02f);
          var samples = new float[2];
          for (int i = 8; i < a.Length; i++) {
            sea.At(a[i]);
            lava.At(a[i]);
            File.WriteAllBytes(path + (a.Length > 9 ? "-" + (i - 8) : "") + ".png", s.Shoot((int)a[6], (int)a[7], 4).EncodeToPNG());
            if (i == 8) samples = lava.Samples((int)a[6], (int)a[7]);
          }
          lava.Dispose();
          Debug.Log("NOVA picture " + path + ".png, " + count + " patches; the lava's samples a pixel: mean " + samples[0].ToString("0.0") + ", most " + samples[1].ToString("0"));
        }
      }
    }
  }
}
