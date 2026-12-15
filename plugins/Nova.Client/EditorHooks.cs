using System;
using System.Collections.Generic;
using System.Reflection;
using KSP.UI.Screens;
using UnityEngine;

namespace Nova.Client {

  // TEST ONLY: stock's editor worked without a mouse, for the headless
  // harness (TestHooks). Each hook does what a click does, through stock's
  // own editor state machine: the part objects, the symmetry counterparts
  // and the events are stock's, so what Nova's editor code (Editor.cs) sees
  // is what it sees in play.
  //
  // Where stock decides from the pointer (which part and node the held
  // part is over), the hook supplies the answer the pointer would have
  // given and runs the same private steps stock runs next. The steps are
  // EditorLogic's st_place update and its on_partAttached, on_partPicked
  // and on_partDropped events (KSP 1.12.5; nothing upstream will move).
  public sealed partial class NovaClient {
    const BindingFlags Any = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.FlattenHierarchy;

    static FieldInfo EditorField(string name) {
      for (Type t = typeof(EditorLogic); t != null; t = t.BaseType) {
        FieldInfo f = t.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly);
        if (f != null) return f;
      }
      throw new MissingFieldException("EditorLogic." + name);
    }

    static object EditorCall(string name, params object[] args) {
      for (Type t = typeof(EditorLogic); t != null; t = t.BaseType) {
        foreach (MethodInfo m in t.GetMethods(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly)) {
          if (m.Name != name || m.GetParameters().Length != args.Length) continue;
          return m.Invoke(EditorLogic.fetch, args);
        }
      }
      throw new MissingMethodException("EditorLogic." + name);
    }

    static void EditorRun(string eventName) {
      var fsm = (KerbalFSM)EditorField("fsm").GetValue(EditorLogic.fetch);
      fsm.RunEvent((KFSMEvent)EditorField(eventName).GetValue(EditorLogic.fetch));
    }

    static Type AttachmentType => typeof(EditorLogic).Assembly.GetType("Attachment", true);

    static object NewAttachment(Part caller, Part parent, bool possible, AttachModes mode, AttachNode callerNode, AttachNode otherNode, Vector3 position, Quaternion rotation) {
      Type t = AttachmentType;
      object a = Activator.CreateInstance(t, true);
      t.GetField("possible").SetValue(a, possible);
      t.GetField("collision").SetValue(a, false);
      t.GetField("mode").SetValue(a, mode);
      t.GetField("potentialParent").SetValue(a, parent);
      t.GetField("caller").SetValue(a, caller);
      t.GetField("callerPartNode").SetValue(a, callerNode);
      t.GetField("otherPartNode").SetValue(a, otherNode);
      t.GetField("position").SetValue(a, position);
      t.GetField("rotation").SetValue(a, rotation);
      return a;
    }

    Part EditorPartById(uint id) {
      foreach (KeyValuePair<Part, uint> entry in editorIds)
        if (entry.Value == id && Exists(entry.Key)) return entry.Key;
      throw new ArgumentException("the editor holds no part with server id " + id);
    }

    static EditorLogic Editor() {
      EditorLogic editor = EditorLogic.fetch;
      if (editor == null || !HighLogic.LoadedSceneIsEditor) throw new InvalidOperationException("not in the editor");
      return editor;
    }

    static bool Flag(Dictionary<string, object> args, string name) =>
      args.TryGetValue(name, out object v) && v != null && v.ToString().ToLowerInvariant() == "true";

    static uint Id(Dictionary<string, object> args, string name) =>
      Convert.ToUInt32(args[name], System.Globalization.CultureInfo.InvariantCulture);

