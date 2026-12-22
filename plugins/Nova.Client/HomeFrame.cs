using System;
using HarmonyLib;
using UnityEngine;

namespace Nova.Client {

  // Kerbin is drawn turned the same way every time KSP loads it
  // (specs/architecture.md §5.10).
  //
  // Near a body KSP's world turns with it: the body's transform stands still
  // at whatever angle it had when that began (CelestialBody.directRotAngle,
  // another in every session), and Unity multiplies that rotation out over
  // the 600 km to the ground in single precision. The space centre came out
  // up to 15 cm from where its transforms put it, elsewhere each time
  // (measured). Turned by nothing, and with the body's centre where single
  // precision can hold it, that product is exact: the space centre is drawn
  // where its transforms, taken together, say it is, which is what the
  // server is given (Terrain.cs).
  //
  // The world's own angle (Planetarium.InverseRotAngle) is stock's free
  // choice: everything KSP places, and Nova's frame conversions, go through
  // it. So it is chosen, while a scene loads:
  //
  // - From PSystemSetup setting up the space centre or a flight (as Unity
  //   has loaded the scene: before anything in it has started, before stock
  //   puts the origin and the camera at the space centre or the craft) until
  //   the world turns with the body, or the flight is ready without that,
  //   the world is kept turned so that the home body stands at angle 0.
  //   Nothing is changed later: a flight that leaves the turning world and
  //   comes back finds the body at another angle, as in stock, and the
  //   next scene at 0 again.
  // - The floating origin is moved by up to 3 cm more or less, so that the
  //   home body's centre lands on a sixteenth of a metre, single precision's
  //   step out there. Everything is moved by the same.
  static class HomeFrame {
    const double GridM = 1.0 / 16.0;

    static bool InCharge => NovaClient.Instance != null && NovaClient.Instance.Active;

    // Whether the world is being kept turned to the home body.
    static bool held;

    static CelestialBody Home => Planetarium.fetch != null && Planetarium.fetch.Home != null ? Planetarium.fetch.Home : FlightGlobals.GetHomeBody();

    static void Begin() {
      held = false;
      if (!InCharge || Planetarium.fetch == null) return;
      CelestialBody home = Home;
      if (home == null || !home.rotates || home.rotationPeriod == 0.0 || home.inverseRotation) return;
      held = true;
      Log.Info("the home body is drawn at angle 0 from here (" + HighLogic.LoadedScene + ", frame " + Time.frameCount + "; it was at " + home.directRotAngle.ToString("0.0000") + ")");
      Planetarium.fetch.UpdateCBs();
    }

    // Before stock works out where the bodies are.
    static void Hold() {
      CelestialBody home = Home;
      if (home.inverseRotation || HighLogic.LoadedSceneIsFlight && FlightGlobals.ready) {
        held = false;
        Log.Info("the home body's angle is stock's again (frame " + Time.frameCount + "): " + (home.inverseRotation ? "the world turns with it, at " : "the flight is not near it, at ") + home.directRotAngle.ToString("R"));
        return;
      }
      // As CelestialBody.CBUpdate works out the body's angle.
      double angle = (home.initialRotation + 360.0 * (1.0 / home.rotationPeriod) * Planetarium.GetUniversalTime()) % 360.0;
      Planetarium.InverseRotAngle = angle;
      Planetarium.CelestialFrame.PlanetaryFrame(0.0, 90.0, angle, ref Planetarium.Zup);
      Planetarium.Rotation = QuaternionD.Inverse(Planetarium.Zup.Rotation).swizzle;
    }

    [HarmonyPatch(typeof(PSystemSetup), "SetSpaceCentre")]
    static class SettingSpaceCentre {
      static void Prefix() => Begin();
    }

    [HarmonyPatch(typeof(PSystemSetup), "SetFlight")]
    static class SettingFlight {
      static void Prefix() => Begin();
    }

    [HarmonyPatch(typeof(Planetarium), "UpdateCBsRecursive")]
    static class UpdatingBodies {
      static void Prefix(Planetarium __instance, CelestialBody cb) {
        if (held && cb == __instance.CurrentMainBody) Hold();
      }
    }

    [HarmonyPatch(typeof(FloatingOrigin), "setOffset")]
    static class MovingOrigin {
      static void Prefix(ref Vector3d refPos, Vector3d nonFrame) {
        if (!InCharge || refPos.IsInvalid()) return;
        CelestialBody home = Home;
        if (home == null) return;
        Vector3d centre = home.position - (refPos + nonFrame);
        // Only where its ground is near.
        if (!(centre.magnitude < 2.0 * home.Radius)) return;
        refPos += centre - new Vector3d(OnGrid(centre.x), OnGrid(centre.y), OnGrid(centre.z));
      }

      static double OnGrid(double x) => Math.Round(x / GridM) * GridM;
    }
  }
}
