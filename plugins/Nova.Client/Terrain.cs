using System;
using System.Collections.Generic;
using System.Diagnostics;
using Nova.Client.Viewer;
using UnityEngine;
using P = Nova.Protocol.Control;
using R = Nova.Protocol.Realtime;

namespace Nova.Client {

  // The ground, from KSP to the server's physics (specs/architecture.md
  // §5.10, D33; design 2026-12-17 server physics §5.8; proto/nova_control
  // .proto, "The ground"):
  //
  // - TerrainWanted is answered with a TerrainPatch: the body's PQS surface
  //   on the grid the request describes (Viewer/TerrainGrid.cs: tangent at
  //   the disc's centre, each height along the grid's up). A request is
  //   sampled a share at a time, at most SampleBudgetMs of each frame, and
  //   sent when whole; one that took more than a frame says so in the log.
  //   A queued request a newer one covers is dropped.
  // - Each launch site's static colliders (the pad, the runway, the
  //   buildings: KSC's scenery, not the terrain) go as one Scenery mesh:
  //   looked for once a second while a vessel or the camera is near the
  //   site, taken once the pad's own collider is there and two looks running
  //   find the same colliders in the same places; again on each flight scene
  //   entered near it, and sent whenever the set differs from the last sent
  //   (a later Scenery replaces the earlier one).
  // - BelowTerrain: a vessel of the server's that the newest snapshot puts
  //   wholly more than BelowTerrainM under its PQS surface, in two
  //   snapshots running, has gone through the ground; the server destroys
  //   it (KSP is the backstop). Judged from the server's own state at its
  //   tick, never from what is drawn (extrapolated or predicted).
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
    // How far below the ground a vessel must be to be reported, m.
    const double BelowTerrainM = 2.0;
    // A vessel reported below the ground is not reported again sooner, s
    // (wall clock).
    const float BelowTerrainRepeatS = 1f;
    // Scenery is what lies within this of a launch site, m.
    const double SceneryRadiusM = 3000.0;
    // Scenery is gathered while a vessel or the camera is within this of a
    // launch site, m, at most once every SceneryEveryS (wall clock).
    const double SceneryNearM = 10000.0;
    const float SceneryEveryS = 1f;
    // KSP's layer for scenery colliders ("Local Scenery"); terrain quads
    // are on it too and are left out.
    const int SceneryLayer = 15;

    // A request being sampled.
    sealed class TerrainJob {
      public P.TerrainWanted Wanted;
      public CelestialBody Body;
      public TerrainGrid Grid;
      public double[] Heights;
      public int Next;
      public double Seed;
      public int Frames;
      public double Ms;
    }
    readonly List<TerrainJob> terrainJobs = new List<TerrainJob>();

    // The scenery last sent for each site, for this server.
    readonly Dictionary<string, List<ColliderSummary>> scenerySent = new Dictionary<string, List<ColliderSummary>>();

    // What one collider of a site's scenery came to: its counts and the
    // centroid of its vertices, body-fixed. A site's scenery is the same as
    // before when its colliders are, in whatever order Unity lists them.
    struct ColliderSummary {
      public int Vertices, Triangles;
      public Vector3d Centroid;
    }
    // The flight scene the scenery was last gathered in, by site (a scene's
    // FlightDriver), and when it was last looked for.
    readonly Dictionary<string, int> sceneryGatheredIn = new Dictionary<string, int>();
    float sceneryLookedAt = -1f;
    // What each site's last look found, until two looks running agree.
    readonly Dictionary<string, List<ColliderSummary>> sceneryLast = new Dictionary<string, List<ColliderSummary>>();

    // When each vessel was last reported below its ground; the snapshot
    // tick each was last judged below at; the newest tick judged.
    readonly Dictionary<uint, float> belowReported = new Dictionary<uint, float>();
    readonly Dictionary<uint, ulong> belowAtTick = new Dictionary<uint, ulong>();
    ulong belowJudgedTick;

    // For the test hooks.
    internal sealed class TerrainStats {
      public int Wanted, Answered, Unanswerable, Superseded, SpreadOverFrames, ScenerySent, SceneryLooks, BelowTerrainSent;
      public long Samples, Evaluations;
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
      sceneryGatheredIn.Clear();
      sceneryLast.Clear();
      belowReported.Clear();
      belowAtTick.Clear();
      belowJudgedTick = 0;
    }

