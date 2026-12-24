using System;
using System.Collections.Generic;

namespace Nova.Client.Planet {

  // Which planet's globe is made next, and how fine (Globe.cs makes them). No
  // type of KSP's or Unity's here.
  //
  // A globe is made only as fine as it can be seen to be: a disc `d` pixels
  // wide shows a map of pi times as many round the planet, so on most of a
  // screen the coarse one is all there is to see. Two threads make them. One
  // sees to what the player looks at: first something for every planet, then
  // finer for whichever is seen to need it most, then the coarse one for the
  // rest. The other makes ready, more slowly, the full ones that will be
  // needed: of home, and of the planet flown at.
  static class GlobePlan {
    // Pixels round a globe. The first is made in a tenth of a second or so,
    // and is a planet's until its coarse one is made. The middle one is what a
    // planet seen large has while its full one is made.
    public const uint First = 512, Coarse = 1024, Middle = 2048;

    public sealed class Body {
      // As many pixels as its full globe has, and as its finest so far. 0:
      // none yet.
      public uint Full, Have;
      // How wide its disc is, or would be if the player looked that way, in
      // the screen's pixels.
      public double Disc;
      // Its full globe will be needed.
      public bool Soon;
      // What each of the two is making of it, 0 for nothing.
      public uint Making, Readying;
    }

    // How fine a globe has to be to be seen `disc` pixels wide.
    public static uint Need(double disc, uint full) {
      uint w = Coarse;
      while (w < full && w < disc * Math.PI) w *= 2;
      return Math.Min(w, full);
    }
    static bool Short(Body b) => b.Have < b.Full && b.Have < b.Disc * Math.PI;

    // Whether the other thread's will do for one of `w`. The full one takes so
    // much longer than the middle one that it does not do for that.
    static bool Coming(Body b, uint w) => b.Readying == w || b.Readying > w && w > Middle;

    // What the first thread makes next: the body's index, or -1.
    public static int Seen(IReadOnlyList<Body> bodies, out uint width) {
      int best = -1;
      double most = -1;
      width = 0;
      void Consider(int i, uint w, double worth) {
        if (w <= bodies[i].Have || Coming(bodies[i], w) || worth <= most) return;
        best = i; most = worth;
      }
      for (int i = 0; i < bodies.Count; i++) if (bodies[i].Have == 0) Consider(i, First, bodies[i].Disc);
      if (best >= 0) { width = First; return best; }
      for (int i = 0; i < bodies.Count; i++) if (Short(bodies[i])) Consider(i, Step(bodies[i]), bodies[i].Disc / bodies[i].Have);
      if (best >= 0) { width = Step(bodies[best]); return best; }
      for (int i = 0; i < bodies.Count; i++) if (bodies[i].Have < Math.Min(Coarse, bodies[i].Full)) Consider(i, Coarse, bodies[i].Disc);
      if (best >= 0) width = Coarse;
      return best;
    }
    static uint Step(Body b) {
      uint need = Need(b.Disc, b.Full);
      return b.Have < Middle && need > Middle ? Middle : need;
    }

    // What the second makes next: full, once every planet has its coarse one.
    public static int Soon(IReadOnlyList<Body> bodies) {
      int best = -1;
      for (int i = 0; i < bodies.Count; i++) {
        Body b = bodies[i];
        if (b.Have < Math.Min(Coarse, b.Full)) return -1;
        if (b.Soon && b.Have < b.Full && b.Making < b.Full && (best < 0 || b.Disc > bodies[best].Disc)) best = i;
      }
      return best;
    }

    // Whether what a thread is making, `width` of a body, is to be given up:
    // the player has turned to another, which would wait for it.
    public static bool GiveUp(IReadOnlyList<Body> bodies, int at, uint width) {
      if (width <= Coarse || Short(bodies[at])) return false;
      for (int i = 0; i < bodies.Count; i++) if (i != at && Short(bodies[i]) && !Coming(bodies[i], Step(bodies[i]))) return true;
      return false;
    }
  }
}