    // The editor as the test sees it.
    object HookEditor() {
      EditorLogic editor = EditorLogic.fetch;
      var result = new Dictionary<string, object> {
        ["in_editor"] = HighLogic.LoadedSceneIsEditor && editor != null,
        ["started"] = editorStarted,
        ["synced"] = editorStarted && !editorDirty && editorInFlight == null && !editorNewCraftPending && editorLaunchSite == null &&
          editorWanted == null && editorCommandsInFlight == 0 && pendingCraftSave == null,
        ["rebuilds"] = editorRebuilds,
        ["kept"] = editorKept,
        ["superseded"] = editorSuperseded,
        ["held_directive"] = editorHeldDirective,
        ["last_save"] = editorLastSave,
        ["reports"] = editorReports,
        ["revision"] = editorRevision,
        ["refusal"] = editorLastRefusal,
        ["open_result"] = editorOpenResult,
      };
      if (editor == null || !HighLogic.LoadedSceneIsEditor) return result;
      result["state"] = editor.currentStateName;
      result["ship_name"] = editor.ship != null ? editor.ship.shipName : "";
      result["ship_description"] = ShipDescription(editor);
      Part held = EditorLogic.SelectedPart;
      result["held"] = Exists(held) ? ClaimedId(held) : 0u;
      result["held_name"] = Exists(held) && held.partInfo != null ? held.partInfo.name : "";
      var parts = new List<object>();
      var listed = new List<Part>();
      Part root = EditorLogic.RootPart;
      if (Exists(root) && editor.ship.Contains(root)) Walk(root, listed);
      int craft = listed.Count;
      foreach (Part loose in LooseRoots(editor)) Walk(loose, listed);
      for (int i = 0; i < listed.Count; i++) {
        Part part = listed[i];
        var symmetry = new List<object>();
        foreach (Part other in part.symmetryCounterparts) if (Exists(other)) symmetry.Add(ClaimedId(other));
        Quaternion q = part.transform.rotation;
        var counterparts = new List<object>();
        foreach (Part other in part.symmetryCounterparts) if (Exists(other) && editorIds.TryGetValue(other, out uint sid)) counterparts.Add(sid);
        parts.Add(new Dictionary<string, object> {
          ["rot"] = new List<object> { (double)q.x, (double)q.y, (double)q.z, (double)q.w },
          ["att_pos"] = new List<object> { (double)part.attPos.x, (double)part.attPos.y, (double)part.attPos.z },
          ["symmetry_ids"] = counterparts,
          ["children"] = part.children.Count,
          ["id"] = editorIds.TryGetValue(part, out uint id) ? id : 0u,
          ["persistent_id"] = part.persistentId,
          ["name"] = part.partInfo != null ? part.partInfo.name : part.name,
          ["parent"] = part.parent != null && editorIds.TryGetValue(part.parent, out uint parent) ? parent : 0u,
          ["loose"] = i >= craft,
          ["surface"] = part.parent != null && part.attachMode == AttachModes.SRF_ATTACH,
          ["symmetry"] = symmetry,
          ["modules"] = part.Modules.Count,
          ["y"] = (double)part.transform.position.y,
          ["x"] = (double)part.transform.position.x,
          ["z"] = (double)part.transform.position.z,
        });
      }
      result["parts"] = parts;
      int dead = 0;
      foreach (Part part in editor.ship.parts) if (!Exists(part)) dead++;
      result["ship_parts"] = editor.ship.parts.Count;
      result["ship_parts_destroyed"] = dead;
      result["craft_parts"] = craft;
      StageManager stages = StageManager.Instance;
      var anchor = stages != null ? HarmonyLib.AccessTools.Field(typeof(StageManager), "mainListAnchor")?.GetValue(stages) as Component : null;
      result["stock_staging_shown"] = anchor != null && anchor.gameObject.activeInHierarchy;
      result["stock_stages"] = stages != null && stages.Stages != null ? stages.Stages.Count : 0;
      return result;
    }

    // The parts the parts list offers: what its filters let through.
    static object HookEditorPartList() {
      EditorPartList list = EditorPartList.Instance;
      if (list == null) throw new InvalidOperationException("no parts list");
      var names = new List<object>();
      foreach (AvailablePart part in list.ExcludeFilters.GetFilteredList(PartLoader.LoadedPartsList))
        if (part != null && part.category != PartCategories.none) names.Add(part.name);
      return names;
    }

    // Stock renders a picture of every part that is picked up (for the
    // cargo icon). The null graphics device the headless game runs on
    // cannot, and has been seen to take the process down trying: under
    // -batchmode the picture is a blank one.
    static bool snapshotsOff;
    static void WithoutPartSnapshots() {
      if (snapshotsOff || !Application.isBatchMode) return;
      snapshotsOff = true;
      var harmony = new HarmonyLib.Harmony(Patches.HarmonyId + ".testhooks");
      var prefix = new HarmonyLib.HarmonyMethod(typeof(NovaClient).GetMethod(nameof(BlankSnapshot), BindingFlags.Static | BindingFlags.NonPublic));
      foreach (MethodInfo method in typeof(CraftThumbnail).GetMethods(BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic))
        if (method.Name == "TakePartSnapshot") harmony.Patch(method, prefix);
    }

