using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using Nova.Protocol.Realtime;

namespace Nova.Client.Viewer {

  // The client's clock: seconds on the monotonic Stopwatch, any origin. The
  // receive thread stamps arrivals on it and the frame loop reads it, so
  // both are on one clock.
  public static class Clock {
    static readonly double perTick = 1.0 / Stopwatch.Frequency;
    public static double Now() => Stopwatch.GetTimestamp() * perTick;
  }

  // What the receive thread can say of when a datagram arrived. The whole
  // process stands now and then (a scene load, a garbage collection: up to
  // most of a second), and what came meanwhile waits in the socket: found
  // together afterwards, it looks late and was not. The thread looks at the
  // socket at least every `Look`; when it has not run for `Stood`, what it
  // finds before the socket is next empty may have come at any time since it
  // last ran.
  public sealed class ReceiveWatch {
    public const double Look = 0.01, Stood = 0.02;
    // When it last ran; and since when it stood, until the socket is empty.
    double ran, stands = double.NaN;
    public ReceiveWatch(double now) { ran = now; }
    // The thread runs at `now`.
    public void Runs(double now) {
      if (now - ran > Stood && double.IsNaN(stands)) stands = ran;
      ran = Math.Max(ran, now);
    }
    // It found the socket empty: what comes next has not been waiting. Said
    // before the Runs that follows the look.
    public void Empty() => stands = double.NaN;
    // The earliest a datagram read at `at` can have arrived.
    public double Since(double at) => double.IsNaN(stands) ? at : stands;
  }

  // The client's end of the real-time channel (proto/nova_realtime.proto;
  // design 2026-12-17 server physics §5.4): a UDP socket on the server's
  // real-time port, a thread that receives snapshots and stamps each as it
  // arrives (stamped at the next frame instead, every arrival looks up to a
  // frame late: viewer notes §3), and the player's input, tagged by tick
  // and sent with the three samples before it. Plain .NET (no UnityEngine,
  // no KSP), checked by `just viewer-cases`.
  //
  // Nothing a datagram carries can throw out of here: one that does not
  // parse is counted and dropped on the receive thread; one from another
  // address never reaches it (the socket is connected to the server's).
  // Snapshots of another timeline are the Playout's to drop. The session
  // key is the server's check of the client: every packet carries it.
  public sealed class Realtime : IDisposable {
    // Older samples repeated in each packet (a lost packet costs nothing).
    public const int Repeat = 3;
    // The largest datagram the server sends is well under this; a larger
    // one is truncated by the socket, fails to parse and is dropped.
    const int Buffer = 65536;

    readonly Socket socket;
    readonly Thread receiver;
    readonly Func<double> now;
    readonly ConcurrentQueue<Arrival> inbox = new ConcurrentQueue<Arrival>();
    volatile bool closed;
    long malformed, received;

    // Samples sent, by the tick each is for (for the packets' repeats, and
    // for prediction's replay of what the server has not yet applied).
    public readonly SortedList<ulong, ControlSample> Sent = new SortedList<ulong, ControlSample>();

    public ulong SessionKey { get; private set; }
    uint epoch;

    public long Malformed => Interlocked.Read(ref malformed);
    public long ReceivedCount => Interlocked.Read(ref received);
    public IPEndPoint Local => (IPEndPoint)socket.LocalEndPoint;

    // Open the channel to `server` (the control connection's host, at
    // Welcome.realtime_port) with Welcome.session_key, and tell the server
    // where its snapshots go with a first, empty packet.
    // `clock` is what the receive thread reads the time from; a test makes
    // the thread stand in it.
    public Realtime(IPEndPoint server, ulong sessionKey, uint epoch, Func<double> clock = null) {
      now = clock ?? Clock.Now;
      SessionKey = sessionKey;
      this.epoch = epoch;
      socket = new Socket(server.AddressFamily, SocketType.Dgram, ProtocolType.Udp);
      socket.Connect(server);
      socket.ReceiveTimeout = 200;
      receiver = new Thread(ReceiveLoop) { IsBackground = true, Name = "nova-realtime-rx" };
      receiver.Start();
      SendPacket();
    }

    void ReceiveLoop() {
      var buf = new byte[Buffer];
      var watch = new ReceiveWatch(now());
      while (!closed) {
        int n;
        try {
          bool any = socket.Poll(0, SelectMode.SelectRead);
          if (!any) {
            watch.Empty();
            any = socket.Poll((int)(ReceiveWatch.Look * 1e6), SelectMode.SelectRead);
          }
          watch.Runs(now());
          if (!any) continue;
          n = socket.Receive(buf);
        } catch (SocketException) {
          // The server's port not there yet (an ICMP reply): keep listening.
          if (closed) return;
          continue;
        } catch (ObjectDisposedException) {
          return;
        }
        double at = now();
        watch.Runs(at);
        Snapshot s = Decode(buf, n);
        if (s == null) { Interlocked.Increment(ref malformed); continue; }
        Interlocked.Increment(ref received);
        inbox.Enqueue(new Arrival(s, at, watch.Since(at)));
      }
    }

