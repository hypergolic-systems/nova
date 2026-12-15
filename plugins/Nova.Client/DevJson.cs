using System;
using System.Collections;
using System.Collections.Generic;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using UnityEngine;

namespace Nova.Client {

  // DEVELOPMENT ONLY. The value of a DevEval as JSON
  // (docs/superpowers/specs/2026-12-15-debug-channel-design.md):
  //
  //   null, booleans, numbers, strings      as JSON values (NaN and the
  //                                          infinities as strings)
  //   enums                                 by name
  //   Vector2/3/4, Vector3d, Quaternion,
  //   QuaternionD, Color, Color32           arrays
  //   dictionaries                          objects, keys as text
  //   other IEnumerables                    arrays
  //   UnityEngine.Object                    {"$type", "name", "path"} (path:
  //                                          its place in the scene); its
  //                                          members only at the top level;
  //                                          a destroyed one says so
  //   other objects                         {"$type", every field and
  //                                          property, public and private}
  //
  // Past the depth limit an object is its "$type" (and a collection its
  // count). An object met again is {"$ref": "<path of the first>"}. A
  // member that throws when read is {"$error": "..."}. A collection shows
  // its first ElementCap elements, then {"$more": n}; past the byte budget
  // what remains is cut, with "$truncated" where it was.
  sealed class DevJson {
    public const int DefaultDepth = 2;
    public const int DefaultMaxBytes = 1 << 20;
    const int ElementCap = 100;
    const int StringCap = 64 * 1024;

    readonly StringBuilder sb = new StringBuilder();
    readonly int maxDepth;
    readonly int maxBytes;
    readonly Dictionary<object, string> seen = new Dictionary<object, string>(ReferenceComparer.Instance);
    public bool Truncated { get; private set; }

    DevJson(int depth, int maxBytes) {
      maxDepth = depth;
      this.maxBytes = maxBytes;
    }

    public static string Write(object value, int depth, int maxBytes) {
      var json = new DevJson(depth <= 0 ? DefaultDepth : depth, maxBytes <= 0 ? DefaultMaxBytes : maxBytes);
      json.Value(value, 0, "$");
      return json.sb.ToString();
    }

    bool Full => sb.Length >= maxBytes;

    void Value(object value, int depth, string path) {
      if (value == null) { sb.Append("null"); return; }
      // A destroyed Unity object compares equal to null but is not.
      if (value is UnityEngine.Object uo && uo == null) {
        sb.Append("{\"$type\":");
        Str(TypeName(value.GetType()));
        sb.Append(",\"$destroyed\":true}");
        return;
      }
      Type type = value.GetType();
      switch (value) {
        case bool b: sb.Append(b ? "true" : "false"); return;
        case string s: Str(s); return;
        case char c: Str(c.ToString()); return;
        case Enum e: Str(e.ToString()); return;
        case float f: Num(f); return;
        case double d: Num(d); return;
        case decimal m: sb.Append(m.ToString(CultureInfo.InvariantCulture)); return;
        case Vector2 v: Nums(v.x, v.y); return;
        case Vector3 v: Nums(v.x, v.y, v.z); return;
        case Vector4 v: Nums(v.x, v.y, v.z, v.w); return;
        case Vector3d v: Nums(v.x, v.y, v.z); return;
        case Quaternion q: Nums(q.x, q.y, q.z, q.w); return;
        case QuaternionD q: Nums(q.x, q.y, q.z, q.w); return;
        case Color c: Nums(c.r, c.g, c.b, c.a); return;
        case Color32 c: Nums(c.r, c.g, c.b, c.a); return;
        case Type t: Str(TypeName(t)); return;
        case Delegate dg: Str(dg.Method != null ? TypeName(dg.Method.DeclaringType) + "." + dg.Method.Name : TypeName(type)); return;
        case DateTime dt: Str(dt.ToString("o", CultureInfo.InvariantCulture)); return;
        case TimeSpan ts: Str(ts.ToString()); return;
        case Guid g: Str(g.ToString()); return;
        case IntPtr p: sb.Append(p.ToInt64().ToString(CultureInfo.InvariantCulture)); return;
        case MemberInfo mi: Str(mi.ToString()); return;
      }
      if (type.IsPrimitive) {
        sb.Append(Convert.ToString(value, CultureInfo.InvariantCulture));
        return;
      }
      if (type.IsPointer) { Str(type.Name); return; }

      if (!type.IsValueType) {
        if (seen.TryGetValue(value, out string first)) {
          sb.Append("{\"$ref\":");
          Str(first);
          sb.Append('}');
          return;
        }
        seen[value] = path;
      }

      if (value is UnityEngine.Object unity) {
        UnityObject(unity, depth, path);
        return;
      }
      if (value is IDictionary dict) {
        if (depth >= maxDepth) { Summary(type, dict.Count); return; }
        sb.Append('{');
        int n = 0;
        foreach (DictionaryEntry entry in dict) {
          if (n > 0) sb.Append(',');
          if (n >= ElementCap) { sb.Append("\"$more\":").Append(dict.Count - n); break; }
          if (Full) { sb.Append("\"$truncated\":true"); Truncated = true; break; }
          string key = entry.Key == null ? "null" : entry.Key.ToString();
          Str(key);
          sb.Append(':');
          Value(entry.Value, depth + 1, path + "[" + key + "]");
          n++;
        }
        sb.Append('}');
        return;
      }
      if (value is IEnumerable sequence) {
        int count = value is ICollection collection ? collection.Count : -1;
        if (depth >= maxDepth) { Summary(type, count); return; }
        sb.Append('[');
        int n = 0;
        IEnumerator it = sequence.GetEnumerator();
        try {
          while (true) {
            bool more;
            try { more = it.MoveNext(); } catch (Exception e) {
              if (n > 0) sb.Append(',');
              Error(e);
              break;
            }
            if (!more) break;
            if (n > 0) sb.Append(',');
            if (n >= ElementCap) {
              sb.Append("{\"$more\":").Append(count >= 0 ? (count - n).ToString(CultureInfo.InvariantCulture) : "true").Append('}');
              break;
            }
            if (Full) { sb.Append("{\"$truncated\":true}"); Truncated = true; break; }
            Value(it.Current, depth + 1, path + "[" + n + "]");
            n++;
          }
        } finally {
          (it as IDisposable)?.Dispose();
        }
        sb.Append(']');
        return;
      }

      if (depth >= maxDepth) { Summary(type, -1); return; }
      sb.Append("{\"$type\":");
      Str(TypeName(type));
      Members(value, type, false, depth, path);
      sb.Append('}');
    }

