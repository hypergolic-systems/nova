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
  //   buildings: KSC's scenery, not the terrain) are one Scenery mesh, sent
  //   once to a server's data directory (OfferScenery, SceneryWanted). It is
  //   put together from the colliders' meshes and their transforms under
  //   the body, not from where KSP draws them, so it is the same to the bit
  //   in every session and every scene and its name is a digest of it;
  //   KSP draws it there (HomeFrame.cs). Looked for once a second at the
  //   space centre and in flight, while a vessel or the camera is near the
  //   site, once a scene, when the pad's own collider is there and two looks
  //   running find the same.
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
    // For how many frames the looks must agree.
    const int ScenerySettledFrames = 30;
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

    // A site's scenery being put together off the main thread, and what each
    // came to: offered, and kept to answer SceneryWanted.
    readonly Dictionary<string, System.Threading.Tasks.Task<P.Scenery>> sceneryBuilding = new Dictionary<string, System.Threading.Tasks.Task<P.Scenery>>();
    readonly Dictionary<string, P.Scenery> scenery = new Dictionary<string, P.Scenery>();
    // The scene each site was last gathered in, and when it was last looked
    // for.
    readonly Dictionary<string, int> sceneryGatheredIn = new Dictionary<string, int>();
    float sceneryLookedAt = -1f;
    // What each site's last look found, and the scene and frame since which
    // the looks have agreed.
    readonly Dictionary<string, List<Standing>> sceneryLast = new Dictionary<string, List<Standing>>();
    readonly Dictionary<string, (int Scene, int Frame)> scenerySince = new Dictionary<string, (int, int)>();

    // When each vessel was last reported below its ground; the snapshot
    // tick each was last judged below at; the newest tick judged.
    readonly Dictionary<uint, float> belowReported = new Dictionary<uint, float>();
    readonly Dictionary<uint, ulong> belowAtTick = new Dictionary<uint, ulong>();
    ulong belowJudgedTick;
    uint belowEpoch;

    // For the test hooks.
    internal sealed class TerrainStats {
      public int Wanted, Answered, Unanswerable, SpreadOverFrames, SceneryOffered, ScenerySent, SceneryLooks, BelowTerrainSent;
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
      sceneryBuilding.Clear();
      sceneryGatheredIn.Clear();
      sceneryLast.Clear();
      scenerySince.Clear();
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
      bool flying = HighLogic.LoadedSceneIsFlight && FlightGlobals.ready;
      if (flying || HighLogic.LoadedScene == GameScenes.SPACECENTER) LookForScenery();
      if (flying) CheckBelowTerrain();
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
    // in this scene: gather it once the pad is there and the looks at it have
    // agreed for ScenerySettledFrames, and offer it to the server.
    //
    // The space centre is put together over frames, not seconds: the
    // crawlerway and the grounds between the buildings take their level
    // three frames after they start (UpgradeableSlave), which on a slow
    // machine is more than a second.
    void LookForScenery() {
      OfferBuilt();
      float now = Time.realtimeSinceStartup;
      if (sceneryLookedAt >= 0f && now - sceneryLookedAt < SceneryEveryS) return;
      sceneryLookedAt = now;
      int scene = UnityEngine.SceneManagement.SceneManager.GetActiveScene().handle;
      foreach (P.LaunchSite site in Install.Sites) {
        if (sceneryGatheredIn.TryGetValue(site.Name, out int gathered) && gathered == scene) continue;
        if (site.Body >= FlightGlobals.Bodies.Count) continue;
        CelestialBody body = FlightGlobals.Bodies[(int)site.Body];
        Vector3d at = body.GetWorldSurfacePosition(site.Latitude * 180.0 / Math.PI, site.Longitude * 180.0 / Math.PI, site.Altitude);
        if (!Near(at)) continue;
        terrainStats.SceneryLooks++;
        // The pad's own collider is the sign that KSP has built the site.
        if (!PadBuilt(body, at)) continue;
        List<Standing> found = Gather(body, site);
        if (found.Count == 0) continue;
        if (!sceneryLast.TryGetValue(site.Name, out List<Standing> last) || !Same(last, found) || !scenerySince.TryGetValue(site.Name, out var since) || since.Scene != scene)
          scenerySince[site.Name] = since = (scene, Time.frameCount);
        sceneryLast[site.Name] = found;
        if (Time.frameCount - since.Frame < ScenerySettledFrames) continue;
        sceneryGatheredIn[site.Name] = scene;
        string name = site.Name, facilities = FacilityLevels();
        sceneryBuilding[name] = System.Threading.Tasks.Task.Run(() => Assemble(name, facilities, found));
      }
    }

    // Offer what has been put together since the last frame.
    void OfferBuilt() {
      if (sceneryBuilding.Count == 0) return;
      foreach (string site in new List<string>(sceneryBuilding.Keys)) {
        var building = sceneryBuilding[site];
        if (!building.IsCompleted) continue;
        sceneryBuilding.Remove(site);
        if (building.IsFaulted) {
          Log.Warn("the scenery of " + site + " could not be put together: " + building.Exception.GetBaseException());
          continue;
        }
        P.Scenery built = building.Result;
        scenery[site] = built;
        terrainStats.SceneryOffered++;
        terrainStats.LastScenery = site + ": " + built.Vertices.Count + " vertices, " + built.Triangles.Length / 3 + " triangles, " + BitConverter.ToString(built.Name).Replace("-", "").ToLowerInvariant();
        Log.Info("scenery for " + terrainStats.LastScenery);
        Send("offer_scenery", new P.Command { OfferScenery = new P.OfferScenery { Site = site, Name = built.Name } });
      }
    }

    // The server does not have what it was offered.
    void OnSceneryWanted(P.SceneryWanted w) {
      if (!scenery.TryGetValue(w.Site, out P.Scenery built) || !Equal(built.Name, w.Name)) {
        // Offered before, and gathered again since: that offer is answered
        // by itself.
        Log.Info("the server asked for scenery of " + w.Site + " that is no longer what KSP has");
        return;
      }
      terrainStats.ScenerySent++;
      Log.Info("the server has not got the scenery of " + w.Site + ": sent");
      Send("scenery", new P.Command { Scenery = built });
    }

    static bool Equal(byte[] a, byte[] b) {
      if (a == null || b == null || a.Length != b.Length) return false;
      for (int i = 0; i < a.Length; i++) if (a[i] != b[i]) return false;
      return true;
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

    // A scenery collider: its mesh in its own axes, and those axes in the
    // body's (Unity's: +Y north).
    struct Standing {
      public Mesh Of;
      public Vector3[] Vertices;
      public int[] Triangles;
      public Affine Pose;
      public string Path;
      public Transform Where;
      // On something that moves (a dish), at rest here.
      public bool Moves;
    }

    // A transform in single precision, multiplied out as Unity does it: with
    // the body at angle 0 (HomeFrame.cs) this is what KSP draws, to a
    // fraction of a millimetre (measured). Every step is rounded by a cast,
    // since Mono may carry more than single precision between them.
    struct Affine {
      public float XX, XY, XZ, YX, YY, YZ, ZX, ZY, ZZ, X, Y, Z;

      public static Affine Local(Transform t, Quaternion q) {
        Vector3 p = t.localPosition, s = t.localScale;
        float x2 = (float)(q.x + q.x), y2 = (float)(q.y + q.y), z2 = (float)(q.z + q.z);
        float xx = (float)(q.x * x2), yy = (float)(q.y * y2), zz = (float)(q.z * z2);
        float xy = (float)(q.x * y2), xz = (float)(q.x * z2), yz = (float)(q.y * z2);
        float wx = (float)(q.w * x2), wy = (float)(q.w * y2), wz = (float)(q.w * z2);
        return new Affine {
          XX = (float)((float)(1f - (float)(yy + zz)) * s.x), XY = (float)((float)(xy - wz) * s.y), XZ = (float)((float)(xz + wy) * s.z), X = p.x,
          YX = (float)((float)(xy + wz) * s.x), YY = (float)((float)(1f - (float)(xx + zz)) * s.y), YZ = (float)((float)(yz - wx) * s.z), Y = p.y,
          ZX = (float)((float)(xz - wy) * s.x), ZY = (float)((float)(yz + wx) * s.y), ZZ = (float)((float)(1f - (float)(xx + yy)) * s.z), Z = p.z,
        };
      }

      static float Dot(float a, float b, float c, float x, float y, float z) => (float)((float)((float)(a * x) + (float)(b * y)) + (float)(c * z));

      // This after `m`: a child's `m` in this one's parent.
      public Affine Times(Affine m) => new Affine {
        XX = Dot(XX, XY, XZ, m.XX, m.YX, m.ZX), XY = Dot(XX, XY, XZ, m.XY, m.YY, m.ZY), XZ = Dot(XX, XY, XZ, m.XZ, m.YZ, m.ZZ), X = (float)(Dot(XX, XY, XZ, m.X, m.Y, m.Z) + X),
        YX = Dot(YX, YY, YZ, m.XX, m.YX, m.ZX), YY = Dot(YX, YY, YZ, m.XY, m.YY, m.ZY), YZ = Dot(YX, YY, YZ, m.XZ, m.YZ, m.ZZ), Y = (float)(Dot(YX, YY, YZ, m.X, m.Y, m.Z) + Y),
        ZX = Dot(ZX, ZY, ZZ, m.XX, m.YX, m.ZX), ZY = Dot(ZX, ZY, ZZ, m.XY, m.YY, m.ZY), ZZ = Dot(ZX, ZY, ZZ, m.XZ, m.YZ, m.ZZ), Z = (float)(Dot(ZX, ZY, ZZ, m.X, m.Y, m.Z) + Z),
      };

      public Vector3d Of(Vector3 v) => new Vector3d(
        (double)XX * v.x + (double)XY * v.y + (double)XZ * v.z + X,
        (double)YX * v.x + (double)YY * v.y + (double)YZ * v.z + Y,
        (double)ZX * v.x + (double)ZY * v.y + (double)ZZ * v.z + Z);

      float At(int i) {
        switch (i) {
          case 0: return X; case 1: return Y; case 2: return Z;
          case 3: return XX; case 4: return XY; case 5: return XZ;
          case 6: return YX; case 7: return YY; case 8: return YZ;
          case 9: return ZX; case 10: return ZY; default: return ZZ;
        }
      }

      public int CompareTo(Affine o) {
        for (int i = 0; i < 12; i++) {
          int c = At(i).CompareTo(o.At(i));
          if (c != 0) return c;
        }
        return 0;
      }
    }

    // The scenery colliders near a site, in an order of their own (Unity
    // lists them in any).
    List<Standing> Gather(CelestialBody body, P.LaunchSite site) {
      double cos = Math.Cos(site.Latitude);
      // In the body's axes as Unity has them.
      Vector3d at = new Vector3d(cos * Math.Cos(site.Longitude), Math.Sin(site.Latitude), cos * Math.Sin(site.Longitude)) * (body.Radius + site.Altitude);
      // The tracking station's dishes turn with the time: as they stand at
      // rest.
      var rest = new Dictionary<Transform, Quaternion>();
      foreach (DishController dishes in UnityEngine.Object.FindObjectsOfType<DishController>()) {
        if (dishes.dishes == null) continue;
        foreach (DishController.Dish d in dishes.dishes) {
          // Not set until it has started, when it has not turned either.
          if (d.elevationTransform != null && Quaternion.Dot(d.elevationInit, d.elevationInit) > 0.5f) rest[d.elevationTransform] = d.elevationInit;
          if (d.rotationTransform != null && Quaternion.Dot(d.rotationInit, d.rotationInit) > 0.5f) rest[d.rotationTransform] = d.rotationInit;
        }
      }
      // An intact runway is one collider, its sections' own switched off;
      // but not before the first change of scene in a KSP, when both stand.
      var doubled = new HashSet<Collider>();
      foreach (RunwayCollisionHandler runway in UnityEngine.Object.FindObjectsOfType<RunwayCollisionHandler>())
        if (runway.runwaySections != null)
          foreach (RunwayCollisionHandler.RunwaySection s in runway.runwaySections) doubled.Add(s.sectionCollider);
      var found = new List<Standing>();
      foreach (Collider c in UnityEngine.Object.FindObjectsOfType<Collider>()) {
        if (!IsScenery(c) || doubled.Contains(c)) continue;
        Bounds own;
        Vector3[] vertices = null;
        int[] triangles = BoxFaces;
        Mesh of = null;
        switch (c) {
          case MeshCollider m when m.sharedMesh != null:
            own = m.sharedMesh.bounds;
            if (!m.sharedMesh.isReadable) break;
            of = m.sharedMesh;
            break;
          case BoxCollider b: own = new Bounds(b.center, b.size); break;
          // Round ones as the box round them.
          case SphereCollider b: own = new Bounds(b.center, Vector3.one * (2f * b.radius)); break;
          case CapsuleCollider b: {
            Vector3 size = Vector3.one * (2f * b.radius);
            size[b.direction] = Mathf.Max(b.height, 2f * b.radius);
            own = new Bounds(b.center, size);
            break;
          }
          default: continue;
        }
        Affine pose = default;
        string path = "";
        bool first = true, under = false, moves = false;
        for (Transform t = c.transform; t != null; t = t.parent) {
          if (t == body.bodyTransform) {
            under = true;
            break;
          }
          bool turns = rest.TryGetValue(t, out Quaternion q);
          moves |= turns;
          Affine local = Affine.Local(t, turns ? q : t.localRotation);
          pose = first ? local : local.Times(pose);
          first = false;
          path = t.name + "/" + path;
        }
        // What does not stand on the body is not its scenery.
        if (!under || first) continue;
        double reach = (pose.Of(own.max) - pose.Of(own.min)).magnitude * 0.5;
        if ((pose.Of(own.center) - at).magnitude - reach > SceneryRadiusM) continue;
        if (of != null) {
          if (!meshData.TryGetValue(of, out var data)) meshData[of] = data = (of.vertices, of.triangles);
          (vertices, triangles) = data;
          if (triangles.Length == 0) continue;
        } else {
          vertices = new Vector3[8];
          for (int i = 0; i < 8; i++)
            vertices[i] = new Vector3((i & 1) != 0 ? own.max.x : own.min.x, (i & 2) != 0 ? own.max.y : own.min.y, (i & 4) != 0 ? own.max.z : own.min.z);
        }
        found.Add(new Standing { Of = of, Vertices = vertices, Triangles = triangles, Pose = pose, Path = path, Where = c.transform, Moves = moves });
      }
      found.Sort((a, b) => {
        int order = string.CompareOrdinal(a.Path, b.Path);
        if (order == 0) order = a.Pose.CompareTo(b.Pose);
        if (order == 0) order = a.Vertices.Length.CompareTo(b.Vertices.Length);
        if (order == 0) order = a.Triangles.Length.CompareTo(b.Triangles.Length);
        for (int i = 0; order == 0 && i < a.Vertices.Length; i++)
          for (int k = 0; order == 0 && k < 3; k++) order = a.Vertices[i][k].CompareTo(b.Vertices[i][k]);
        return order;
      });
      return found;
    }

    // Unity's copies of the scenery's meshes: each is read once.
    readonly Dictionary<Mesh, (Vector3[] Vertices, int[] Triangles)> meshData = new Dictionary<Mesh, (Vector3[], int[])>();

    // Whether two looks at a site found the same.
    static bool Same(List<Standing> a, List<Standing> b) {
      if (a.Count != b.Count) return false;
      for (int i = 0; i < a.Count; i++)
        if (a[i].Of != b[i].Of || a[i].Pose.CompareTo(b[i].Pose) != 0 || a[i].Vertices.Length != b[i].Vertices.Length) return false;
      return true;
    }

    // The colliders as one mesh in the protocol's body-fixed axes (+Z north),
    // and its name: a SHA-256 of all of it, so whatever changes the geometry
    // (a facility's level, a mod, another build of KSP) changes the name,
    // and nothing else does. On a thread of the pool: no Unity objects.
    static P.Scenery Assemble(string site, string facilities, List<Standing> placed) {
      var scenery = new P.Scenery { Site = site, Facilities = facilities };
      var triangles = new List<uint>();
      using (var sha = System.Security.Cryptography.SHA256.Create()) {
        var block = new byte[24];
        var three = new double[3];
        void Add(byte[] bytes, int length) => sha.TransformBlock(bytes, 0, length, null, 0);
        byte[] text = System.Text.Encoding.UTF8.GetBytes(site + "\n" + facilities + "\n");
        Add(text, text.Length);
        foreach (Standing p in placed) {
          uint first = (uint)scenery.Vertices.Count;
          foreach (Vector3 own in p.Vertices) {
            Vector3d v = p.Pose.Of(own);
            three[0] = v.x; three[1] = v.z; three[2] = v.y;
            Buffer.BlockCopy(three, 0, block, 0, 24);
            Add(block, 24);
            scenery.Vertices.Add(new P.Vec3d { X = three[0], Y = three[1], Z = three[2] });
          }
          foreach (int i in p.Triangles) triangles.Add(first + (uint)i);
        }
        scenery.Triangles = triangles.ToArray();
        var indices = new byte[4 * scenery.Triangles.Length];
        Buffer.BlockCopy(scenery.Triangles, 0, indices, 0, indices.Length);
        sha.TransformFinalBlock(indices, 0, indices.Length);
        scenery.Name = sha.Hash;
      }
      return scenery;
    }

    // For the test hooks: how far what a site's last look found is from where
    // KSP draws it now, mm: the largest over every vertex, and over those of
    // the pad's own ground, with how far that is upward.
    internal Dictionary<string, object> SceneryAsDrawn(string site) {
      if (!sceneryLast.TryGetValue(site, out List<Standing> found)) return null;
      CelestialBody body = FlightGlobals.GetHomeBody();
      double worst = 0.0, pad = 0.0, padUp = 0.0;
      string where = "";
      int gone = 0;
      foreach (Standing p in found) {
        if (p.Moves) continue;
        if (p.Where == null) {
          gone++;
          continue;
        }
        Matrix4x4 m = p.Where.localToWorldMatrix;
        bool ground = p.Path.Contains("launchpad_ground_collider");
        foreach (Vector3 own in p.Vertices) {
          var world = new Vector3d(
            (double)m.m00 * own.x + (double)m.m01 * own.y + (double)m.m02 * own.z + m.m03,
            (double)m.m10 * own.x + (double)m.m11 * own.y + (double)m.m12 * own.z + m.m13,
            (double)m.m20 * own.x + (double)m.m21 * own.y + (double)m.m22 * own.z + m.m23);
          Vector3d drawn = BodyFixed(body, world), v = p.Pose.Of(own);
          Vector3d off = drawn - new Vector3d(v.x, v.z, v.y);
          double mm = off.magnitude * 1000.0;
          if (mm > worst) {
            worst = mm;
            where = p.Path;
          }
          if (ground && mm > pad) {
            pad = mm;
            padUp = Vector3d.Dot(off, drawn.normalized) * 1000.0;
          }
        }
      }
      return new Dictionary<string, object> {
        ["colliders"] = found.Count, ["gone"] = gone, ["worst_mm"] = worst, ["worst_at"] = where, ["pad_mm"] = pad, ["pad_up_mm"] = padUp,
        ["angle_deg"] = body.directRotAngle, ["turning"] = body.inverseRotation, ["centre"] = new List<object> { body.position.x, body.position.y, body.position.z },
        ["name"] = scenery.TryGetValue(site, out P.Scenery built) ? BitConverter.ToString(built.Name).Replace("-", "").ToLowerInvariant() : "",
      };
    }

    // What distinguishes the space centre's buildings' geometry: each
    // upgradeable facility's level as stock has it, "<id>=<level>" in the
    // order of id (Scenery.facilities).
    static string FacilityLevels() {
      var ids = new List<string>(ScenarioUpgradeableFacilities.protoUpgradeables.Keys);
      ids.Sort(StringComparer.Ordinal);
      var parts = new List<string>();
      foreach (string id in ids)
        parts.Add(id + "=" + ScenarioUpgradeableFacilities.GetFacilityLevel(id).ToString("R", System.Globalization.CultureInfo.InvariantCulture));
      return string.Join(";", parts);
    }

    static readonly int[] BoxFaces = { 0, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0, 6, 4, 1, 5, 7, 1, 7, 3 };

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
