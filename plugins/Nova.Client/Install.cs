using System;
using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // What KSP loaded, reported to the server, and what the server then asks
  // of the prefabs (proto/nova_control.proto, "What a part is").
  //
  // What a part is to the simulation is in Nova's own definition files,
  // which the server reads; nothing of that passes through here. This
  // reports what only KSP has: the names of the parts its part loader
  // holds, their attach nodes as it compiled them (some come from model
  // transforms and some move with a part's variant, so the config files do
  // not give them), the bodies and the launch site.
  static class Install {
    // STAND-IN: stock's launch pad. KSP only knows where its launch sites
    // are once the space centre has been loaded, which is after this is
    // needed. Degrees and metres.
    const double PadLatitude = -0.0972;
    const double PadLongitude = -74.5577;
    const double PadAltitude = 72.5;

    // The parts the server simulates, whose prefabs carry the Nova module.
    public static readonly List<string> Simulated = new List<string>();

    // The parts as last reported: taken before stock's modules (and with
    // them the variants) come off the prefabs. For the harness, which
    // writes the attach nodes out for servers that run with no KSP.
    public static List<P.LoadedPart> Reported = new List<P.LoadedPart>();
    // The launch sites as last reported (Terrain.cs sends their scenery).
    public static List<P.LaunchSite> Sites = new List<P.LaunchSite>();

    public static P.ReportInstall Report() {
      var report = new P.ReportInstall();
      foreach (AvailablePart info in PartLoader.LoadedPartsList) {
        if (info == null || string.IsNullOrEmpty(info.name)) continue;
        report.Parts.Add(Describe(info));
      }
      Reported = new List<P.LoadedPart>(report.Parts);
      Bodies(report);
      Sites = new List<P.LaunchSite> {
        new P.LaunchSite {
          Name = "LaunchPad",
          Body = (uint)FlightGlobals.GetHomeBodyIndex(),
          Latitude = PadLatitude * Math.PI / 180.0,
          Longitude = PadLongitude * Math.PI / 180.0,
          Altitude = PadAltitude,
        },
      };
      report.LaunchSites.AddRange(Sites);
      return report;
    }

    static P.Vec3d Vec(Vector3 v) => new P.Vec3d { X = v.x, Y = v.y, Z = v.z };

    static P.AttachNode Node(AttachNode node) => new P.AttachNode {
      Id = node.id ?? "",
      Kind = node.nodeType == AttachNode.NodeType.Dock ? P.NodeKind.NodeKindDock
        : node.nodeType == AttachNode.NodeType.Surface ? P.NodeKind.NodeKindSurface
        : P.NodeKind.NodeKindStack,
      Position = Vec(node.position),
      Orientation = Vec(node.orientation),
      Size = node.size,
    };

    // A part's name and its prefab's attach nodes, in the part's own axes.
    static P.LoadedPart Describe(AvailablePart info) {
      var loaded = new P.LoadedPart { Name = info.name };
      Part prefab = info.partPrefab;
      if (prefab == null) return loaded;
      foreach (AttachNode node in prefab.attachNodes) loaded.AttachNodes.Add(Node(node));
      if (prefab.srfAttachNode != null && prefab.attachRules != null && prefab.attachRules.srfAttach) {
        P.AttachNode surface = Node(prefab.srfAttachNode);
        surface.Kind = P.NodeKind.NodeKindSurface;
        loaded.SurfaceNode = surface;
      }

      Transform root = prefab.transform.Find("model") ?? prefab.transform;
      P.Bounds bounds = Bounds(prefab, null);
      loaded.Bounds = bounds;

      // A variant holds a copy of every node, changed or not, and applying
      // it overwrites the part's node of the same id (ModulePartVariants);
      // it also switches some of the model's objects on or off. Only the
      // variants under which a node ends up somewhere else, or the model
      // takes another box, are reported, each with the whole node list as
      // it then is (the server requires every variant to restate them all).
      ModulePartVariants variants = prefab.FindModuleImplementing<ModulePartVariants>();
      if (variants == null || variants.variantList == null) return loaded;
      foreach (PartVariant variant in variants.variantList) {
        if (variant == null) continue;
        var under = new P.VariantNodes { Variant = variant.Name ?? "" };
        bool differs = false;
        foreach (AttachNode node in prefab.attachNodes) {
          AttachNode moved = variant.AttachNodes?.Find(n => n.id == node.id);
          if (moved == null) {
            under.AttachNodes.Add(Node(node));
            continue;
          }
          P.AttachNode described = Node(node);
          described.Position = Vec(moved.position);
          described.Orientation = Vec(moved.orientation);
          described.Size = moved.size;
          differs |= moved.position != node.position || moved.orientation != node.orientation || moved.size != node.size;
          under.AttachNodes.Add(described);
        }
        under.Bounds = Bounds(prefab, Switches(variant, root));
        differs |= !SameBounds(under.Bounds, bounds);
        if (differs) loaded.Variants.Add(under);
      }
      return loaded;
    }

    // The objects of the model a variant switches on or off
    // (PartVariant.UpdateModel: the first transform of each name).
    static Dictionary<Transform, bool> Switches(PartVariant variant, Transform root) {
      var switches = new Dictionary<Transform, bool>();
      if (variant.InfoGameObjects == null) return switches;
      foreach (PartGameObjectInfo info in variant.InfoGameObjects) {
        Transform t = variant.FindChild(root, info.Name);
        if (t != null) switches[t] = info.Status;
      }
      return switches;
    }

    // The box of a prefab's meshes in the part's own axes, with the model's
    // objects on or off as they are, or as `switches` sets them. Worked out
    // from the meshes, not Renderer.bounds: a prefab is inactive, and an
    // inactive renderer has no bounds. Null if no mesh shows.
    static P.Bounds Bounds(Part prefab, Dictionary<Transform, bool> switches) {
      Transform part = prefab.transform;
      Matrix4x4 toPart = part.worldToLocalMatrix;
      bool any = false;
      Vector3 min = Vector3.zero, max = Vector3.zero;
      void Add(Transform t, UnityEngine.Bounds local) {
        Matrix4x4 m = toPart * t.localToWorldMatrix;
        Vector3 c = local.center, e = local.extents;
        for (int i = 0; i < 8; i++) {
          Vector3 corner = c + new Vector3((i & 1) == 0 ? -e.x : e.x, (i & 2) == 0 ? -e.y : e.y, (i & 4) == 0 ? -e.z : e.z);
          Vector3 p = m.MultiplyPoint3x4(corner);
          if (!any) {
            min = max = p;
            any = true;
          } else {
            min = Vector3.Min(min, p);
            max = Vector3.Max(max, p);
          }
        }
      }
      bool Shows(Transform t) {
        for (; t != null && t != part; t = t.parent) {
          bool on = switches != null && switches.TryGetValue(t, out bool set) ? set : t.gameObject.activeSelf;
          if (!on) return false;
        }
        return true;
      }
      foreach (MeshRenderer r in part.GetComponentsInChildren<MeshRenderer>(true)) {
        if (!r.enabled || !Shows(r.transform)) continue;
        MeshFilter filter = r.GetComponent<MeshFilter>();
        if (filter != null && filter.sharedMesh != null) Add(r.transform, filter.sharedMesh.bounds);
      }
      foreach (SkinnedMeshRenderer r in part.GetComponentsInChildren<SkinnedMeshRenderer>(true)) {
        if (!r.enabled || !Shows(r.transform) || r.sharedMesh == null) continue;
        Add(r.transform, r.sharedMesh.bounds);
      }
      if (!any) return null;
      return new P.Bounds { Min = Vec(min), Max = Vec(max) };
    }

    // The same for who draws; nothing of a part with no mesh.
    internal static UnityEngine.Bounds BoxOf(Part prefab) {
      P.Bounds b = Bounds(prefab, null);
      var box = new UnityEngine.Bounds();
      if (b != null) box.SetMinMax(new Vector3((float)b.Min.X, (float)b.Min.Y, (float)b.Min.Z), new Vector3((float)b.Max.X, (float)b.Max.Y, (float)b.Max.Z));
      return box;
    }

    static bool SameBounds(P.Bounds a, P.Bounds b) {
      if (a == null || b == null) return a == b;
      const double Mm = 0.001;
      return Math.Abs(a.Min.X - b.Min.X) < Mm && Math.Abs(a.Min.Y - b.Min.Y) < Mm && Math.Abs(a.Min.Z - b.Min.Z) < Mm &&
        Math.Abs(a.Max.X - b.Max.X) < Mm && Math.Abs(a.Max.Y - b.Max.Y) < Mm && Math.Abs(a.Max.Z - b.Max.Z) < Mm;
    }

    static void Bodies(P.ReportInstall report) {
      List<CelestialBody> bodies = FlightGlobals.Bodies;
      for (int i = 0; i < bodies.Count; i++) {
        CelestialBody body = bodies[i];
        CelestialBody parent = body.orbit != null ? body.orbit.referenceBody : null;
        var def = new P.BodyDef {
          Index = (uint)i,
          Name = body.bodyName,
          Parent = parent != null && parent != body ? bodies.IndexOf(parent) : -1,
          Mu = body.gravParameter,
          Radius = body.Radius,
          SoiRadius = body.sphereOfInfluence,
          Rotates = body.rotates,
          RotationPeriod = body.rotationPeriod,
          InitialRotation = body.initialRotation * Math.PI / 180.0,
          TidallyLocked = body.tidallyLocked,
          // The surface (D33): the sea at the radius, and the ceiling of
          // the ground (Terrain.cs).
          Ocean = body.ocean,
          HighestTerrainM = NovaClient.HighestTerrain(body),
          // How its ground is divided into quads (StockQuads.cs).
          Lattice = StockQuads.LatticeOf(body),
          // No air: each body's atmosphere is Nova's (data/Bodies), never KSP's.
        };
        if (def.Parent >= 0) {
          Orbit o = body.orbit;
          def.Orbit = new P.Orbit {
            Body = (uint)def.Parent,
            SemiMajorAxis = o.semiMajorAxis,
            Eccentricity = o.eccentricity,
            Inclination = o.inclination * Math.PI / 180.0,
            Lan = o.LAN * Math.PI / 180.0,
            ArgumentOfPeriapsis = o.argumentOfPeriapsis * Math.PI / 180.0,
            MeanAnomalyAtEpoch = o.meanAnomalyAtEpoch,
            Epoch = o.epoch,
          };
        }
        report.Bodies.Add(def);
      }
    }

    // A solar panel's model, as the server needs it (power.md POW-11,
    // POW-12): the direction of its face (a fixed panel: the transform's
    // forward axis) or of the axis it turns about (a tracking panel: the
    // transform's up axis), in the part's own axes; and how long its
    // deploy animation takes. The clip is the named one, else the model's
    // first animation's first clip (the old NovaDeployableSolarModule's
    // ResolveAnimation: mods that replace meshes rename clips).
    // Resolve a deploy animation clip on `prefab` by name, falling back to
    // the model's first animation's first clip (mods that replace meshes
    // rename clips). Returns the clip duration in seconds (0 if none).
    static double ResolveDeployClip(Part prefab, string animationName, out string clip) => ResolveDeployClip(prefab, animationName, out clip, out _);

    static double ResolveDeployClip(Part prefab, string animationName, out string clip, out Animation animation) {
      clip = "";
      animation = null;
      if (string.IsNullOrEmpty(animationName)) return 0.0;
      Animation[] animations = prefab.FindModelAnimators(animationName);
      Animation found = animations != null && animations.Length > 0 ? animations[0] : null;
      if (found != null) {
        clip = animationName;
      } else {
        foreach (Animation a in prefab.FindModelComponents<Animation>()) {
          foreach (AnimationState state in a) {
            clip = state.name;
            found = a;
            break;
          }
          if (found != null) break;
        }
      }
      AnimationClip c = found != null && !string.IsNullOrEmpty(clip) ? found.GetClip(clip) : null;
      if (c == null) {
        clip = "";
        return 0.0;
      }
      animation = found;
      return c.length;
    }

    static P.PartGeometry Solar(Part prefab, string name, P.SolarModel model, out string clip) {
      var g = new P.PartGeometry { Name = name, SunAxis = new P.Vec3d() };
      Transform t = string.IsNullOrEmpty(model.AxisTransform) ? null : prefab.FindModelTransform(model.AxisTransform);
      if (t != null) {
        Vector3 axis = prefab.transform.InverseTransformDirection(model.Tracking ? t.up : t.forward);
        g.SunAxis = Vec(axis.normalized);
      }
      g.DeploySeconds = ResolveDeployClip(prefab, model.DeployAnimation, out clip);
      return g;
    }

    // A vector of a part's own axes into protocol axes: Y and Z swapped
    // (Frames.cs), so the stack axis is +Z.
    static P.Vec3d Swapped(Vector3 v) => new P.Vec3d { X = v.x, Y = v.z, Z = v.y };

    // Whether `t` shows in its part's model: it and every object above it
    // up to the part switched on. A prefab is inactive as a whole, so
    // activeInHierarchy says nothing there; this asks the same of a prefab
    // and of a part in flight.
    static bool Shows(Transform t, Transform part) {
      for (; t != null && t != part; t = t.parent)
        if (!t.gameObject.activeSelf) return false;
      return t == part;
    }

    // A part's RCS nozzles: the model transforms of that name that show, in
    // KSP's FindModelTransforms order. The one rule for which nozzles there
    // are, used for the report (the order of rcs_nozzles, and so of
    // PartOutput.rcs_thrust) and by NovaPartModule when it applies them.
    public static Transform[] RcsNozzles(Part part, string name) {
      if (string.IsNullOrEmpty(name)) return new Transform[0];
      var shown = new List<Transform>();
      foreach (Transform t in part.FindModelTransforms(name))
        if (t != null && Shows(t, part.transform)) shown.Add(t);
      return shown.ToArray();
    }

    // Which way an RCS nozzle's exhaust leaves, as stock's ModuleRCS has
    // it: the transform's up axis, or its forward axis where the module
    // says useZaxis. Its thrust is the other way.
    public static Vector3 RcsExhaust(Transform nozzle, bool useZ) => useZ ? nozzle.forward : nozzle.up;

    // A part's actuators as the server needs them (specs/design/control.md
    // CTL-20, CTL-21; proto/nova_control.proto PartGeometry), in the part's
    // own axes, protocol convention:
    // - RCS nozzles (RcsNozzles): where each is and where its exhaust goes;
    // - thrust transforms: where each is and where its exhaust goes (the
    //   transform's forward axis; NovaPartModule pushes along -forward);
    // - the gimbal transform (the first of its name): its pivot and its own
    //   x (right) and y (up) axes, which NovaPartModule turns it about;
    // - the control reference: a docking port's control transform, else
    //   the part itself (stock's ModuleCommand's default control point is
    //   the part's own transform), as a rotation relative to the part.
    // Adds to `geometry`, made if null and the part has any of them.
    static void Actuators(Part prefab, P.SimulatedPart simulated, bool rcsUseZ, string controlTransform, ref P.PartGeometry geometry) {
      Transform part = prefab.transform;
      Transform[] nozzles = RcsNozzles(prefab, simulated.RcsTransform);
      Transform[] thrusts = string.IsNullOrEmpty(simulated.ThrustTransform) ? new Transform[0] : prefab.FindModelTransforms(simulated.ThrustTransform);
      Transform[] gimbals = string.IsNullOrEmpty(simulated.GimbalTransform) ? new Transform[0] : prefab.FindModelTransforms(simulated.GimbalTransform);
      bool control = simulated.Command || controlTransform.Length > 0;
      if (nozzles.Length == 0 && thrusts.Length == 0 && gimbals.Length == 0 && !control) return;
      if (geometry == null) geometry = new P.PartGeometry { Name = simulated.Name, SunAxis = new P.Vec3d() };
      P.Nozzle Nozzle(Transform t, Vector3 exhaust) => new P.Nozzle {
        Position = Swapped(part.InverseTransformPoint(t.position)),
        Direction = Swapped(part.InverseTransformDirection(exhaust).normalized),
      };
      foreach (Transform t in nozzles) geometry.RcsNozzles.Add(Nozzle(t, RcsExhaust(t, rcsUseZ)));
      foreach (Transform t in thrusts) if (t != null) geometry.Thrusts.Add(Nozzle(t, t.forward));
      if (gimbals.Length > 0 && gimbals[0] != null) {
        Transform g = gimbals[0];
        geometry.HasGimbal = true;
        geometry.GimbalPivot = Swapped(part.InverseTransformPoint(g.position));
        geometry.GimbalX = Swapped(part.InverseTransformDirection(g.right).normalized);
        geometry.GimbalY = Swapped(part.InverseTransformDirection(g.up).normalized);
        if (gimbals.Length > 1)
          Log.Info(simulated.Name + " has " + gimbals.Length + " gimbal transforms named " + simulated.GimbalTransform + "; the first is reported, and all turn alike");
      }
      geometry.HasControl = control;
      Quaternion reference = Quaternion.identity;
      if (controlTransform.Length > 0) reference = Quaternion.Inverse(part.rotation) * prefab.FindModelTransform(controlTransform).rotation;
      geometry.ControlRotation = Frames.ToProto(Frames.FromUnity(reference));
    }

    // What a part's model calls its transforms and its deploy animation, as
    // the part's own modules have it (specs/part-data.md §2). A mod that
    // replaces the model (ReStock) writes its names into the modules, in
    // memory; the definition has the names of the model it was written for.
    // So: the definition's name where one of the part's modules of that kind
    // has it too (which of several modules is meant is the definition's to
    // say), else the first such module's, and the definition's where there
    // is no such module. Only for what the definition gives the part: a
    // module Nova has no design for adds nothing. A name the model does not
    // have is warned of, since the part then lacks what hangs on it.
    // Adds to `renamed` what came out other than the definition has it.
    static void NamesFromModules(Part prefab, P.SimulatedPart simulated, List<string> renamed) {
      string Name<T>(string what, string defined, Func<T, string> says) where T : PartModule {
        if (string.IsNullOrEmpty(defined)) return defined;
        string first = null;
        foreach (T module in prefab.FindModulesImplementing<T>()) {
          string said = says(module);
          if (string.IsNullOrEmpty(said)) continue;
          if (said == defined) return defined;
          if (first == null) first = said;
        }
        if (first == null) return defined;
        string line = simulated.Name + " " + what + " " + first + " (" + defined + ")";
        if (!renamed.Contains(line)) renamed.Add(line);
        return first;
      }
      void Look(string what, string name) {
        if (!string.IsNullOrEmpty(name) && prefab.FindModelTransform(name) == null)
          Log.Warn("the " + what + " " + name + " of " + simulated.Name + " was not found in its model");
      }

      simulated.ThrustTransform = Name<ModuleEngines>("thrust transform", simulated.ThrustTransform, m => m.thrustVectorTransformName);
      Look("thrust transform", simulated.ThrustTransform);
      simulated.GimbalTransform = Name<ModuleGimbal>("gimbal", simulated.GimbalTransform, m => m.gimbalTransformName);
      Look("gimbal", simulated.GimbalTransform);
      simulated.RcsTransform = Name<ModuleRCS>("RCS nozzle", simulated.RcsTransform, m => m.thrusterTransformName);
      Look("RCS nozzle", simulated.RcsTransform);
      if (simulated.Solar != null) {
        P.SolarModel solar = simulated.Solar;
        solar.AxisTransform = Name<ModuleDeployableSolarPanel>("Sun axis", solar.AxisTransform, m => solar.Tracking ? m.pivotName : m.secondaryTransformName);
        Look("Sun axis", solar.AxisTransform);
        solar.DeployAnimation = Name<ModuleDeployableSolarPanel>("deploy animation", solar.DeployAnimation, m => m.animationName);
      }
      simulated.AntennaDeployAnimation = Name<ModuleDeployableAntenna>("deploy animation", simulated.AntennaDeployAnimation, m => m.animationName);
      simulated.LegAnimation = Name<ModuleWheels.ModuleWheelDeployment>("deploy animation", simulated.LegAnimation, m => m.animationStateName);
      // The same animation under another heading, or a radiator's.
      if (simulated.Shape != null) {
        string deploy = Name<ModuleDeployablePart>("deploy animation", simulated.Shape.DeployAnimation, m => m.animationName);
        simulated.Shape.DeployAnimation = string.IsNullOrEmpty(simulated.LegAnimation) ? deploy : simulated.LegAnimation;
      }
    }

    // Take stock behaviour off the prefabs of the parts the server
    // simulates: every stock module and every stock resource goes, and one
    // NovaPartModule goes on. From then on no instance of the part runs any
    // stock simulation: there is no module left to consume, thrust, stage
    // or decide, and no resource to hold.
    //
    // Nova's own parts (GameData/Nova/Parts) carry the Nova module in their
    // configs, and there is nothing to take off them.
    // What the server asked to have measured on the parts' models (solar
    // panels, deployable antennas, actuators), answered with
    // ReportPartGeometry once the parts are taken over.
    public static readonly List<P.PartGeometry> Geometry = new List<P.PartGeometry>();
    // Each part's measurement, kept for a second report on reconnecting,
    // when the prefabs have been taken over already and stock's modules
    // (useZaxis, a docking port's control transform) are gone.
    static readonly Dictionary<string, P.PartGeometry> measured = new Dictionary<string, P.PartGeometry>();

    // Each simulated part's mesh assembly, one list per part (PartMeshes),
    // answered with ReportPartGeometry once the parts are taken over.
    public static readonly List<List<P.PartMeshes>> Meshes = new List<List<P.PartMeshes>>();

    // Waterfall's part module, which the takeover leaves on a part.
    public const string WaterfallModule = "ModuleWaterfallFX";

    public static void TakeOver(IEnumerable<P.SimulatedPart> parts) {
      Geometry.Clear();
      Meshes.Clear();
      var own = new List<string>();
      var renamed = new List<string>();
      foreach (P.SimulatedPart simulated in parts) {
        AvailablePart info = PartLoader.getPartInfoByName(simulated.Name);
        if (info == null || info.partPrefab == null) {
          Log.Error("the server simulates part '" + simulated.Name + "', which KSP has not loaded");
          continue;
        }
        Part prefab = info.partPrefab;
        // Nova's own parts carry the module in their configs and have no
        // stock module to take off; a part taken over before (a second
        // report on reconnecting) has it already.
        if (prefab.FindModuleImplementing<NovaPartModule>() != null) {
          if (!Simulated.Contains(info.name)) Simulated.Add(info.name);
          if (measured.TryGetValue(simulated.Name, out P.PartGeometry again)) Geometry.Add(again);
          if (prefab.FindModuleImplementing<NovaShapeModule>() != null) own.Add(info.name);
          // Its meshes as they were reported when it was taken over.
          List<P.PartMeshes> before = PartMeshes.Reported(info.name);
          if (before != null) Meshes.Add(before);
          continue;
        }
        // A part with variants (ModulePartVariants) has every variant's
        // meshes in its model, and the module is what switches them on and
        // off. Without it they would all show (an engine with several
        // shrouds and bells in one place), so the base variant's are set
        // now, once, before anything is measured: which RCS nozzles are
        // there is the base variant's. Choosing a variant is not Nova's yet.
        ModulePartVariants variants = prefab.FindModuleImplementing<ModulePartVariants>();
        if (variants != null && variants.variantList != null && variants.variantList.Count > 0) {
          PartVariant chosen = prefab.baseVariant != null && variants.variantList.Contains(prefab.baseVariant)
            ? prefab.baseVariant : variants.variantList[0];
          chosen.UpdateModel(prefab.transform.Find("model") ?? prefab.transform);
        }

        NamesFromModules(prefab, simulated, renamed);

        // Measured before stock's modules come off: the model as it loaded,
        // with the base variant, and what those modules say of it.
        string clip = "";
        P.PartGeometry geometry = null;
        if (simulated.Solar != null) {
          geometry = Solar(prefab, simulated.Name, simulated.Solar, out clip);
        }
        bool leg = !string.IsNullOrEmpty(simulated.LegAnimation);
        // An antenna that unfolds; or a radiator, which does so by the
        // animation its shape is asked for at both ends of.
        string unfolds = simulated.AntennaDeployAnimation;
        if (string.IsNullOrEmpty(unfolds) && !leg && simulated.Shape != null) unfolds = simulated.Shape.DeployAnimation;
        if (geometry == null && !string.IsNullOrEmpty(unfolds)) {
          double seconds = ResolveDeployClip(prefab, unfolds, out clip);
          geometry = new P.PartGeometry { Name = simulated.Name, SunAxis = new P.Vec3d(), DeploySeconds = seconds };
        }
        Legs.Rig rig = null;
        if (leg) {
          geometry = new P.PartGeometry { Name = simulated.Name, SunAxis = new P.Vec3d() };
          geometry.DeploySeconds = ResolveDeployClip(prefab, simulated.LegAnimation, out clip, out Animation out_);
          geometry.Leg = Legs.Measure(prefab, simulated.Name, out_, clip, out rig);
        }
        ModuleRCS rcsModule = prefab.FindModuleImplementing<ModuleRCS>();
        bool rcsUseZ = rcsModule != null && rcsModule.useZaxis;
        ModuleDockingNode dock = prefab.FindModuleImplementing<ModuleDockingNode>();
        string controlTransform = dock != null && !string.IsNullOrEmpty(dock.controlTransformName) && prefab.FindModelTransform(dock.controlTransformName) != null
          ? dock.controlTransformName : "";
        Actuators(prefab, simulated, rcsUseZ, controlTransform, ref geometry);
        if (geometry != null) {
          Geometry.Add(geometry);
          measured[simulated.Name] = geometry;
        }

        // Presentation only: the engine shroud is the stock module's to
        // show and drop; without the module it would stay on for ever.
        // jettisonName may list several, one per variant ("Shroud,Shroud_Compact").
        foreach (ConfigNode module in info.partConfig.GetNodes("MODULE")) {
          if (module.GetValue("name") != "ModuleJettison") continue;
          string shrouds = module.GetValue("jettisonName");
          if (string.IsNullOrEmpty(shrouds)) continue;
          foreach (string shroud in shrouds.Split(',')) {
            string name = shroud.Trim();
            if (name.Length == 0) continue;
            foreach (Transform t in prefab.FindModelTransforms(name)) t.gameObject.SetActive(false);
          }
        }

        // A parachute's canopy is not part of its shape (aero plan Decision
        // 14): the model term `Canopy` is its drag. Stock's ModuleParachute,
        // which hid it while stowed, comes off below, so it is hidden here,
        // before the meshes are described; NovaPartModule shows it while
        // the canopy is out.
        //
        // What the canopy, the pack's cap and the two clips are called is
        // the model's to say, and a mod that replaces the model (ReStock)
        // writes its own names into the part's ModuleParachute: they are
        // read from there, and the definition's are for a part without one.
        P.ParachuteDrawing chute = simulated.Parachute;
        string semiClip = "", fullClip = "", canopyName = "", capName = "";
        if (chute != null) {
          ModuleParachute stock = prefab.FindModuleImplementing<ModuleParachute>();
          semiClip = (stock != null ? stock.semiDeployedAnimation : chute.SemiAnimation) ?? "";
          fullClip = (stock != null ? stock.fullyDeployedAnimation : chute.FullAnimation) ?? "";
          canopyName = (stock != null ? stock.canopyName : chute.CanopyTransform) ?? "";
          capName = (stock != null ? stock.capName : "") ?? "";
          foreach (string drawn in new[] { semiClip, fullClip })
            if (drawn.Length > 0 && prefab.FindModelAnimators(drawn).Length == 0) Log.Warn("the parachute animation " + drawn + " of " + info.name + " was not found in its model");
        }
        if (canopyName.Length > 0) {
          Transform canopy = prefab.FindModelTransform(canopyName);
          if (canopy != null) canopy.gameObject.SetActive(false);
          else Log.Warn("the canopy " + canopyName + " of " + info.name + " was not found in its model");
        }

        // The mesh assembly (aero.md AERO-2), of the model as it now shows
        // (the base variant's objects, no shrouds) and before the modules
        // come off: a module may have built a mesh of its own.
        try {
          string deploy = simulated.Shape != null ? simulated.Shape.DeployAnimation : "";
          ResolveDeployClip(prefab, deploy, out string shapeClip, out Animation animation);
          if (!string.IsNullOrEmpty(deploy) && animation == null)
            Log.Warn("the deploy animation " + deploy + " of " + info.name + " was not found; its shapes are its rest pose");
          string variant = variants != null && prefab.baseVariant != null ? prefab.baseVariant.Name : "";
          Meshes.Add(PartMeshes.Report(prefab, info.name, variant, !string.IsNullOrEmpty(deploy), animation, shapeClip, leg ? Legs.StrutOf(prefab) : null));
        } catch (Exception e) {
          Log.Error("could not describe the meshes of " + info.name + ": " + e);
        }

        // The part's sounds, which its modules name.
        Sounds.Read(prefab, info);

        // Every stock module comes off but Waterfall's: its effects are
        // how an engine or a thruster is drawn, and Nova.Client.Waterfall
        // feeds them from the server's output instead of stock's modules.
        for (int i = prefab.Modules.Count - 1; i >= 0; i--) {
          if (prefab.Modules[i].moduleName == WaterfallModule) continue;
          prefab.RemoveModule(prefab.Modules[i]);
        }
        prefab.Resources.Clear();
        prefab.SimulationResources?.Clear();

        var node = new ConfigNode("MODULE");
        node.AddValue("name", nameof(NovaPartModule));
        var nova = (NovaPartModule)prefab.AddModule(node, true);
        nova.thrustTransformName = simulated.ThrustTransform ?? "";
        nova.rcsTransformName = simulated.RcsTransform ?? "";
        nova.rcsUseZ = rcsUseZ;
        nova.gimbalTransformName = simulated.GimbalTransform ?? "";
        nova.gimbalRangeDeg = (float)simulated.GimbalRangeDeg;
        nova.controlTransformName = controlTransform;
        nova.command = simulated.Command;
        nova.deployAnimation = clip;
        nova.leg = leg;
        if (rig != null) {
          nova.strutTransform = rig.Strut;
          nova.footTransform = rig.Foot;
          nova.strutAxis = rig.Axis;
          nova.footHinge = rig.Hinge;
          nova.footUp = rig.FootUp;
          nova.footPoint = rig.FootPoint;
          nova.footMinPitch = rig.MinPitch;
          nova.footMaxPitch = rig.MaxPitch;
          nova.footPitchRate = rig.PitchRate;
          nova.footSole = rig.Sole;
        }
        nova.semiAnimation = semiClip;
        nova.fullAnimation = fullClip;
        nova.canopyTransform = canopyName;
        nova.capTransform = capName;
        nova.semiShare = chute != null ? chute.SemiDeployedFraction : 0.0;
        // Stock staging has nothing to stage on this part.
        prefab.stagingIcon = "";
        prefab.inverseStage = -1;
        Simulated.Add(info.name);
      }
      // Stock keeps its own lists of the parts that can be carried as cargo,
      // made when the parts were loaded, and its inventory code works from
      // those lists and then asks the part for the module. A part that is
      // listed and no longer has the module is taken for cargo when it is
      // picked up in the editor and is destroyed, as cargo left over, when it
      // is attached. Cargo and inventories are not Nova's yet: the parts
      // come off the lists with the modules.
      var taken = new HashSet<string>(Simulated);
      taken.ExceptWith(own);
      foreach (string list in new[] { "cargoParts", "cargoInventoryParts" }) {
        var listed = HarmonyLib.AccessTools.Field(typeof(PartLoader), list)?.GetValue(PartLoader.Instance) as List<AvailablePart>;
        if (listed == null) Log.Error("PartLoader." + list + " was not found; a part taken over may be destroyed when it is attached in the editor");
        else listed.RemoveAll(part => part != null && taken.Contains(part.name));
      }
      if (renamed.Count > 0)
        Log.Info("named otherwise in this install than in their definitions: " + string.Join(", ", renamed.ToArray()));
      Log.Info("the server simulates " + Simulated.Count + " part(s); stock modules and resources removed from their prefabs: " +
        string.Join(", ", Simulated.FindAll(name => !own.Contains(name)).ToArray()) +
        (own.Count > 0 ? "; Nova's own: " + string.Join(", ", own.ToArray()) : ""));
    }
  }
}
