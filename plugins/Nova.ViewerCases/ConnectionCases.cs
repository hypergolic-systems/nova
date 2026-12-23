using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using Nova.Client;
using Nova.Protocol.Control;
using ProtoBuf;

namespace Nova.ViewerCases {

  // The control channel's sending side (plugins/Nova.Client/Connection.cs)
  // over a real socket to a stand-in for the server behind a slow link:
  // what the player does reaches it promptly, whatever is being uploaded
  // (proto/nova_control.proto, "What may overtake what").
  static class ConnectionCases {
    static string F(string format, params object[] a) => Program.F(format, a);

    // The upload over a network that issue #253 was reported from.
    const double LinkBytesPerS = 0.3e6;

    // A server's end of the control channel, reading `rate` bytes a second
    // and no more: what the client's system still holds, waiting for the
    // link, waits in the client's send buffer, as on a real one (its own
    // receive buffer is kept small). Notes when each whole message came.
    sealed class SlowServer : IDisposable {
      public readonly string Address;
      readonly TcpListener listener;
      readonly Thread thread;
      readonly Stopwatch clock = Stopwatch.StartNew();
      readonly List<(double At, ClientToServer Message)> got = new List<(double, ClientToServer)>();
      readonly Dictionary<uint, MemoryStream> unfinished = new Dictionary<uint, MemoryStream>();
      volatile bool stopped;
      public volatile string Error;
      public long Bytes;

      public SlowServer(double rate) {
        listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Server.ReceiveBufferSize = 4096;
        listener.Start();
        Address = listener.LocalEndpoint.ToString();
        thread = new Thread(() => Read(rate)) { IsBackground = true };
        thread.Start();
      }

      public double Now => clock.Elapsed.TotalSeconds;

      void Read(double rate) {
        try {
          using (Socket s = listener.AcceptSocket()) {
            var held = new MemoryStream();
            var chunk = new byte[2048];
            double from = Now;
            while (!stopped) {
              int n = s.Receive(chunk);
              if (n == 0) return;
              Interlocked.Add(ref Bytes, n);
              // The link carries these at its rate; an idle link saves up
              // nothing.
              from = Math.Max(from, Now - 0.01) + n / rate;
              while (Now < from) Thread.Sleep(1);
              held.Write(chunk, 0, n);
              Take(held);
            }
          }
        } catch (Exception e) {
          if (!stopped) Error = e.Message;
        }
      }

      void Take(MemoryStream held) {
        byte[] all = held.GetBuffer();
        int at = 0, end = (int)held.Length;
        while (end - at >= 4 && end - at - 4 >= BitConverter.ToInt32(all, at)) {
          int length = BitConverter.ToInt32(all, at);
          var m = Serializer.Deserialize<ClientToServer>(new MemoryStream(all, at + 4, length));
          at += 4 + length;
          if (m.KindCase == ClientToServer.KindOneofCase.Piece) m = Whole(m.Piece);
          if (m != null) lock (got) got.Add((Now, m));
        }
        if (at == 0) return;
        var rest = new byte[end - at];
        Buffer.BlockCopy(all, at, rest, 0, rest.Length);
        held.SetLength(0);
        held.Write(rest, 0, rest.Length);
      }

      ClientToServer Whole(Piece p) {
        if (p.Index == 0) {
          if (unfinished.ContainsKey(p.Lane)) throw new InvalidDataException("a message begun in lane " + p.Lane + " inside another");
          unfinished[p.Lane] = new MemoryStream();
        }
        MemoryStream s = unfinished[p.Lane];
        s.Write(p.Data, 0, p.Data.Length);
        if (s.Length < p.Size) return null;
        unfinished.Remove(p.Lane);
        s.Position = 0;
        return Serializer.Deserialize<ClientToServer>(s);
      }

      public List<(double At, ClientToServer Message)> Got { get { lock (got) return new List<(double, ClientToServer)>(got); } }