    void OnTerrainWanted(P.TerrainWanted w) {
      terrainStats.Wanted++;
      TerrainJob job = TerrainJobFor(w);
      if (job == null) {
        terrainStats.Unanswerable++;
        Log.Warn("terrain request " + w.RequestId + " cannot be answered: body " + w.Body + ", radius " + w.RadiusM + " m, spacing " + w.SpacingM + " m");
        return;
      }
      // A queued request whose disc this one holds is not sampled: the
      // newer answer covers it.
      int before = terrainJobs.Count;
      terrainJobs.RemoveAll(old => old.Wanted.Body == w.Body && Holds(w, old.Wanted, job.Body.Radius));
      terrainStats.Superseded += before - terrainJobs.Count;
      terrainJobs.Add(job);
    }

    // Whether the disc `outer` asks for holds the disc of `inner` (along the
    // surface, at the body's radius).
    static bool Holds(P.TerrainWanted outer, P.TerrainWanted inner, double radius) {
      Vector3d a = Frames.Vec(outer.CentreBodyFixed).normalized, b = Frames.Vec(inner.CentreBodyFixed).normalized;
      double apart = radius * Math.Atan2(Vector3d.Cross(a, b).magnitude, Vector3d.Dot(a, b));
      return apart + inner.RadiusM <= outer.RadiusM;
    }

    static TerrainJob TerrainJobFor(P.TerrainWanted w) {
      if (FlightGlobals.Bodies == null || w.Body >= FlightGlobals.Bodies.Count || w.CentreBodyFixed == null) return null;
      Vec3 centre = V(Frames.Vec(w.CentreBodyFixed));
      TerrainGrid grid = TerrainGrid.For(centre, w.RadiusM, w.SpacingM);
      if (grid == null) return null;
      CelestialBody body = FlightGlobals.Bodies[(int)w.Body];
      double c = centre.Length;
      return new TerrainJob {
        Wanted = w,
        Body = body,
        Grid = grid,
        Heights = new double[grid.Count],
        Seed = SurfaceRadius(body, centre * (1.0 / c)) - c,
      };
    }

    static Vec3 V(Vector3d v) => new Vec3(v.x, v.y, v.z);
    static Vector3d D(Vec3 v) => new Vector3d(v.X, v.Y, v.Z);

    // The radius of the body's surface (PQS terrain, the sea floor under
    // water) along a body-fixed unit direction, m from its centre.
    static double SurfaceRadius(CelestialBody body, Vec3 bodyFixed) {
      PQS pqs = body.pqsController;
      if (pqs == null) return body.Radius;
      return pqs.GetSurfaceHeight(new Vector3d(bodyFixed.X, bodyFixed.Z, bodyFixed.Y));
    }

    // Each frame: sample what is asked, within the budget, and send each
    // request that is whole; then the scenery and the backstop.
    void TerrainUpdate() {
      if (State != Link.Up || !HighLogic.LoadedSceneHasPlanetarium) return;
      var clock = Stopwatch.StartNew();
      while (terrainJobs.Count > 0) {
        TerrainJob job = terrainJobs[0];
        job.Frames++;
        double startedAt = clock.Elapsed.TotalMilliseconds;
        CelestialBody body = job.Body;
        Func<Vec3, double> surface = q => { terrainStats.Evaluations++; return SurfaceRadius(body, q); };
        int total = job.Grid.Count;
        while (job.Next < total) {
          // Each sample from the one before (rows run east, so the seed is
          // the neighbour's but at a row's start).
          job.Seed = job.Heights[job.Next] = job.Grid.Height(job.Next, surface, job.Seed);
          job.Next++;
          // The clock is read once every 32 samples.
          if ((job.Next & 31) == 0 && clock.Elapsed.TotalMilliseconds > SampleBudgetMs) break;
        }
        job.Ms += clock.Elapsed.TotalMilliseconds - startedAt;
        if (job.Next < total) break;
        terrainJobs.RemoveAt(0);
        SendPatch(job);
      }
      double spent = clock.Elapsed.TotalMilliseconds;
      if (spent > terrainStats.LongestFrameMs) terrainStats.LongestFrameMs = spent;
      if (HighLogic.LoadedSceneIsFlight && FlightGlobals.ready) {
        LookForScenery();
        CheckBelowTerrain();
      }
    }

