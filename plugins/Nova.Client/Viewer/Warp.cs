using System;

namespace Nova.Client.Viewer {

  // Who moved stock's warp rate (Patches.cs 39, TimeWarp.setRate).
  public enum WarpSource {
    // The player: stock's warp keys, or a button of its warp UI.
    Player,
    // The viewer showing the server's rate (NovaClient.FollowWarp).
    Follow,
    // Anything else of stock's: its re-assertion every physics frame, its
    // drops for air, acceleration or a coming impact, warp-to, a pause.
    Stock,
  }

  // The rule between stock's warp and the server's clock (specs/
  // architecture.md §6, D30): warp is the server's, which keeps its own
  // limits; stock's warp is only its display and the player's way to ask.
  // Plain C#, checked by `just viewer-cases`.
  //
  // - Only the player's own change becomes a request (SetWarp), and the
  //   same rate is asked for once until the server's rate changes.
  // - Stock's rate changes only to show the server's (Follow). Every other
  //   change of stock's is refused: its own limits read KSP's air and
  //   state, which decide nothing.
  // - The display is set to the server's rate until stock has accepted it,
  //   at most once a second while stock refuses.
  public sealed class WarpRule {
    public const double RetryInterval = 1.0;

    double asked = double.NaN;
    double serverRate = double.NaN;
    double shownRate = double.NaN;
    double retryAt = double.NegativeInfinity;

    // Stock's setRate called from `source` for `rate`: the rate to ask the
    // server for, or null.
    public double? Request(WarpSource source, double rate) {
      if (source != WarpSource.Player || !(rate > 0) || double.IsInfinity(rate) || rate == asked) return null;
      asked = rate;
      return rate;
    }

    // Whether stock's own setRate may go ahead.
    public static bool StockMayChange(WarpSource source) => source == WarpSource.Follow;

    // The rate the newest snapshot carries: a change lets a rate be asked
    // for again (the player may ask anew for what a limit took away).
    public void ServerRate(double rate) {
      if (rate == serverRate) return;
      serverRate = rate;
      asked = double.NaN;
    }

    // Whether stock's display should be set to the server's rate now
    // (`stockShows`: it shows it already).
    public bool ShouldShow(bool stockShows, double now) {
      if (stockShows) {
        shownRate = serverRate;
        return false;
      }
      return now >= retryAt;
    }

    // The display was set (`accepted`: stock took it) at `now`.
    public void Shown(bool accepted, double now) {
      if (accepted) shownRate = serverRate;
      else retryAt = now + RetryInterval;
    }

    public double ShownRate => shownRate;

    // Stock's mode and rate index that show `rate`: physics warp up to 4x,
    // rails warp above, the highest of stock's rates at or below it.
    public static void Display(double rate, float[] physicsRates, float[] railsRates, out bool physics, out int index) {
      physics = rate > 1 && rate <= 4.0 + 1e-9;
      float[] rates = physics ? physicsRates : railsRates;
      index = 0;
      if (rates == null) return;
      for (int i = 0; i < rates.Length; i++) if (rates[i] <= rate + 1e-6) index = i;
    }
  }
}