      // When the first message `which` holds of came; NaN after `within` s.
      public double Arrived(Func<ClientToServer, bool> which, double within) {
        double until = Now + within;
        while (Now < until && Error == null) {
          foreach (var (at, m) in Got) if (which(m)) return at;
          Thread.Sleep(2);
        }
        return double.NaN;
      }

      public void Dispose() {
        stopped = true;
        listener.Stop();
      }
    }

    static bool Is(ClientToServer m, Command.OpOneofCase op) => m.Command != null && m.Command.OpCase == op;

    // About `bytes` of a site's scenery in one message.
    static ClientToServer Upload(int bytes) {
      var scenery = new Scenery { Site = "LaunchPad", Facilities = new string('x', bytes) };
      return new ClientToServer { Command = new Command { Scenery = scenery } };
    }

    // The launch pad's scenery as it was, 7.5 MB, on its way over the link:
    // a key pressed half a second in arrives within 0.2 s.
    public static string KeyDuringUpload() {
      using (var server = new SlowServer(LinkBytesPerS)) {
        var c = new Connection(server.Address);
        try {
          c.Send(Upload(7500000));
          double worst = 0;
          for (int press = 0; press < 5; press++) {
            Thread.Sleep(500);
            double at = server.Now;
            uint id = (uint)(100 + press);
            c.Send(new ClientToServer { Command = new Command { Id = id, SetSas = new SetSas { Vessel = 1, On = true } } });
            double came = server.Arrived(m => m.Command != null && m.Command.Id == id, 60) - at;
            if (double.IsNaN(came)) return "press " + press + " never arrived: " + (server.Error ?? c.Failure);
            worst = Math.Max(worst, came);
            if (worst > 1) break;
          }
          Console.WriteLine(F("     a command during a 7.5 MB upload at {0:0.0} MB/s: {1:0.000} s at worst; {2:0.0} MB of it sent by then", LinkBytesPerS / 1e6, worst, server.Bytes / 1e6));
          return worst <= 0.2 ? null : F("a command took {0:0.00} s behind an upload", worst);
        } finally {
          c.Close();
        }
      }
    }

    static ClientToServer Log(string text) {
      var log = new KspLog();
      log.Lines.Add(new KspLogLine { Text = text });
      return new ClientToServer { KspLog = log };
    }

    // Leaving the game in the middle of an upload: the Goodbye is there
    // within the second Close waits, after the log made before it and with
    // nothing of the upload behind it.
    public static string GoodbyeDuringUpload() {
      using (var server = new SlowServer(LinkBytesPerS)) {
        var c = new Connection(server.Address);
        c.Send(Upload(7500000));
        Thread.Sleep(300);
        c.Send(Log(new string('x', 20000)));
        c.Send(new ClientToServer { Goodbye = new Goodbye() });
        c.Close();
        if (double.IsNaN(server.Arrived(m => m.KindCase == ClientToServer.KindOneofCase.Goodbye, 5))) return "no Goodbye: " + server.Error;
        var got = server.Got;
        if (got.Count != 2 || got[0].Message.KindCase != ClientToServer.KindOneofCase.KspLog) return "the server got " + got.Count + " messages, the first " + got[0].Message.KindCase;
        return null;
      }
    }

    static List<ClientToServer> Drain(Outbox o) {
      var s = new MemoryStream();
      while (o.Take(s, 1 << 16)) { }
      return Decode(s);
    }

    static List<ClientToServer> Decode(MemoryStream s) {
      s.Position = 0;
      var all = new List<ClientToServer>();
      while (s.Position < s.Length) all.Add(Serializer.DeserializeWithLengthPrefix<ClientToServer>(s, PrefixStyle.Fixed32));
      return all;
    }