    void SendPatch(TerrainJob job) {
      TerrainGrid g = job.Grid;
      Quat r = g.Rotation;
      var patch = new P.TerrainPatch {
        RequestId = job.Wanted.RequestId,
        Body = job.Wanted.Body,
        Origin = Frames.Vec(D(g.Origin)),
        Rotation = new P.Quatd { X = r.X, Y = r.Y, Z = r.Z, W = r.W },
        Nx = (uint)g.N,
        Nz = (uint)g.N,
        SpacingM = g.Spacing,
      };
      patch.Heights = job.Heights;
      terrainStats.Answered++;
      terrainStats.Samples += job.Heights.Length;
      terrainStats.LastMs = job.Ms;
      terrainStats.LastFrames = job.Frames;
      terrainStats.LastSamples = job.Heights.Length;
      if (job.Frames > 1) {
        terrainStats.SpreadOverFrames++;
        Log.Info("terrain request " + job.Wanted.RequestId + ": " + job.Heights.Length + " samples (" + g.N + " a side, " +
          g.Spacing.ToString("0.###") + " m) over " + job.Frames + " frames, " + job.Ms.ToString("0") + " ms of sampling");
      }
      Send("terrain_patch", new P.Command { TerrainPatch = patch });
    }

    // A world point in the body's fixed axes, m from its centre, as KSP
    // draws the body this frame: the inverse of the frame rule puppets are
    // placed by (Puppet.cs, PlaceAt), turned back by the meridian KSP draws
    // the body at. (Stock's BodyFrame is set from UT and can be a frame
    // apart from the body drawn: 4 m at the KSC.)
    static Vector3d BodyFixed(CelestialBody body, Vector3d world) =>
      Frames.RotateZ(Frames.DirectionToInertial(world - body.position), -DrawnMeridian(body));

    // ---- Scenery -------------------------------------------------------------

    // Once a second, for each launch site the install reported that a
    // vessel or the camera is near and whose scenery has not been gathered
    // in this flight scene: gather it once the pad is there and two looks a
    // second apart agree, and send it if it is not what the server was last
    // sent.
    void LookForScenery() {
      float now = Time.realtimeSinceStartup;
      if (sceneryLookedAt >= 0f && now - sceneryLookedAt < SceneryEveryS) return;
      sceneryLookedAt = now;
      int scene = FlightDriver.fetch != null ? FlightDriver.fetch.GetInstanceID() : 0;
      foreach (P.LaunchSite site in Install.Sites) {
        if (sceneryGatheredIn.TryGetValue(site.Name, out int gathered) && gathered == scene) continue;
        if (site.Body >= FlightGlobals.Bodies.Count) continue;
        CelestialBody body = FlightGlobals.Bodies[(int)site.Body];
        Vector3d at = body.GetWorldSurfacePosition(site.Latitude * 180.0 / Math.PI, site.Longitude * 180.0 / Math.PI, site.Altitude);
        if (!Near(at)) continue;
        terrainStats.SceneryLooks++;
        // The pad's own collider is the sign that KSP has built the site.
        if (!PadBuilt(body, at)) continue;
        var summary = new List<ColliderSummary>();
        P.Scenery scenery = Scenery(site.Name, body, at, summary);
        if (scenery == null) continue;
        // KSP settles the site's objects onto the terrain for a while after
        // the scene starts: what is sent is what two looks running agree on.
        bool settled = sceneryLast.TryGetValue(site.Name, out List<ColliderSummary> last) && Same(last, summary);
        sceneryLast[site.Name] = summary;
        if (!settled) continue;
        sceneryGatheredIn[site.Name] = scene;
        if (scenerySent.TryGetValue(site.Name, out List<ColliderSummary> sent) && Same(sent, summary)) continue;
        scenerySent[site.Name] = summary;
        terrainStats.ScenerySent++;
        terrainStats.LastScenery = site.Name + ": " + scenery.Vertices.Count + " vertices, " + scenery.Triangles.Length / 3 + " triangles";
        Log.Info("scenery for " + terrainStats.LastScenery);
        Send("scenery", new P.Command { Scenery = scenery });
      }
    }

    // Whether the active vessel or the camera is within SceneryNearM of a
    // world point.
    static bool Near(Vector3d at) {
      Vessel v = FlightGlobals.ActiveVessel;
      if (v != null && (v.GetWorldPos3D() - at).magnitude < SceneryNearM) return true;
      Camera cam = FlightCamera.fetch != null ? FlightCamera.fetch.mainCamera : null;
      return cam != null && ((Vector3d)cam.transform.position - at).magnitude < SceneryNearM;
    }

    static bool IsScenery(Collider c) =>
      c != null && c.enabled && !c.isTrigger && c.gameObject.layer == SceneryLayer && c.gameObject.activeInHierarchy &&
      c.GetComponentInParent<PQ>() == null && c.GetComponentInParent<Part>() == null;