    void UnityObject(UnityEngine.Object unity, int depth, string path) {
      Type type = unity.GetType();
      sb.Append("{\"$type\":");
      Str(TypeName(type));
      sb.Append(",\"name\":");
      Str(Try(() => unity.name));
      Transform transform = unity is Component component ? Try(() => component.transform) : unity is GameObject go ? Try(() => go.transform) : null;
      if (transform != null) {
        sb.Append(",\"path\":");
        Str(ScenePath(transform));
      }
      if (depth == 0) Members(unity, type, true, depth, path);
      sb.Append('}');
    }

    static T Try<T>(Func<T> read) where T : class {
      try { return read(); } catch (Exception) { return null; }
    }

    static string ScenePath(Transform t) {
      var names = new List<string>();
      for (int guard = 0; t != null && guard < 64; guard++, t = t.parent) names.Add(t.name);
      names.Reverse();
      return string.Join("/", names.ToArray());
    }

    // Fields and properties, public and private, of the type and its bases.
    // For a Unity object, the members of Unity's own classes (Object,
    // Component, MonoBehaviour, ...) are left out, except where the type
    // is Unity's own (a Transform): then its public properties.
    void Members(object value, Type type, bool unity, int depth, string path) {
      // A Unity object's name is written already.
      var names = unity ? new HashSet<string> { "name" } : new HashSet<string>();
      const BindingFlags flags = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
      bool any = false;
      for (Type t = type; t != null && t != typeof(object) && t != typeof(ValueType); t = t.BaseType) {
        if (unity && IsUnitys(t)) {
          if (any) break;
          // Unity's own type: what it shows the world.
          foreach (PropertyInfo p in t.GetProperties(BindingFlags.Instance | BindingFlags.Public)) {
            if (!Readable(p) || !names.Add(p.Name)) continue;
            if (!Member(p.Name, () => p.GetValue(value, null), depth, path)) return;
          }
          break;
        }
        any = true;
        foreach (FieldInfo f in t.GetFields(flags)) {
          if (f.Name.StartsWith("<", StringComparison.Ordinal) || f.IsDefined(typeof(CompilerGeneratedAttribute), false)) continue;
          if (!names.Add(f.Name)) continue;
          if (!Member(f.Name, () => f.GetValue(value), depth, path)) return;
        }
        foreach (PropertyInfo p in t.GetProperties(flags)) {
          if (!Readable(p) || !names.Add(p.Name)) continue;
          if (!Member(p.Name, () => p.GetValue(value, null), depth, path)) return;
        }
      }
    }

