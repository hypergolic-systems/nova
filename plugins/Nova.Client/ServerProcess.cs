using System;
using System.Diagnostics;
using System.IO;
using System.Text.RegularExpressions;
using System.Threading;

namespace Nova.Client {

  // What nova-server says about itself: one line of JSON on its standard
  // output (specs/architecture.md §4).
  sealed class Announcement {
    public string Control;
    public string Topics;
    public string Token;
    public string LogPath;
    public string Build;
    public int Pid;

    static string Text(string line, string key) {
      var m = Regex.Match(line, "\"" + key + "\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"");
      if (!m.Success) throw new FormatException("nova-server's announcement has no \"" + key + "\": " + line);
      return Regex.Unescape(m.Groups[1].Value);
    }

    public static Announcement Parse(string line) {
      if (line == null || !line.Contains("\"nova_server\""))
        throw new FormatException("nova-server did not announce itself; it wrote: " + (line ?? "(nothing)"));
      var pid = Regex.Match(line, "\"pid\"\\s*:\\s*(\\d+)");
      return new Announcement {
        Control = Text(line, "control"),
        Topics = Text(line, "topics"),
        Token = Text(line, "token"),
        LogPath = Text(line, "log"),
        Build = Text(line, "build"),
        Pid = pid.Success ? int.Parse(pid.Groups[1].Value) : 0,
      };
    }
  }

  // nova-server as a child process (decision D14). The pipe on its standard
  // input is held open for as long as the game runs: end of file on it is
  // how the server learns that KSP has gone, however KSP went.
  sealed class ServerProcess {
    public const string BinaryEnv = "NOVA_SERVER_BIN";
    public const string DataDirEnv = "NOVA_DATA_DIR";
    // The directory of Nova's definition files the server reads (parts,
    // resources). Default: GameData/Nova/Data of this KSP. Anything else is
    // for development and tests.
    public const string DefinitionsEnv = "NOVA_DEFINITIONS";

    Process process;
    public Announcement Announcement { get; private set; }

    public static string BinaryPath(string modDirectory) {
      string fromEnv = Environment.GetEnvironmentVariable(BinaryEnv);
      if (!string.IsNullOrEmpty(fromEnv)) return fromEnv;
      string name = Environment.OSVersion.Platform == PlatformID.Win32NT ? "nova-server.exe" : "nova-server";
      return Path.Combine(Path.Combine(modDirectory, "bin"), name);
    }

    // Blocks until the server has announced itself; call it off the main
    // thread. Throws with a message fit to show the player.
    public void Start(string binary, string dataDirectory, string gameData, string definitions, TimeSpan timeout) {
      if (!File.Exists(binary)) throw new FileNotFoundException("nova-server is not installed at " + binary);
      Directory.CreateDirectory(dataDirectory);
      var info = new ProcessStartInfo {
        FileName = binary,
        Arguments = "--data-dir \"" + dataDirectory + "\" --gamedata \"" + gameData + "\" --definitions \"" + definitions + "\"",
        UseShellExecute = false,
        CreateNoWindow = true,
        RedirectStandardInput = true,
        RedirectStandardOutput = true,
      };
      process = Process.Start(info);
      if (process == null) throw new InvalidOperationException("could not start " + binary);

      string line = null;
      Exception failure = null;
      var reader = new Thread(() => {
        try { line = process.StandardOutput.ReadLine(); } catch (Exception e) { failure = e; }
      }) { IsBackground = true, Name = "Nova.ServerAnnouncement" };
      reader.Start();
      if (!reader.Join(timeout)) {
        Stop();
        throw new TimeoutException("nova-server did not announce itself within " + timeout.TotalSeconds + " s");
      }
      if (failure != null) throw failure;
      if (line == null) {
        int code = process.WaitForExit(2000) ? process.ExitCode : -1;
        throw new InvalidOperationException("nova-server exited at start (code " + code + "); see " +
          Path.Combine(dataDirectory, "nova-server.log"));
      }
      Announcement = Announcement.Parse(line);
    }

    public bool Running {
      get {
        try { return process != null && !process.HasExited; } catch (Exception) { return false; }
      }
    }

    public int ExitCode {
      get {
        try { return process != null && process.HasExited ? process.ExitCode : 0; } catch (Exception) { return -1; }
      }
    }

    // Closing standard input is the instruction to exit; killing is for a
    // server that does not listen.
    public void Stop() {
      if (process == null) return;
      try { process.StandardInput.Close(); } catch (Exception) { }
      try {
        if (!process.WaitForExit(3000)) process.Kill();
      } catch (Exception) { }
      try { process.Dispose(); } catch (Exception) { }
      process = null;
    }
  }
}
