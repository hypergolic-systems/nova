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
  // - TerrainWanted is answered with TerrainQuads: each quad of the body's
  //   lattice asked for, built as stock's PQS builds it (PQS.BuildQuad, the
  //   steps in Viewer/QuadLattice.cs): its place on the cube-sphere added up
  //   as PQ.Subdivide adds it, stock's float matrix and cache vertices, and
  //   each vertex's height from the PQS's own mods, run as BuildQuad runs
  //   them (OnQuadPreBuild for the quad, then OnVertexBuildHeight a vertex),
  //   so that a quad is the one stock draws there whether or not the camera
  //   has built it. A request is built a quad at a time, at most
  //   BuildBudgetMs of each frame, and sent when whole; a vertex that is not
  //   a number refuses the request (logged), never sends it.
  // - Each launch site's static colliders (the pad, the runway, the
  //   buildings: KSC's scenery, not the terrain) go as one Scenery mesh:
  //   looked for once a second while a vessel or the camera is near the
  //   site, taken once the pad's own collider is there and two looks running
  //   find the same colliders in the same places; again on each flight scene
  //   entered near it, and sent whenever the set differs from the last sent
  //   (a later Scenery replaces the earlier one).
  // - BelowTerrain: a vessel of the server's that the newest snapshot puts
  //   wholly more than BelowTerrainM under its ground (the quads, built
  //   as for the server and kept for a while), in two
  //   snapshots running, has gone through the ground; the server destroys
  //   it (KSP is the backstop). Judged from the server's own state at its
  //   tick, never from what is drawn (extrapolated or predicted).
  //
  // Body-fixed axes are the protocol's: +Z north, the prime meridian on +X,
  // a point at latitude φ and longitude λ along (cos φ cos λ, cos φ sin λ,
  // sin φ), as stock's Planetarium.SphericalVector and BodyFrame have it.
  // The PQS's own local axes are those with Y and Z swapped
  // (CelestialBody.GetRelSurfaceNVector).
  public sealed partial class NovaClient {
    // The most of a frame spent building terrain quads, ms.
    const double BuildBudgetMs = 6.0;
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

    // A request being built.
    sealed class TerrainJob {
      public P.TerrainWanted Wanted;
      public CelestialBody Body;
      public P.TerrainQuads Answer;
      public int Next;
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
    uint belowEpoch;

    // For the test hooks.
    internal sealed class TerrainStats {
      public int Wanted, Answered, Unanswerable, SpreadOverFrames, ScenerySent, SceneryLooks, BelowTerrainSent;
      public long Quads;
      // Of the quads sent, those that were stock's own built quad.
      public long QuadsStockBuilt;
      public double LastMs;
      public int LastFrames, LastQuads;
      public double LongestFrameMs;
      // The frames that built quads, and all their time.
      public int BuildingFrames;
      public double TotalMs;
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
      belowEpoch = 0;
      groundQuads.Clear();
    }

    void OnTerrainWanted(P.TerrainWanted w) {
      terrainStats.Wanted++;
      CelestialBody body = FlightGlobals.Bodies != null && w.Body < FlightGlobals.Bodies.Count ? FlightGlobals.Bodies[(int)w.Body] : null;
      if (body == null || body.pqsController == null) {
        terrainStats.Unanswerable++;
        Log.Warn("terrain request " + w.RequestId + " cannot be answered: body " + w.Body + " has no terrain");
        return;
      }
      terrainJobs.Add(new TerrainJob { Wanted = w, Body = body, Answer = new P.TerrainQuads { RequestId = w.RequestId, Body = w.Body } });
    }

    static Vec3 V(Vector3d v) => new Vec3(v.x, v.y, v.z);
    static Vector3d D(Vec3 v) => new Vector3d(v.X, v.Y, v.Z);

    // The radius of the body's surface (PQS terrain, the sea floor under
    // water) along a body-fixed unit direction, m from its centre: the
    // function the quads' vertices are taken from.
    static double SurfaceRadius(CelestialBody body, Vec3 bodyFixed) {
      PQS pqs = body.pqsController;
      if (pqs == null) return body.Radius;
      return pqs.GetSurfaceHeight(new Vector3d(bodyFixed.X, bodyFixed.Z, bodyFixed.Y));
    }

    // Each frame: build what is asked, within the budget, and send each
    // request that is whole; then the scenery and the backstop.
    void TerrainUpdate() {
      if (State != Link.Up || !HighLogic.LoadedSceneHasPlanetarium) return;
      var clock = Stopwatch.StartNew();
      bool building = terrainJobs.Count > 0;
      long heights = Planet.NovaTerrain.HeightCalls, heightTicks = Planet.NovaTerrain.HeightTicks;
      while (terrainJobs.Count > 0 && clock.Elapsed.TotalMilliseconds < BuildBudgetMs) {
        TerrainJob job = terrainJobs[0];
        job.Frames++;
        double startedAt = clock.Elapsed.TotalMilliseconds;
        bool failed = false;
        while (job.Next < job.Wanted.Quads.Count && clock.Elapsed.TotalMilliseconds < BuildBudgetMs) {
          P.QuadKey k = job.Wanted.Quads[job.Next++];
          P.TerrainQuad quad = StockQuads.Build(job.Body, new QuadKey(k.Face, k.Level, k.X, k.Y), out string why, out bool stockBuilt);
          if (stockBuilt) terrainStats.QuadsStockBuilt++;
          if (quad == null) {
            Log.Warn("terrain request " + job.Wanted.RequestId + ": quad (" + k.Face + ", " + k.Level + ", " + k.X + ", " + k.Y + ") of " + job.Body.bodyName + " cannot be built: " + why + "; the request is not answered");
            failed = true;
            break;
          }
          job.Answer.Quads.Add(quad);
        }
        job.Ms += clock.Elapsed.TotalMilliseconds - startedAt;
        if (failed) {
          terrainStats.Unanswerable++;
          terrainJobs.RemoveAt(0);
          continue;
        }
        if (job.Next < job.Wanted.Quads.Count) break;
        terrainJobs.RemoveAt(0);
        SendQuads(job);
      }
      double spent = clock.Elapsed.TotalMilliseconds;
      if (spent > terrainStats.LongestFrameMs) terrainStats.LongestFrameMs = spent;
      if (building) {
        terrainStats.BuildingFrames++;
        terrainStats.TotalMs += spent;
        Planet.NovaTerrain.QuadHeightCalls += Planet.NovaTerrain.HeightCalls - heights;
        Planet.NovaTerrain.QuadHeightTicks += Planet.NovaTerrain.HeightTicks - heightTicks;
      }
      if (HighLogic.LoadedSceneIsFlight && FlightGlobals.ready) {
        LookForScenery();
        CheckBelowTerrain();
      }
    }

    void SendQuads(TerrainJob job) {
      terrainStats.Answered++;
      terrainStats.Quads += job.Answer.Quads.Count;
      terrainStats.LastMs = job.Ms;
      terrainStats.LastFrames = job.Frames;
      terrainStats.LastQuads = job.Answer.Quads.Count;
      if (job.Frames > 1) {
        terrainStats.SpreadOverFrames++;
        Log.Info("terrain request " + job.Wanted.RequestId + ": " + job.Answer.Quads.Count + " quads over " + job.Frames + " frames, " + job.Ms.ToString("0") + " ms of building");
      }
      Send("terrain_quads", new P.Command { TerrainQuads = job.Answer });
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
      var scenery = new P.Scenery { Site = site, Triangles = triangles.ToArray(), Facilities = FacilityLevels() };
      scenery.Vertices.AddRange(vertices);
      return scenery;
    }

    // What distinguishes the space centre's buildings' geometry: each
    // upgradeable facility's level as stock has it, "<id>=<level>" in the
    // order of id (Scenery.facilities; the server's cache keeps it with the
    // scenery, and a change is a different scenery).
    static string FacilityLevels() {
      var ids = new List<string>(ScenarioUpgradeableFacilities.protoUpgradeables.Keys);
      ids.Sort(StringComparer.Ordinal);
      var parts = new List<string>();
      foreach (string id in ids)
        parts.Add(id + "=" + ScenarioUpgradeableFacilities.GetFacilityLevel(id).ToString("R", System.Globalization.CultureInfo.InvariantCulture));
      return string.Join(";", parts);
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
      if (snap == null || snap.Epoch != epoch) return;
      // A new timeline: nothing judged on the last one carries over.
      if (belowEpoch != epoch) {
        belowEpoch = epoch;
        belowJudgedTick = 0;
        belowAtTick.Clear();
      }
      if (snap.Tick == belowJudgedTick) return;
      ulong previous = belowJudgedTick;
      belowJudgedTick = snap.Tick;
      float now = Time.realtimeSinceStartup;
      foreach (R.VesselMotion m in snap.Vessels) {
        if (!live.TryGetValue(m.Vessel, out LiveVessel lv) || lv.Revision != m.StructureRevision) continue;
        Vessel v = lv.Vessel;
        if (v == null || v.state == Vessel.State.DEAD || !v.loaded || v.parts.Count == 0 || v.rootPart == null) continue;
        if (m.Body >= FlightGlobals.Bodies.Count || m.Position == null || m.Rotation == null) continue;
        CelestialBody body = FlightGlobals.Bodies[(int)m.Body];
        // The server makes this ground itself, caves and all.
        if (body.pqsController == null || Planet.NovaTerrain.Of(body) != null) continue;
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

    // How far the vessel's highest part is above its ground (the quads), m, with
    // its root at the snapshot's pose `m` at `ut`. Each part's place on the
    // vessel is taken from how KSP holds the part tree (rigid: the drawn
    // offset from the root, in the root's axes).
    double HighestClearance(CelestialBody body, Vessel v, R.VesselMotion m, double ut) {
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
        best = Math.Max(best, r - GroundRadius(body, fixedAxes * (1.0 / r)));
        if (best > -BelowTerrainM) break;
      }
      return best;
    }

    // The ground's quads the backstop has built, by body and key, the
    // oldest let go past GroundQuadsKept.
    const int GroundQuadsKept = 64;
    readonly Dictionary<(uint, uint, uint, uint, uint), (Vec3[] Vertices, int[] Triangles)> groundQuads = new Dictionary<(uint, uint, uint, uint, uint), (Vec3[], int[])>();
    readonly Queue<(uint, uint, uint, uint, uint)> groundQuadOrder = new Queue<(uint, uint, uint, uint, uint)>();

    // The radius of the ground along a body-fixed unit direction: where it
    // meets the quad it is in, as built for the server; the PQS's own
    // height where that quad cannot be built.
    double GroundRadius(CelestialBody body, Vec3 bodyFixed) {
      if (!StockQuads.KeyOf(body, bodyFixed, out QuadKey key)) return SurfaceRadius(body, bodyFixed);
      var id = ((uint)body.flightGlobalsIndex, key.Face, key.Level, key.X, key.Y);
      if (!groundQuads.TryGetValue(id, out var quad)) {
        P.TerrainQuad built = StockQuads.Build(body, key, out string _);
        if (built == null) return SurfaceRadius(body, bodyFixed);
        var vertices = new Vec3[built.Vertices.Count];
        for (int i = 0; i < vertices.Length; i++) vertices[i] = new Vec3(built.Vertices[i].X, built.Vertices[i].Y, built.Vertices[i].Z);
        var triangles = new int[built.Triangles.Length];
        for (int i = 0; i < triangles.Length; i++) triangles[i] = (int)built.Triangles[i];
        quad = (vertices, triangles);
        groundQuads[id] = quad;
        groundQuadOrder.Enqueue(id);
        while (groundQuadOrder.Count > GroundQuadsKept) groundQuads.Remove(groundQuadOrder.Dequeue());
      }
      double r = QuadLattice.RadiusAlong(bodyFixed, quad.Vertices, quad.Triangles);
      return double.IsNaN(r) ? SurfaceRadius(body, bodyFixed) : r;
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
