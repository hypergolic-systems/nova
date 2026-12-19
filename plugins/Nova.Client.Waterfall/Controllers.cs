using System;
using UnityEngine;
using Waterfall;
using WVersion = Waterfall.Version;

namespace Nova.Client.Waterfall {

  // Nova's versions of the Waterfall controllers that read stock's engine,
  // RCS and gimbal modules (gone from every part Nova draws) or KSP's air
  // (not kept for a puppet). Each reads the same config node as Waterfall's
  // own (same persistent fields, same ramps) and is fed from Nova.Client's
  // Effects: the server's PartOutput and the newest snapshot. Each saves
  // under its Waterfall node name, so Waterfall's editor writes configs that
  // load anywhere.
  //
  // An engine is "on" while it makes thrust: the server sends thrust, not
  // ignition, so an engine lit at zero throttle draws as off.
  static class Controllers {
    // By the old form's kind (CONTROLLER { linkedTo = ... }).
    public static WaterfallController Create(string kind, ConfigNode node) {
      switch (kind) {
        case "throttle": return new NovaThrottleController(node);
        case "thrust": return new NovaThrustController(node);
        case "rcs": return new NovaRcsController(node);
        case "gimbal": return new NovaGimbalController(node);
        case "engineEvent": return new NovaEngineEventController(node);
        case "atmosphere_density": return new NovaAtmosphereDensityController(node);
        case "mach": return new NovaMachController(node);
        default: return null;
      }
    }

    // By node name (THROTTLECONTROLLER and the like).
    public static WaterfallController CreateByNode(string name, ConfigNode node) {
      switch (name) {
        case "THROTTLECONTROLLER": return new NovaThrottleController(node);
        case "THRUSTCONTROLLER": return new NovaThrustController(node);
        case "RCSCONTROLLER": return new NovaRcsController(node);
        case "GIMBALCONTROLLER": return new NovaGimbalController(node);
        case "ENGINEONOFFCONTROLLER": return new NovaEngineOnOffController(node);
        case "ENGINEEVENTCONTROLLER": return new NovaEngineEventController(node);
        case "ATMOSPHEREDENSITYCONTROLLER": return new NovaAtmosphereDensityController(node);
        case "MACHCONTROLLER": return new NovaMachController(node);
        default: return null;
      }
    }

    // Waterfall's ramp: toward `target` at the up or down rate.
    public static float Ramp(float current, float target, float up, float down) =>
      current == target ? target : Mathf.MoveTowards(current, target, (target > current ? up : down) * TimeWarp.deltaTime);
  }

  public abstract class NovaController : WaterfallController {
    protected NovaController() { }
    protected NovaController(ConfigNode node) : base(node) { }
    protected abstract string NodeName { get; }
    protected Part Part => ParentModule != null ? ParentModule.part : null;

    public override void Initialize(ModuleWaterfallFX host) {
      base.Initialize(host);
      values = new float[1];
    }

    public override ConfigNode Save() {
      ConfigNode node = base.Save();
      node.name = NodeName;
      return node;
    }
  }

  // Waterfall's ThrottleController: the engine's output, ramped.
  public class NovaThrottleController : NovaController {
    [Persistent] public float responseRateUp = 100f;
    [Persistent] public float responseRateDown = 100f;
    [Persistent] public string engineID = "";
    public NovaThrottleController() { }
    public NovaThrottleController(ConfigNode node) : base(node) { }
    protected override string NodeName => "THROTTLECONTROLLER";

    public override void Initialize(ModuleWaterfallFX host) {
      base.Initialize(host);
      values[0] = Effects.ThrustFraction(Part);
    }

    protected override float UpdateSingleValue() =>
      Controllers.Ramp(values[0], Effects.ThrustFraction(Part), responseRateUp, responseRateDown);

    public override void UpgradeToCurrentVersion(WVersion loadedVersion) {
      base.UpgradeToCurrentVersion(loadedVersion);
      if (loadedVersion < WVersion.FixedRampRates) {
        responseRateDown *= Math.Max(1, referencingModifierCount);
        responseRateUp *= Math.Max(1, referencingModifierCount);
      }
    }
  }

  // Waterfall's ThrustController: the share of full thrust, unramped.
  public class NovaThrustController : NovaController {
    [Persistent] public string engineID = "";
    public NovaThrustController() { }
    public NovaThrustController(ConfigNode node) : base(node) { }
    protected override string NodeName => "THRUSTCONTROLLER";
    protected override float UpdateSingleValue() => Effects.ThrustFraction(Part);
  }

  // Waterfall's EngineOnOffController: 1 while the engine makes thrust.
  public class NovaEngineOnOffController : NovaController {
    [Persistent] public string engineID = "";
    [Persistent] public float responseRateUp = 100f;
    [Persistent] public float responseRateDown = 100f;
    public NovaEngineOnOffController() { }
    public NovaEngineOnOffController(ConfigNode node) : base(node) { }
    protected override string NodeName => "ENGINEONOFFCONTROLLER";

    public override void Initialize(ModuleWaterfallFX host) {
      base.Initialize(host);
      values[0] = On(Part) ? 1f : 0f;
    }

    public static bool On(Part part) => Effects.ThrustFraction(part) > 0f;

    protected override float UpdateSingleValue() =>
      Controllers.Ramp(values[0], On(Part) ? 1f : 0f, responseRateUp, responseRateDown);
  }