    static bool BlankSnapshot(ref Texture2D __result, ref string fullFileName) {
      __result = new Texture2D(4, 4);
      fullFileName = "";
      return false;
    }

    // Click a part in the parts list: with an empty editor it becomes the
    // craft's root, otherwise it is held.
    object HookEditorPick(Dictionary<string, object> args) {
      EditorLogic editor = Editor();
      string name = Text(args, "part", "");
      AvailablePart info = PartLoader.getPartInfoByName(name);
      if (info == null) throw new ArgumentException("KSP has no part '" + name + "'");
      if (EditorLogic.SelectedPart != null) throw new InvalidOperationException("a part is already held");
      WithoutPartSnapshots();
      editor.SpawnPart(info);
      return true;
    }

    void SetSymmetry(EditorLogic editor, int count) {
      int mode = Math.Max(0, count - 1);
      editor.symmetryMethod = SymmetryMethod.Radial;
      if (editor.symmetryMode == mode) return;
      editor.symmetryMode = mode;
      GameEvents.onEditorSymmetryModeChange.Fire(mode);
      try {
        EditorCall("SetSymState");
      } catch (Exception e) {
        Log.Warn("test hook: SetSymState: " + (e.InnerException ?? e).Message);
      }
    }

    // Click the held part onto another: on one of its stack nodes, or on
    // its surface. `symmetry` is the number of copies placed (1: no
    // symmetry), radial.
    object HookEditorAttach(Dictionary<string, object> args) {
      EditorLogic editor = Editor();
      Part held = EditorLogic.SelectedPart;
      if (!Exists(held)) throw new InvalidOperationException("no part is held");
      Part parent = EditorPartById(Id(args, "parent"));
      if (!editor.ship.Contains(parent)) throw new ArgumentException("the parent is not part of the craft");
      SetSymmetry(editor, (int)Number(args, "symmetry", 1));

      // What st_place's update does each frame, with the pointer's answer
      // supplied.
      held.transform.rotation = editor.vesselRotation * held.initRotation * held.attRotation;
      object attachment;
      if (Flag(args, "surface")) {
        if (held.srfAttachNode == null || held.attachRules == null || !held.attachRules.srfAttach) throw new ArgumentException(held.partInfo.name + " does not attach to a surface");
        if (parent.attachRules == null || !parent.attachRules.allowSrfAttach) throw new ArgumentException(parent.partInfo.name + " takes no surface attachment");
        Vector3 up = parent.transform.up;
        // Which side of the parent: `angle` round its axis from its own
        // right; or, for a parent that itself sits on the side of another
        // part, `away`: the side facing away from that part.
        Vector3 outward = Quaternion.AngleAxis((float)Number(args, "angle", 0), up) * parent.transform.right;
        if (Flag(args, "away") && parent.parent != null) {
          up = parent.parent.transform.up;
          outward = Vector3.ProjectOnPlane(parent.transform.position - parent.parent.transform.position, up).normalized;
        }
        Vector3 from = parent.transform.position + up * (float)Number(args, "height", 0) + outward * 30f;
        var ray = new Ray(from, -outward);
        Physics.SyncTransforms();
        bool found = false;
        RaycastHit hit = default(RaycastHit);
        int tried = 0;
        foreach (Collider collider in parent.GetComponentsInChildren<Collider>()) {
          if (!collider.enabled || collider.GetComponentInParent<Part>() != parent) continue;
          tried++;
          if (collider.Raycast(ray, out RaycastHit h, 60f) && (!found || h.distance < hit.distance)) {
            hit = h;
            found = true;
          }
        }
        if (!found) throw new InvalidOperationException("the ray from " + from + " along " + (-outward) + " did not meet any of " + parent.partInfo.name + "'s " + tried + " collider(s) at " + parent.transform.position);
        held.attachMode = AttachModes.SRF_ATTACH;
        held.srfAttachNode.srfAttachMeshName = hit.collider.name;
        Quaternion rotation = Quaternion.LookRotation(hit.normal, parent.transform.rotation * Vector3.up) * Quaternion.LookRotation(held.srfAttachNode.orientation, Vector3.up);
        Vector3 position = hit.point - rotation * held.attRotation * held.srfAttachNode.position;
        attachment = NewAttachment(held, parent, true, AttachModes.SRF_ATTACH, held.srfAttachNode, null, position, rotation);
      } else {
        AttachNode mine = held.FindAttachNode(Text(args, "child_node", "top"));
        AttachNode theirs = parent.FindAttachNode(Text(args, "node", "bottom"));
        if (mine == null || theirs == null) throw new ArgumentException("no such attach node");
        if (theirs.attachedPart != null) throw new ArgumentException("the parent's node is taken");
        Vector3 d1 = held.transform.TransformDirection(mine.orientation).normalized;
        Vector3 d2 = parent.transform.TransformDirection(theirs.orientation).normalized;
        Quaternion stack = Quaternion.FromToRotation(d1, -d2);
        EditorField("stackRotation").SetValue(editor, stack);
        Quaternion rotation = stack * editor.vesselRotation;
        Vector3 position = parent.transform.TransformPoint(theirs.position + theirs.offset) - rotation * held.attRotation * mine.position;
        held.attachMode = AttachModes.STACK;
        attachment = NewAttachment(held, parent, true, AttachModes.STACK, mine, theirs, position, rotation);
      }
      Type t = AttachmentType;
      var rot = (Quaternion)t.GetField("rotation").GetValue(attachment);
      var pos = (Vector3)t.GetField("position").GetValue(attachment);
      held.attRotation0 = rot;
      held.attPos0 = pos;
      held.transform.rotation = rot * held.attRotation;
      held.transform.position = pos;
      if (held.potentialParent != null && held.potentialParent != parent) {
        EditorCall("deleteSymmetryParts");
        EditorCall("wipeSymmetry", held);
      }
      held.potentialParent = parent;
      EditorField("attachment").SetValue(editor, attachment);

