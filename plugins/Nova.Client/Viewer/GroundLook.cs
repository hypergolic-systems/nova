using System;

namespace Nova.Client.Viewer {

  // The ground as the flight camera meets it (GroundLook), about the body's
  // centre and turning with it, m.
  public interface ICameraGround {
    // The drawn ground's distance from the centre at a place; 0 where the
    // place is well above it, or there is none.
    double Surface(Vec3 at);
    // Whether a place is in a cave's air.
    bool InCave(Vec3 at);
    // How far of the way from a place in a cave to another is open, 0 to 1.
    double OpenWay(Vec3 from, Vec3 to);
  }

  // Where the flight camera looks while its craft may be drawn in the ground
  // (GroundCamera.cs has the why, and the Unity side). Places are about the
  // body's centre and turn with it.
  //
  //   Following: where stock looks, which goes to the craft's centre over
  //     seconds, brought out of the ground where it is in it. So a craft that
  //     slides or bounces, now a little in the ground and now over it, stays
  //     in the picture.
  //   Held: the craft is deeper in than Deep. It crashed, and is drawn on
  //     along its way until word of it comes: the last place looked at
  //     stands. When the craft is gone it still does.
  //   Easing: the craft is out again, and has not come there through the
  //     ground: the way from the held place to it goes by halves.
  //
  // Plain .NET, one thread.
  public sealed class GroundLook {
    // As deep as a craft that lives is drawn at a touch, m, and more.
    public const double Deep = 2.0;
    // The viewer's corrections' (Prediction.cs), s.
    public const double HalfLife = 0.06;
    // Farther than this it is no correction but another place (a quickload):
    // cut to, m.
    public const double Far = 200.0;
    // How finely the way from the server's place is looked at, m, and with
    // how many looks at most: a longer way's are farther apart.
    const double Step = 2.0;
    const int Looks = 16;

    public struct Frame {
      public int Number;       // of frames, those of a pause not counted
      public double Seconds;   // since the frame before
      public uint Target;      // what the camera hangs on; 0 when that is gone
      public Vec3 Centre;      // the craft's centre of mass as drawn
      public Vec3 Stock;       // where stock would look
      // Where the craft's centre is by the server's newest word. Of one the
      // server no longer has there is none.
      public bool Known;
      public Vec3 Server;
    }

    enum State { Following, Held, Easing }
    State state;
    bool begun;
    int number;
    uint target;
    Vec3 away; // easing: from where it goes to, to where it looks

    public Vec3 Look { get; private set; }
    public bool Held => state == State.Held;
    // Whether it looks where stock does, and nothing is to be moved.
    public bool Stocks { get; private set; }

    public void Forget() => begun = false;

    public void Next(ICameraGround ground, Frame f) {
      bool gone = f.Target == 0;
      // After a gap (the map, a kerbal's view) or on another craft nothing
      // seen before counts. What is left of a craft that is gone is where it
      // was looked at.
      bool goesOn = begun && f.Number - number <= 1 && (gone || f.Target == target);
      if (!goesOn) state = State.Following;
      begun = true;
      number = f.Number;
      target = f.Target;

      if (gone) {
        // Stock leaves the camera's place where it is.
        if (goesOn && !Stocks) return;
        Look = Out(ground, f.Stock, f.Stock);
        Stocks = (Look - f.Stock).Length == 0.0;
        return;
      }
      Stocks = false;
      if (IsDeep(ground, f.Centre)) {
        if (!goesOn) Look = Out(ground, f.Centre, f.Centre);
        state = State.Held;
        return;
      }
      Vec3 to = Out(ground, f.Stock, f.Centre);
      if (state == State.Held) {
        if (!f.Known || Through(ground, f.Server, f.Centre)) return;
        away = Look - to;
        state = away.Length < Far ? State.Easing : State.Following;
      }
      if (state == State.Easing) {
        away = away * Math.Pow(2.0, -f.Seconds / HalfLife);
        if (away.Length > 0.01) { Look = Out(ground, to + away, f.Centre); return; }
        state = State.Following;
      }
      Look = to;
      Stocks = (to - f.Stock).Length == 0.0;
    }

    static Vec3 Over(Vec3 at) => at * (1.0 + Deep / at.Length);

    static bool IsDeep(ICameraGround ground, Vec3 at) => at.Length + Deep < ground.Surface(at) && !ground.InCave(at) && !ground.InCave(Over(at));

    // A place brought out of the ground: up to it, or in a cave to its floor,
    // or through its air from the craft's centre.
    static Vec3 Out(ICameraGround ground, Vec3 at, Vec3 centre) {
      double surface = ground.Surface(at);
      if (at.Length >= surface || ground.InCave(at)) return at;
      Vec3 over = Over(at);
      if (over.Length < surface) {
        if (ground.InCave(over)) {
          // The floor, to a centimetre.
          for (int i = 0; i < 8; i++) {
            Vec3 half = (over + at) * 0.5;
            if (ground.InCave(half)) over = half; else at = half;
          }
          return over;
        }
        if (ground.InCave(centre)) return centre + (at - centre) * ground.OpenWay(centre, at);
      }
      return at * (surface / at.Length);
    }

    // Whether there is ground, as deep, between two places.
    static bool Through(ICameraGround ground, Vec3 from, Vec3 to) {
      int n = (int)Math.Min(Math.Ceiling((to - from).Length / Step), Looks);
      for (int i = 1; i < n; i++) if (IsDeep(ground, from + (to - from) * ((double)i / n))) return true;
      return false;
    }
  }
}
