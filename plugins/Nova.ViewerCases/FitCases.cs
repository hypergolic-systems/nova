using System;
using Nova.Client.Planet;

namespace Nova.ViewerCases {

  // How Nova's globes and stock's models are fitted to each other's planets
  // (plugins/Nova.Client/Planet/StockFit.cs).
  static class FitCases {
    static void Check(bool holds, string otherwise) {
      if (!holds) throw new Exception(otherwise);
    }

    // Stock's object is scaled so that its own mesh is as large as the body.
    // Nova's mesh on the same object has to be too.
    public static string Globes() {
      const double perMetre = 1.0 / 6000.0;
      foreach (double body in new[] { 13e3, 44e3, 65e3, 300e3, 600e3, 700e3 })
        foreach (double stockMesh in new[] { 1000.0, 100.0 }) {
          double scale = body * perMetre / stockMesh;
          double drawn = StockFit.GlobeRadius * StockFit.GlobeSize(body, perMetre, scale) * scale / perMetre;
          Check(Math.Abs(drawn / body - 1.0) < 1e-9, "a body of " + body + " m whose stock globe has a radius of " + stockMesh + " is drawn " + drawn + " m in radius");
        }
      return null;
    }

    public static string Models() {
      foreach (double stock in new[] { 0.0, 65.0, 2519.5, 13944.5 })
        foreach (double off in new[] { -5000.0, -428.0, -10.5, -9.5, 0.0, 3.7, 9.5, 10.5, 1145.0 })
          foreach (double over in new[] { -434.5, 0.0, 5.0 }) {
            double nova = stock + off, model = stock + over, moved = model + StockFit.ModelShift(stock, nova);
            if (Math.Abs(off) < StockFit.LeastM) Check(moved == model, "a model was moved " + (moved - model) + " m for ground " + off + " m off");
            else Check(Math.Abs(moved - nova - over) < 1e-6, "a model " + over + " m over stock's ground is " + (moved - nova) + " m over Nova's, " + off + " m off");
          }
      Check(StockFit.ModelShift(double.NaN, 100.0) == 0.0 && StockFit.ModelShift(100.0, double.NaN) == 0.0, "a model is moved by no number");
      return null;
    }
  }
}