    // A datagram as a snapshot; null if it does not parse.
    public static Snapshot Decode(byte[] buf, int len) {
      if (buf == null || len <= 0 || len > buf.Length) return null;
      try {
        using (var m = new MemoryStream(buf, 0, len, false)) {
          return ProtoBuf.Serializer.Deserialize<Snapshot>(m);
        }
      } catch (Exception) {
        // protobuf-net throws several kinds on bad wire data
        // (ProtoException, EndOfStreamException, OverflowException, ...).
        return null;
      }
    }

    // The snapshots that arrived since the last call, each with its
    // arrival stamp, appended to `into`. Samples the server has passed are
    // let go (a few kept, as the Rust twin keeps them).
    public void Drain(List<Arrival> into) {
      ulong applied = 0;
      while (inbox.TryDequeue(out Arrival a)) {
        into.Add(a);
        if (a.Snapshot.Epoch != epoch) continue;
        // What the server applied; and, while it applies nothing (no
        // vessel flown), what is 20 s behind it, so the samples stay few.
        ulong passed = Math.Max(a.Snapshot.LastInputTick, a.Snapshot.Tick > 1000 ? a.Snapshot.Tick - 1000 : 0);
        if (passed > applied) applied = passed;
      }
      Forget(applied > 4 ? applied - 4 : 0);
    }

    void Forget(ulong before) {
      while (Sent.Count > 0 && Sent.Keys[0] < before) Sent.RemoveAt(0);
    }

    // The control channel's timeline (Reconcile.epoch): samples of another
    // are forgotten.
    public uint Epoch {
      get => epoch;
      set { if (value != epoch) { epoch = value; Sent.Clear(); } }
    }

    // A new Welcome: a new key, and nothing sent before it stands.
    public void NewSession(ulong sessionKey, uint epoch) {
      SessionKey = sessionKey;
      this.epoch = epoch;
      Sent.Clear();
      SendPacket();
    }

    // The tick a sample read at `wall` is for: ceil((wall + baseline +
    // lead) / dt) + 1 (architecture §5.11; the playout's baseline and
    // lead, the wall paced as the playout paces it). Null before any
    // snapshot.
    public static ulong? Tag(Playout playout, double wall) {
      if (!playout.HasBaseline) return null;
      double x = Math.Ceiling((playout.Paced(wall) + playout.Baseline + playout.Lead) / PlayoutSettings.Dt);
      if (!Num.IsFinite(x) || x < 0) return null;
      return (ulong)x + 1;
    }

    // Send `sample` (its tick set by the caller, from Tag), with the
    // samples sent for the ticks before it.
    public void Send(ControlSample sample) {
      Sent[sample.Tick] = sample;
      SendPacket(sample.Tick);
    }

    // A packet with no sample: the server learns where to send snapshots
    // from it, and its echo measures the lead while nothing is flown.
    public void Ping() => SendPacket();

    // The samples sent are for no tick the server will run: its clock held
    // (Playout.Restarts moved), or the client paused it.
    public void Forget() => Sent.Clear();

    void SendPacket(ulong? newest = null) {
      byte[] bytes = Packet(SessionKey, epoch, Sent, newest, Clock.Now());
      try { socket.Send(bytes); } catch (SocketException) { } catch (ObjectDisposedException) { }
    }

    // A ClientPacket: the sample for `newest` and up to Repeat before it,
    // newest first (none for null).
    public static byte[] Packet(ulong key, uint epoch, SortedList<ulong, ControlSample> sent, ulong? newest, double clientTime) {
      var p = new ClientPacket { SessionKey = key, Epoch = epoch, ClientTime = clientTime };
      if (newest.HasValue) {
        IList<ulong> keys = sent.Keys;
        int i = keys.Count - 1;
        while (i >= 0 && keys[i] > newest.Value) i--;
        for (; i >= 0 && p.Samples.Count < Repeat + 1; i--) p.Samples.Add(sent.Values[i]);
      }
      using (var m = new MemoryStream()) {
        ProtoBuf.Serializer.Serialize(m, p);
        return m.ToArray();
      }
    }

    public void Dispose() {
      closed = true;
      try { socket.Close(); } catch (Exception) { }
    }
  }
}