      // Twice: where stock changes the symmetry mode to suit the parent it
      // settles on the next frame.
      EditorCall("createSymmetry", editor.symmetryMode, attachment);
      EditorCall("createSymmetry", editor.symmetryMode, attachment);
      EditorField("cPartAttachments").SetValue(editor, EditorCall("CheckSymPartsAttach", attachment));
      int counterparts = held.symmetryCounterparts.Count;
      // The click.
      EditorRun("on_partAttached");
      if (!editor.ship.Contains(held)) throw new InvalidOperationException("stock did not attach the part (editor state " + editor.currentStateName + ")");
      return counterparts + 1;
    }

    // Click a part of the craft: it comes off with everything on it, held.
    object HookEditorDetach(Dictionary<string, object> args) {
      EditorLogic editor = Editor();
      if (EditorLogic.SelectedPart != null) throw new InvalidOperationException("a part is already held");
      Part part = EditorPartById(Id(args, "part"));
      WithoutPartSnapshots();
      EditorField("selectedPart").SetValue(editor, part);
      editor.selPartGrabOffset = Vector3.zero;
      EditorCall("CenterDragPlane", part.transform.position);
      EditorRun("on_partPicked");
      return true;
    }

    // Click in empty space: the held part is put down, unattached.
    object HookEditorDrop() {
      EditorLogic editor = Editor();
      Part held = EditorLogic.SelectedPart;
      if (!Exists(held)) throw new InvalidOperationException("no part is held");
      EditorField("attachment").SetValue(editor, NewAttachment(held, null, false, held.attachMode, null, null, held.transform.position, held.transform.rotation));
      if (held == EditorLogic.RootPart) editor.SetBackup();
      EditorRun("on_partDropped");
      return true;
    }

    // Alt-click on a part of the craft: stock copies it, with everything on
    // it, and the copy is held. The pointer's answer (which part) is
    // supplied; the copying is stock's own on_partCopied.
    object HookEditorCopy(Dictionary<string, object> args) {
      EditorLogic editor = Editor();
      if (EditorLogic.SelectedPart != null) throw new InvalidOperationException("a part is already held");
      Part part = EditorPartById(Id(args, "part"));
      if (part == EditorLogic.RootPart) throw new ArgumentException("stock does not copy the root part");
      WithoutPartSnapshots();
      EditorField("selectedPart").SetValue(editor, part);
      EditorRun("on_partCopied");
      Part copy = EditorLogic.SelectedPart;
      if (!Exists(copy) || copy == part) throw new InvalidOperationException("stock did not copy the part (editor state " + editor.currentStateName + ")");
      return true;
    }