    // Whether a scenery collider stands under the site: a ray down through
    // it, from 200 m above, meets one before the terrain.
    static bool PadBuilt(CelestialBody body, Vector3d at) {
      Vector3d up = (at - body.position).normalized;
      RaycastHit[] hits = Physics.RaycastAll((Vector3)(at + up * 200.0), (Vector3)(-up), 400f, 1 << SceneryLayer);
      foreach (RaycastHit h in hits) if (IsScenery(h.collider)) return true;
      return false;
    }

    // The scenery colliders near `at` (world) as one mesh in the body's
    // fixed axes, and what each collider came to; null if there are none.
    static P.Scenery Scenery(string site, CelestialBody body, Vector3d at, List<ColliderSummary> summary) {
      var vertices = new List<P.Vec3d>();
      var triangles = new List<uint>();
      foreach (Collider c in UnityEngine.Object.FindObjectsOfType<Collider>()) {
        if (!IsScenery(c)) continue;
        if (((Vector3d)c.bounds.center - at).magnitude - c.bounds.extents.magnitude > SceneryRadiusM) continue;
        int firstVertex = vertices.Count, firstIndex = triangles.Count;
        AddCollider(body, c, vertices, triangles);
        Vector3d sum = Vector3d.zero;
        for (int i = firstVertex; i < vertices.Count; i++) sum += Frames.Vec(vertices[i]);
        int n = vertices.Count - firstVertex;
        if (n > 0) summary.Add(new ColliderSummary { Vertices = n, Triangles = (triangles.Count - firstIndex) / 3, Centroid = sum / n });
      }
      if (triangles.Count == 0) return null;
      var scenery = new P.Scenery { Site = site, Triangles = triangles.ToArray() };
      scenery.Vertices.AddRange(vertices);
      return scenery;
    }

    // Whether two gatherings of a site are the same colliders: the same
    // counts, each centroid within SameSceneryM of one of the other's,
    // whatever order Unity listed them in. The body's drawn rotation is a single-precision quaternion
    // (about 1e-7 rad, 6 cm at Kerbin's radius), so the same collider
    // gathered in another frame comes back up to about 7 cm off (measured).
    const double SameSceneryM = 0.25;
    static bool Same(List<ColliderSummary> a, List<ColliderSummary> b) {
      if (a.Count != b.Count) return false;
      var used = new bool[b.Count];
      foreach (ColliderSummary x in a) {
        int match = -1;
        for (int j = 0; j < b.Count && match < 0; j++) {
          ColliderSummary y = b[j];
          if (!used[j] && x.Vertices == y.Vertices && x.Triangles == y.Triangles && (x.Centroid - y.Centroid).magnitude <= SameSceneryM) match = j;
        }
        if (match < 0) return false;
        used[match] = true;
      }
      return true;
    }

    static readonly int[] BoxFaces = { 0, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0, 6, 4, 1, 5, 7, 1, 7, 3 };

    static void AddCollider(CelestialBody body, Collider c, List<P.Vec3d> vertices, List<uint> triangles) {
      Transform t = c.transform;
      var mesh = c as MeshCollider;
      var box = c as BoxCollider;
      uint first = (uint)vertices.Count;
      if (mesh != null && mesh.sharedMesh != null && mesh.sharedMesh.isReadable) {
        foreach (Vector3 x in mesh.sharedMesh.vertices) vertices.Add(Frames.Vec(BodyFixed(body, t.TransformPoint(x))));
        foreach (int i in mesh.sharedMesh.triangles) triangles.Add(first + (uint)i);
        return;
      }
      // A box as its box; spheres, capsules and the rest as their bounds.
      // Two triangles a face; the winding is not read (a static mesh).
      for (int i = 0; i < 8; i++) {
        Vector3d corner;
        if (box != null) {
          Vector3 h = box.size * 0.5f;
          corner = t.TransformPoint(box.center + new Vector3((i & 1) != 0 ? h.x : -h.x, (i & 2) != 0 ? h.y : -h.y, (i & 4) != 0 ? h.z : -h.z));
        } else {
          Bounds b = c.bounds;
          corner = new Vector3((i & 1) != 0 ? b.max.x : b.min.x, (i & 2) != 0 ? b.max.y : b.min.y, (i & 4) != 0 ? b.max.z : b.min.z);
        }
        vertices.Add(Frames.Vec(BodyFixed(body, corner)));
      }
      foreach (int i in BoxFaces) triangles.Add(first + (uint)i);
    }

