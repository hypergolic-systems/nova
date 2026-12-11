using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Text;
using System.Threading;
using UnityEngine;

namespace Nova.TestDriver {

  // Wire protocol: line-delimited JSON over TCP on 127.0.0.1.
  //   request:  {"id": 7, "cmd": "status", "args": {...}}
  //   response: {"id": 7, "ok": true, "result": {...}}
  //          or {"id": 7, "ok": false, "error": "...", "stack": "..."}
  // Requests are read on socket threads and executed one per frame-drain
  // on the Unity main thread, so commands may touch any KSP API. Commands
  // never block: waiting for a condition is the client's job (poll status).
  //
  // The driver is inert unless NOVA_TESTDRIVER_PORT is set in the
  // environment, so leaving it installed does not open a port in normal play.
  [KSPAddon(KSPAddon.Startup.Instantly, true)]
  public sealed class TestDriverAddon : MonoBehaviour {
    public const string PortEnvVar = "NOVA_TESTDRIVER_PORT";
    const string Tag = "[NovaTestDriver] ";

    sealed class Client {
      public TcpClient Tcp;
      public StreamWriter Writer;
    }

    sealed class Request {
      public Client Client;
      public string Line;
    }

    readonly Queue<Request> pending = new Queue<Request>();
    readonly Dictionary<string, CommandInfo> commands = new Dictionary<string, CommandInfo>();
    TcpListener listener;
    Thread acceptThread;
    volatile bool stopping;

    public static int QuitRequested = int.MinValue;

    sealed class CommandInfo {
      public string Help;
      public Func<Args, object> Run;
    }

    void Awake() {
      DontDestroyOnLoad(gameObject);
      string portText = Environment.GetEnvironmentVariable(PortEnvVar);
      if (string.IsNullOrEmpty(portText)) {
        Debug.Log(Tag + PortEnvVar + " not set; driver disabled");
        enabled = false;
        return;
      }
      LogCapture.Install();
      FastBoot.Parse();
      SceneState.Install();
      BootProfile.Install(gameObject);
      RegisterCommands();
      try {
        int port = int.Parse(portText);
        listener = new TcpListener(IPAddress.Loopback, port);
        listener.Server.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.ReuseAddress, true);
        listener.Start();
        acceptThread = new Thread(AcceptLoop) { IsBackground = true, Name = "NovaTestDriver.Accept" };
        acceptThread.Start();
        Debug.Log(Tag + "listening on 127.0.0.1:" + port + " (" + commands.Count + " commands)");
      } catch (Exception e) {
        Debug.LogError(Tag + "failed to listen on port '" + portText + "': " + e);
        enabled = false;
      }
    }

    void RegisterCommands() {
      foreach (var type in typeof(TestDriverAddon).Assembly.GetTypes()) {
        foreach (var method in type.GetMethods(BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic)) {
          var attr = (CommandAttribute)Attribute.GetCustomAttribute(method, typeof(CommandAttribute));
          if (attr == null) continue;
          var run = (Func<Args, object>)Delegate.CreateDelegate(typeof(Func<Args, object>), method);
          commands[attr.Name] = new CommandInfo { Help = attr.Help, Run = run };
        }
      }
      commands["help"] = new CommandInfo {
        Help = "List commands.",
        Run = _ => {
          var result = new SortedDictionary<string, object>();
          foreach (var kv in commands) result[kv.Key] = kv.Value.Help;
          return result;
        },
      };
    }

    void AcceptLoop() {
      while (!stopping) {
        TcpClient tcp;
        try {
          tcp = listener.AcceptTcpClient();
        } catch (Exception) {
          return;
        }
        tcp.NoDelay = true;
        var client = new Client {
          Tcp = tcp,
          Writer = new StreamWriter(tcp.GetStream(), new UTF8Encoding(false)) { NewLine = "\n" },
        };
        var reader = new Thread(() => ReadLoop(client)) { IsBackground = true, Name = "NovaTestDriver.Read" };
        reader.Start();
      }
    }

    void ReadLoop(Client client) {
      try {
        var reader = new StreamReader(client.Tcp.GetStream(), new UTF8Encoding(false));
        string line;
        while ((line = reader.ReadLine()) != null) {
          if (line.Length == 0) continue;
          lock (pending) pending.Enqueue(new Request { Client = client, Line = line });
        }
      } catch (Exception) {
        // Client went away; nothing to report.
      } finally {
        try { client.Tcp.Close(); } catch (Exception) { }
      }
    }

