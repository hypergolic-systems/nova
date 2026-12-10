using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // What KSP loaded, reported to the server, and what the server then asks
  // of the prefabs (proto/nova_control.proto, "What a part is").
  //
  // The server reads part definitions itself, from the same GameData
  // directory. This sends it no part data: only, for every part KSP's part
  // loader holds, the name, the config file it came from and a hash of that
  // file, so that the server can tell whether it read the same thing. The
  // bodies and the launch site do come from here: stock's bodies are not in
  // config files.
  static class Install {
    // STAND-IN: stock's launch pad. KSP only knows where its launch sites
    // are once the space centre has been loaded, which is after this is
    // needed. Degrees and metres.
    const double PadLatitude = -0.0972;
    const double PadLongitude = -74.5577;
    const double PadAltitude = 72.5;

    // The parts the server simulates, whose prefabs carry the Nova module.
    public static readonly List<string> Simulated = new List<string>();

    static string GameData => Path.GetFullPath(Path.Combine(KSPUtil.ApplicationRootPath, "GameData"));

    // Path below GameData with '/' separators: the form the server uses.
    static string Relative(string path) {
      string root = GameData.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
      string full = Path.GetFullPath(path);
      if (full.StartsWith(root, StringComparison.Ordinal)) full = full.Substring(root.Length);
      return full.TrimStart(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar).Replace(Path.DirectorySeparatorChar, '/');
    }

    public static P.ReportInstall Report() {
      var report = new P.ReportInstall();
      var hashes = new Dictionary<string, byte[]>();
      var changed = new Dictionary<string, bool>();
      using (SHA256 sha = SHA256.Create()) {
        foreach (AvailablePart info in PartLoader.LoadedPartsList) {
          if (info == null || string.IsNullOrEmpty(info.name)) continue;
          var loaded = new P.LoadedPart { Name = info.name, File = "", Sha256 = new byte[0] };
          string path = info.configFileFullName;
          if (!string.IsNullOrEmpty(path)) {
            loaded.File = Relative(path);
            if (!hashes.TryGetValue(path, out byte[] hash)) {
              try {
                hash = sha.ComputeHash(File.ReadAllBytes(path));
                // What KSP holds is the file as it was when the game
                // database read it; the time it recorded then says whether
                // the bytes just hashed are still those.
                UrlDir.UrlFile file = info.partUrlConfig != null ? info.partUrlConfig.parent : null;
                changed[path] = file != null && File.GetLastWriteTime(path) != file.fileTime;
              } catch (Exception e) {
                Log.Warn("cannot read " + path + ": " + e.Message);
                hash = new byte[0];
                changed[path] = true;
              }
              hashes[path] = hash;
            }
            loaded.Sha256 = hash;
            loaded.ChangedSinceLoad = changed[path];
          }
          report.Parts.Add(loaded);
        }
      }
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

    // Take stock behaviour off the prefabs of the parts the server
    // simulates: every stock module and every stock resource goes, and one
    // NovaPartModule goes on. From then on no instance of the part runs any
    // stock simulation: there is no module left to consume, thrust, stage
    // or decide, and no resource to hold.
    //
    // STAND-IN: with parts of Nova's own the config would carry the Nova
    // module itself and there would be nothing to take off.
    public static void TakeOver(IEnumerable<P.SimulatedPart> parts) {
      foreach (P.SimulatedPart simulated in parts) {
        AvailablePart info = PartLoader.getPartInfoByName(simulated.Name);
        if (info == null || info.partPrefab == null) {
          Log.Error("the server simulates part '" + simulated.Name + "', which KSP has not loaded");
          continue;
        }
        Part prefab = info.partPrefab;
        if (prefab.FindModuleImplementing<NovaPartModule>() != null) continue;

        // Presentation only: the engine shroud is the stock module's to
        // show and drop; without the module it would stay on for ever.
        foreach (ConfigNode module in info.partConfig.GetNodes("MODULE")) {
          if (module.GetValue("name") != "ModuleJettison") continue;
          string shroud = module.GetValue("jettisonName");
          if (!string.IsNullOrEmpty(shroud))
            foreach (Transform t in prefab.FindModelTransforms(shroud)) t.gameObject.SetActive(false);
        }

        for (int i = prefab.Modules.Count - 1; i >= 0; i--) prefab.RemoveModule(prefab.Modules[i]);
        prefab.Resources.Clear();
        prefab.SimulationResources?.Clear();

        var node = new ConfigNode("MODULE");
        node.AddValue("name", nameof(NovaPartModule));
        var nova = (NovaPartModule)prefab.AddModule(node, true);
        nova.thrustTransformName = simulated.ThrustTransform ?? "";
        nova.command = simulated.Command;
        // Stock staging has nothing to stage on this part.
        prefab.stagingIcon = "";
        prefab.inverseStage = -1;
        Simulated.Add(info.name);
      }
      Log.Info("the server simulates " + Simulated.Count + " part(s); stock modules and resources removed from their prefabs: " +
        string.Join(", ", Simulated.ToArray()));
    }
  }
}
