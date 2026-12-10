using System;
using System.Collections.Generic;
using System.Globalization;
using UnityEngine;
using P = Nova.Protocol.Control;
using S = Nova.Core.Persistence.Protos;

namespace Nova.Client {

  // STAND-IN for Nova's own part configs: the catalogue the server needs
  // (proto/nova_control.proto, Catalogue), derived from a handful of stock
  // parts' configs, and those parts' prefabs stripped of stock behaviour.
  //
  // Everything here that is a provisional choice is marked STAND-IN. The
  // mapping is deliberately small and explicit: it reads the part config
  // (AvailablePart.partConfig), not the live stock modules, so it is the
  // same before and after the modules are removed.
  static class StockMapping {
    // STAND-IN: the parts Nova takes over. A part not listed keeps its
    // stock modules and is unknown to the server.
    public static readonly string[] Parts = {
      "probeCoreOcto.v2",   // OKTO: command, avionics load, small battery
      "batteryBankMini",    // Z-200 battery
      "fuelTankSmallFlat",  // FL-T100
      "fuelTank",           // FL-T400
      "liquidEngine3.v2",   // LV-909 Terrier
      "liquidEngine2.v2",   // LV-T45 Swivel
      "Decoupler.1",        // TD-12
    };

    // STAND-IN: one stock unit of ElectricCharge is a kilojoule.
    public const double JoulesPerElectricCharge = 1000.0;
    const string ElectricCharge = "ElectricCharge";

    // STAND-IN: a stock unit of a fluid stands for a litre, so densities are
    // stock's tonnes per unit times 1000 (kg per "litre").

    // STAND-IN for the editor and craft files: the slice's craft, a stack
    // from the top down. Stage is the position in the firing order.
    public const string SliceCraft = "slice";
    struct Stacked {
      public string Part;
      public int Stage;
      public Stacked(string part, int stage = -1) { Part = part; Stage = stage; }
    }
    static readonly Stacked[] Slice = {
      new Stacked("probeCoreOcto.v2"),
      new Stacked("batteryBankMini"),
      new Stacked("fuelTankSmallFlat"),
      new Stacked("liquidEngine3.v2", 2),
      new Stacked("Decoupler.1", 1),
      new Stacked("fuelTank"),
      new Stacked("liquidEngine2.v2", 0),
    };

    // STAND-IN: stock's launch pad. KSP only knows where its launch sites
    // are once the space centre has been loaded, which is after the
    // catalogue is needed. Degrees and metres.
    const double PadLatitude = -0.0972;
    const double PadLongitude = -74.5577;
    const double PadAltitude = 72.5;
    // Gap left under a craft put on a site, metres.
    const double LaunchClearance = 0.15;

    public static readonly List<string> Stripped = new List<string>();

    static double Number(ConfigNode node, string name, double fallback = 0.0) {
      string text = node.GetValue(name);
      return text != null && double.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out double v) ? v : fallback;
    }

    // The catalogue for the listed parts that this install has. `missing`
    // gets the ones it does not (a pruned test install, say).
    public static P.Catalogue Build(List<string> missing) {
      var catalogue = new P.Catalogue();
      var resources = new HashSet<string>();
      var known = new HashSet<string>();

      foreach (string name in Parts) {
        AvailablePart info = PartLoader.getPartInfoByName(name);
        if (info == null || info.partPrefab == null || info.partConfig == null) {
          missing.Add(name);
          continue;
        }
        ConfigNode config = info.partConfig;
        var def = new P.PartDef {
          Name = info.name,
          Title = info.title ?? info.name,
          DryMass = Number(config, "mass") * 1000.0,
        };
        foreach (ConfigNode resource in config.GetNodes("RESOURCE")) {
          string resourceName = resource.GetValue("name");
          double capacity = Number(resource, "maxAmount");
          if (resourceName == ElectricCharge) {
            def.Battery += capacity * JoulesPerElectricCharge;
            continue;
          }
          def.Tanks.Add(new P.TankDef { Resource = resourceName, Capacity = capacity, Tier = S.InsulationTier.TierMli });
          if (resources.Add(resourceName)) {
            PartResourceDefinition stock = PartResourceLibrary.Instance.GetDefinition(resourceName);
            catalogue.Resources.Add(new P.ResourceDef {
              Name = resourceName,
              Density = stock != null ? stock.density * 1000.0 : 0.0,
            });
          }
        }
        foreach (ConfigNode module in config.GetNodes("MODULE")) {
          switch (module.GetValue("name")) {
            case "ModuleEngines":
            case "ModuleEnginesFX":
              def.Engine = Engine(module, catalogue, resources);
              break;
            case "ModuleDecouple":
            case "ModuleAnchoredDecoupler":
              def.Decoupler = true;
              break;
            case "ModuleCommand":
              // The probe core's standing draw: RESOURCE { rate } is units
              // per second.
              foreach (ConfigNode input in module.GetNodes("RESOURCE"))
                if (input.GetValue("name") == ElectricCharge) def.LoadWatts += Number(input, "rate") * JoulesPerElectricCharge;
              break;
          }
        }
        catalogue.Parts.Add(def);
        known.Add(info.name);
      }

      Bodies(catalogue);
      catalogue.LaunchSites.Add(new P.LaunchSite {
        Name = "LaunchPad",
        Body = (uint)FlightGlobals.GetHomeBodyIndex(),
        Latitude = PadLatitude * Math.PI / 180.0,
        Longitude = PadLongitude * Math.PI / 180.0,
        Altitude = PadAltitude,
      });

      P.CraftDef slice = Stack(SliceCraft, "Nova Slice", Slice, known);
      if (slice != null) catalogue.Crafts.Add(slice);
      return catalogue;
    }

