using System;
using System.Collections.Generic;
using System.IO;
using UnityEngine;

namespace Nova.TestDriver {

  // Where does boot time go? Attributes every frame between process start
  // and the main menu to a phase and records, per phase: wall time, frame
  // count, longest frame, and CPU time (whole process and main thread).
  //
  // A phase is "<loader>/<marker>": the LoadingSystem that LoadingScreen is
  // currently waiting on, refined by the last recognisable KSP.log line
  // (Load(Texture), PartLoader: Compiling Part, ...). CPU time matters
  // because wall time on a shared machine is noisy; main-thread CPU close
  // to wall time means the phase is single-thread bound, not frame-paced.
  public sealed class BootProfile : MonoBehaviour {
    sealed class Phase {
      public string Name;
      public double Wall;
      public int Frames;
      public double MaxFrame;
      public double ProcCpu;
      public double MainCpu;
    }

    static readonly string[] Markers = {
      "Load(Audio)", "Load(Texture)", "Load(Model)", "Load(Assembly)", "Config(",
      "AssetLoader", "PartLoader: Compiling Part", "PartLoader: Compiling Internal Prop",
      "PartLoader: Compiling Internal Space", "DragCubeSystem", "ExpansionsLoader", "FontLoader",
    };

    static readonly List<Phase> Phases = new List<Phase>();
    static readonly Dictionary<string, Phase> ByName = new Dictionary<string, Phase>();
    static Phase current;
    static string marker = "";
    static string loader = "engine";
    static double lastWall;
    static double lastProcCpu;
    static double lastMainCpu;
    static double processAgeAtInstall;
    static double wallAtMainMenu = -1;
    static bool done;
    static BootProfile instance;

    public static void Install(GameObject host) {
      processAgeAtInstall = ProcessAge();
      // Everything before the first addon runs is Unity engine start-up.
      double proc, main;
      CpuTimes(out proc, out main);
      var engine = Get("engine start (before first addon)");
      engine.Wall = processAgeAtInstall;
      engine.ProcCpu = proc;
      engine.MainCpu = main;
      lastProcCpu = proc;
      lastMainCpu = main;
      lastWall = Time.realtimeSinceStartup;
      loader = "startup";
      current = Get("startup (addons, first frames)");
      Application.logMessageReceived += OnLog;
      instance = host.AddComponent<BootProfile>();
      // An instance method: EventData cannot hold a static delegate.
      GameEvents.onLevelWasLoadedGUIReady.Add(instance.OnSceneReady);
    }

    static Phase Get(string name) {
      if (!ByName.TryGetValue(name, out var p)) {
        p = new Phase { Name = name };
        ByName[name] = p;
        Phases.Add(p);
      }
      return p;
    }

    static void OnLog(string message, string stack, LogType type) {
      if (done) return;
      foreach (var m in Markers) {
        if (message.StartsWith(m, StringComparison.Ordinal)) {
          if (marker != m) {
            marker = m;
            Switch();
          }
          return;
        }
      }
    }

    static string CurrentLoader() {
      if (HighLogic.LoadedScene == GameScenes.MAINMENU) return "main menu scene";
      var screen = LoadingScreen.Instance;
      if (screen == null) return loader == "startup" ? "startup" : "after loaders (scene switch)";
      foreach (var l in screen.loaders) {
        if (l != null && !l.IsReady()) return l.GetType().Name;
      }
      return "after loaders (scene switch)";
    }

    static void Switch() {
      double now = Time.realtimeSinceStartup;
      double proc, main;
      CpuTimes(out proc, out main);
      if (current != null) {
        current.Wall += now - lastWall;
        current.ProcCpu += proc - lastProcCpu;
        current.MainCpu += main - lastMainCpu;
      }
      lastWall = now;
      lastProcCpu = proc;
      lastMainCpu = main;
      string name = loader;
      if (loader == "GameDatabase" || loader == "PartLoader") name += "/" + (marker.Length > 0 ? marker : "start");
      current = Get(name);
    }

    float frameStart;

    void Update() {
      if (done) return;
      float now = Time.realtimeSinceStartup;
      if (current != null) {
        current.Frames++;
        double dt = now - frameStart;
        if (frameStart > 0 && dt > current.MaxFrame) current.MaxFrame = dt;
      }
      frameStart = now;
      string l = CurrentLoader();
      if (l != loader) {
        loader = l;
        marker = "";
        Switch();
      }
    }

