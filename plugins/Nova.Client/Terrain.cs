using System;
using System.Collections.Generic;
using System.Diagnostics;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The ground, from KSP to the server's physics (specs/architecture.md
  // §5.10, D33; design 2026-12-17 server physics §5.8; proto/nova_control
  // .proto, "The ground"):
  //
  // - TerrainWanted is answered with a TerrainPatch: the body's PQS surface
  //   height sampled on a grid tangent to the body at the disc's centre, at
  //   the spacing asked. A request is sampled a share at a time, at most
  //   SampleBudgetMs of each frame, and sent when whole; one that took more
  //   than a frame says so in the log.
  // - Each launch site's static colliders (the pad, the runway, the
  //   buildings: KSC's scenery, not the terrain) go as one Scenery mesh,
  //   once per site per server, when KSP has built them.
  // - BelowTerrain: a vessel of the server's that KSP draws wholly more than
  //   BelowTerrainM under its PQS surface has gone through the ground; the
  //   server destroys it (KSP is the backstop).
  //
  // The height is PQS.GetSurfaceHeight, the function stock's own terrain
  // altitude (CelestialBody.TerrainAltitude) and its quad builder use: the
  // same mods, in the same order, as built every vertex KSP draws. The
  // drawn surface is that function at the quads' vertices with flat
  // triangles between them; a sample is exact at its point. PQS works from
  // its mods' setup, not from any quad built near the camera, so a patch
  // can be sampled anywhere on the body.
  //
  // Body-fixed axes are the protocol's: +Z north, the prime meridian on +X,
  // a point at latitude φ and longitude λ along (cos φ cos λ, cos φ sin λ,
  // sin φ), as stock's Planetarium.SphericalVector and BodyFrame have it.
  // The PQS's own local axes are those with Y and Z swapped
  // (CelestialBody.GetRelSurfaceNVector).
  public sealed partial class NovaClient {
    // The most of a frame spent sampling terrain, ms.
    const double SampleBudgetMs = 6.0;
    // How far below the ground a vessel KSP draws must be to be reported, m.
    const double BelowTerrainM = 2.0;
    // A vessel reported below the ground is not reported again sooner, s
    // (wall clock).
    const float BelowTerrainRepeatS = 1f;
    // Scenery is what lies within this of a launch site, m.
    const double SceneryRadiusM = 3000.0;
    // KSP's layer for scenery colliders ("Local Scenery"); terrain quads
    // are on it too and are left out.
    const int SceneryLayer = 15;

    // A request being sampled.
    sealed class TerrainJob {
      public P.TerrainWanted Wanted;
      public CelestialBody Body;
      public Vector3d Origin, East, Back;
      public int N;
      public double[] Heights;
      public int Next;
      public int Frames;
      public double Ms;
    }
    readonly Queue<TerrainJob> terrainJobs = new Queue<TerrainJob>();
    // Sites whose scenery the server has been sent, for this server.
    readonly HashSet<string> scenerySent = new HashSet<string>();
    // When each vessel was last reported below its ground.
    readonly Dictionary<uint, float> belowReported = new Dictionary<uint, float>();

    // For the test hooks.
    internal sealed class TerrainStats {
      public int Wanted, Answered, Unanswerable, SpreadOverFrames, ScenerySent, BelowTerrainSent;
      public long Samples;
      public double LastMs;
      public int LastFrames, LastSamples;
      public double LongestFrameMs;
      public string LastScenery = "";
    }
    internal readonly TerrainStats terrainStats = new TerrainStats();

    // A new server: it was sent nothing.
    void TerrainConnected() {
      terrainJobs.Clear();
      scenerySent.Clear();
      belowReported.Clear();
    }

    void OnTerrainWanted(P.TerrainWanted w) {
      terrainStats.Wanted++;
      TerrainJob job = TerrainJobFor(w);
      if (job == null) {
        terrainStats.Unanswerable++;
        Log.Warn("terrain request " + w.RequestId + " cannot be answered: body " + w.Body + ", radius " + w.RadiusM + " m, spacing " + w.SpacingM + " m");
        return;
      }
      terrainJobs.Enqueue(job);
    }

    // The grid for `w`: tangent at the disc's centre, +X east, +Y up, +Z
    // the third axis (east × up, south), wide enough to hold the disc.
    static TerrainJob TerrainJobFor(P.TerrainWanted w) {
      if (FlightGlobals.Bodies == null || w.Body >= FlightGlobals.Bodies.Count || w.CentreBodyFixed == null) return null;
      Vector3d c = Frames.Vec(w.CentreBodyFixed);
      if (!(c.magnitude > 0.0) || !(w.SpacingM > 0.0) || !(w.RadiusM > 0.0) || double.IsInfinity(w.RadiusM) || double.IsInfinity(w.SpacingM)) return null;
      Vector3d up = c.normalized;
      Vector3d east = Vector3d.Cross(new Vector3d(0, 0, 1), up);
      east = east.magnitude > 1e-9 ? east.normalized : new Vector3d(0, 1, 0);
      Vector3d back = Vector3d.Cross(east, up);
      double sides = Math.Ceiling(2.0 * w.RadiusM / w.SpacingM) + 1.0;
      int n = (int)Math.Max(2.0, Math.Min(1025.0, sides));
      double half = (n - 1) * w.SpacingM / 2.0;
      return new TerrainJob {
        Wanted = w,
        Body = FlightGlobals.Bodies[(int)w.Body],
        Origin = c - east * half - back * half,
        East = east,
        Back = back,
        N = n,
        Heights = new double[n * n],
      };
    }

    // The radius of the body's surface (PQS terrain, the sea floor under
    // water) along a body-fixed direction, m from its centre.
    static double SurfaceRadius(CelestialBody body, Vector3d bodyFixed) {
      PQS pqs = body.pqsController;
      if (pqs == null) return body.Radius;
      return pqs.GetSurfaceHeight(new Vector3d(bodyFixed.x, bodyFixed.z, bodyFixed.y).normalized);
    }

    // Each frame: sample what is asked, within the budget, and send each
    // request that is whole; then the scenery and the backstop.
    void TerrainUpdate() {
      if (State != Link.Up || !HighLogic.LoadedSceneHasPlanetarium) return;
      var clock = Stopwatch.StartNew();
      while (terrainJobs.Count > 0) {
        TerrainJob job = terrainJobs.Peek();
        job.Frames++;
        double startedAt = clock.Elapsed.TotalMilliseconds;
        int total = job.N * job.N;
        double s = job.Wanted.SpacingM;
        while (job.Next < total) {
          int ix = job.Next % job.N, iz = job.Next / job.N;
          Vector3d p = job.Origin + job.East * (ix * s) + job.Back * (iz * s);
          job.Heights[job.Next] = SurfaceRadius(job.Body, p) - p.magnitude;
          job.Next++;
          // The clock is read once every 64 samples.
          if ((job.Next & 63) == 0 && clock.Elapsed.TotalMilliseconds > SampleBudgetMs) break;
        }
        job.Ms += clock.Elapsed.TotalMilliseconds - startedAt;
        if (job.Next < total) break;
        terrainJobs.Dequeue();
        SendPatch(job);
      }
      double spent = clock.Elapsed.TotalMilliseconds;
      if (spent > terrainStats.LongestFrameMs) terrainStats.LongestFrameMs = spent;
      if (HighLogic.LoadedSceneIsFlight && FlightGlobals.ready) {
        SendScenery();
        CheckBelowTerrain();
      }
    }

    void SendPatch(TerrainJob job) {
      Vector3d up = Vector3d.Cross(job.Back, job.East);
      var patch = new P.TerrainPatch {
        RequestId = job.Wanted.RequestId,
        Body = job.Wanted.Body,
        Origin = Frames.Vec(job.Origin),
        Rotation = Frames.ToProto(FromAxes(job.East, up, job.Back)),
        Nx = (uint)job.N,
        Nz = (uint)job.N,
        SpacingM = job.Wanted.SpacingM,
      };
      patch.Heights = job.Heights;
      terrainStats.Answered++;
      terrainStats.Samples += job.Heights.Length;
      terrainStats.LastMs = job.Ms;
      terrainStats.LastFrames = job.Frames;
      terrainStats.LastSamples = job.Heights.Length;
      if (job.Frames > 1) {
        terrainStats.SpreadOverFrames++;
        Log.Info("terrain request " + job.Wanted.RequestId + ": " + job.Heights.Length + " samples (" + job.N + " a side, " +
          job.Wanted.SpacingM.ToString("0.###") + " m) over " + job.Frames + " frames, " + job.Ms.ToString("0") + " ms of sampling");
      }
      Send("terrain_patch", new P.Command { TerrainPatch = patch });
    }

    // The rotation whose columns are the given orthonormal axes.
    static Frames.Quat FromAxes(Vector3d x, Vector3d y, Vector3d z) {
      double m00 = x.x, m01 = y.x, m02 = z.x;
      double m10 = x.y, m11 = y.y, m12 = z.y;
      double m20 = x.z, m21 = y.z, m22 = z.z;
      double trace = m00 + m11 + m22;
      Frames.Quat q;
      if (trace > 0) {
        double s = Math.Sqrt(trace + 1.0) * 2;
        q = new Frames.Quat((m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s);
      } else if (m00 > m11 && m00 > m22) {
        double s = Math.Sqrt(1.0 + m00 - m11 - m22) * 2;
        q = new Frames.Quat(0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s);
      } else if (m11 > m22) {
        double s = Math.Sqrt(1.0 + m11 - m00 - m22) * 2;
        q = new Frames.Quat((m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s);
      } else {
        double s = Math.Sqrt(1.0 + m22 - m00 - m11) * 2;
        q = new Frames.Quat((m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s);
      }
      return q.Normalized();
    }

    // A world point in the body's fixed axes, m from its centre.
    static Vector3d BodyFixed(CelestialBody body, Vector3d world) =>
      body.BodyFrame.WorldToLocal((world - body.position).xzy);

    // ---- Scenery -------------------------------------------------------------

    // Each launch site the install reported, once its colliders are in the
    // scene: every scenery collider within SceneryRadiusM of it.
    void SendScenery() {
      foreach (P.LaunchSite site in Install.Sites) {
        if (scenerySent.Contains(site.Name) || site.Body >= FlightGlobals.Bodies.Count) continue;
        CelestialBody body = FlightGlobals.Bodies[(int)site.Body];
        Vector3d at = body.GetWorldSurfacePosition(site.Latitude * 180.0 / Math.PI, site.Longitude * 180.0 / Math.PI, site.Altitude);
        P.Scenery scenery = Scenery(body, site.Name, at);
        if (scenery == null) continue;
        scenerySent.Add(site.Name);
        terrainStats.ScenerySent++;
        terrainStats.LastScenery = site.Name + ": " + scenery.Vertices.Count + " vertices, " + scenery.Triangles.Length / 3 + " triangles";
        Log.Info("scenery for " + terrainStats.LastScenery);
        Send("scenery", new P.Command { Scenery = scenery });
      }
    }

    // The scenery colliders near `at` (world) as one mesh in the body's
    // fixed axes; null while KSP has built none there.
    static P.Scenery Scenery(CelestialBody body, string site, Vector3d at) {
      var vertices = new List<P.Vec3d>();
      var triangles = new List<uint>();
      foreach (Collider c in UnityEngine.Object.FindObjectsOfType<Collider>()) {
        if (!c.enabled || c.isTrigger || c.gameObject.layer != SceneryLayer || !c.gameObject.activeInHierarchy) continue;
        if (c.GetComponentInParent<PQ>() != null || c.GetComponentInParent<Part>() != null) continue;
        if (((Vector3d)c.bounds.center - at).magnitude - c.bounds.extents.magnitude > SceneryRadiusM) continue;
        AddCollider(body, c, vertices, triangles);
      }
      if (triangles.Count == 0) return null;
      var scenery = new P.Scenery { Site = site, Triangles = triangles.ToArray() };
      scenery.Vertices.AddRange(vertices);
      return scenery;
    }

    static void AddCollider(CelestialBody body, Collider c, List<P.Vec3d> vertices, List<uint> triangles) {
      Transform t = c.transform;
      var mesh = c as MeshCollider;
      var box = c as BoxCollider;
      if (mesh != null && mesh.sharedMesh != null && mesh.sharedMesh.isReadable) {
        Vector3[] v = mesh.sharedMesh.vertices;
        int[] tris = mesh.sharedMesh.triangles;
        uint first = (uint)vertices.Count;
        foreach (Vector3 x in v) vertices.Add(Frames.Vec(BodyFixed(body, t.TransformPoint(x))));
        foreach (int i in tris) triangles.Add(first + (uint)i);
      } else if (box != null) {
        uint first = (uint)vertices.Count;
        Vector3 h = box.size * 0.5f;
        for (int i = 0; i < 8; i++) {
          var corner = new Vector3((i & 1) != 0 ? h.x : -h.x, (i & 2) != 0 ? h.y : -h.y, (i & 4) != 0 ? h.z : -h.z);
          vertices.Add(Frames.Vec(BodyFixed(body, t.TransformPoint(box.center + corner))));
        }
        // Two triangles a face; the winding is not read (a static mesh).
        int[] faces = { 0, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0, 6, 4, 1, 5, 7, 1, 7, 3 };
        foreach (int i in faces) triangles.Add(first + (uint)i);
      } else {
        // Spheres, capsules and the rest: their bounding box.
        Bounds b = c.bounds;
        uint first = (uint)vertices.Count;
        for (int i = 0; i < 8; i++) {
          var corner = new Vector3((i & 1) != 0 ? b.max.x : b.min.x, (i & 2) != 0 ? b.max.y : b.min.y, (i & 4) != 0 ? b.max.z : b.min.z);
          vertices.Add(Frames.Vec(BodyFixed(body, corner)));
        }
        int[] faces = { 0, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0, 6, 4, 1, 5, 7, 1, 7, 3 };
        foreach (int i in faces) triangles.Add(first + (uint)i);
      }
    }

    // ---- The backstop --------------------------------------------------------

    // Every vessel of the server's KSP draws: wholly (its highest part)
    // more than BelowTerrainM below the PQS surface is reported.
    void CheckBelowTerrain() {
      float now = Time.realtimeSinceStartup;
      foreach (LiveVessel lv in live.Values) {
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD || !v.loaded || v.parts.Count == 0) continue;
        CelestialBody body = v.mainBody;
        if (body == null || body.pqsController == null) continue;
        double clearance = double.NegativeInfinity;
        foreach (Part part in v.parts) {
          clearance = Math.Max(clearance, Clearance(body, part.transform.position));
          if (clearance > -BelowTerrainM) break;
        }
        if (clearance > -BelowTerrainM) continue;
        if (belowReported.TryGetValue(lv.Id, out float at) && now - at < BelowTerrainRepeatS) continue;
        belowReported[lv.Id] = now;
        terrainStats.BelowTerrainSent++;
        Log.Warn("vessel " + lv.Id + " (" + v.vesselName + ") is drawn " + (-clearance).ToString("0.0") + " m under the ground: reported");
        Send("below_terrain", new P.Command { BelowTerrain = new P.BelowTerrain { Vessel = lv.Id } });
      }
    }

    // How far a world point is above the body's PQS surface, m.
    static double Clearance(CelestialBody body, Vector3d world) {
      Vector3d p = BodyFixed(body, world);
      return p.magnitude - SurfaceRadius(body, p);
    }

    // ---- The install ---------------------------------------------------------

    // How far the body's highest ground reaches above its radius, m
    // (BodyDef.highest_terrain_m): the server never asks for ground above
    // it, so it must not be below the true highest point. Stock's own
    // ceiling is PQS.radiusMax (its terrain colliders and warp limits read
    // it), the sum of its mods' own bounds; some mods that raise the ground
    // state no bound (offsets, decals, flattened areas, Voronoi terrain),
    // and theirs is added here, each at its most.
    public static double HighestTerrain(CelestialBody body) {
      PQS pqs = body.pqsController;
      if (pqs == null) return 0.0;
      double sum = 0.0;
      foreach (PQSMod mod in pqs.GetComponentsInChildren<PQSMod>(true)) {
        if (mod == null || !mod.modEnabled || mod.sphere != null && mod.sphere != pqs) continue;
        sum += Math.Max(0.0, Math.Max(mod.GetVertexMaxHeight(), Unbounded(mod)));
      }
      double stock = pqs.radiusMax > 0.0 ? pqs.radiusMax - pqs.radius : 0.0;
      return Math.Max(stock, sum);
    }

    // At most how far a mod that states no bound raises the ground, m.
    static double Unbounded(PQSMod mod) {
      switch (mod) {
        case PQSMod_VertexHeightOffset m: return m.offset;
        case PQSMod_VertexHeightOblate m: return m.height;
        case PQSMod_VertexVoronoi m: return Math.Abs(m.deformation);
        case PQSMod_VoronoiCraters m: return Math.Abs(m.deformation) * (1.0 + Math.Abs(m.jitterHeight));
        case PQSMod_VoronoiCraters2 m: return Math.Abs(m.deformation);
        case PQSMod_MapDecal m: return Math.Abs(m.heightMapDeformity) + Math.Abs(m.absoluteOffset);
        case PQSMod_MapDecalTangent m: return Math.Abs(m.heightMapDeformity) + Math.Abs(m.absoluteOffset);
        case PQSMod_FlattenArea m: return m.flattenTo;
        case PQSMod_FlattenAreaTangential m: return m.flattenTo;
        default: return 0.0;
      }
    }
  }
}