    // The lanes and what is held back, as proto/nova_control.proto lists
    // them ("What may overtake what").
    static int Lane(ClientToServer m) {
      if (m.KindCase == ClientToServer.KindOneofCase.KspLog) return 2;
      if (Is(m, Command.OpOneofCase.TerrainQuads)) return 1;
      if (Is(m, Command.OpOneofCase.ReportPartGeometry) || Is(m, Command.OpOneofCase.Scenery)) return 3;
      return 0;
    }

    static readonly HashSet<Command.OpOneofCase> NeedGeometry = new HashSet<Command.OpOneofCase> {
      Command.OpOneofCase.NewGame, Command.OpOneofCase.LoadGame, Command.OpOneofCase.RequestScene, Command.OpOneofCase.Launch,
      Command.OpOneofCase.StructureChanged, Command.OpOneofCase.OpenCraft, Command.OpOneofCase.DevPlace,
    };

    // Any mix of messages, added while others are being taken: each comes
    // whole and once, in order within its lane and never ahead of one it
    // must follow.
    public static string Order() {
      Func<Random, Command>[] kinds = {
        r => new Command { SetSas = new SetSas { Vessel = 1, On = r.Next(2) == 0 } },
        r => new Command { Stage = new Stage() },
        r => new Command { SwitchTo = new SwitchTo { Vessel = 2 } },
        r => new Command { Launch = new Launch { Craft = "slice" } },
        r => new Command { NewGame = new NewGame { Title = new string('n', r.Next(3) * 5000) } },
        r => new Command { LoadGame = new LoadGame { Name = "a" } },
        r => new Command { RequestScene = new RequestScene() },
        r => new Command { StructureChanged = new StructureChanged() },
        r => new Command { OpenCraft = new OpenCraft { Name = "c" } },
        r => new Command { DevPlace = new DevPlace { Craft = "slice" } },
        r => new Command { TerrainQuads = new TerrainQuads { RequestId = 5 } },
        r => new Command { ReportPartGeometry = new ReportPartGeometry() },
        r => new Command { Scenery = new Scenery { Site = new string('s', r.Next(3) * 7000) } },
        r => Upload(1 + r.Next(40000)).Command,
      };
      for (int seed = 0; seed < 300; seed++) {
        var r = new Random(seed);
        var o = new Outbox();
        var added = new List<ClientToServer>();
        var bytes = new MemoryStream();
        int n = 1 + r.Next(30);
        while (added.Count < n) {
          for (int k = r.Next(4); k >= 0 && added.Count < n; k--) {
            var m = r.Next(8) == 0
              ? Log(added.Count + 1 + " " + new string('l', 1 + r.Next(9000)))
              : new ClientToServer { Command = kinds[r.Next(kinds.Length)](r) };
            if (m.Command != null) m.Command.Id = (uint)added.Count + 1;
            added.Add(m);
            o.Add(m);
          }
          // Not when empty: Take would wait for more.
          if (r.Next(2) == 0 && Undone(bytes, added.Count)) o.Take(bytes, 1);
        }
        o.Close();
        while (o.Take(bytes, 1 << 14)) { }

        // The order they came whole in.
        var order = new List<int>();
        var whole = new Dictionary<uint, MemoryStream>();
        List<ClientToServer> frames = Decode(bytes);
        for (int f = 0; f < frames.Count; f++) {
          ClientToServer m = frames[f];
          if (m.KindCase == ClientToServer.KindOneofCase.Piece) {
            Piece p = m.Piece;
            if (!whole.TryGetValue(p.Lane, out MemoryStream s)) whole[p.Lane] = s = new MemoryStream();
            if (p.Index != s.Length / Outbox.PieceBytes) return "seed " + seed + ": piece " + p.Index + " of lane " + p.Lane + " out of turn";
            s.Write(p.Data, 0, p.Data.Length);
            if (s.Length < p.Size) continue;
            whole.Remove(p.Lane);
            s.Position = 0;
            m = Serializer.Deserialize<ClientToServer>(s);
            if (Lane(m) != p.Lane) return "seed " + seed + ": sent in lane " + p.Lane + ", which is not its own";
          }
          order.Add(m.Command != null ? (int)m.Command.Id - 1 : int.Parse(m.KspLog.Lines[0].Text.Split(' ')[0]) - 1);
        }
        if (order.Count != n || new HashSet<int>(order).Count != n) return "seed " + seed + ": " + n + " messages went in, " + order.Count + " came out";
        for (int i = 0; i < n; i++) {
          for (int j = i + 1; j < n; j++) {
            // order[j] came after order[i]; was it made before?
            if (order[j] > order[i]) continue;
            ClientToServer first = added[order[j]], overtook = added[order[i]];
            if (Lane(first) == Lane(overtook)) return "seed " + seed + ": a message overtook one of its own lane";
            if (Is(first, Command.OpOneofCase.ReportPartGeometry) && overtook.Command != null && NeedGeometry.Contains(overtook.Command.OpCase))
              return "seed " + seed + ": " + overtook.Command.OpCase + " overtook the parts' geometry";
          }
        }
      }

      // What each lane holds, all waiting at once: the first lane first.
      var box = new Outbox();
      box.Add(Upload(20000));
      box.Add(Log("log"));
      box.Add(new ClientToServer { Command = new Command { TerrainQuads = new TerrainQuads() } });
      box.Add(new ClientToServer { Command = new Command { Stage = new Stage() } });
      box.Close();
      List<ClientToServer> sent = Drain(box);
      if (!Is(sent[0], Command.OpOneofCase.Stage) || !Is(sent[1], Command.OpOneofCase.TerrainQuads) || sent[2].KspLog == null || sent[3].Piece == null)
        return "the lanes did not go in order";
      return null;
    }

