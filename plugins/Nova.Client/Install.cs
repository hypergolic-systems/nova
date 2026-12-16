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

    public static P.ReportInstall Report() {
      var report = new P.ReportInstall();
      foreach (AvailablePart info in PartLoader.LoadedPartsList) {
        if (info == null || string.IsNullOrEmpty(info.name)) continue;
        report.Parts.Add(Describe(info));
      }
      Reported = new List<P.LoadedPart>(report.Parts);
      Bodies(report);
      report.LaunchSites.Add(new P.LaunchSite {
        Name = "LaunchPad",
        Body = (uint)FlightGlobals.GetHomeBodyIndex(),
        Latitude = PadLatitude * Math.PI / 180.0,
        Longitude = PadLongitude * Math.PI / 180.0,
        Altitude = PadAltitude,
      });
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

      // A variant holds a copy of every node, changed or not, and applying
      // it overwrites the part's node of the same id (ModulePartVariants).
      // Only the variants under which a node ends up somewhere else are
      // reported, each with the whole list as it then is.
      ModulePartVariants variants = prefab.FindModuleImplementing<ModulePartVariants>();
      if (variants == null || variants.variantList == null) return loaded;
      foreach (PartVariant variant in variants.variantList) {
        if (variant == null || variant.AttachNodes == null) continue;
        var under = new P.VariantNodes { Variant = variant.Name ?? "" };
        bool differs = false;
        foreach (AttachNode node in prefab.attachNodes) {
          AttachNode moved = variant.AttachNodes.Find(n => n.id == node.id);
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
        if (differs) loaded.Variants.Add(under);
      }
      return loaded;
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
          AtmosphereDepth = body.atmosphere ? body.atmosphereDepth : 0.0,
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
    static double ResolveDeployClip(Part prefab, string animationName, out string clip) {
      clip = "";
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

    // Take stock behaviour off the prefabs of the parts the server
    // simulates: every stock module and every stock resource goes, and one
    // NovaPartModule goes on. From then on no instance of the part runs any
    // stock simulation: there is no module left to consume, thrust, stage
    // or decide, and no resource to hold.
    //
    // STAND-IN: with parts of Nova's own the config would carry the Nova
    // module itself and there would be nothing to take off.
    // What the server asked to have measured on the solar panels' models,
    // answered with ReportPartGeometry once the parts are taken over.
    public static readonly List<P.PartGeometry> Geometry = new List<P.PartGeometry>();

    public static void TakeOver(IEnumerable<P.SimulatedPart> parts) {
      Geometry.Clear();
      foreach (P.SimulatedPart simulated in parts) {
        AvailablePart info = PartLoader.getPartInfoByName(simulated.Name);
        if (info == null || info.partPrefab == null) {
          Log.Error("the server simulates part '" + simulated.Name + "', which KSP has not loaded");
          continue;
        }
        Part prefab = info.partPrefab;
        if (prefab.FindModuleImplementing<NovaPartModule>() != null) continue;
        // Measured before anything comes off: the model as it loaded.
        string clip = "";
        if (simulated.Solar != null) {
          Geometry.Add(Solar(prefab, simulated.Name, simulated.Solar, out clip));
        } else if (!string.IsNullOrEmpty(simulated.AntennaDeployAnimation)) {
          double seconds = ResolveDeployClip(prefab, simulated.AntennaDeployAnimation, out clip);
          Geometry.Add(new P.PartGeometry { Name = simulated.Name, SunAxis = new P.Vec3d(), DeploySeconds = seconds });
        }

        // Presentation only: a part with variants (ModulePartVariants) has
        // every variant's meshes in its model, and the module is what
        // switches them on and off. Without it they would all show (an
        // engine with several shrouds and bells in one place), so the base
        // variant's are set now, once. Choosing a variant is not Nova's yet.
        ModulePartVariants variants = prefab.FindModuleImplementing<ModulePartVariants>();
        if (variants != null && variants.variantList != null && variants.variantList.Count > 0) {
          PartVariant chosen = prefab.baseVariant != null && variants.variantList.Contains(prefab.baseVariant)
            ? prefab.baseVariant : variants.variantList[0];
          chosen.UpdateModel(prefab.transform.Find("model") ?? prefab.transform);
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

        for (int i = prefab.Modules.Count - 1; i >= 0; i--) prefab.RemoveModule(prefab.Modules[i]);
        prefab.Resources.Clear();
        prefab.SimulationResources?.Clear();

        var node = new ConfigNode("MODULE");
        node.AddValue("name", nameof(NovaPartModule));
        var nova = (NovaPartModule)prefab.AddModule(node, true);
        nova.thrustTransformName = simulated.ThrustTransform ?? "";
        nova.command = simulated.Command;
        nova.deployAnimation = clip;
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
      foreach (string list in new[] { "cargoParts", "cargoInventoryParts" }) {
        var listed = HarmonyLib.AccessTools.Field(typeof(PartLoader), list)?.GetValue(PartLoader.Instance) as List<AvailablePart>;
        if (listed == null) Log.Error("PartLoader." + list + " was not found; a part taken over may be destroyed when it is attached in the editor");
        else listed.RemoveAll(part => part != null && taken.Contains(part.name));
      }
      Log.Info("the server simulates " + Simulated.Count + " part(s); stock modules and resources removed from their prefabs: " +
        string.Join(", ", Simulated.ToArray()));
    }
  }
}