    // The root tool: another part of the craft becomes its root. The tree
    // is turned by stock's own EditorReRootUtil.MakeRoot; the pointer work
    // round it (pick the craft up, click the new root, put it down) is not
    // gone through.
    object HookEditorReroot(Dictionary<string, object> args) {
      EditorLogic editor = Editor();
      Part part = EditorPartById(Id(args, "part"));
      Part root = EditorLogic.RootPart;
      if (!editor.ship.Contains(part) || part == root) throw new ArgumentException("not a part of the craft other than its root");
      if (!EditorReRootUtil.MakeRoot(part, root)) throw new InvalidOperationException("stock would not make " + part.partInfo.name + " the root");
      EditorField("rootPart").SetValue(editor, part);
      // Stock lists a craft root first.
      editor.ship.parts.Remove(part);
      editor.ship.parts.Insert(0, part);
      GameEvents.onEditorPartEvent.Fire(ConstructionEventType.PartRootSelected, part);
      editor.SetBackup();
      return true;
    }

    // The offset and rotate tools on a part of the craft: stock's own tool
    // states and gizmo callbacks, with the gizmo's handle moved by the
    // amount a drag would have moved it.
    object HookEditorTweak(Dictionary<string, object> args, bool rotate) {
      EditorLogic editor = Editor();
      if (EditorLogic.SelectedPart != null) throw new InvalidOperationException("a part is held");
      Part part = EditorPartById(Id(args, "part"));
      if (!editor.ship.Contains(part)) throw new ArgumentException("not a part of the craft");
      EditorField("selectedPart").SetValue(editor, part);
      EditorRun(rotate ? "on_goToModeRotate" : "on_goToModeOffset");
      string state = editor.currentStateName;
      if (state != (rotate ? "st_rotate_tweak" : "st_offset_tweak")) throw new InvalidOperationException("stock's editor went to " + state);
      if (rotate) {
        var gizmo = (Component)EditorField("gizmoRotate").GetValue(editor);
        Vector3 axis = new Vector3((float)Number(args, "ax", 0), (float)Number(args, "ay", 1), (float)Number(args, "az", 0)).normalized;
        Quaternion turn = Quaternion.AngleAxis((float)Number(args, "angle", 0), axis);
        gizmo.transform.rotation = turn * gizmo.transform.rotation;
        EditorCall("onRotateGizmoUpdate", turn);
        EditorCall("onRotateGizmoUpdated", turn);
      } else {
        var gizmo = (Component)EditorField("gizmoOffset").GetValue(editor);
        var by = new Vector3((float)Number(args, "dx", 0), (float)Number(args, "dy", 0), (float)Number(args, "dz", 0));
        gizmo.transform.position += by;
        EditorCall("onOffsetGizmoUpdate", by);
        EditorCall("onOffsetGizmoUpdated", by);
      }
      // Back to the place tool, nothing held.
      EditorField("selectedPart").SetValue(editor, null);
      EditorRun("on_goToModePlace");
      return editor.currentStateName;
    }

    // Stock's Save button, past its dialogs: the name field's craft is
    // saved (EditorLogic.onSaveConfirm, which ends in the patched
    // ShipConstruction.SaveShipToPath).
    object HookEditorSave(Dictionary<string, object> args) {
      EditorLogic editor = Editor();
      string name = Text(args, "name", "");
      if (name != "") {
        editor.shipNameField.text = name;
        editor.ship.shipName = name;
      }
      editorLastSave = "";
      EditorCall("onSaveConfirm");
      return true;
    }

    // Stock's New button, past its confirmation dialog.
    object HookEditorNew() {
      Editor();
      EditorCall("OnNewShipConfirm");
      return true;
    }

    // What Nova's craft list does: ask the server to open a craft file.
    string editorOpenResult = "";
    object HookEditorOpen(Dictionary<string, object> args) {
      Editor();
      editorOpenResult = "";
      EditorOpenCraft(Text(args, "name", ""), result => editorOpenResult = result.Status + " " + result.Message);
      return true;
    }

    // Drop the held part on the parts list: it is deleted.
    object HookEditorDelete() {
      EditorLogic editor = Editor();
      if (EditorLogic.SelectedPart == null) throw new InvalidOperationException("no part is held");
      // st_place.OnLeave reads the attachment.
      Part held = EditorLogic.SelectedPart;
      EditorField("attachment").SetValue(editor, NewAttachment(held, null, false, held.attachMode, null, null, held.transform.position, held.transform.rotation));
      editor.DestroySelectedPart();
      return true;
    }
  }
}