    static P.EngineDef Engine(ConfigNode module, P.Catalogue catalogue, HashSet<string> resources) {
      var engine = new P.EngineDef { MaxThrust = Number(module, "maxThrust") * 1000.0 };
      // atmosphereCurve: "key = <pressure, atm> <Isp, s>"; vacuum is 0.
      ConfigNode curve = module.GetNode("atmosphereCurve");
      if (curve != null) {
        foreach (string key in curve.GetValues("key")) {
          string[] fields = key.Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
          if (fields.Length >= 2 && double.Parse(fields[0], CultureInfo.InvariantCulture) == 0.0)
            engine.Isp = double.Parse(fields[1], CultureInfo.InvariantCulture);
        }
      }
      foreach (ConfigNode propellant in module.GetNodes("PROPELLANT")) {
        string name = propellant.GetValue("name");
        engine.Propellants.Add(new P.Propellant { Resource = name, Ratio = Number(propellant, "ratio") });
        if (resources.Add(name)) {
          PartResourceDefinition stock = PartResourceLibrary.Instance.GetDefinition(name);
          catalogue.Resources.Add(new P.ResourceDef { Name = name, Density = stock != null ? stock.density * 1000.0 : 0.0 });
        }
      }
      return engine;
    }

    static void Bodies(P.Catalogue catalogue) {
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
        catalogue.Bodies.Add(def);
      }
    }

    static int NodeIndex(Part prefab, string id) {
      for (int i = 0; i < prefab.attachNodes.Count; i++)
        if (prefab.attachNodes[i].id == id) return i;
      return -1;
    }

    // A craft that is one stack: each part's "top" node on the "bottom"
    // node of the one before it.
    static P.CraftDef Stack(string name, string title, Stacked[] stack, HashSet<string> known) {
      var craft = new P.CraftDef { Name = name, Title = title };
      Vector3 position = Vector3.zero;
      float lowest = 0f;
      Part previous = null;
      for (int i = 0; i < stack.Length; i++) {
        if (!known.Contains(stack[i].Part)) return null;
        Part prefab = PartLoader.getPartInfoByName(stack[i].Part).partPrefab;
        var structure = new S.PartStructure { PartName = stack[i].Part, ParentIndex = i - 1 };
        if (previous != null) {
          int above = NodeIndex(previous, "bottom");
          int below = NodeIndex(prefab, "top");
          if (above < 0 || below < 0) {
            Log.Warn("craft " + name + ": " + stack[i].Part + " does not stack under " + stack[i - 1].Part);
            return null;
          }
          position += previous.attachNodes[above].position - prefab.attachNodes[below].position;
          structure.Attachment = new S.Attachment { ParentNodeIndex = above, ChildNodeIndex = below };
        }
        structure.OrgPos = new S.Vec3 { X = position.x, Y = position.y, Z = position.z };
        structure.OrgRot = new S.Quat { X = 0, Y = 0, Z = 0, W = 1 };
        foreach (AttachNode node in prefab.attachNodes) lowest = Mathf.Min(lowest, position.y + node.position.y);
        craft.Parts.Add(new P.CraftPart { Structure = structure, Stage = stack[i].Stage });
        previous = prefab;
      }
      craft.RootHeight = -lowest + LaunchClearance;
      return craft;
    }

    // Take stock behaviour off the listed parts' prefabs: every stock module
    // and every stock resource goes, and one NovaPartModule goes on. From
    // then on no instance of the part runs any stock simulation: there is
    // no module left to consume, thrust, stage or decide, and no resource to
    // hold. Run once, after the catalogue has been read from the configs.
    public static void StripPrefabs() {
      foreach (string name in Parts) {
        AvailablePart info = PartLoader.getPartInfoByName(name);
        if (info == null || info.partPrefab == null) continue;
        Part prefab = info.partPrefab;
        if (prefab.FindModuleImplementing<NovaPartModule>() != null) continue;

        string thrustTransform = "";
        bool command = false, decoupler = false;
        float ejectionForce = 0f;
        foreach (ConfigNode module in info.partConfig.GetNodes("MODULE")) {
          switch (module.GetValue("name")) {
            case "ModuleEngines":
            case "ModuleEnginesFX":
              thrustTransform = module.GetValue("thrustVectorTransformName") ?? "thrustTransform";
              break;
            case "ModuleCommand":
              command = true;
              break;
            case "ModuleDecouple":
            case "ModuleAnchoredDecoupler":
              decoupler = true;
              ejectionForce = (float)Number(module, "ejectionForce");
              break;
            case "ModuleJettison":
              // The engine shroud is the stock module's to show and drop;
              // without the module it would stay on for ever.
              string shroud = module.GetValue("jettisonName");
              if (!string.IsNullOrEmpty(shroud))
                foreach (Transform t in prefab.FindModelTransforms(shroud)) t.gameObject.SetActive(false);
              break;
          }
        }

        for (int i = prefab.Modules.Count - 1; i >= 0; i--) prefab.RemoveModule(prefab.Modules[i]);
        prefab.Resources.Clear();
        prefab.SimulationResources?.Clear();

        var node = new ConfigNode("MODULE");
        node.AddValue("name", nameof(NovaPartModule));
        var nova = (NovaPartModule)prefab.AddModule(node, true);
        nova.thrustTransformName = thrustTransform;
        nova.command = command;
        nova.decoupler = decoupler;
        nova.ejectionForce = ejectionForce;
        // Stock staging has nothing to stage on this part.
        prefab.stagingIcon = "";
        prefab.inverseStage = -1;
        Stripped.Add(info.name);
      }
      Log.Info("stock modules and resources removed from " + Stripped.Count + " part prefab(s): " + string.Join(", ", Stripped.ToArray()));
    }
  }
}
