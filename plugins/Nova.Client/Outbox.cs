using System;
using System.Collections.Generic;
using System.IO;
using System.Threading;
using Nova.Protocol.Control;
using ProtoBuf;

namespace Nova.Client {

  // What waits to be sent on the control channel, and what goes next: the
  // rule of proto/nova_control.proto, "What may overtake what". A command
  // the player gives goes ahead of whatever is being uploaded, and a large
  // message goes in pieces so that it can. Plain C#, no Unity: checked by
  // plugins/Nova.ViewerCases.
  //
  // Any thread adds; one thread (Connection's writer) takes.
  sealed class Outbox {
    // The most of a message that goes in one frame, bytes. A longer one goes
    // as Pieces of this.
    public const int PieceBytes = 4 * 1024;

    const int Lanes = 4;

    sealed class Waiting {
      public ClientToServer Message;
      public int Lane;
      public ulong Order;
      // Once its first piece has gone: the whole, encoded, and how much of
      // it has gone in how many pieces.
      public byte[] Whole;
      public int Sent;
      public uint Pieces;
    }

    readonly Queue<Waiting>[] lanes = new Queue<Waiting>[Lanes];
    readonly object sync = new object();
    ulong order;
    bool closed;

    public Outbox() {
      for (int i = 0; i < Lanes; i++) lanes[i] = new Queue<Waiting>();
    }

    // A message handed over must not be changed afterwards.
    public void Add(ClientToServer message) {
      lock (sync) {
        if (closed) return;
        int lane = LaneOf(message);
        lanes[lane].Enqueue(new Waiting { Message = message, Lane = lane, Order = order++ });
        Monitor.Pulse(sync);
      }
    }

    // Nothing more is taken in; what waits still goes, up to a Goodbye.
    public void Close() {
      lock (sync) {
        closed = true;
        Monitor.Pulse(sync);
      }
    }

    // Put what goes next into `to` as whole frames, `most` bytes of them or
    // a little over, waiting until there is something. False when closed
    // and nothing is left.
    public bool Take(Stream to, int most) {
      long from = to.Length;
      while (to.Length - from < most) {
        Waiting next;
        lock (sync) {
          while ((next = Next()) == null) {
            if (to.Length > from) return true;
            if (closed) return false;
            Monitor.Wait(sync);
          }
        }
        // Encoded outside the lock: the game's thread adds under it. Only
        // this thread takes messages out, so `next` is still its lane's first.
        bool done = Write(next, to);
        if (!done) continue;
        lock (sync) {
          lanes[next.Lane].Dequeue();
          // The server ends with the client's Goodbye.
          if (next.Message.KindCase == ClientToServer.KindOneofCase.Goodbye)
            foreach (Queue<Waiting> lane in lanes) lane.Clear();
        }
      }
      return true;
    }

    // One frame of a message; whether that was the last of it.
    static bool Write(Waiting w, Stream to) {
      if (w.Whole == null) {
        var encoded = new MemoryStream();
        Serializer.Serialize(encoded, w.Message);
        w.Whole = encoded.ToArray();
        if (w.Whole.Length <= PieceBytes) {
          to.Write(BitConverter.GetBytes(w.Whole.Length), 0, 4);
          to.Write(w.Whole, 0, w.Whole.Length);
          return true;
        }
      }
      var data = new byte[Math.Min(PieceBytes, w.Whole.Length - w.Sent)];
      Buffer.BlockCopy(w.Whole, w.Sent, data, 0, data.Length);
      var piece = new Piece { Lane = (uint)w.Lane, Index = w.Pieces++, Size = (uint)w.Whole.Length, Data = data };
      Serializer.SerializeWithLengthPrefix(to, new ClientToServer { Piece = piece }, PrefixStyle.Fixed32);
      w.Sent += data.Length;
      return w.Sent == w.Whole.Length;
    }

    // The message to send from next; null when none waits.
    Waiting Next() {
      foreach (Queue<Waiting> lane in lanes)
        if (lane.Count > 0) return NothingBefore(lane.Peek());
      return null;
    }

    // `w`, or if a message made before it must go first, the first of that
    // one's lane (and so on: each is older than the last, so this ends).
    Waiting NothingBefore(Waiting w) {
      foreach (Queue<Waiting> lane in lanes) {
        foreach (Waiting earlier in lane) {
          if (earlier.Order >= w.Order) break;
          if (earlier.Lane != w.Lane && MustPrecede(earlier.Message, w.Message)) return NothingBefore(lane.Peek());
        }
      }
      return w;
    }

    static int LaneOf(ClientToServer m) {
      switch (m.KindCase) {
        case ClientToServer.KindOneofCase.KspLog:
        case ClientToServer.KindOneofCase.DevEvalResult:
        case ClientToServer.KindOneofCase.DevScreenshotResult:
          return 2;
      }
      switch (OpOf(m)) {
        case Command.OpOneofCase.TerrainQuads:
          return 1;
        case Command.OpOneofCase.ReportPartGeometry:
        case Command.OpOneofCase.Scenery:
          return 3;
        default:
          return 0;
      }
    }

    // Whether `later` waits for `earlier`, of another lane, to have gone.
    static bool MustPrecede(ClientToServer earlier, ClientToServer later) {
      if (later.KindCase == ClientToServer.KindOneofCase.Goodbye) return earlier.KindCase == ClientToServer.KindOneofCase.KspLog;
      if (OpOf(earlier) != Command.OpOneofCase.ReportPartGeometry) return false;
      switch (OpOf(later)) {
        case Command.OpOneofCase.NewGame:
        case Command.OpOneofCase.LoadGame:
        case Command.OpOneofCase.RequestScene:
        case Command.OpOneofCase.Launch:
        case Command.OpOneofCase.StructureChanged:
        case Command.OpOneofCase.OpenCraft:
        case Command.OpOneofCase.DevPlace:
          return true;
        default:
          return false;
      }
    }

    static Command.OpOneofCase OpOf(ClientToServer m) => m.Command != null ? m.Command.OpCase : Command.OpOneofCase.None;
  }
}
