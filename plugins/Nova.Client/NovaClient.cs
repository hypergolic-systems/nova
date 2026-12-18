using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Threading;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The KSP side of Nova (specs/architecture.md): a client of nova-server.
  //
  // This object lives for the whole game. It starts the server (or attaches
  // to one it did not start: Attach.cs), holds the control connection, and
  // runs the per-frame exchange. The world is the server's: what this holds
  // is the connection, the last output the server sent for each part, and
  // the correspondence between the server's vessels and the KSP objects
  // standing for them.
  //
  // Threads: everything here runs on Unity's main thread except starting
  // the server and connecting, which a worker does once, and the socket
  // itself, which belongs to Connection's reader and writer threads. The
  // main thread only ever puts messages on a queue and takes them off one.
  //
  // The split into files is by concern: this one is lifecycle, messages and
  // scenes; FrameExchange.cs is the physics frame; Reconciler.cs is §7;
  // Editor.cs is §9.
  [KSPAddon(KSPAddon.Startup.Instantly, true)]
  public sealed partial class NovaClient : MonoBehaviour {
    public static NovaClient Instance { get; private set; }

    public enum Link { Starting, Up, Failed }

    public Link State { get; private set; } = Link.Starting;
    // Why the link failed, as shown to the player.
    public string Failure { get; private set; }
    // Connected, KSP's parts reported, stock behaviour off the parts the
    // server simulates: Nova is in charge.
    public bool Active => State == Link.Up && installAccepted;

    readonly ServerProcess server = new ServerProcess();
    // Set when the server is one the mod did not start; null otherwise.
    Attach attach;
    // An attach setting was found, whether or not it could be read.
    bool attaching;
    Connection connection;
    volatile string startFailure;
    volatile bool startDone;
    string dataDirectory;
    bool failureShown;
    bool quitting;

    P.Welcome welcome;
    bool installReported;
    bool installAccepted;
    // What the server said of the report: definitions it does not use
    // (the game goes on), and what makes it refuse (no game starts).
    readonly List<string> installWarnings = new List<string>();
    readonly List<string> installProblems = new List<string>();
    string gameData;
    string definitions;

    uint nextCommand = 1;
    readonly Dictionary<uint, Action<P.CommandResult>> commandCallbacks = new Dictionary<uint, Action<P.CommandResult>>();
    // The last result of each kind of command, for the test hooks.
    readonly Dictionary<string, Dictionary<string, object>> lastResults = new Dictionary<string, Dictionary<string, object>>();

    // ---- Start and stop ---------------------------------------------------

    void Awake() {
      Instance = this;
      DontDestroyOnLoad(gameObject);
      string modDirectory = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
      dataDirectory = Environment.GetEnvironmentVariable(ServerProcess.DataDirEnv);
      if (string.IsNullOrEmpty(dataDirectory)) dataDirectory = Path.Combine(KSPUtil.ApplicationRootPath, "NovaData");
      string binary = ServerProcess.BinaryPath(modDirectory);
      gameData = Path.GetFullPath(Path.Combine(KSPUtil.ApplicationRootPath, "GameData"));
      definitions = Environment.GetEnvironmentVariable(ServerProcess.DefinitionsEnv);
      if (string.IsNullOrEmpty(definitions)) definitions = Path.Combine(Path.Combine(gameData, "Nova"), "Data");
      Patches.Install();
      GameEvents.onLevelWasLoadedGUIReady.Add(OnSceneReady);
      SubscribeEditor();

      try {
        attach = Attach.Read(modDirectory);
        attaching = attach != null;
      } catch (Exception e) {
        // Wrong (FormatException, naming the setting) or unreadable.
        attaching = true;
        startFailure = e.Message;
      }
      // KSP's log goes to the server from here on (LogForwarder), and
      // stock's KSP.log stops.
      LogForwarder.Start();
      kspLogOff = LogForwarder.TurnOffKspLog(KspLogDestination());
      if (startFailure != null) {
        startDone = true;
        return;
      }

      if (attach != null) Log.Info("attaching to nova-server at " + attach.Control + " (" + attach.Source + ")");
      else Log.Info("starting " + binary + " (data in " + dataDirectory + ", definitions from " + definitions + ")");
      var worker = new Thread(() => {
        string control = null;
        try {
          string token;
          if (attach != null) {
            control = attach.Control;
            token = attach.Token;
          } else {
            server.Start(binary, dataDirectory, gameData, definitions, TimeSpan.FromSeconds(15));
            control = server.Announcement.Control;
            token = server.Announcement.Token;
          }
          connection = new Connection(control);
          connection.Send(new P.ClientToServer {
            Hello = new P.Hello {
              Protocol = (uint)P.ProtocolVersion.ProtocolVersionCurrent,
              Build = BuildInfo.Id,
              Client = "Nova.Client in KSP " + Versioning.GetVersionString(),
              Token = token,
            },
          });
        } catch (Exception e) {
          startFailure = attach != null ? "could not reach nova-server at " + control + ": " + e.Message : e.Message;
        }
        startDone = true;
      }) { IsBackground = true, Name = "Nova.ServerStart" };
      worker.Start();
    }

    bool kspLogOff;
    int kspLogTries;

    // Where the server writes KSP's log: ksp.log in its data directory.
    string KspLogDestination() =>
      attaching
        ? "ksp.log in its data directory, on the machine it runs on" + (attach != null ? " (" + attach.Control + ")" : "")
        : Path.GetFullPath(Path.Combine(dataDirectory, "ksp.log"));

    // Everything KSP has logged since the last batch, once the server has
    // welcomed the mod. At most one batch a frame, except on the way out.
    void ForwardLog(bool all) {
      if (State != Link.Up || connection == null) return;
      for (P.KspLog batch = LogForwarder.Take(); batch != null; batch = all ? LogForwarder.Take() : null)
        connection.Send(new P.ClientToServer { KspLog = batch });
    }

    // Where the player (or the developer) finds out more about the server.
    string ServerLog() {
      if (attach != null)
        return "Server: nova-server at " + attach.Control + " (" + attach.Source + ")" +
          (welcome != null ? ", its log at " + welcome.LogPath + " on that machine" : "");
      if (attaching) return "No server was started: the attach setting is wrong.";
      return "Server log: " + (server.Announcement != null ? server.Announcement.LogPath : Path.Combine(dataDirectory, "nova-server.log"));
    }

    void OnApplicationQuit() {
      quitting = true;
      UiHandoff.Withdraw();
      if (connection != null) {
        ForwardLog(true);
        connection.Send(new P.ClientToServer { Goodbye = new P.Goodbye() });
        connection.Close();
      }
      if (attach != null) {
        Log.Info("left nova-server at " + attach.Control);
      } else if (!attaching) {
        server.Stop();
        Log.Info("nova-server stopped");
      }
    }

    void OnDestroy() {
      if (!quitting) OnApplicationQuit();
    }

    // The link is gone: say so where the player will see it, and hold the
    // game. Recovery is restart and load, never silent continuation.
    void Fail(string why) {
      if (State == Link.Failed) return;
      State = Link.Failed;
      Failure = why;
      enteringGame = false;
      UiHandoff.Withdraw();
      Log.Error("nova-server is not available: " + why + " (" + ServerLog() + ")");
      if (HighLogic.LoadedSceneIsFlight && !FlightDriver.Pause) FlightDriver.SetPause(true, false);
    }

    // The server is there, and will not run a game: a definition file is
    // wrong, or what KSP reported could not be used. Nova does not take
    // charge, and says why.
    bool refused;
    void Refuse(string why) {
      if (State == Link.Failed) return;
      State = Link.Failed;
      refused = true;
      Failure = why;
      Log.Error("Nova cannot run on this install: " + why);
    }

    void ShowFailure() {
      if (failureShown || State != Link.Failed) return;
      // A dialog needs the UI, which exists from the main menu on.
      if (HighLogic.LoadedScene == GameScenes.LOADING || HighLogic.LoadedScene == GameScenes.LOADINGBUFFER || HighLogic.LoadedScene == GameScenes.PSYSTEM) return;
      if (HighLogic.UISkin == null) return;
      failureShown = true;
      // Attached, the definitions are the server's, on the machine it runs on.
      string correct = attach != null
        ? "Correct the definition files it names on the machine nova-server runs on (" + attach.Control + ", from " + attach.Source + "), restart that server, and restart KSP."
        : "Correct the definition files it names (GameData/Nova/Data) and restart KSP.";
      string text = refused
        ? "Nova cannot run on this install:\n\n" + Failure + "\n\nNo Nova game can be started. " + correct + "\n" + ServerLog()
        : "Nova's simulation server is not available:\n\n" + Failure + "\n\nThe game cannot continue. Restart KSP and load your save.\n" + ServerLog();
      PopupDialog.SpawnPopupDialog(new Vector2(0.5f, 0.5f), new Vector2(0.5f, 0.5f), "NovaServerFailure", "Nova", text, "OK", true, HighLogic.UISkin);
    }

    // ---- Messages ---------------------------------------------------------

    // Take everything the server has sent off the queue. Called from Update
    // and at the start of every physics frame; never waits.
    void Drain() {
      if (State == Link.Failed) return;
      if (!startDone) return;
      if (startFailure != null) {
        Fail(startFailure);
        return;
      }
      while (connection.TryReceive(out P.ServerToClient message)) Handle(message);
      if (connection.Failure != null && !quitting) {
        string why = connection.Failure;
        if (attach == null && !server.Running) why += " (nova-server has exited, code " + server.ExitCode + ")";
        Fail(why);
      }
    }

    void Handle(P.ServerToClient message) {
      switch (message.KindCase) {
        case P.ServerToClient.KindOneofCase.Welcome:
          welcome = message.Welcome;
          State = Link.Up;
          Aero.Atmospheres.Connected();
          Aero.Models.Clear();
          Log.Info("connected to nova-server " + welcome.Build + " (protocol " + welcome.Protocol +
            (attach != null ? ", at " + attach.Control : ", pid " + server.Announcement.Pid) + "); topics at " + welcome.TopicsUrl + "; server log " + welcome.LogPath);
          UiHandoff.Publish(welcome);
          break;
        case P.ServerToClient.KindOneofCase.Reject:
          Fail("nova-server refused the connection: " + message.Reject.Message);
          break;
        case P.ServerToClient.KindOneofCase.Frame:
          OnFrameOutput(message.Frame);
          break;
        case P.ServerToClient.KindOneofCase.Result:
          if (commandCallbacks.TryGetValue(message.Result.Id, out var callback)) {
            commandCallbacks.Remove(message.Result.Id);
            callback(message.Result);
          }
          break;
        case P.ServerToClient.KindOneofCase.EnterScene:
          serverScene = message.EnterScene.Scene;
          break;
        case P.ServerToClient.KindOneofCase.Reconcile:
          OnReconcile(message.Reconcile);
          break;
        case P.ServerToClient.KindOneofCase.SnapshotRequest:
          pendingSnapshots.Add(message.SnapshotRequest.Id);
          break;
        case P.ServerToClient.KindOneofCase.SetOrbit:
          OnSetOrbit(message.SetOrbit);
          break;
        case P.ServerToClient.KindOneofCase.Separate:
          OnSeparate(message.Separate);
          break;
        case P.ServerToClient.KindOneofCase.SetActiveVessel:
          OnSetActiveVessel(message.SetActiveVessel);
          break;
        case P.ServerToClient.KindOneofCase.WarpLimit:
          warpLimit = message.WarpLimit;
          stats.WarpLimits++;
          break;
        case P.ServerToClient.KindOneofCase.SetCraftInfo:
          OnSetCraftInfo(message.SetCraftInfo);
          break;
        case P.ServerToClient.KindOneofCase.EditorAction:
          OnEditorAction(message.EditorAction);
          break;
        case P.ServerToClient.KindOneofCase.Notice:
          OnNotice(message.Notice);
          break;
        case P.ServerToClient.KindOneofCase.SetEditorCraft:
          OnSetEditorCraft(message.SetEditorCraft);
          break;
        case P.ServerToClient.KindOneofCase.EditorShapes:
          OnEditorShapes(message.EditorShapes);
          break;
        case P.ServerToClient.KindOneofCase.SendMeshes:
          foreach (P.PartMeshes answer in PartMeshes.Answer(message.SendMeshes)) SendMeshes(new List<P.PartMeshes> { answer });
          break;
        case P.ServerToClient.KindOneofCase.SetAtmospheres:
          Aero.Atmospheres.Set(message.SetAtmospheres);
          break;
        case P.ServerToClient.KindOneofCase.SetAeroModel:
          // Adopted on arrival, on the timeline it was sent on.
          Aero.Models.Adopt(message.SetAeroModel.Model, receivedEpoch != 0 ? receivedEpoch : epoch);
          break;
        case P.ServerToClient.KindOneofCase.DevEval:
          OnDevEval(message.DevEval);
          break;
        case P.ServerToClient.KindOneofCase.DevScreenshot:
          OnDevScreenshot(message.DevScreenshot);
          break;
      }
    }

    // Send a command; `done` runs on the main thread when its result comes.
    public uint Send(string what, P.Command command, Action<P.CommandResult> done = null) {
      if (State != Link.Up) {
        Log.Warn(what + ": not connected to nova-server");
        return 0;
      }
      uint id = nextCommand++;
      command.Id = id;
      var record = new Dictionary<string, object> { ["id"] = id, ["done"] = false };
      lastResults[what] = record;
      commandCallbacks[id] = result => {
        record["done"] = true;
        record["status"] = result.Status.ToString();
        record["ok"] = result.Status == P.Status.StatusOk;
        record["message"] = result.Message;
        record["vessel"] = result.Vessel;
        // An undo or a redo with no step to take is the server's ordinary
        // answer to a key pressed once too often, not something gone wrong.
        bool nothingToDo = (what == "undo" || what == "redo") && result.Status == P.Status.StatusRefused;
        // A report the server set aside for a newer directive: the caller
        // says so (Editor.OnStructureAnswer).
        bool superseded = result.Status == P.Status.StatusSuperseded;
        if (nothingToDo) Log.Info(what + ": " + result.Message);
        else if (superseded) { }
        else if (result.Status != P.Status.StatusOk) Log.Warn(what + " was not done: " + result.Status + " " + result.Message);
        done?.Invoke(result);
      };
      connection.Send(new P.ClientToServer { Command = command });
      return id;
    }

    static void Tell(string text) {
      if (HighLogic.LoadedSceneIsGame) ScreenMessages.PostScreenMessage(text, 3f, ScreenMessageStyle.UPPER_CENTER);
    }

    // ---- Player operations (reached through the patches and the hooks) ----

    public void NewGame(string title) => Send("new_game", new P.Command { NewGame = new P.NewGame { Title = title ?? "" } });

    public void Launch(string craft, string site) =>
      Send("launch", new P.Command { Launch = new P.Launch { Craft = craft, Site = site ?? "LaunchPad" } });

    public void Stage() => Send("stage", new P.Command { Stage = new P.Stage() });

    // The player's SAS and RCS switches (specs/design/control.md CTL-7,
    // CTL-11): the server's. KSP's lamps change when the server's answer
    // says the switch changed (VesselOutput.control, MirrorControl).
    public void ToggleSas(uint vessel) => Send("toggle_sas", new P.Command { ToggleSas = new P.ToggleSas { Vessel = vessel } });
    public void ToggleRcs(uint vessel) => Send("toggle_rcs", new P.Command { ToggleRcs = new P.ToggleRcs { Vessel = vessel } });

    public void Quicksave() =>
      Send("quicksave", new P.Command { Quicksave = new P.Quicksave() },
        r => Tell(r.Status == P.Status.StatusOk ? "Quicksaved" : "Quicksave failed: " + r.Message));

    public void Quickload() =>
      Send("quickload", new P.Command { Quickload = new P.Quickload() },
        r => { if (r.Status != P.Status.StatusOk) Tell("Quickload failed: " + r.Message); });

    public void RevertToLaunch() =>
      Send("revert_to_launch", new P.Command { RevertToLaunch = new P.RevertToLaunch() },
        r => { if (r.Status != P.Status.StatusOk) Tell("Cannot revert: " + r.Message); });

    public void RevertToEditor() => Send("revert_to_editor", new P.Command { RevertToEditor = new P.RevertToEditor() });

    // The player asked to fly another vessel. KSP does not switch: the
    // server answers with SetActiveVessel, or refuses.
    public void SwitchTo(uint vessel) =>
      Send("switch_to", new P.Command { SwitchTo = new P.SwitchTo { Vessel = vessel } },
        r => { if (r.Status != P.Status.StatusOk) Tell("Cannot switch vessel: " + r.Message); });

    public void Recover(uint vessel) =>
      Send("recover", new P.Command { Recover = new P.Recover { Vessel = vessel } },
        r => Tell(r.Status == P.Status.StatusOk ? "Recovered" : "Cannot recover: " + r.Message));

    public void Terminate(uint vessel) =>
      Send("terminate", new P.Command { Terminate = new P.Terminate { Vessel = vessel } },
        r => { if (r.Status != P.Status.StatusOk) Tell("Cannot terminate: " + r.Message); });

    // The tracking station's Recover or Terminate, confirmed by the player:
    // the command goes to the server, and stock's dialog is closed as stock
    // closes it. The vessel stays in the list until the server's world no
    // longer has it.
    internal void FromTrackingStation(KSP.UI.Screens.SpaceTracking station, bool recover) {
      Vessel vessel = station.SelectedVessel;
      uint id = vessel != null && Knows(vessel) ? vessel.persistentId : 0;
      HarmonyLib.AccessTools.Method(typeof(KSP.UI.Screens.SpaceTracking), "OnDialogDismiss").Invoke(station, null);
      if (id == 0) {
        Log.Warn("the tracking station asked to " + (recover ? "recover" : "terminate") + " a vessel the server does not know");
        return;
      }
      Log.Info((recover ? "recovery" : "termination") + " of vessel " + id + " asked for in the tracking station; requesting it from the server");
      if (recover) Recover(id); else Terminate(id);
    }

    public void RequestScene(P.Scene scene) =>
      Send("request_scene", new P.Command { RequestScene = new P.RequestScene { Scene = scene } });

    // Enter the server's single save straight from the main menu, skipping
    // KSP's save submenu and creation dialog. Named saves are tracked in
    // issue #137.
    bool enteringGame;
    public void EnterGame() {
      if (!Active || enteringGame || sceneLoading) return;
      enteringGame = true;
      Log.Info("main menu Start Game; entering the server's save");
      Send("request_scene", new P.Command { RequestScene = new P.RequestScene { Scene = P.Scene.SceneSpaceCenter } }, r => {
        if (r.Status != P.Status.StatusOk) {
          enteringGame = false;
          Log.Warn("could not enter game: " + r.Message);
          if (HighLogic.UISkin != null)
            PopupDialog.SpawnPopupDialog(new Vector2(0.5f, 0.5f), new Vector2(0.5f, 0.5f),
              "NovaEnterGameFailed", "Nova", "Could not enter game:\n\n" + r.Message, "OK", true, HighLogic.UISkin);
        }
      });
    }

    // ---- The install -------------------------------------------------------

    // Once, at the first main menu after the handshake: tell the server what
    // KSP loaded. It answers with the parts it simulates, and stock
    // behaviour comes off those. A definition for a part KSP does not have
    // is a warning and the game goes on; a definition file that is wrong
    // refuses every game.
    void ReportInstall() {
      if (installReported || State != Link.Up || HighLogic.LoadedScene != GameScenes.MAINMENU) return;
      if (!PartLoader.Instance.IsReady() || FlightGlobals.Bodies == null || FlightGlobals.Bodies.Count == 0) return;
      installReported = true;
      P.ReportInstall report;
      try {
        report = Install.Report();
      } catch (Exception e) {
        Fail("could not describe what KSP loaded: " + e);
        return;
      }
      Log.Info("reporting what KSP loaded: " + report.Parts.Count + " parts with their attach nodes, " + report.Bodies.Count + " bodies");
      Send("report_install", new P.Command { ReportInstall = report }, result => {
        if (result.Status != P.Status.StatusOk) {
          if (result.Install != null) installProblems.AddRange(result.Install.Problems);
          foreach (string problem in installProblems) Log.Info("install problem: " + problem);
          Refuse(result.Message);
          return;
        }
        // The SetAtmospheres that follows this answer is keyed by KSP's own
        // body indices.
        Aero.Atmospheres.InstallAccepted();
        if (result.Install != null) installWarnings.AddRange(result.Install.Warnings);
        foreach (string warning in installWarnings) Log.Warn("a Nova definition is not in use: " + warning);
        Install.TakeOver(result.Install != null ? result.Install.Parts : new List<P.SimulatedPart>());
        if (Install.Geometry.Count > 0) {
          var geometry = new P.ReportPartGeometry();
          geometry.Parts.AddRange(Install.Geometry);
          Send("report_part_geometry", new P.Command { ReportPartGeometry = geometry }, r => {
            if (r.Status != P.Status.StatusOk) Log.Error("the server did not take the parts' geometry: " + r.Message);
          });
        }
        foreach (List<P.PartMeshes> part in Install.Meshes) SendMeshes(part);
        // The editor lists craft files from these folders and logs an error
        // if they are missing. They stay empty: craft files are the
        // server's, and KSP's save path writes nothing.
        string ships = Path.Combine(Path.Combine(KSPUtil.ApplicationRootPath, "saves"), Path.Combine(SaveFolder, "Ships"));
        Directory.CreateDirectory(Path.Combine(ships, "VAB"));
        Directory.CreateDirectory(Path.Combine(ships, "SPH"));
        // Stock's delta-v readout works from stock engine modules, which
        // the parts Nova simulates do not have, so it has nothing to say;
        // and its recalculation, queued whenever a vessel changes, throws
        // if the flight scene is left before it has run. Off for this
        // session (the setting is stock's own; nothing here saves it).
        GameSettings.DELTAV_CALCULATIONS_ENABLED = false;
        GameSettings.DELTAV_APP_ENABLED = false;
        // A seated kerbal's mass is the server's (45 kg, in the part mass
        // KSP is sent); stock would add its own 45 kg per kerbal in
        // Part.FixedUpdate. Off for this session, like the delta-v
        // settings; the inventory and EVA resource terms are Patches 27-29.
        PhysicsGlobals.KerbalCrewMass = 0f;
        installAccepted = true;
      });
    }

    // A part's mesh assembly, one message for the part (each report stands
    // alone, so a part the server refuses takes no other with it), or one a
    // state where together they would be large. A state that alone would
    // be more than MeshMessageBytes has its largest meshes sent as empty
    // triangles until it fits: the server makes its shape of the rest.
    const long MeshMessageBytes = 8L << 20;

    void SendMeshes(List<P.PartMeshes> states) {
      var batches = new List<List<P.PartMeshes>>();
      long total = 0;
      foreach (P.PartMeshes state in states) total += PartMeshes.Size(state);
      if (total <= MeshMessageBytes) {
        batches.Add(states);
      } else {
        foreach (P.PartMeshes state in states) batches.Add(new List<P.PartMeshes> { PartMeshes.Within(state, MeshMessageBytes) });
      }
      foreach (List<P.PartMeshes> batch in batches) {
        if (batch.Count == 0) continue;
        var report = new P.ReportPartGeometry();
        report.Meshes.AddRange(batch);
        string part = batch[0].Name;
        Send("report_part_geometry", new P.Command { ReportPartGeometry = report }, r => {
          if (r.Status != P.Status.StatusOk) Log.Error("the server did not take the meshes of " + part + ": " + r.Message);
        });
      }
    }

    // ---- Scenes -----------------------------------------------------------

    P.Scene serverScene = P.Scene.SceneUnspecified;
    // The latest desired world, the scene it is for, and whether the live
    // scene has been brought in line with it.
    P.Reconcile desired;
    P.Scene desiredScene;
    bool desiredApplied = true;
    // The Reconcile the current flight scene was loaded from.
    P.Reconcile loadedFrom;
    P.Reconcile freshAttempted;
    bool sceneLoading;
    GameScenes sceneAttempted = GameScenes.LOADING;
    // Set while this code calls HighLogic.LoadScene itself.
    public bool LoadingByNova { get; private set; }

    static GameScenes ToKsp(P.Scene scene) {
      switch (scene) {
        case P.Scene.SceneMainMenu: return GameScenes.MAINMENU;
        case P.Scene.SceneSpaceCenter: return GameScenes.SPACECENTER;
        case P.Scene.SceneEditor: return GameScenes.EDITOR;
        case P.Scene.SceneFlight: return GameScenes.FLIGHT;
        case P.Scene.SceneTrackingStation: return GameScenes.TRACKSTATION;
        default: return GameScenes.LOADING;
      }
    }

    public static P.Scene FromKsp(GameScenes scene) {
      switch (scene) {
        case GameScenes.MAINMENU: return P.Scene.SceneMainMenu;
        case GameScenes.SPACECENTER: return P.Scene.SceneSpaceCenter;
        case GameScenes.EDITOR: return P.Scene.SceneEditor;
        case GameScenes.FLIGHT: return P.Scene.SceneFlight;
        case GameScenes.TRACKSTATION: return P.Scene.SceneTrackingStation;
        default: return P.Scene.SceneUnspecified;
      }
    }

    void OnReconcile(P.Reconcile world) {
      // A directive that follows this world is applied after it.
      activeAfterWorld = null;
      stats.Reconciles++;
      receivedEpoch = world.Epoch;
      desired = world;
      desiredScene = serverScene;
      desiredApplied = false;
      sceneAttempted = GameScenes.LOADING;
    }

    void OnSceneReady(GameScenes scene) {
      sceneLoading = false;
      enteringGame = false;
      // Staging is drawn by Nova's UI in flight, where it is installed
      // (NovaUiPresent, EditorActions.cs).
      if (Active && scene == GameScenes.FLIGHT && NovaUiPresent) HideStockStaging();
    }

    // Bring KSP in line with the desired world: change scene if it is for
    // another one, otherwise reconcile the live scene (in flight, from the
    // physics frame only).
    void Converge(bool physicsFrame) {
      if (desired == null || desiredApplied || !Active || sceneLoading) return;
      GameScenes want = ToKsp(desiredScene);
      if (want == GameScenes.LOADING) return;
      if (HighLogic.LoadedScene == GameScenes.LOADING || HighLogic.LoadedScene == GameScenes.LOADINGBUFFER) return;
      // The flight scene anew, around a vessel that was not in it.
      bool fresh = want == GameScenes.FLIGHT && desired.FreshScene && loadedFrom != desired && HighLogic.LoadedScene == want;
      if (fresh) {
        if (physicsFrame) return;
        if (freshAttempted == desired) {
          Log.Error("KSP did not load the flight scene anew; giving up on this desired world");
          desiredApplied = true;
          return;
        }
        freshAttempted = desired;
        ChangeScene(want, desired);
        return;
      }
      if (HighLogic.LoadedScene != want) {
        // A scene is only ever left from Update. Asked for inside a physics
        // frame, the load would let the rest of that frame run, in which
        // stock marks the flight as ready again just before tearing it
        // down, and its camera then starts up on destroyed objects.
        if (physicsFrame) return;
        if (sceneAttempted == want) {
          Log.Error("KSP did not stay in scene " + want + " (it is in " + HighLogic.LoadedScene + "); giving up on this desired world");
          desiredApplied = true;
          return;
        }
        sceneAttempted = want;
        ChangeScene(want, desired);
        return;
      }
      if (want == GameScenes.FLIGHT) {
        if (!FlightGlobals.ready || FlightGlobals.ActiveVessel == null) return;
        if (loadedFrom == desired) {
          Adopt(desired);
        } else {
          // Kinematics are applied between physics steps. A paused game has
          // none: resume it, as stock does on a quickload.
          if (FlightDriver.Pause) FlightDriver.SetPause(false, false);
          if (!physicsFrame) return;
          ReconcileLive(desired);
        }
        // The world names the vessel flown, unless a directive sent after
        // it has named another since.
        serverActive = activeAfterWorld ?? desired.ActiveVessel;
        activeAfterWorld = null;
      } else {
        bool newTimeline = desired.Epoch != epoch;
        if (newTimeline && HighLogic.LoadedSceneHasPlanetarium) Planetarium.SetUniversalTime(desired.Ut);
        ResetTimeline(desired.Epoch);
        serverActive = desired.ActiveVessel;
        activeAfterWorld = null;
        if (want == GameScenes.TRACKSTATION) {
          // The tracking station shows every vessel of the world, each a
          // ghost. Stock's lists follow the vessels as they come and go.
          if (FlightGlobals.fetch == null) return;
          if (loadedFrom == desired) AdoptGhosts(desired);
          else ReconcileGhosts(desired, newTimeline);
        }
      }
      desiredApplied = true;
    }

    // A scene is left after every Update of the frame has run, as stock
    // leaves one (its own scene changes come from coroutines and UI
    // callbacks, which run then). HighLogic.LoadScene says at once that the
    // new scene is the loaded one, while the objects of the old one live
    // until the frame ends; any of them whose Update runs in between looks
    // for the new scene's singletons. Leaving the editor with a craft in it
    // from inside Update made every part throw once (Part.UpdateMouseOver).
    void ChangeScene(GameScenes want, P.Reconcile world) {
      sceneLoading = true;
      StartCoroutine(ChangeSceneAfterUpdates(want, world));
    }

    System.Collections.IEnumerator ChangeSceneAfterUpdates(GameScenes want, P.Reconcile world) {
      yield return null;
      // Superseded while it waited: the newer world asks again.
      if (world != desired) {
        sceneLoading = false;
        yield break;
      }
      ChangeSceneNow(want, world);
    }

    void ChangeSceneNow(GameScenes want, P.Reconcile world) {
      Log.Info("entering " + want + " (epoch " + world.Epoch + ", UT " + world.Ut.ToString("F2") + ", " + world.Vessels.Count + " vessel(s))");
      sceneLoading = true;
      sceneRequestedAt = Time.realtimeSinceStartup;
      live.Clear();
      limbo.Clear();
      ghosts.Clear();
      ghostsFrom = null;
      loadedFrom = null;
      LoadingByNova = true;
      try {
        if (want == GameScenes.MAINMENU) {
          HighLogic.LoadScene(GameScenes.MAINMENU);
          return;
        }
        if (want == GameScenes.FLIGHT && world.Vessels.Count == 0) {
          // Stock cannot hold a flight scene with nothing in it.
          Log.Warn("the server asked for the flight scene with no vessel in it; staying in " + HighLogic.LoadedScene);
          sceneLoading = false;
          desiredApplied = true;
          return;
        }
        // KSP is the time master: the scene starts at KSP's own UT, unless
        // the world is on a timeline KSP has not been on yet.
        double ut = world.Epoch == epoch && HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : world.Ut;
        // Stock does this before every scene it loads vessels into; it is
        // internal to KSP's assembly. Before the Game is built: stock gives
        // a vessel another id as it reads it if the id is in use, and the
        // scene being left may hold these very vessels.
        HarmonyLib.AccessTools.Method(typeof(FlightGlobals), "ClearpersistentIdDictionaries").Invoke(null, null);
        Game game = Materialiser.BuildGame(world, want == GameScenes.FLIGHT, "Nova", ut,
          want == GameScenes.FLIGHT || want == GameScenes.TRACKSTATION);
        game.startScene = want;
        game.editorFacility = EditorFacility.VAB;
        bool newTimeline = world.Epoch != epoch;
        if (want == GameScenes.EDITOR) PrepareEditorStart(game, newTimeline, false);
        HighLogic.CurrentGame = game;
        HighLogic.SaveFolder = SaveFolder;
        if (want == GameScenes.FLIGHT || want == GameScenes.TRACKSTATION) loadedFrom = world;
        game.Start();
        if (want == GameScenes.EDITOR) PrepareEditorStart(game, newTimeline, true);
      } catch (Exception e) {
        sceneLoading = false;
        desiredApplied = true;
        Log.Error("could not enter " + want + ": " + e);
      } finally {
        LoadingByNova = false;
      }
    }

    // Stock wants a save folder name for paths it builds; nothing is ever
    // written there by the game.
    public const string SaveFolder = "Nova";

    // ---- Unity ------------------------------------------------------------

    // The physics frame is split in two with stock's TimingManager: messages
    // are taken at the very start, so that modules see the newest output,
    // and the frame is sent at the very end, after Planetarium and the
    // bodies have moved to this frame's UT. Sent any earlier, a frame would
    // pair this step's positions with the last step's clock and frames.
    object timingManager;
    static readonly PropertyInfo TimingInstance =
      typeof(TimingManager).GetProperty("Instance", BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public);

    void HookPhysicsFrame() {
      object current = TimingInstance?.GetValue(null, null);
      if (current == null || ReferenceEquals(current, timingManager)) return;
      timingManager = current;
      TimingManager.FixedUpdateAdd(TimingManager.TimingStage.ObscenelyEarly, FixedEarly);
      TimingManager.FixedUpdateAdd(TimingManager.TimingStage.BetterLateThanNever, FixedLate);
      Log.Info("hooked the physics frame");
    }

    void Update() {
      // Stock opens KSP.log before any mod loads; if it had not, ask again
      // for a while (it may also never open one: its logToFile is off).
      if (!kspLogOff && kspLogTries++ < 600) kspLogOff = LogForwarder.TurnOffKspLog(KspLogDestination());
      HookPhysicsFrame();
      Drain();
      if (devEvals.Count > 0) RunDevEvals();
      ForwardLog(false);
      ShowFailure();
      ReportInstall();
      RunSeparations();
      Converge(false);
      SyncEditor();
      PollEditorState();
      EnforceWarpLimit();
      Pointer.Watch(this);
      // A paused game has no physics frames; say so once, and answer any
      // snapshot request.
      if (Active && HighLogic.LoadedSceneIsFlight && FlightDriver.Pause && (!pauseReported || pendingSnapshots.Count > 0)) {
        SendFrame(true);
        pauseReported = true;
      }
    }

    // Whether Planetarium advances UT between the two halves of the frame.
    bool planetariumStepsAfterEarly = true;
    double earlyUt = double.NaN;

    // Start of the physics frame, before any stock FixedUpdate. A reconcile
    // of the live scene happens here and nowhere else: every force stock
    // computes in this frame (aerodynamics, gravity) is then computed from
    // the placed state. Placed at the end of the frame instead, a vessel
    // would take one step under forces that were worked out for where it
    // was before, which is enough to set a reloaded rocket tumbling.
    void FixedEarly() {
      long start = Stopwatch.GetTimestamp();
      Drain();
      // What the part modules apply in this step is the newest output now.
      appliedSeq = lastOutputSeq;
      earlyUt = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : double.NaN;
      if (HighLogic.LoadedSceneIsFlight) {
        // In the order the server sent them: directives up to the one the
        // waiting desired world includes, that world, then the rest.
        RunSeparations();
        Converge(true);
        RunSeparations();
        FollowActive();
        MirrorControl();
      }
      earlyCost = Stopwatch.GetTimestamp() - start;
    }

    long earlyCost;

    // End of the physics frame, after Planetarium and the bodies have moved
    // to this frame's UT.
    void FixedLate() {
      long start = Stopwatch.GetTimestamp() - earlyCost;
      earlyCost = 0;
      if (!double.IsNaN(earlyUt) && HighLogic.LoadedSceneHasPlanetarium && !Planetarium.fetch.pause) {
        bool after = Planetarium.GetUniversalTime() != earlyUt;
        if (after != planetariumStepsAfterEarly) {
          planetariumStepsAfterEarly = after;
          Log.Info("Planetarium steps " + (after ? "after" : "before") + " the start of the physics frame");
        }
      }
      if (Active) {
        pauseReported = false;
        if (HighLogic.LoadedSceneIsFlight) {
          TrackFlight();
          Observe();
        }
        SendFrame(false);
      }
      stats.AddFrameCost(Stopwatch.GetTimestamp() - start);
    }
  }

  static class BuildInfo {
    // Empty: an unstamped development build, which the server accepts.
    public const string Id = "";
  }
}