    static bool IsUnitys(Type t) => t.Namespace != null && t.Namespace.StartsWith("UnityEngine", StringComparison.Ordinal);

    static bool Readable(PropertyInfo p) =>
      p.CanRead && p.GetIndexParameters().Length == 0 && p.GetGetMethod(true) != null &&
      !p.IsDefined(typeof(ObsoleteAttribute), true) && !p.PropertyType.IsPointer;

    // False when the budget is spent: the object is closed as it stands.
    bool Member(string name, Func<object> read, int depth, string path) {
      sb.Append(',');
      if (Full) {
        sb.Append("\"$truncated\":true");
        Truncated = true;
        return false;
      }
      Str(name);
      sb.Append(':');
      object v;
      try {
        v = read();
      } catch (Exception e) {
        Error(e);
        return true;
      }
      Value(v, depth + 1, path + "." + name);
      return true;
    }

    void Error(Exception e) {
      while (e is TargetInvocationException && e.InnerException != null) e = e.InnerException;
      sb.Append("{\"$error\":");
      Str(e.GetType().Name + ": " + e.Message);
      sb.Append('}');
    }

    void Summary(Type type, int count) {
      sb.Append("{\"$type\":");
      Str(TypeName(type));
      if (count >= 0) sb.Append(",\"count\":").Append(count);
      sb.Append('}');
    }

    void Num(double d) {
      if (double.IsNaN(d) || double.IsInfinity(d)) Str(d.ToString(CultureInfo.InvariantCulture));
      else sb.Append(d.ToString("R", CultureInfo.InvariantCulture));
    }

    void Num(float f) {
      if (float.IsNaN(f) || float.IsInfinity(f)) Str(f.ToString(CultureInfo.InvariantCulture));
      else sb.Append(f.ToString("R", CultureInfo.InvariantCulture));
    }

    void Nums(params double[] values) {
      sb.Append('[');
      for (int i = 0; i < values.Length; i++) {
        if (i > 0) sb.Append(',');
        Num(values[i]);
      }
      sb.Append(']');
    }

    void Nums(params float[] values) {
      sb.Append('[');
      for (int i = 0; i < values.Length; i++) {
        if (i > 0) sb.Append(',');
        Num(values[i]);
      }
      sb.Append(']');
    }

    void Str(string s) {
      if (s == null) { sb.Append("null"); return; }
      // No longer than the budget left (a few hundred characters at least).
      int cap = Math.Min(StringCap, Math.Max(256, maxBytes - sb.Length));
      bool cut = s.Length > cap;
      if (cut) {
        s = s.Substring(0, cap);
        Truncated = true;
      }
      sb.Append('"');
      foreach (char c in s) {
        switch (c) {
          case '"': sb.Append("\\\""); break;
          case '\\': sb.Append("\\\\"); break;
          case '\n': sb.Append("\\n"); break;
          case '\r': sb.Append("\\r"); break;
          case '\t': sb.Append("\\t"); break;
          default:
            if (c < 0x20) sb.Append("\\u").Append(((int)c).ToString("x4", CultureInfo.InvariantCulture));
            else sb.Append(c);
            break;
        }
      }
      if (cut) sb.Append("...(truncated)");
      sb.Append('"');
    }

    // List<Part>, Dictionary<string, int>, Vessel, Foo.Bar for nested types.
    public static string TypeName(Type t) {
      if (t == null) return "null";
      if (t.IsArray) return TypeName(t.GetElementType()) + "[]";
      string name = t.Name;
      if (t.IsNested && !t.IsGenericParameter) name = TypeName(t.DeclaringType) + "." + name;
      if (!t.IsGenericType) return name;
      int tick = name.IndexOf('`');
      if (tick >= 0) name = name.Substring(0, tick);
      Type[] args = t.GetGenericArguments();
      var parts = new string[args.Length];
      for (int i = 0; i < args.Length; i++) parts[i] = TypeName(args[i]);
      return name + "<" + string.Join(", ", parts) + ">";
    }

    sealed class ReferenceComparer : IEqualityComparer<object> {
      public static readonly ReferenceComparer Instance = new ReferenceComparer();
      public new bool Equals(object a, object b) => ReferenceEquals(a, b);
      public int GetHashCode(object o) => RuntimeHelpers.GetHashCode(o);
    }
  }
}
