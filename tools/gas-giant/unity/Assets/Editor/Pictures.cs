using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using Nova.Client.Planet;
using UnityEditor;
using UnityEngine;

// The planet by the client's own material and ball, in a scaled space like
// KSP's: 1000 units to its radius.
public sealed class Stage : IDisposable {
  public const float Size = 1000f;
  public readonly GasGiant planet;
  public readonly Camera camera;
  readonly GameObject ball, eye;

  public Stage(Vector3 at, Quaternion turned) {
    Func<string, UnityEngine.Object> asset = n => AssetDatabase.LoadMainAssetAtPath("Assets/Nova/" + n);
    planet = new GasGiant((Shader)asset("GasGiant.shader"), (Texture)asset("Clouds.asset"), (Texture)asset("Storms.asset"), (Texture)asset("Detail.asset"), ((TextAsset)asset("jool.txt")).text, new GasGiantLook(), 6e6);
    ball = new GameObject("Planet", typeof(MeshFilter), typeof(MeshRenderer));
    ball.transform.SetPositionAndRotation(at, turned);
    ball.GetComponent<MeshFilter>().sharedMesh = GasGiant.Ball(GasGiant.Top * Size);
    planet.Wear(ball.GetComponent<Renderer>());
    planet.Material.SetFloat("_Size", Size);
    eye = new GameObject("Eye", typeof(Camera));
    camera = eye.GetComponent<Camera>();
    camera.clearFlags = CameraClearFlags.SolidColor;
    camera.backgroundColor = Color.black;
    camera.nearClipPlane = 0.5f;
    camera.farClipPlane = 1e7f;
    camera.enabled = false;
  }

  public static Vector3 Way(double latitude, double longitude) {
    double a = latitude * Math.PI / 180, o = longitude * Math.PI / 180;
    return new Vector3((float)(Math.Cos(a) * Math.Cos(o)), (float)Math.Sin(a), (float)(Math.Cos(a) * Math.Sin(o)));
  }

  // As a line of views.txt.
  public void Look(float[] v) {
    Vector3 up = Way(v[1], v[2]), east = Way(0, v[2] + 90), north = Way(v[1] + 90, v[2]);
    Vector3 level = north * Mathf.Cos(v[4] * Mathf.Deg2Rad) + east * Mathf.Sin(v[4] * Mathf.Deg2Rad);
    float pitch = v[5] * Mathf.Deg2Rad;
    Vector3 ahead = level * Mathf.Cos(pitch) + up * Mathf.Sin(pitch), above = up * Mathf.Cos(pitch) - level * Mathf.Sin(pitch);
    Transform t = ball.transform;
    float r = 1f + v[3] / 6e6f;
    camera.transform.SetPositionAndRotation(t.position + t.rotation * (up * (r * Size)), t.rotation * Quaternion.LookRotation(ahead, above));
    camera.fieldOfView = v[6];
    planet.At(v[9]);
    planet.Seen(Way(v[7], v[8]), 1f, r);
  }

  public Texture2D Shoot(int width, int height) {
    var to = RenderTexture.GetTemporary(width, height, 24, RenderTextureFormat.ARGB32, RenderTextureReadWrite.Default, 2);
    camera.targetTexture = to;
    camera.Render();
    RenderTexture.active = to;
    var t = new Texture2D(width, height, TextureFormat.RGB24, false);
    t.ReadPixels(new Rect(0, 0, width, height), 0, 0);
    t.Apply();
    RenderTexture.active = null;
    camera.targetTexture = null;
    RenderTexture.ReleaseTemporary(to);
    return t;
  }

  public void Dispose() {
    UnityEngine.Object.DestroyImmediate(ball);
    UnityEngine.Object.DestroyImmediate(eye);
  }
}

public static class Pictures {
  public static void All() {
    UnityEngine.Debug.Log("NOVA drawing on " + SystemInfo.graphicsDeviceName + ", " + SystemInfo.graphicsDeviceVersion);
    string dir = Environment.GetEnvironmentVariable("NOVA_VIEWS"), only = " " + Environment.GetEnvironmentVariable("NOVA_ONLY") + " ";
    using (var stage = new Stage(new Vector3(31f, -250f, 77f), Quaternion.Euler(0f, 57f, 0f)))
      foreach (var line in File.ReadAllLines("views.txt")) {
        var f = line.Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
        if (f.Length < 10 || f[0] == "#" || only.Trim().Length > 0 && !only.Contains(" " + f[0] + " ")) continue;
        float n;
        stage.Look(Array.ConvertAll(f, x => float.TryParse(x, NumberStyles.Float, CultureInfo.InvariantCulture, out n) ? n : 0f));
        var clock = Stopwatch.StartNew();
        File.WriteAllBytes(Path.Combine(dir, f[0] + ".png"), stage.Shoot(1280, 800).EncodeToPNG());
        UnityEngine.Debug.Log("NOVA picture " + f[0] + ", " + clock.ElapsedMilliseconds + " ms");
      }
  }
}