    void Update() {
      if (HighLogic.LoadedScene == GameScenes.LOADING) FastBoot.LoadingFrame();
      SceneState.Tick();
      while (true) {
        Request request;
        lock (pending) {
          if (pending.Count == 0) break;
          request = pending.Dequeue();
        }
        string response = Execute(request.Line);
        try {
          request.Client.Writer.WriteLine(response);
          request.Client.Writer.Flush();
        } catch (Exception) {
          // Client disconnected before the reply; the command still ran.
        }
      }
      if (QuitRequested != int.MinValue) {
        int code = QuitRequested;
        QuitRequested = int.MinValue;
        Debug.Log(Tag + "quit requested, exit code " + code);
        Application.Quit(code);
      }
    }

    string Execute(string line) {
      object id = null;
      var response = new Dictionary<string, object>();
      try {
        var request = Json.Parse(line) as Dictionary<string, object>;
        if (request == null) throw new CommandException("request must be a JSON object");
        request.TryGetValue("id", out id);
        request.TryGetValue("cmd", out var cmdValue);
        string cmd = cmdValue as string;
        if (cmd == null) throw new CommandException("request has no \"cmd\" string");
        if (!commands.TryGetValue(cmd, out var info)) throw new CommandException("unknown command '" + cmd + "' (try \"help\")");
        request.TryGetValue("args", out var argsValue);
        response["id"] = id;
        response["ok"] = true;
        response["result"] = info.Run(new Args(argsValue as Dictionary<string, object>));
      } catch (Exception e) {
        response.Clear();
        response["id"] = id;
        response["ok"] = false;
        if (e is CommandException || e is FormatException) {
          response["error"] = e.Message;
        } else {
          response["error"] = e.GetType().Name + ": " + e.Message;
          response["stack"] = e.StackTrace;
          Debug.LogError(Tag + "command failed: " + line + "\n" + e);
        }
      }
      return Json.Write(response);
    }

    void OnDestroy() {
      stopping = true;
      try { listener?.Stop(); } catch (Exception) { }
    }
  }

  [AttributeUsage(AttributeTargets.Method)]
  public sealed class CommandAttribute : Attribute {
    public readonly string Name;
    public readonly string Help;

    public CommandAttribute(string name, string help) {
      Name = name;
      Help = help;
    }
  }

  // Tracks scene transitions so "scene == FLIGHT" can be distinguished
  // from "FLIGHT has been requested but is still loading".
  //
  // A scene counts as loaded only once it has settled. Stock KSP finishes
  // setting a scene up over the frames after onLevelWasLoadedGUIReady
  // (SurfaceObject pops the space centre scenery after a frame delay; every
  // UIApp registers with the app launcher after five frames and then runs
  // delayed callbacks). A player cannot act inside that window; a script
  // does every time, and leaving the scene mid-setup logs errors such as
  // "[AlarmClockUIAddPane]: There are no alarm types loaded" and
  // "[SurfaceObject]: Cannot return to original parent". So Transitioning
  // stays true until the frame delays have run out.
  public static class SceneState {
    // Longer than any stock start-up frame delay, short in wall time.
    const int SettleFrames = 30;
    // Give up waiting for app launcher buttons after this many more frames.
    const int AppWaitFrames = 240;

    public static bool Transitioning;
    public static string Requested = "";
    public static int LoadCount;
    public static bool SpaceCenterVisited;
    // new_game start=false made a game current that no scene has run yet.
    public static bool UnstartedGame;

    static int settleFrame = -1;

    public static void Install() {
      GameEvents.onGameSceneLoadRequested.Add(scene => {
        Transitioning = true;
        settleFrame = -1;
        Requested = scene.ToString();
      });
      GameEvents.onLevelWasLoadedGUIReady.Add(scene => {
        settleFrame = Time.frameCount;
        LoadCount++;
        if (scene == GameScenes.SPACECENTER) SpaceCenterVisited = true;
        if (scene != GameScenes.MAINMENU) UnstartedGame = false;
      });
    }

    // Called once per frame by the driver.
    public static void Tick() {
      if (settleFrame < 0) return;
      int waited = Time.frameCount - settleFrame;
      if (waited < SettleFrames) return;
      if (waited < SettleFrames + AppWaitFrames && AppsPending()) return;
      settleFrame = -1;
      Transitioning = false;
    }

    // An app that will get a launcher button but does not have it yet.
    // Apps that do not run in this game mode destroy themselves instead.
    static bool AppsPending() {
      if (!KSP.UI.Screens.ApplicationLauncher.Ready) return false;
      foreach (var app in UnityEngine.Object.FindObjectsOfType<KSP.UI.Screens.UIApp>()) {
        if (app != null && app.isActiveAndEnabled && app.appLauncherButton == null) return true;
      }
      return false;
    }
  }
}
