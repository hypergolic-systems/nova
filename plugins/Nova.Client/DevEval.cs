using System;
using System.Collections.Generic;
using System.Reflection;
using System.Text;
using Mono.CSharp;

namespace Nova.Client {

  // DEVELOPMENT ONLY. C# evaluated inside KSP for a debug peer of the
  // server (DevEval on the control channel; design:
  // docs/superpowers/specs/2026-12-15-debug-channel-design.md).
  //
  // Mono's own C# evaluator (Mono.CSharp.dll, shipped beside the mod as
  // 0Mono.CSharp.dll so that it loads first). Made on the first evaluation
  // of the KSP process and kept, so a variable defined in one evaluation is
  // there in the next. Every assembly loaded is referenced, and those
  // loaded since the last evaluation before each one. Main thread only.
  //
  // All use of Mono.CSharp is in this class: the rest of the mod loads and
  // runs whether or not the DLL is there.
  sealed class DevEvaluator {
    static DevEvaluator instance;

    readonly Evaluator evaluator;
    readonly Errors errors = new Errors();
    readonly HashSet<Assembly> referenced = new HashSet<Assembly>();
    int assembliesSeen;
    // Keyed by the code's text: the same text runs the method first compiled
    // for it, so a declaration sent again (`var x = ...;`) re-runs against
    // the field that first compilation made, not a new one.
    readonly Dictionary<string, CompiledMethod> compiledByCode = new Dictionary<string, CompiledMethod>();

    // Evaluator.Evaluate's own sentinel for "no value" (the type object of
    // its private QuitValue), which a compiled method leaves in place.
    static readonly object NoValue = typeof(Evaluator).GetNestedType("QuitValue", BindingFlags.NonPublic);

    // The evaluator references the core library itself; referencing it
    // again makes every type in it ambiguous.
    static readonly HashSet<string> Implicit = new HashSet<string> { "mscorlib" };

    DevEvaluator() {
      // No default references: the evaluator would load them by name, and
      // one of them (Microsoft.CSharp, for `dynamic`) is not in KSP's Mono,
      // which KSP logs as an error. What is loaded is referenced instead.
      var settings = new CompilerSettings { Unsafe = true, LoadDefaultReferences = false };
      evaluator = new Evaluator(new CompilerContext(settings, errors));
      ReferenceNew();
      evaluator.Run("using System; using System.Linq; using System.Collections.Generic; using UnityEngine;");
      if (errors.Text.Length > 0) Log.Warn("the C# evaluator's usings: " + errors.Text);
    }

    void ReferenceNew() {
      Assembly[] loaded = AppDomain.CurrentDomain.GetAssemblies();
      if (loaded.Length == assembliesSeen) return;
      assembliesSeen = loaded.Length;
      foreach (Assembly assembly in loaded) {
        if (!referenced.Add(assembly)) continue;
        string name = assembly.GetName().Name;
        // Harmony's patches and the evaluator's own results are dynamic.
        if (Implicit.Contains(name) || IsDynamic(assembly) || name.StartsWith("eval-", StringComparison.Ordinal)) continue;
        try {
          evaluator.ReferenceAssembly(assembly);
        } catch (Exception e) {
          Log.Warn("the C# evaluator cannot reference " + name + ": " + e.Message);
        }
      }
    }

    static bool IsDynamic(Assembly assembly) {
      if (assembly is System.Reflection.Emit.AssemblyBuilder) return true;
      try { return string.IsNullOrEmpty(assembly.Location); } catch (NotSupportedException) { return true; }
    }

    // What the code evaluates to, as JSON; or why it has none.
    public struct Outcome {
      public string Json;
      public string Error;
    }

    public static Outcome Run(string code, int depth, int maxBytes) {
      try {
        if (instance == null) instance = new DevEvaluator();
        return instance.Evaluate(code, depth, maxBytes);
      } catch (Exception e) {
        // Mono.CSharp.dll missing or broken, or the evaluator itself failed.
        return new Outcome { Error = "the C# evaluator failed: " + Describe(e) };
      }
    }

