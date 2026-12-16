using System;
using System.Collections.Generic;
using System.Reflection;
using System.Text;
using EditorGizmos;
using KSP.UI.Screens;
using UnityEngine;
using UnityEngine.EventSystems;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // Stock's editor toolbar, replaced by Nova's (ui/apps/nova:
  // components/editor/EditorToolbar.svelte, which lists every control of
  // stock's and where it went).
  //
  // - Stock's toolbar is not shown (HideStockToolbar). It is made invisible
  //   and deaf to the pointer, not switched off: stock's keys for the
  //   tools, symmetry, angle snap and coordinate space are read by the
  //   same objects (EditorToolsUI, EditorLogic) and keep working.
  // - What Nova's toolbar asks of KSP comes from the server as the
  //   EditorAction directive (proto/nova_control.proto) and is carried out
  //   here with stock's own editor actions, as a click on stock's button
  //   would: the UI never acts on the game through Dragonglass.
  // - Stock's parts list is not shown either (HideStockPartsList): Nova's
  //   UI draws its own from the server's catalogue, and a part is picked up
  //   or thrown away by the EditorAction directive, as a tap on stock's
  //   icon or on the list's background would.
  // - What the editor shows (its tool, symmetry, snap, coordinate space,
  //   the part held) is KSP's visual state. It is read once a frame and,
  //   when it changes, published (EditorToolState) for
  //   plugins/Nova.Client.Dragonglass's NovaEditorState topic.
  public sealed partial class NovaClient {
    // ---- Whether Nova's UI is there to replace stock's ----------------------

    // THE decision for everything Nova's UI replaces in stock's own chrome
    // (stock's editor toolbar, stock's staging stack in flight): it is
    // hidden only when Nova's UI is installed to stand in for it, which is
    // when Nova.Client.Dragonglass is loaded (client-install puts it, and
    // the UI, only where Dragonglass is). Without it stock's stays, and a
    // player keeps Launch, Exit and the stage display. NOVA_UI=1 makes the
    // client behave as if it were there: the headless harness has no
    // Dragonglass and checks the hiding that way.
    static bool? novaUiPresent;
    internal static bool NovaUiPresent {
      get {
        if (novaUiPresent == null) {
          bool loaded = false;
          foreach (AssemblyLoader.LoadedAssembly a in AssemblyLoader.loadedAssemblies) {
            if (a.name == "Nova.Client.Dragonglass") loaded = true;
          }
          novaUiPresent = loaded || Environment.GetEnvironmentVariable("NOVA_UI") == "1";
          Log.Info(novaUiPresent.Value ? "Nova's UI is installed: stock's editor toolbar and parts list and flight staging stack are hidden" : "Nova's UI is not installed: stock's editor toolbar and parts list and flight staging stack stay");
        }
        return novaUiPresent.Value;
      }
    }

    // ---- Stock's toolbar -----------------------------------------------------

    // Stock's top bar ("Top Bar" under the editor's canvas in 1.12.5): the
    // lowest object holding its buttons and the craft's name. It is found
    // from the controls (EditorLogic's fields), not by name.
    internal static Transform StockToolbar(EditorLogic editor) {
      if (editor == null) return null;
      var controls = new List<Component> { editor.saveBtn, editor.launchBtn, editor.exitBtn, editor.newBtn, editor.loadBtn, editor.partPanelBtn, editor.shipNameField };
      Transform common = null;
      foreach (Component c in controls) {
        if (c == null) continue;
        common = common == null ? c.transform : CommonAncestor(common, c.transform);
      }
      return common;
    }

    // The rest of what Nova's toolbar replaces, which stock keeps at the
    // head and foot of the parts list ("Mode Transition"): the four tools,
    // symmetry, angle snap, and the coordinate-space toggles. Each control
    // alone: the parts list around them stays.
    internal static List<Transform> StockToolControls(EditorLogic editor) {
      var found = new List<Transform>();
      if (editor == null) return found;
      foreach (Component c in new Component[] { editor.toolsUI, editor.symmetryButton, editor.angleSnapButton, editor.coordSpaceBtn, editor.radialSymmetryBtn }) {
        if (c != null) found.Add(c.transform);
      }
      return found;
    }

    static Transform CommonAncestor(Transform a, Transform b) {
      var above = new HashSet<Transform>();
      for (Transform t = a; t != null; t = t.parent) above.Add(t);
      for (Transform t = b; t != null; t = t.parent) if (above.Contains(t)) return t;
      return null;
    }

    internal static string PathOf(Transform t) {
      var names = new List<string>();
      for (; t != null; t = t.parent) names.Insert(0, t.name);
      return string.Join("/", names.ToArray());
    }

    // Unseen and deaf to the pointer, and still alive: stock switches some
    // of these on and off itself, and reads its keys in their Update.
    static void Conceal(Transform t) {
      CanvasGroup group = t.GetComponent<CanvasGroup>();
      if (group == null) group = t.gameObject.AddComponent<CanvasGroup>();
      group.alpha = 0f;
      group.interactable = false;
      group.blocksRaycasts = false;
      group.ignoreParentGroups = false;
      // Nothing below may undo it (a nested group that ignores its parents).
      foreach (CanvasGroup inner in t.GetComponentsInChildren<CanvasGroup>(true)) {
        if (inner != group) inner.ignoreParentGroups = false;
      }
    }

    static bool Concealed(Transform t) {
      CanvasGroup group = t.GetComponent<CanvasGroup>();
      return group != null && group.alpha == 0f && !group.blocksRaycasts;
    }

    // Nova's UI draws the toolbar. Stock's is kept alive (its key
    // handlers run in its objects' Update) but cannot be seen or clicked.
    static void HideStockToolbar() {
      if (!NovaUiPresent) return;
      EditorLogic editor = EditorLogic.fetch;
      Transform bar = StockToolbar(editor);
      if (bar == null) {
        Log.Warn("stock's editor toolbar was not found; it stays shown");
        return;
      }
      if (EditorPartList.Instance != null && EditorPartList.Instance.transform.IsChildOf(bar)) {
        Log.Warn("stock's editor toolbar shares its parent with the parts list (" + PathOf(bar) + "); it stays shown");
        return;
      }
      Conceal(bar);
      foreach (Transform control in StockToolControls(editor)) Conceal(control);
      Log.Info("stock's editor toolbar is hidden (" + PathOf(bar) + ", and the tools by the parts list)");
    }

    // Whether any of it can be seen.
    internal static bool StockToolbarShown() {
      EditorLogic editor = EditorLogic.fetch;
      Transform bar = StockToolbar(editor);
      if (bar == null) return false;
      if (!Concealed(bar)) return true;
      foreach (Transform control in StockToolControls(editor)) {
        if (!Concealed(control)) return true;
      }
      return false;
    }

    // ---- Stock's parts list ----------------------------------------------------

    // The parts list, its category bar and its search field: what Nova's
    // parts browser replaces. Each alone, as it may sit apart from the
    // others.
    static List<Transform> StockPartsList() {
      var found = new List<Transform>();
      if (EditorPartList.Instance != null) found.Add(EditorPartList.Instance.transform);
      if (PartCategorizer.Instance != null) found.Add(PartCategorizer.Instance.transform);
      EditorPanels panels = EditorPanels.Instance;
      if (panels != null) {
        foreach (Component c in new Component[] { panels.partsEditor, panels.partcategorizerModes, panels.searchField }) {
          if (c != null) found.Add(c.transform);
        }
      }
      return found;
    }

    // Nova's UI draws the parts browser. Stock's list is concealed, not
    // switched off: EditorPartList.Instance stays alive, with the filter
    // that keeps parts with no Nova definition out of the editor
    // (Editor.cs, HideUndefinedParts). Stock's part tooltip is spawned
    // only by the pointer entering an icon of the list
    // (PartListTooltipController.OnPointerEnter), which a concealed list
    // never receives: it is not shown either.
    static void HideStockPartsList() {
      if (!NovaUiPresent) return;
      List<Transform> list = StockPartsList();
      if (list.Count == 0) {
        Log.Warn("stock's parts list was not found; it stays shown");
        return;
      }
      foreach (Transform t in list) Conceal(t);
      Log.Info("stock's parts list, its categories and its tooltip are hidden");
    }

    // Whether any of it can be seen.
    internal static bool StockPartsListShown() {
      foreach (Transform t in StockPartsList()) {
        if (t.gameObject.activeInHierarchy && !Concealed(t)) return true;
      }
      return false;
    }

    // ---- The directive --------------------------------------------------------

    int editorActionsDone;
    string editorLastAction = "";

    static MethodInfo EditorMethod(string name) {
      MethodInfo m = HarmonyLib.AccessTools.Method(typeof(EditorLogic), name);
      if (m == null) throw new MissingMethodException("EditorLogic." + name);
      return m;
    }

    void OnEditorAction(P.EditorAction action) {
      EditorLogic editor = EditorLogic.fetch;
      if (!HighLogic.LoadedSceneIsEditor || editor == null) {
        Log.Warn("an editor action (" + action.Kind + ") came outside the editor; nothing is done");
        return;
      }
      try {
        CarryOut(editor, action);
        editorActionsDone++;
        editorLastAction = action.Kind + " " + action.Arg + (action.Part != "" ? " " + action.Part : "");
      } catch (Exception e) {
        Log.Error("could not carry out the editor action " + action.Kind + ": " + (e.InnerException ?? e));
      }
    }

    static void CarryOut(EditorLogic editor, P.EditorAction action) {
      switch (action.Kind) {
        case P.EditorActionKind.EditorActionKindTool:
          // Stock's four tool buttons and its 1-4 keys.
          editor.toolsUI.SetMode((ConstructionMode)action.Arg);
          break;
        case P.EditorActionKind.EditorActionKindSymmetry:
          // Stock's symmetry button (left click more, right click fewer),
          // as its X and Shift-X keys do it.
          EditorMethod("RestoreSymmetryState").Invoke(editor, null);
          EditorMethod(action.Arg == 0 ? "nextSymMode" : "prevSymMode").Invoke(editor, null);
          break;
        case P.EditorActionKind.EditorActionKindSymmetryMethod:
          // The middle click on stock's symmetry button, through stock's
          // own handler (it also shows or hides the radial-axis button).
          editor.symButton(new PointerEventData(EventSystem.current) { button = PointerEventData.InputButton.Middle });
          break;
        case P.EditorActionKind.EditorActionKindAngleSnap:
          editor.snapButton();
          break;
        case P.EditorActionKind.EditorActionKindCoordinateSpace:
          // Stock's F key: the gizmo's axes while one is up, otherwise the
          // axis radial symmetry turns about. Each is a button of stock's.
          if (Gizmo(editor) != null) EditorMethod("changeCoordSpace").Invoke(editor, null);
          else EditorMethod("changeRadialSymmetrySpace").Invoke(editor, null);
          break;
        case P.EditorActionKind.EditorActionKindLaunch:
          // Stock's Launch button; under Nova it asks the server
          // (Patches, EditorLaunch).
          editor.launchVessel();
          break;
        case P.EditorActionKind.EditorActionKindExit:
          // What stock's exit button ends in once nothing is to be saved:
          // a scene change, which under Nova is asked of the server
          // (Patches, LoadScene). Stock's "unsaved changes" dialog is not
          // shown: Nova's toolbar asks first, from the server's comparison
          // (EditorCraft.unsaved), not stock's undo counter.
          HighLogic.LoadScene(GameScenes.SPACECENTER);
          break;
        case P.EditorActionKind.EditorActionKindPickPart:
          PickPart(editor, action.Part);
          break;
        case P.EditorActionKind.EditorActionKindDiscardHeld:
          // A tap on the parts list's background: the held part, or the
          // subtree it carries, is thrown away. Nothing held, nothing done.
          if (EditorLogic.SelectedPart != null) editor.OnPartListBackgroundTap();
          break;
        default:
          Log.Warn("an editor action of a kind this client does not know: " + action.Kind);
          break;
      }
    }

    // A tap on stock's icon for the part (EditorPartIcon.MouseInput_SpawnPart):
    // nothing while stock's locks forbid picking or while the icon would be
    // greyed out (an empty editor offers only parts that can be the root).
    // With nothing held the part is taken up, or becomes the root of an
    // empty craft; with something held it is thrown away and nothing is
    // taken (EditorLogic.OnPartListIconTap).
    static void PickPart(EditorLogic editor, string name) {
      AvailablePart info = PartLoader.getPartInfoByName(name);
      if (info == null) {
        Log.Warn("a pick of a part KSP has not loaded ('" + name + "'); nothing is done");
        return;
      }
      if (!InputLockManager.IsUnlocked(ControlTypes.EDITOR_ICON_PICK)) {
        Log.Warn("a pick of " + name + " while the editor's locks forbid it; nothing is done");
        return;
      }
      EditorPartList list = EditorPartList.Instance;
      if (list != null) {
        for (int i = 0; i < list.GreyoutFilters.Count; i++) {
          EditorPartListFilter<AvailablePart> filter = list.GreyoutFilters[i];
          if (!filter.FilterCriteria(info)) {
            Log.Warn("a pick of " + name + ", which stock's parts list offers greyed out (" + filter.criteriaFailMessage + "); nothing is done");
            return;
          }
        }
      }
      editor.OnPartListIconTap(info);
    }

    // Read once a frame: looked up once.
    static readonly FieldInfo GizmoOffsetField = HarmonyLib.AccessTools.Field(typeof(EditorLogic), "gizmoOffset");
    static readonly FieldInfo GizmoRotateField = HarmonyLib.AccessTools.Field(typeof(EditorLogic), "gizmoRotate");
    static readonly FieldInfo SymmetryCoordSpaceField = HarmonyLib.AccessTools.Field(typeof(EditorLogic), "symmetryCoordSpace");

    // The offset or rotate gizmo, while one is up.
    static Component Gizmo(EditorLogic editor) {
      var offset = GizmoOffsetField?.GetValue(editor) as Component;
      if (offset != null) return offset;
      return GizmoRotateField?.GetValue(editor) as Component;
    }

    // ---- What the editor shows ---------------------------------------------------

    // Read once a frame in the editor; EditorToolState.Changed is raised when
    // anything in it changes.
    void PollEditorState() {
      EditorLogic editor = EditorLogic.fetch;
      if (!HighLogic.LoadedSceneIsEditor || editor == null) {
        EditorToolState.Set(null);
        return;
      }
      var now = new EditorToolState.Values {
        Tool = (int)editor.EditorConstructionMode,
        Symmetry = editor.symmetryMode + 1,
        Mirror = editor.symmetryMethod == SymmetryMethod.Mirror,
        Snap = GameSettings.VAB_USE_ANGLE_SNAP,
        Space = CoordinateSpace(editor),
        Held = EditorLogic.SelectedPart != null && EditorLogic.SelectedPart.partInfo != null ? EditorLogic.SelectedPart.partInfo.name : null,
      };
      EditorToolState.Set(now);
    }

    // 0: nothing to set the axes of. 1: the part's own axes. 2: the
    // editor's.
    static int CoordinateSpace(EditorLogic editor) {
      Component gizmo = Gizmo(editor);
      Space? space = null;
      if (gizmo is GizmoOffset offset) space = offset.CoordSpace;
      else if (gizmo is GizmoRotate rotate) space = rotate.CoordSpace;
      else if (editor.symmetryMethod == SymmetryMethod.Radial && editor.EditorConstructionMode == ConstructionMode.Place) {
        if (SymmetryCoordSpaceField != null) space = (Space)SymmetryCoordSpaceField.GetValue(editor);
      }
      return space == null ? 0 : space == Space.Self ? 1 : 2;
    }
  }

  // What stock's editor shows, for Nova's toolbar: the shape is the UI's,
  // `NovaEditorState` in ui/apps/nova/src/components/editor/editor-state.ts,
  // positional JSON
  //     [tool, symmetry, mirror, snap, space, held]
  //     tool      0 place, 1 offset, 2 rotate, 3 re-root
  //     symmetry  how many parts a placement makes (1: no symmetry)
  //     mirror    0 radial, 1 mirror
  //     snap      0 off, 1 on (angle snap)
  //     space     0 none to set, 1 local, 2 absolute
  //     held      the held part's KSP name (a carried subtree's root), a
  //               JSON string, or null when nothing is held
  // or null outside the editor. Event-driven: Changed is raised when a
  // value changes, never per frame. Published as statics, as Pointer is;
  // plugins/Nova.Client.Dragonglass puts it on the Dragonglass topic.
  public static class EditorToolState {
    public struct Values {
      public int Tool, Symmetry, Space;
      public bool Mirror, Snap;
      public string Held;
    }

    static Values? current;
    public static int Revision { get; private set; }
    public static event Action Changed;

    internal static void Set(Values? next) {
      if (Nullable.Equals(current, next)) return;
      current = next;
      Revision++;
      try {
        Changed?.Invoke();
      } catch (Exception e) {
        Log.Warn("a listener for the editor's state failed: " + e.Message);
      }
    }

    public static void WriteFrame(StringBuilder sb) {
      if (current == null) {
        sb.Append("null");
        return;
      }
      Values v = current.Value;
      sb.Append('[').Append(v.Tool).Append(',').Append(v.Symmetry).Append(',').Append(v.Mirror ? 1 : 0)
        .Append(',').Append(v.Snap ? 1 : 0).Append(',').Append(v.Space).Append(',');
      if (v.Held == null) {
        sb.Append("null");
      } else {
        sb.Append('"');
        foreach (char c in v.Held) {
          if (c == '"' || c == '\\') sb.Append('\\').Append(c);
          else if (c < ' ') sb.Append("\\u").Append(((int)c).ToString("x4"));
          else sb.Append(c);
        }
        sb.Append('"');
      }
      sb.Append(']');
    }

    public static string Frame() {
      var sb = new StringBuilder();
      WriteFrame(sb);
      return sb.ToString();
    }
  }
}
