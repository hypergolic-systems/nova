using System;
using System.Collections;
using System.Collections.Generic;
using System.Globalization;
using System.Text;

namespace Nova.TestDriver {

  // Minimal JSON reader/writer so the driver has no dependencies beyond
  // stock KSP. Parsed values are Dictionary<string, object>, List<object>,
  // string, double, bool or null.
  public static class Json {

    public static object Parse(string text) {
      int i = 0;
      var value = ReadValue(text, ref i);
      SkipWs(text, ref i);
      if (i != text.Length) throw new FormatException("trailing characters at " + i);
      return value;
    }

    public static string Write(object value) {
      var sb = new StringBuilder();
      WriteValue(sb, value);
      return sb.ToString();
    }

    static void SkipWs(string s, ref int i) {
      while (i < s.Length && char.IsWhiteSpace(s[i])) i++;
    }

    static object ReadValue(string s, ref int i) {
      SkipWs(s, ref i);
      if (i >= s.Length) throw new FormatException("unexpected end of input");
      char c = s[i];
      if (c == '{') {
        i++;
        var obj = new Dictionary<string, object>();
        SkipWs(s, ref i);
        if (i < s.Length && s[i] == '}') { i++; return obj; }
        while (true) {
          SkipWs(s, ref i);
          string key = ReadString(s, ref i);
          SkipWs(s, ref i);
          Expect(s, ref i, ':');
          obj[key] = ReadValue(s, ref i);
          SkipWs(s, ref i);
          if (i < s.Length && s[i] == ',') { i++; continue; }
          Expect(s, ref i, '}');
          return obj;
        }
      }
      if (c == '[') {
        i++;
        var list = new List<object>();
        SkipWs(s, ref i);
        if (i < s.Length && s[i] == ']') { i++; return list; }
        while (true) {
          list.Add(ReadValue(s, ref i));
          SkipWs(s, ref i);
          if (i < s.Length && s[i] == ',') { i++; continue; }
          Expect(s, ref i, ']');
          return list;
        }
      }
      if (c == '"') return ReadString(s, ref i);
      if (Match(s, ref i, "true")) return true;
      if (Match(s, ref i, "false")) return false;
      if (Match(s, ref i, "null")) return null;
      int start = i;
      while (i < s.Length && "+-0123456789.eE".IndexOf(s[i]) >= 0) i++;
      if (start == i) throw new FormatException("unexpected '" + c + "' at " + i);
      return double.Parse(s.Substring(start, i - start), CultureInfo.InvariantCulture);
    }

    static bool Match(string s, ref int i, string word) {
      if (string.CompareOrdinal(s, i, word, 0, word.Length) != 0) return false;
      i += word.Length;
      return true;
    }

    static void Expect(string s, ref int i, char c) {
      if (i >= s.Length || s[i] != c) throw new FormatException("expected '" + c + "' at " + i);
      i++;
    }

    static string ReadString(string s, ref int i) {
      Expect(s, ref i, '"');
      var sb = new StringBuilder();
      while (true) {
        if (i >= s.Length) throw new FormatException("unterminated string");
        char c = s[i++];
        if (c == '"') return sb.ToString();
        if (c != '\\') { sb.Append(c); continue; }
        if (i >= s.Length) throw new FormatException("unterminated escape");
        char e = s[i++];
        switch (e) {
          case 'n': sb.Append('\n'); break;
          case 't': sb.Append('\t'); break;
          case 'r': sb.Append('\r'); break;
          case 'b': sb.Append('\b'); break;
          case 'f': sb.Append('\f'); break;
          case 'u':
            sb.Append((char)int.Parse(s.Substring(i, 4), NumberStyles.HexNumber, CultureInfo.InvariantCulture));
            i += 4;
            break;
          default: sb.Append(e); break;
        }
      }
    }