    // Whether fewer than `n` messages are whole in what was taken.
    static bool Undone(MemoryStream taken, int n) {
      int whole = 0;
      var got = new Dictionary<uint, int>();
      foreach (ClientToServer m in Decode(new MemoryStream(taken.ToArray()))) {
        if (m.KindCase != ClientToServer.KindOneofCase.Piece) { whole++; continue; }
        got.TryGetValue(m.Piece.Lane, out int have);
        have += m.Piece.Data.Length;
        if (have == m.Piece.Size) { whole++; have = 0; }
        got[m.Piece.Lane] = have;
      }
      return whole < n;
    }

    // SAS, RCS and gear presses, and clicks on the speed display, ask for a
    // state (CTL-7, CTL-11, CTL-25, LEG-1).
    public static string SwitchPresses() {
      const Switches.Which Sas = Switches.Which.Sas, Rcs = Switches.Which.Rcs, Legs = Switches.Which.Legs;
      var s = new Switches();
      uint command = 0;
      // A press as the client makes one: the state asked for.
      bool Press(uint vessel, Switches.Which which, bool served) {
        bool on = !s.Expected(vessel, which, served);
        s.Ask(vessel, which, on, ++command);
        return on;
      }
      // Two quick presses, the server's word still "off" on both: on, off.
      if (!Press(1, Sas, false) || Press(1, Sas, false)) return "two quick presses are not on, then off";
      // The first's answer leaves the second's standing: a third is on.
      s.Answered(1, Sas, 1);
      if (!Press(1, Sas, true)) return "a third press during the second's trip is not on";
      // Other switches and vessels are their own.
      if (Press(1, Rcs, true) || !Press(1, Legs, false) || !Press(2, Sas, false) || !Press(1, Switches.Which.OrbitFrame, false)) return "a switch answered for another";
      // Answered (or refused), what the server says is what counts, also
      // when the UI changed it meanwhile.
      s.Answered(1, Sas, 3);
      if (s.Expected(1, Sas, false) || !s.Expected(1, Sas, true)) return "an answered press still counts";
      if (Press(1, Sas, true)) return "a press with SAS on, by the UI, is not off";
      s.Clear();
      return s.Expected(1, Sas, true) ? null : "a press of another timeline still counts";
    }
  }
}
