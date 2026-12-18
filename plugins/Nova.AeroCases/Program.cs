using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using Nova.Client.Aero;

namespace Nova.AeroCases {

  // `dotnet run --project plugins/Nova.AeroCases -- <cases file>...`: each
  // file is checked by the kind its first line names, and the run stops at
  // the first disagreement (exit 1). Every file the Rust writes is a
  // `# nova <kind> cases v<n>` header, then one record a line.
  static class Program {
    static int Main(string[] args) {
      if (args.Length == 0) {
        Console.Error.WriteLine("usage: Nova.AeroCases <cases file>...");
        return 2;
      }
      foreach (string path in args) {
        string[] lines;
        try {
          lines = File.ReadAllLines(path);
        } catch (Exception e) {
          Console.Error.WriteLine(path + ": " + e.Message);
          return 1;
        }
        string header = lines.Length > 0 ? lines[0] : "";
        string failure;
        if (header.StartsWith("# nova atmosphere cases v1", StringComparison.Ordinal)) {
          failure = AtmosphereCases.Check(lines, out int n);
          if (failure == null) Console.WriteLine("ok " + n + " atmosphere cases, every figure exact");
        } else if (header.StartsWith("# nova evaluator cases v1", StringComparison.Ordinal)) {
          failure = EvaluatorCases.Check(lines, out int n);
          if (failure == null) Console.WriteLine("ok " + n + " evaluator cases");
        } else {
          failure = "not a cases file this checker knows: " + header;
        }
        if (failure != null) {
          Console.Error.WriteLine(path + ": " + failure);
          return 1;
        }
      }
      return 0;
    }
  }

  // Numbers as Rust's `{:?}` writes them: the shortest round trip, `NaN`,
  // `inf`, `-inf`.
  static class Numbers {
    public static double Parse(string s) {
      switch (s) {
        case "NaN": return double.NaN;
        case "inf": return double.PositiveInfinity;
        case "-inf": return double.NegativeInfinity;
      }
      return double.Parse(s, NumberStyles.Float, CultureInfo.InvariantCulture);
    }

    public static string Show(double x) => x.ToString("R", CultureInfo.InvariantCulture);

    // Exactly equal (NaN with NaN too; 0 and -0 are one number). The
    // operations are IEEE + − × ÷ √ in the Rust's order, so the figures are
    // the same to the bit: any difference is drift, and fails.
    public static bool Same(double expected, double got) {
      return expected == got || (double.IsNaN(expected) && double.IsNaN(got));
    }
  }

  // server/nova-server/tests/atmosphere-cases.txt against Air.cs.
  static class AtmosphereCases {
    public static string Check(string[] lines, out int cases) {
      cases = 0;
      Atmosphere atmosphere = null;
      string name = null;
      var keys = new List<CurveKey>();
      int pressureKeys = 0, temperatureKeys = 0;
      for (int l = 0; l < lines.Length; l++) {
        string line = lines[l];
        if (line.Length == 0 || line[0] == '#') continue;
        string[] f = line.Split(' ');
        string where = "line " + (l + 1) + ": ";
        try {
          switch (f[0]) {
            case "atmosphere":
              if (atmosphere != null && keys.Count != pressureKeys + temperatureKeys) return where + "keys missing for " + name;
              name = f[1];
              atmosphere = new Atmosphere {
                DepthM = Numbers.Parse(f[2]),
                MolarMassKgPerMol = Numbers.Parse(f[3]),
                AdiabaticIndex = Numbers.Parse(f[4]),
              };
              pressureKeys = int.Parse(f[5], CultureInfo.InvariantCulture);
              temperatureKeys = int.Parse(f[6], CultureInfo.InvariantCulture);
              keys.Clear();
              Fill(atmosphere, keys, pressureKeys);
              break;
            case "key":
              if (atmosphere == null || keys.Count >= pressureKeys + temperatureKeys) return where + "a key with no table";
              keys.Add(new CurveKey(Numbers.Parse(f[1]), Numbers.Parse(f[2]), Numbers.Parse(f[3]), Numbers.Parse(f[4])));
              Fill(atmosphere, keys, pressureKeys);
              break;
            case "at": {
              if (atmosphere == null || keys.Count != pressureKeys + temperatureKeys) return where + "a case with no complete table";
              double x = Numbers.Parse(f[1]);
              string[] what = { "pressure_pa", "temperature_k", "density_kg_m3", "speed_of_sound_m_s" };
              double[] got = {
                atmosphere.PressureAt(x),
                atmosphere.TemperatureAt(x),
                atmosphere.DensityKgM3(x),
                atmosphere.SpeedOfSoundMS(x),
              };
              Air air = atmosphere.At(x);
              double[] viaAir = { got[0], air.TemperatureK, air.DensityKgM3, air.SpeedOfSoundMS };
              for (int i = 0; i < what.Length; i++) {
                double expected = Numbers.Parse(f[2 + i]);
                if (!Numbers.Same(expected, got[i]) || !Numbers.Same(expected, viaAir[i]))
                  return where + name + " at " + Numbers.Show(x) + " m: " + what[i] + " expected " + Numbers.Show(expected) +
                    ", got " + Numbers.Show(got[i]) + " (Air: " + Numbers.Show(viaAir[i]) + ")";
              }
              if (!Numbers.Same(atmosphere.AdiabaticIndex, air.AdiabaticIndex))
                return where + name + ": the air's adiabatic index is not the table's";
              cases++;
              break;
            }
            default:
              return where + "unknown record " + f[0];
          }
        } catch (Exception e) when (e is FormatException || e is IndexOutOfRangeException || e is OverflowException) {
          return where + "malformed: " + e.Message;
        }
      }
      if (cases == 0) return "no cases";
      return null;
    }