    static void WriteValue(StringBuilder sb, object v) {
      switch (v) {
        case null: sb.Append("null"); return;
        case string s: WriteString(sb, s); return;
        case bool b: sb.Append(b ? "true" : "false"); return;
        case double d: WriteNumber(sb, d); return;
        case float f: WriteNumber(sb, f); return;
        case int n: sb.Append(n.ToString(CultureInfo.InvariantCulture)); return;
        case long n: sb.Append(n.ToString(CultureInfo.InvariantCulture)); return;
        case uint n: sb.Append(n.ToString(CultureInfo.InvariantCulture)); return;
        case Enum e: WriteString(sb, e.ToString()); return;
        case IDictionary<string, object> map: {
          sb.Append('{');
          bool first = true;
          foreach (var kv in map) {
            if (!first) sb.Append(',');
            first = false;
            WriteString(sb, kv.Key);
            sb.Append(':');
            WriteValue(sb, kv.Value);
          }
          sb.Append('}');
          return;
        }
        case IEnumerable seq: {
          sb.Append('[');
          bool first = true;
          foreach (var item in seq) {
            if (!first) sb.Append(',');
            first = false;
            WriteValue(sb, item);
          }
          sb.Append(']');
          return;
        }
        default: WriteString(sb, v.ToString()); return;
      }
    }

    // JSON has no NaN/Infinity; emit null so the line always parses.
    static void WriteNumber(StringBuilder sb, double d) {
      if (double.IsNaN(d) || double.IsInfinity(d)) sb.Append("null");
      else sb.Append(d.ToString("R", CultureInfo.InvariantCulture));
    }

    static void WriteString(StringBuilder sb, string s) {
      sb.Append('"');
      foreach (char c in s) {
        switch (c) {
          case '"': sb.Append("\\\""); break;
          case '\\': sb.Append("\\\\"); break;
          case '\n': sb.Append("\\n"); break;
          case '\r': sb.Append("\\r"); break;
          case '\t': sb.Append("\\t"); break;
          default:
            if (c < 0x20) sb.Append("\\u").Append(((int)c).ToString("x4"));
            else sb.Append(c);
            break;
        }
      }
      sb.Append('"');
    }
  }

  // Typed access to a command's "args" object.
  public sealed class Args {
    readonly Dictionary<string, object> map;

    public Args(Dictionary<string, object> map) {
      this.map = map ?? new Dictionary<string, object>();
    }

    public Dictionary<string, object> Raw => map;

    public bool Has(string key) => map.TryGetValue(key, out var v) && v != null;

    public string Str(string key, string fallback = null) {
      if (!Has(key)) return fallback;
      return map[key] as string ?? Convert.ToString(map[key], CultureInfo.InvariantCulture);
    }

    public string RequireStr(string key) {
      var s = Str(key);
      if (string.IsNullOrEmpty(s)) throw new CommandException("missing argument '" + key + "'");
      return s;
    }

    public double Num(string key, double fallback) {
      if (!Has(key)) return fallback;
      switch (map[key]) {
        case double d: return d;
        case string s: return double.Parse(s, CultureInfo.InvariantCulture);
        default: throw new CommandException("argument '" + key + "' must be a number");
      }
    }

    public double RequireNum(string key) {
      if (!Has(key)) throw new CommandException("missing argument '" + key + "'");
      return Num(key, 0);
    }

    public int Int(string key, int fallback) => (int)Num(key, fallback);

    public bool Bool(string key, bool fallback) {
      if (!Has(key)) return fallback;
      switch (map[key]) {
        case bool b: return b;
        case string s: return s == "true" || s == "1";
        case double d: return d != 0;
        default: throw new CommandException("argument '" + key + "' must be a boolean");
      }
    }
  }

  // Thrown by a command to report a clean, expected failure (bad argument,
  // wrong scene). Anything else is reported with its stack trace.
  public sealed class CommandException : Exception {
    public CommandException(string message) : base(message) { }
  }
}
