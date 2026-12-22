using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net.Sockets;
using System.Threading;
using Nova.Protocol.Control;
using ProtoBuf;

namespace Nova.Client {

  // The control channel: TCP (on loopback, unless attached to a server
  // elsewhere), each message a 4-byte little-endian length and that many
  // bytes of protobuf.
  //
  // The main thread never touches the socket. Send puts a message in the
  // outbox (Outbox.cs: which goes first, and large ones in pieces), from
  // which a writer thread encodes and writes; a reader thread decodes what
  // arrives onto a queue that the main thread drains. A message handed to
  // Send must not be changed afterwards.
  sealed class Connection {
    readonly TcpClient tcp;
    readonly Stream stream;
    readonly ConcurrentQueue<ServerToClient> inbox = new ConcurrentQueue<ServerToClient>();
    // Unbounded: log batches (LogForwarder) add to it while a remote link stalls.
    readonly Outbox outbox = new Outbox();
    readonly Thread reader;
    readonly Thread writer;
    volatile bool closing;
    volatile string failure;

    // Null while the connection is up; otherwise why it is not.
    public string Failure => failure;
    public long BytesSent;
    public long BytesReceived;

    // The socket's send buffer, bytes: what is in it nothing can overtake,
    // so on a slow link it is what a command waits for (0.1 s at 0.3 MB/s).
    // It holds what is on its way too, so it bounds an upload to this much a
    // round trip: 0.4 MB/s at 80 ms, which uploads can afford and commands
    // cannot.
    const int SendBufferBytes = 32 * 1024;
    // The most encoded and handed to the socket at once, bytes.
    const int WriteBytes = 4 * 1024;

    static readonly TimeSpan ConnectTimeout = TimeSpan.FromSeconds(10);

    public Connection(string address) {
      int colon = address.LastIndexOf(':');
      if (colon < 0) throw new FormatException("control address '" + address + "' is not host:port");
      tcp = new TcpClient();
      tcp.NoDelay = true;
      tcp.SendBufferSize = SendBufferBytes;
      // A server on another machine may be unreachable rather than
      // refusing: give up after a while instead of holding the game.
      IAsyncResult connecting = tcp.BeginConnect(address.Substring(0, colon), int.Parse(address.Substring(colon + 1)), null, null);
      if (!connecting.AsyncWaitHandle.WaitOne(ConnectTimeout)) {
        tcp.Close();
        throw new TimeoutException("no answer from " + address + " within " + ConnectTimeout.TotalSeconds + " s");
      }
      tcp.EndConnect(connecting);
      stream = tcp.GetStream();
      reader = new Thread(ReadLoop) { IsBackground = true, Name = "Nova.ControlRead" };
      writer = new Thread(WriteLoop) { IsBackground = true, Name = "Nova.ControlWrite" };
      reader.Start();
      writer.Start();
    }

    // The server's address on the control connection: its real-time
    // channel is on the same host (Welcome.realtime_port).
    public System.Net.IPAddress RemoteAddress => ((System.Net.IPEndPoint)tcp.Client.RemoteEndPoint).Address;

    public void Send(ClientToServer message) {
      if (failure != null || closing) return;
      outbox.Add(message);
    }

    public bool TryReceive(out ServerToClient message) => inbox.TryDequeue(out message);

    void Fail(string why) {
      if (closing) return;
      if (failure == null) failure = why;
    }

    void ReadLoop() {
      try {
        var counted = new CountingStream(stream, n => Interlocked.Add(ref BytesReceived, n));
        while (!closing) {
          var message = Serializer.DeserializeWithLengthPrefix<ServerToClient>(counted, PrefixStyle.Fixed32);
          if (message == null) {
            Fail("nova-server closed the control connection");
            return;
          }
          inbox.Enqueue(message);
        }
      } catch (Exception e) {
        Fail("reading from nova-server failed: " + e.Message);
      }
    }

    void WriteLoop() {
      try {
        var buffer = new MemoryStream(4096);
        while (true) {
          // What goes next is chosen once the socket has room for it, not
          // before: a message chosen and waiting is one more ahead of a
          // command.
          while (!closing && !tcp.Client.Poll(1000000, SelectMode.SelectWrite)) { }
          if (!outbox.Take(buffer, WriteBytes)) break;
          stream.Write(buffer.GetBuffer(), 0, (int)buffer.Length);
          Interlocked.Add(ref BytesSent, buffer.Length);
          buffer.SetLength(0);
        }
      } catch (Exception e) {
        Fail("writing to nova-server failed: " + e.Message);
      }
    }

    // Sends what is queued, up to a Goodbye (which goes ahead of uploads), for
    // at most a second, and closes.
    public void Close() {
      if (closing) return;
      outbox.Close();
      writer.Join(1000);
      closing = true;
      try { tcp.Close(); } catch (Exception) { }
    }

    sealed class CountingStream : Stream {
      readonly Stream inner;
      readonly Action<int> count;
      public CountingStream(Stream inner, Action<int> count) { this.inner = inner; this.count = count; }
      public override int Read(byte[] buffer, int offset, int size) {
        int n = inner.Read(buffer, offset, size);
        if (n > 0) count(n);
        return n;
      }
      public override bool CanRead => true;
      public override bool CanSeek => false;
      public override bool CanWrite => false;
      public override long Length => throw new NotSupportedException();
      public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
      public override void Flush() { }
      public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
      public override void SetLength(long value) => throw new NotSupportedException();
      public override void Write(byte[] buffer, int offset, int size) => throw new NotSupportedException();
    }
  }
}
