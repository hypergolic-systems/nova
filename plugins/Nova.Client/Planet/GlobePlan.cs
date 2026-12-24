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
    // A bake finer than this holds some 700 MB: one at a time.
    const uint Light = 4096;
    // How often one that fails is tried before a coarser one has to do.
    const int Tries = 3;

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
      // The widths that are on disk, added up: each is a power of two.
      public uint Kept;
      // How often one has failed since the last that was worn.
      public int Failed;
    }

    // How fine a globe has to be to be seen `disc` pixels wide.
    public static uint Need(double disc, uint full) {
      uint w = Coarse;
      while (w < full && w < disc * Math.PI) w *= 2;
      return Math.Min(w, full);
    }
    static bool Short(Body b) => b.Have < b.Full && b.Have < b.Disc * Math.PI;

    // Whether the other thread's will do for one of `w`. A full one takes so
    // much longer to make than the middle one that it does not do for that.
    static bool Coming(Body b, uint w) => b.Readying == w || b.Readying > w && (w > Middle || (b.Kept & b.Readying) != 0);
    static bool Heavy(Body b, uint w) => w > Light && (b.Kept & w) == 0;

    // How fine the first thread's next of a body is, which it was to make
    // `step`; 0 for none.
    static uint Next(IReadOnlyList<Body> bodies, Body b, uint step) {
      // Reading takes no time beside making: what is kept is gone to at once,
      // the least that is enough, or else the best there is.
      uint need = Need(b.Disc, b.Full), w = step;
      for (uint k = step; k <= b.Full; k *= 2) {
        if ((b.Kept & k) == 0) continue;
        w = k;
        if (k >= need) break;
      }
      if (Heavy(b, w)) foreach (Body o in bodies) if (Heavy(o, o.Readying)) { w = Light; break; }
      return w <= b.Have || Coming(b, w) ? 0 : w;
    }

    // What the first thread makes next: the body's index, or -1.
    public static int Seen(IReadOnlyList<Body> bodies, out uint width) {
      int best = -1;
      double most = -1;
      uint wide = 0;
      void Consider(int i, uint step, double worth) {
        if (worth <= most) return;
        uint w = Next(bodies, bodies[i], step);
        if (w == 0) return;
        best = i; most = worth; wide = w;
      }
      for (int i = 0; i < bodies.Count; i++) if (bodies[i].Have == 0) Consider(i, First, bodies[i].Disc);
      if (best < 0) for (int i = 0; i < bodies.Count; i++) if (Short(bodies[i])) Consider(i, Step(bodies[i]), bodies[i].Disc / bodies[i].Have);
      if (best < 0) for (int i = 0; i < bodies.Count; i++) if (bodies[i].Have < Math.Min(Coarse, bodies[i].Full)) Consider(i, Coarse, bodies[i].Disc);
      width = wide;
      return best;
    }
    static uint Step(Body b) {
      uint need = Need(b.Disc, b.Full);
      return b.Have < Middle && need > Middle ? Middle : need;
    }

    // What the second makes next: full, once every planet has its coarse one.
    public static int Soon(IReadOnlyList<Body> bodies) {
      int best = -1;
      bool heavy = false;
      foreach (Body b in bodies) heavy |= Heavy(b, b.Making);
      for (int i = 0; i < bodies.Count; i++) {
        Body b = bodies[i];
        if (b.Have < Math.Min(Coarse, b.Full)) return -1;
        if (b.Soon && b.Have < b.Full && b.Making < b.Full && !(heavy && Heavy(b, b.Full)) && (best < 0 || b.Disc > bodies[best].Disc)) best = i;
      }
      return best;
    }

    // Whether what a thread is making, `width` of a body, is to be given up:
    // the player has turned to another, which would wait for it.
    public static bool GiveUp(IReadOnlyList<Body> bodies, int at, uint width) {
      if (width <= Coarse || Short(bodies[at])) return false;
      for (int i = 0; i < bodies.Count; i++) if (i != at && Short(bodies[i]) && Next(bodies, bodies[i], Step(bodies[i])) != 0) return true;
      return false;
    }

    // The planet wears a new one: what failed before it was by the way.
    public static void Wear(Body b) => b.Failed = 0;

    // One of `width` could not be made, or not be given to Unity, and the
    // planet wears one of `worn`. It is tried again, and after some tries a
    // coarser one has to do.
    public static void Fail(Body b, uint width, uint worn) {
      if (b.Have == width) b.Have = worn;
      if (++b.Failed < Tries) return;
      b.Failed = 0;
      b.Full = Math.Min(b.Full, Math.Max(width / 2, worn));
      // Stock's globe stays.
      if (b.Full < Coarse) b.Full = b.Have = Math.Max(worn, 1);
    }
  }
}