  // Waterfall's EngineEventController: its curve played from the moment
  // the engine lights ("ignition") or goes out ("flameout").
  public class NovaEngineEventController : NovaController {
    [Persistent] public string eventName;
    [Persistent] public string engineID;
    [Persistent] public float eventDuration = 1f;
    public FastFloatCurve eventCurve = new FastFloatCurve();
    bool playing, ready;
    float time;

    public NovaEngineEventController() { }
    public NovaEngineEventController(ConfigNode node) : base(node) {
      eventCurve.Load(node.GetNode(nameof(eventCurve)));
    }
    protected override string NodeName => "ENGINEEVENTCONTROLLER";

    public override ConfigNode Save() {
      ConfigNode node = base.Save();
      node.AddNode(Utils.SerializeFloatCurve(nameof(eventCurve), eventCurve));
      return node;
    }

    // Whether the event's state holds: the engine lit, or out.
    bool State() {
      bool on = NovaEngineOnOffController.On(Part);
      return eventName == "ignition" ? on : eventName == "flameout" ? !on : false;
    }

    public override void Initialize(ModuleWaterfallFX host) {
      base.Initialize(host);
      ready = !State();
    }

    protected override float UpdateSingleValue() {
      if (eventName != "ignition" && eventName != "flameout") return 0f;
      return eventCurve.Evaluate(Step());
    }

    // As Waterfall's: fires once when the state starts to hold, plays for
    // the event's duration, and is ready again once the state has ended.
    float Step() {
      if (ready) {
        if (!State()) return 0f;
        ready = false;
        playing = true;
        time = TimeWarp.deltaTime;
        return time;
      }
      if (playing) {
        time += TimeWarp.deltaTime;
        playing = time <= eventDuration;
        return time;
      }
      if (!State()) ready = true;
      return 0f;
    }

    public override void UpgradeToCurrentVersion(WVersion loadedVersion) {
      base.UpgradeToCurrentVersion(loadedVersion);
      if (loadedVersion < WVersion.FixedRampRates) {
        float scale = 1.0f / Math.Max(1, referencingModifierCount);
        eventDuration *= scale;
        for (int i = 0; i < eventCurve.KeyCount; ++i) {
          var key = eventCurve[i];
          key.time *= scale;
          key.inTangent /= scale;
          key.outTangent /= scale;
          eventCurve[i] = key;
        }
      }
    }
  }

  // Waterfall's RCSController: one value per nozzle, ramped.
  public class NovaRcsController : NovaController {
    [Persistent] public float responseRateUp = 100f;
    [Persistent] public float responseRateDown = 100f;
    [Persistent] public string thrusterTransformName = "";
    public NovaRcsController() { }
    public NovaRcsController(ConfigNode node) : base(node) { }
    protected override string NodeName => "RCSCONTROLLER";

    public override void Initialize(ModuleWaterfallFX host) {
      base.Initialize(host);
      values = new float[Effects.RcsNozzleCount(Part)];
    }

    protected override bool UpdateInternal() {
      bool awake = false;
      for (int i = 0; i < values.Length; i++) {
        float target = Effects.RcsThrottle(Part, i);
        if (Utils.ApproximatelyEqual(values[i], target)) continue;
        values[i] = Controllers.Ramp(values[i], target, responseRateUp, responseRateDown);
        awake = true;
      }
      return awake;
    }

    public override void UpgradeToCurrentVersion(WVersion loadedVersion) {
      base.UpgradeToCurrentVersion(loadedVersion);
      if (loadedVersion < WVersion.FixedRampRates) {
        responseRateDown *= Math.Max(1, referencingModifierCount);
        responseRateUp *= Math.Max(1, referencingModifierCount);
      }
    }
  }

  // Waterfall's GimbalController: the deflection about x or y as a share of
  // the range; z, which stock reports unscaled, is always 0 here.
  public class NovaGimbalController : NovaController {
    [Persistent] public string axis = "x";
    public NovaGimbalController() { }
    public NovaGimbalController(ConfigNode node) : base(node) { }
    protected override string NodeName => "GIMBALCONTROLLER";
    protected override float UpdateSingleValue() =>
      axis == "x" ? Effects.GimbalShare(Part, 0) : axis == "y" ? Effects.GimbalShare(Part, 1) : 0f;
  }

  // Waterfall's AtmosphereDensityController: the air's density, raised to
  // Waterfall's exponent; the server's air, not KSP's.
  public class NovaAtmosphereDensityController : NovaController {
    public NovaAtmosphereDensityController() { }
    public NovaAtmosphereDensityController(ConfigNode node) : base(node) { }
    protected override string NodeName => "ATMOSPHEREDENSITYCONTROLLER";
    protected override float UpdateSingleValue() {
      Effects.Air(Part != null ? Part.vessel : null, out float density, out _);
      return (float)Math.Pow(density, Settings.AtmosphereDensityExponent);
    }
  }

  // Waterfall's MachController: the vessel's Mach number through the
  // server's air.
  public class NovaMachController : NovaController {
    public NovaMachController() { }
    public NovaMachController(ConfigNode node) : base(node) { }
    protected override string NodeName => "MACHCONTROLLER";
    protected override float UpdateSingleValue() {
      Effects.Air(Part != null ? Part.vessel : null, out _, out float mach);
      return mach;
    }
  }
}