    Outcome Evaluate(string code, int depth, int maxBytes) {
      ReferenceNew();
      errors.Clear();
      object result = null;
      bool hasResult = false;
      try {
        // Every compilation is a dynamic assembly, which Mono never frees,
        // and each registers GC roots for good; Unity's Boehm collector
        // pushes every root at once and aborts ("Unexpected mark stack
        // overflow") past a few thousand. So code already compiled is run
        // again, not compiled again: a peer that polls (the harness's
        // scenarios) costs one compilation per distinct text.
        if (!compiledByCode.TryGetValue(code, out CompiledMethod compiled)) {
          string remains = evaluator.Compile(code, out compiled);
          // The evaluator's parser reads `a * b` at the start of the input as
          // the declaration of a pointer `b` of type `a*`, and fails on
          // `n * 10`. Code that did not compile ran not at all; as an
          // expression in parentheses it may compile, and its own errors are
          // the ones shown if it does not.
          string trimmed = code.Trim();
          if (errors.Count > 0 && trimmed.Length > 0 && !trimmed.EndsWith(";", StringComparison.Ordinal) && !trimmed.EndsWith("}", StringComparison.Ordinal)) {
            string first = errors.Text;
            errors.Clear();
            remains = evaluator.Compile("(" + trimmed + ")", out compiled);
            if (errors.Count > 0) {
              errors.Clear();
              return new Outcome { Error = "compile error:\n" + first };
            }
          }
          if (errors.Count > 0) return new Outcome { Error = "compile error:\n" + errors.Text };
          if (remains != null) return new Outcome { Error = "incomplete input (a statement or block is not closed): " + remains };
          // Null for what compiles to nothing to run (a `using`).
          if (compiled != null) compiledByCode[code] = compiled;
        }
        if (compiled != null) {
          // As Evaluator.Evaluate: the method leaves its sentinel in place
          // when the code has no value.
          object value = NoValue;
          compiled(ref value);
          if (!ReferenceEquals(value, NoValue)) {
            hasResult = true;
            result = value;
          }
        }
      } catch (Exception e) {
        return new Outcome { Error = "exception: " + Describe(e, true) };
      }
      // CHOICE: a statement (a declaration, an assignment to a variable, a
      // call to a void method) ran and has no value. That is not a failure:
      // it is answered with an object saying so, never with JSON null,
      // which is the value of an expression that is null.
      if (!hasResult) return new Outcome { Json = "{\"$statement\":true}" };
      try {
        return new Outcome { Json = DevJson.Write(result, depth, maxBytes) };
      } catch (Exception e) {
        return new Outcome { Error = "the value could not be written as JSON: " + Describe(e) };
      }
    }

    // The exception, and where it was thrown: in the evaluated code, the
    // frames down to the evaluator's or this class's own (the same every
    // time).
    static string Describe(Exception e, bool evaluated = false) {
      while (e is TargetInvocationException && e.InnerException != null) e = e.InnerException;
      string trace = e.StackTrace ?? "";
      if (evaluated) {
        // Code run again is called from here, not from the evaluator.
        foreach (string frame in new[] { "  at Mono.CSharp.Evaluator.", "  at Nova.Client.DevEvaluator." }) {
          int cut = trace.IndexOf(frame, StringComparison.Ordinal);
          if (cut >= 0) trace = trace.Substring(0, cut);
        }
      }
      return e.GetType().FullName + ": " + e.Message + (trace.Trim().Length > 0 ? "\n" + trace.TrimEnd() : "");
    }

    // The compiler's errors (warnings are not wanted) of one evaluation.
    sealed class Errors : ReportPrinter {
      readonly StringBuilder text = new StringBuilder();
      public int Count { get; private set; }
      public string Text => text.ToString();

      public void Clear() {
        text.Length = 0;
        Count = 0;
        Reset();
      }

      public override void Print(AbstractMessage msg, bool showFullPath) {
        base.Print(msg, showFullPath);
        if (msg.IsWarning) return;
        Count++;
        if (text.Length > 0) text.Append('\n');
        Location at = msg.Location;
        if (!at.IsNull) text.Append('(').Append(at.Row).Append(',').Append(at.Column).Append(") ");
        text.Append("error CS").Append(msg.Code.ToString("0000")).Append(": ").Append(msg.Text);
      }
    }
  }
}