    void OnSceneReady(GameScenes scene) {
      if (done || scene != GameScenes.MAINMENU) return;
      loader = "done";
      Switch();
      done = true;
      wallAtMainMenu = ProcessAge();
      Application.logMessageReceived -= OnLog;
      GameEvents.onLevelWasLoadedGUIReady.Remove(OnSceneReady);
      Destroy(this);
      Debug.Log("[NovaTestDriver] boot profile\n" + Table());
    }

    public static string Table() {
      var sb = new System.Text.StringBuilder();
      sb.AppendFormat("{0,-52} {1,8} {2,7} {3,9} {4,9} {5,9}\n", "phase", "wall s", "frames", "max fr s", "cpu s", "main cpu");
      double wall = 0, cpu = 0, main = 0;
      int frames = 0;
      foreach (var p in Phases) {
        if (p.Wall < 0.005 && p.Frames == 0) continue;
        sb.AppendFormat("{0,-52} {1,8:F2} {2,7} {3,9:F3} {4,9:F2} {5,9:F2}\n", p.Name, p.Wall, p.Frames, p.MaxFrame, p.ProcCpu, p.MainCpu);
        wall += p.Wall;
        cpu += p.ProcCpu;
        main += p.MainCpu;
        frames += p.Frames;
      }
      sb.AppendFormat("{0,-52} {1,8:F2} {2,7} {3,9} {4,9:F2} {5,9:F2}\n", "total", wall, frames, "", cpu, main);
      return sb.ToString();
    }

    [Command("boot_profile", "Boot time by phase (wall, frames, CPU) from process start to the main menu. Complete once scene==MAINMENU.")]
    static object Report(Args a) {
      var phases = new List<object>();
      foreach (var p in Phases) {
        phases.Add(new Dictionary<string, object> {
          ["phase"] = p.Name, ["wall_s"] = p.Wall, ["frames"] = p.Frames, ["max_frame_s"] = p.MaxFrame,
          ["cpu_s"] = p.ProcCpu, ["main_cpu_s"] = p.MainCpu,
        });
      }
      double proc, main;
      CpuTimes(out proc, out main);
      return new Dictionary<string, object> {
        ["complete"] = done,
        ["process_age_at_driver_s"] = processAgeAtInstall,
        ["process_age_at_mainmenu_s"] = wallAtMainMenu,
        ["process_age_s"] = ProcessAge(),
        ["cpu_s"] = proc,
        ["main_cpu_s"] = main,
        ["gc_collections"] = GC.CollectionCount(0),
        ["phases"] = phases,
        ["table"] = Table(),
      };
    }

    // --- /proc helpers (Linux only; zeros elsewhere) ---

    const double Tick = 0.01; // USER_HZ is 100 on every Linux KSP runs on.

    static string[] StatFields(string path) {
      // Fields after the parenthesised command name, so index 0 is field 3.
      string text = File.ReadAllText(path);
      return text.Substring(text.LastIndexOf(')') + 2).Split(' ');
    }

    public static void CpuTimes(out double process, out double mainThread) {
      process = 0;
      mainThread = 0;
      try {
        var f = StatFields("/proc/self/stat");
        process = (double.Parse(f[11]) + double.Parse(f[12])) * Tick;
        int pid = System.Diagnostics.Process.GetCurrentProcess().Id;
        var t = StatFields("/proc/self/task/" + pid + "/stat");
        mainThread = (double.Parse(t[11]) + double.Parse(t[12])) * Tick;
      } catch (Exception) { }
    }

    // Seconds since the harness launched this process. /proc's start time
    // is useless in a container (its uptime clock is not the host's), so
    // the harness passes its launch instant instead.
    public static double ProcessAge() {
      string launched = Environment.GetEnvironmentVariable("NOVA_TESTDRIVER_LAUNCHED_UNIX");
      double t;
      if (string.IsNullOrEmpty(launched) || !double.TryParse(launched, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out t)) return 0;
      return (DateTime.UtcNow - new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc)).TotalSeconds - t;
    }
  }
}