    // The keys read so far: the first `pressureKeys` are the pressure
    // curve's, the rest the temperature curve's.
    static void Fill(Atmosphere a, List<CurveKey> keys, int pressureKeys) {
      int p = Math.Min(keys.Count, pressureKeys);
      a.PressurePa = keys.GetRange(0, p).ToArray();
      a.TemperatureK = keys.GetRange(p, keys.Count - p).ToArray();
    }
  }

  // server/nova-aero/tests/cases.txt against AeroEval.cs: each case is
  // `case <name> <flat part…> | <ρ a T γ> | <v 3> <ω 3> <exhaust> <chute>
  // <alone> <L> <stall_before> <steady> | <F 3> <M 3> <stall_after>`
  // (nova_aero::cases). The forces' resultant and their moment about the
  // part's origin agree to 1e-9 of each component, floored at 1e-9 of the
  // vector's length (a port may split a torque into forces as it likes);
  // the stall after exactly.
  static class EvaluatorCases {
    const double Tolerance = 1e-9;

    public static string Check(string[] lines, out int cases) {
      cases = 0;
      var forces = new List<AppliedForce>();
      for (int l = 1; l < lines.Length; l++) {
        string line = lines[l];
        if (line.Length == 0 || line[0] == '#') continue;
        string where = "line " + (l + 1) + ": ";
        string[] parts = line.Split(new[] { " | " }, StringSplitOptions.None);
        if (parts.Length != 4) return where + "not four fields";
        string[] head = parts[0].Split(' ');
        if (head.Length < 3 || head[0] != "case") return where + "not a case";
        string name = head[1];
        try {
          var flat = new double[head.Length - 2];
          for (int i = 0; i < flat.Length; i++) flat[i] = Numbers.Parse(head[i + 2]);
          PartModel part = PartModel.FromFlat(flat);
          if (part == null) return where + name + ": the part does not read";
          double[] a = Fields(parts[1], 4);
          double[] f = Fields(parts[2], 12);
          double[] e = Fields(parts[3], 7);
          if (a == null || f == null || e == null) return where + name + ": wrong count of numbers";
          var air = new Air { DensityKgM3 = a[0], SpeedOfSoundMS = a[1], TemperatureK = a[2], AdiabaticIndex = a[3] };
          var flow = new PartFlow {
            Velocity = new Vec3d(f[0], f[1], f[2]),
            AngularVelocity = new Vec3d(f[3], f[4], f[5]),
            Exhaust = f[6],
            Chute = f[7],
            Alone = f[8] == 1.0,
          };
          var state = new WingState { Stall = f[10] };
          AeroEval.EvaluatePart(part, air, flow, f[9], state, f[11] == 1.0, forces);

          Vec3d force = default, moment = default;
          foreach (AppliedForce x in forces) {
            force = Vec3d.Add(force, x.Force);
            moment = Vec3d.Add(moment, Vec3d.Cross(x.Point, x.Force));
          }
          var wantForce = new Vec3d(e[0], e[1], e[2]);
          var wantMoment = new Vec3d(e[3], e[4], e[5]);
          string bad = Compare("force", wantForce, force) ?? Compare("moment", wantMoment, moment);
          if (bad == null && !Numbers.Same(e[6], state.Stall))
            bad = "stall after expected " + Numbers.Show(e[6]) + ", got " + Numbers.Show(state.Stall);
          if (bad != null) return where + name + ": " + bad;
          cases++;
        } catch (Exception x) when (x is FormatException || x is OverflowException) {
          return where + name + ": malformed: " + x.Message;
        }
      }
      if (cases == 0) return "no cases";
      return null;
    }

    static double[] Fields(string s, int count) {
      string[] f = s.Split(' ');
      if (f.Length != count) return null;
      var x = new double[count];
      for (int i = 0; i < count; i++) x[i] = Numbers.Parse(f[i]);
      return x;
    }

    static string Compare(string what, Vec3d expected, Vec3d got) {
      double length = Math.Sqrt(Vec3d.Dot(expected, expected));
      double[] e = { expected.X, expected.Y, expected.Z };
      double[] g = { got.X, got.Y, got.Z };
      for (int i = 0; i < 3; i++) {
        double allowed = Math.Max(Math.Abs(e[i]), length) * Tolerance;
        if (!(Math.Abs(e[i] - g[i]) <= allowed))
          return what + " expected " + Show(expected) + ", got " + Show(got);
      }
      return null;
    }

    static string Show(Vec3d v) => "(" + Numbers.Show(v.X) + ", " + Numbers.Show(v.Y) + ", " + Numbers.Show(v.Z) + ")";
  }
}