    // ---- The backstop --------------------------------------------------------

    // Each new snapshot: every vessel of the server's in it, its parts where
    // the snapshot puts them (the root's pose, each part's place on the
    // rigid vessel as KSP holds it), against the PQS surface at the
    // snapshot's UT. A vessel whose highest part is more than BelowTerrainM
    // under it in this snapshot and the one judged before is reported.
    void CheckBelowTerrain() {
      R.Snapshot snap = playout.Newest;
      if (snap == null || snap.Tick == belowJudgedTick || snap.Epoch != epoch) return;
      ulong previous = belowJudgedTick;
      belowJudgedTick = snap.Tick;
      float now = Time.realtimeSinceStartup;
      foreach (R.VesselMotion m in snap.Vessels) {
        if (!live.TryGetValue(m.Vessel, out LiveVessel lv) || lv.Revision != m.StructureRevision) continue;
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD || !v.loaded || v.parts.Count == 0 || v.rootPart == null) continue;
        if (m.Body >= FlightGlobals.Bodies.Count || m.Position == null || m.Rotation == null) continue;
        CelestialBody body = FlightGlobals.Bodies[(int)m.Body];
        if (body.pqsController == null) continue;
        double clearance = HighestClearance(body, v, m, snap.Ut);
        if (!(clearance < -BelowTerrainM)) {
          belowAtTick.Remove(m.Vessel);
          continue;
        }
        bool before = belowAtTick.TryGetValue(m.Vessel, out ulong at) && at == previous;
        belowAtTick[m.Vessel] = snap.Tick;
        if (!before) continue;
        if (belowReported.TryGetValue(lv.Id, out float last) && now - last < BelowTerrainRepeatS) continue;
        belowReported[lv.Id] = now;
        terrainStats.BelowTerrainSent++;
        Log.Warn("vessel " + lv.Id + " (" + v.vesselName + ") is " + (-clearance).ToString("0.0") + " m under the ground in two snapshots (tick " + snap.Tick + "): reported");
        Send("below_terrain", new P.Command { BelowTerrain = new P.BelowTerrain { Vessel = lv.Id } });
      }
    }

    // How far the vessel's highest part is above the PQS surface, m, with
    // its root at the snapshot's pose `m` at `ut`. Each part's place on the
    // vessel is taken from how KSP holds the part tree (rigid: the drawn
    // offset from the root, in the root's axes).
    static double HighestClearance(CelestialBody body, Vessel v, R.VesselMotion m, double ut) {
      Transform root = v.rootPart.transform;
      Frames.Quat drawn = Frames.RotationToInertial(root.rotation);
      Quat back = new Quat(drawn.X, drawn.Y, drawn.Z, drawn.W).Conj;
      Quat pose = new Quat(m.Rotation.X, m.Rotation.Y, m.Rotation.Z, m.Rotation.W).Normalized();
      Vec3 position = new Vec3(m.Position.X, m.Position.Y, m.Position.Z);
      double turn = -Frames.MeridianAngle(body, ut);
      double best = double.NegativeInfinity;
      foreach (Part part in v.parts) {
        Vec3 offset = V(Frames.DirectionToInertial((Vector3d)part.transform.position - (Vector3d)root.position));
        Vec3 inertial = position + pose.Rotate(back.Rotate(offset));
        Vec3 fixedAxes = V(Frames.RotateZ(D(inertial), turn));
        double r = fixedAxes.Length;
        if (!(r > 0.0)) continue;
        best = Math.Max(best, r - SurfaceRadius(body, fixedAxes * (1.0 / r)));
        if (best > -BelowTerrainM) break;
      }
      return best;
    }

    // ---- The install ---------------------------------------------------------

    // How far the body's highest ground reaches above its radius, m
    // (BodyDef.highest_terrain_m): the server never asks for ground above
    // it, so it must not be below the true highest point. Stock's own
    // ceiling is PQS.radiusMax (its terrain colliders and warp limits read
    // it), the sum of its mods' own bounds; some mods that raise the ground
    // state no bound (offsets, decals, flattened areas, Voronoi terrain,
    // land classes), and theirs is added here, each at its most.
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
        case PQSLandControl m: {
          // A land class alters the height by its delta (at most 1) times
          // its alterRealHeight.
          double most = 0.0;
          if (m.landClasses != null) foreach (PQSLandControl.LandClass c in m.landClasses) if (c != null) most = Math.Max(most, Math.Abs(c.alterRealHeight));
          return most;
        }
        default: return 0.0;
      }
    }
  }
}
