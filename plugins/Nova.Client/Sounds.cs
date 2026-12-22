using System;
using System.Collections.Generic;
using System.IO;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The sounds of engines, RCS thrusters and landing legs (engines.md ENG-23,
  // landing-legs.md,
  // specs/architecture.md §5.12). Which clip, how loud and at what pitch is
  // the install's: the part's config, as an effects pack left it. When it
  // sounds is the server's: a loop follows the thrust given, and ignition,
  // shutdown and flameout are changes of the engine's state; a leg's motor
  // sounds while the leg moves, and its stop when it is all the way out or in.
  //
  // Stock plays them from its engine and RCS modules, through part.Effect,
  // which come off every simulated part; Waterfall plays none (a pack such
  // as WaterfallRestock only writes AUDIO nodes into the part's EFFECTS for
  // stock to play). part.Effect is not called instead: the same effect
  // names hold stock's and ReStock's particle plumes, which Waterfall's
  // stand in for. So the clips are played here, on AudioSources of our own.
  public static class Sounds {
    // One sound of a part: a clip, its volume and pitch against power
    // (0..1), and KSP's volume setting it is under.
    public sealed class Clip {
      public AudioClip Audio;
      public FXCurve Volume = new FXCurve("volume", 1f);
      public FXCurve Pitch = new FXCurve("pitch", 1f);
      public AudioFX.AudioChannel Channel = AudioFX.AudioChannel.Ship;
      public float MaxDistance = 500f;
    }

    // What a part has: `Thrust` and `Rcs` loop; the others play once.
    public sealed class Set {
      public readonly List<Clip> Thrust = new List<Clip>();
      public readonly List<Clip> Rcs = new List<Clip>();
      public readonly List<Clip> Ignition = new List<Clip>();
      public readonly List<Clip> Shutdown = new List<Clip>();
      public readonly List<Clip> Flameout = new List<Clip>();
      // A leg's: played as it starts, looped as it moves, played as it stops.
      public readonly List<Clip> Extend = new List<Clip>(), Extending = new List<Clip>(), Extended = new List<Clip>();
      public readonly List<Clip> Retract = new List<Clip>(), Retracting = new List<Clip>(), Retracted = new List<Clip>();
      public bool Empty => Thrust.Count + Rcs.Count + Ignition.Count + Shutdown.Count + Flameout.Count
        + Extend.Count + Extending.Count + Extended.Count + Retract.Count + Retracting.Count + Retracted.Count == 0;
    }

    static readonly Dictionary<string, Set> sets = new Dictionary<string, Set>();

    // A part's sounds in flight, or null if its config has none.
    public static PartSounds For(Part part) =>
      part.partInfo != null && sets.TryGetValue(part.partInfo.name, out Set set) ? new PartSounds(part, set) : null;

    // Read a part's sounds, while its stock modules, which name its
    // effects, are still on the prefab (Install.TakeOver).
    public static void Read(Part prefab, AvailablePart info) {
      var set = new Set();
      ConfigNode effects = info.partConfig != null ? info.partConfig.GetNode("EFFECTS") : null;
      ModuleEngines engine = prefab.FindModuleImplementing<ModuleEngines>();
      if (engine is ModuleEnginesFX fx) {
        // Stock drives `running` by the throttle and `power` by the thrust
        // (ENG-23 wants both by the thrust); which holds the sound is the
        // config's choice. `spool` and `directThrottle` follow what is not
        // thrust, and are left.
        FromEffects(effects, fx.runningEffectName, set.Thrust);
        if (fx.powerEffectName != fx.runningEffectName) FromEffects(effects, fx.powerEffectName, set.Thrust);
        FromEffects(effects, fx.engageEffectName, set.Ignition);
        FromEffects(effects, fx.disengageEffectName, set.Shutdown);
        FromEffects(effects, fx.flameoutEffectName, set.Flameout);
      } else if (engine != null) {
        // The older form: `sound_<clip> = <group>`, which the part loader
        // made into the part's FXGroups, their particles beside them.
        FromGroup(prefab, "running", set.Thrust, true);
        FromGroup(prefab, "power", set.Thrust, true);
        FromGroup(prefab, "engage", set.Ignition, false);
        FromGroup(prefab, "disengage", set.Shutdown, false);
        FromGroup(prefab, "flameout", set.Flameout, false);
      }
      ModuleRCSFX rcs = prefab.FindModuleImplementing<ModuleRCSFX>();
      if (rcs != null) FromEffects(effects, rcs.runningEffectName, set.Rcs);
      var leg = prefab.FindModuleImplementing<ModuleWheels.ModuleWheelDeployment>();
      if (leg != null) {
        FromEffects(effects, leg.fxDeploy, set.Extend, set.Extending);
        FromEffects(effects, leg.fxDeployed, set.Extended);
        FromEffects(effects, leg.fxRetract, set.Retract, set.Retracting);
        FromEffects(effects, leg.fxRetracted, set.Retracted);
      }
      if (!set.Empty) sets[info.name] = set;
    }

    // The sounds of one effect: its AUDIO nodes, of any of stock's kinds
    // (they differ in how stock keeps their sources), without the rest. Those
    // stock loops go into `loops` where that is given.
    static void FromEffects(ConfigNode effects, string effect, List<Clip> into, List<Clip> loops = null) {
      ConfigNode node = effects != null && !string.IsNullOrEmpty(effect) ? effects.GetNode(effect) : null;
      if (node == null) return;
      foreach (ConfigNode audio in node.GetNodes()) {
        if (!audio.name.StartsWith("AUDIO", StringComparison.Ordinal)) continue;
        string url = audio.GetValue("clip");
        if (string.IsNullOrEmpty(url)) continue;
        AudioClip found = GameDatabase.Instance.GetAudioClip(url) ?? GameDatabase.Instance.GetAudioClip(Path.ChangeExtension(url, null));
        if (found == null) {
          Log.Warn("the sound " + url + " (effect " + effect + ") is not installed; it will be silent");
          continue;
        }
        var clip = new Clip { Audio = found };
        if (audio.HasValue("volume")) clip.Volume.Load("volume", audio);
        if (audio.HasValue("pitch")) clip.Pitch.Load("pitch", audio);
        audio.TryGetEnum("channel", ref clip.Channel, AudioFX.AudioChannel.Ship);
        audio.TryGetValue("maxVolumeDistance", ref clip.MaxDistance);
        (loops != null && audio.name == "AUDIO_LOOP" ? loops : into).Add(clip);
      }
    }

    static void FromGroup(Part prefab, string name, List<Clip> into, bool loop) {
      FXGroup group = prefab.findFxGroup(name);
      if (group == null || group.sfx == null) return;
      var clip = new Clip { Audio = group.sfx };
      if (loop) {
        // The older form has no curves: stock played it at full volume
        // whatever the thrust, only its pitch following (ModuleEngines
        // .FXUpdate: twice the share of full thrust, 0.5 to 1.75). A
        // starved engine is to quieten, so the volume is the curve stock's
        // own configs of the newer form give an engine.
        clip.Volume = Curve("volume", 0f, 0f, 0.05f, 0.4f, 1f, 1f);
        clip.Pitch = Curve("pitch", 0f, 0.5f, 0.25f, 0.5f, 0.875f, 1.75f);
      }
      into.Add(clip);
    }

    static FXCurve Curve(string name, params float[] keys) {
      var node = new ConfigNode();
      for (int i = 0; i < keys.Length; i += 2)
        node.AddValue(name, keys[i].ToString("R", System.Globalization.CultureInfo.InvariantCulture) + " " + keys[i + 1].ToString("R", System.Globalization.CultureInfo.InvariantCulture));
      var curve = new FXCurve(name, 1f);
      curve.Load(name, node);
      return curve;
    }
  }

  // One part's sounds, brought to the server's latest output every frame.
  // The loops are a function of that output alone. The engine's state as
  // last heard is kept only to notice a change of it; the first one seen,
  // and the first of a new timeline (a quickload, a revert), is where the
  // engine already was and plays nothing. The sources are on the part, and
  // end with it.
  public sealed class PartSounds {
    sealed class Voice {
      public Sounds.Clip Clip;
      public string Role;
      public bool Loop;
      public AudioSource Source;
      public float Power = 1f;
      // Times started, for the test hooks.
      public int Starts;
    }

    readonly Part part;
    readonly List<Voice> voices = new List<Voice>();
    uint timeline;
    P.EngineState heard = P.EngineState.EngineStateUnspecified;
    bool held;
    // What a leg was doing: null before anything is known of it.
    string leg;

    public PartSounds(Part part, Sounds.Set set) {
      this.part = part;
      Add(set.Thrust, "thrust", true);
      Add(set.Rcs, "rcs", true);
      Add(set.Ignition, "ignition", false);
      Add(set.Shutdown, "shutdown", false);
      Add(set.Flameout, "flameout", false);
      Add(set.Extend, "extend", false);
      Add(set.Extending, "extending", true);
      Add(set.Extended, "extended", false);
      Add(set.Retract, "retract", false);
      Add(set.Retracting, "retracting", true);
      Add(set.Retracted, "retracted", false);
    }

    void Add(List<Sounds.Clip> clips, string role, bool loop) {
      foreach (Sounds.Clip clip in clips) voices.Add(new Voice { Clip = clip, Role = role, Loop = loop });
    }

    public void Update(P.PartOutput output) {
      if (timeline != NovaClient.Timeline) {
        timeline = NovaClient.Timeline;
        heard = P.EngineState.EngineStateUnspecified;
        leg = null;
        foreach (Voice v in voices) if (!v.Loop) Stop(v);
      }
      // Paused, the world stands still and is silent. (Unity's sound does
      // not stop with Time.timeScale.)
      if (FlightDriver.Pause != held) {
        held = FlightDriver.Pause;
        foreach (Voice v in voices) {
          if (v.Source == null) continue;
          if (held) v.Source.Pause();
          else v.Source.UnPause();
        }
      }
      if (held) return;

      float thrust = Effects.ThrustFraction(output), rcs = Effects.RcsPeak(output);
      string doing = Leg(output);
      foreach (Voice v in voices) {
        if (v.Loop) Follow(v, v.Role == "rcs" ? rcs : v.Role == "thrust" ? thrust : v.Role == doing ? 1f : 0f);
        else if (v.Source != null && v.Source.isPlaying) v.Source.volume = Volume(v);
      }

      if (doing != leg) {
        // Starting to move, and coming to the end of the way; a leg that
        // stalls between only falls silent.
        string once = leg == null ? null : doing == "extending" ? "extend" : doing == "retracting" ? "retract" : doing;
        if (doing != null) leg = doing;
        if (once != null) foreach (Voice v in voices) if (v.Role == once) Start(v);
      }

      P.EngineState state = Effects.State(output);
      if (state == heard) return;
      string change = Change(heard, state);
      heard = state;
      if (change == null) return;
      foreach (Voice v in voices) if (v.Role == change) Start(v);
    }

    // What a leg is doing: moving, at rest at an end of its way ("extended",
    // "retracted"), "stalled" between, or null for a part that has none. It
    // has arrived when the server says it stands at the end, not when its
    // last ramp would have it there: a leg whose pace changes on the way
    // (another's motor stopping leaves it more power) is restated short of
    // the end, and would be heard to arrive twice.
    static string Leg(P.PartOutput output) {
      if (output == null || output.Deploy == null) return null;
      P.Ramp r = output.Deploy;
      if (r.Rate != 0.0) return r.Rate > 0.0 ? "extending" : "retracting";
      return r.Value >= 1.0 ? "extended" : r.Value <= 0.0 ? "retracted" : "stalled";
    }

    // The sound a change of an engine's state makes, or null. Opening and
    // closing the throttle of a lit engine is neither ignition nor shutdown
    // (ENG-9, ENG-11), and only an engine that was giving thrust flames out
    // (ENG-16).
    static string Change(P.EngineState from, P.EngineState to) {
      if (from == P.EngineState.EngineStateUnspecified || to == P.EngineState.EngineStateUnspecified) return null;
      if (from == P.EngineState.EngineStateOff) return "ignition";
      if (to == P.EngineState.EngineStateOff) return "shutdown";
      return from == P.EngineState.EngineStateBurning && to == P.EngineState.EngineStateFlamedOut ? "flameout" : null;
    }

    void Follow(Voice v, float power) {
      v.Power = power;
      float volume = power > 0f ? Volume(v) : 0f;
      if (!(volume > 0f)) {
        Stop(v);
        return;
      }
      if (v.Source == null || !v.Source.isPlaying) Start(v);
      v.Source.volume = volume;
      v.Source.pitch = v.Clip.Pitch.Value(power);
    }

    void Start(Voice v) {
      if (v.Source == null) {
        // Set as stock's AudioFX sets its own.
        v.Source = part.gameObject.AddComponent<AudioSource>();
        v.Source.clip = v.Clip.Audio;
        v.Source.loop = v.Loop;
        v.Source.playOnAwake = false;
        v.Source.dopplerLevel = 0f;
        v.Source.spatialBlend = 1f;
        v.Source.rolloffMode = AudioRolloffMode.Logarithmic;
        v.Source.maxDistance = v.Clip.MaxDistance;
      }
      v.Source.volume = Volume(v);
      v.Source.pitch = v.Clip.Pitch.Value(v.Power);
      v.Source.Play();
      v.Starts++;
    }

    static void Stop(Voice v) {
      if (v.Source != null) v.Source.Stop();
    }

    // Under the player's volume setting, as it is now.
    static float Volume(Voice v) => Setting(v.Clip.Channel) * v.Clip.Volume.Value(v.Power);

    static float Setting(AudioFX.AudioChannel channel) {
      switch (channel) {
        case AudioFX.AudioChannel.Voice: return GameSettings.VOICE_VOLUME;
        case AudioFX.AudioChannel.Ambient: return GameSettings.AMBIENCE_VOLUME;
        case AudioFX.AudioChannel.Music: return GameSettings.MUSIC_VOLUME;
        case AudioFX.AudioChannel.UI: return GameSettings.UI_VOLUME;
        default: return GameSettings.SHIP_VOLUME;
      }
    }

    // For the test hooks: what each AudioSource is doing.
    public List<object> Describe() {
      var list = new List<object>();
      foreach (Voice v in voices)
        list.Add(new Dictionary<string, object> {
          ["role"] = v.Role,
          ["clip"] = v.Clip.Audio.name,
          ["length"] = v.Clip.Audio.length,
          ["playing"] = v.Source != null && v.Source.isPlaying,
          ["volume"] = v.Source != null ? v.Source.volume : 0f,
          ["pitch"] = v.Source != null ? v.Source.pitch : 0f,
          ["time"] = v.Source != null ? v.Source.time : 0f,
          ["starts"] = v.Starts,
          // What this output should sound like, from the config's curves.
          ["volume_at_full"] = Setting(v.Clip.Channel) * v.Clip.Volume.Value(1f),
        });
      return list;
    }
  }
}
