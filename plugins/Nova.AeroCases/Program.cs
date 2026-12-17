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
          if (failure == null) Console.WriteLine("ok " + n + " atmosphere cases");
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

    // Equal (NaN with NaN too), or within `relative` of the larger. The
    // operations are IEEE + − × ÷ √ in the Rust's order, so they should be
    // bit-equal; the margin is for a compiler's contraction.
    public static bool Agree(double expected, double got, double relative) {
      if (expected == got) return true;
      if (double.IsNaN(expected) && double.IsNaN(got)) return true;
      double scale = Math.Max(Math.Abs(expected), Math.Abs(got));
      return Math.Abs(expected - got) <= relative * scale;
    }
  }

  // server/nova-server/tests/atmosphere-cases.txt against Air.cs.
  static class AtmosphereCases {
    const double Relative = 1e-12;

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
                if (!Numbers.Agree(expected, got[i], Relative) || !Numbers.Agree(expected, viaAir[i], Relative))
                  return where + name + " at " + Numbers.Show(x) + " m: " + what[i] + " expected " + Numbers.Show(expected) +
                    ", got " + Numbers.Show(got[i]) + " (Air: " + Numbers.Show(viaAir[i]) + ")";
              }
              if (air.AdiabaticIndex != atmosphere.AdiabaticIndex && !(double.IsNaN(air.AdiabaticIndex) && double.IsNaN(atmosphere.AdiabaticIndex)))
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
}
