using System;
using System.Collections.Generic;
using KSP.UI.Screens;
using UnityEngine;
using P = Nova.Protocol.Control;
using S = Nova.Core.Persistence.Protos;

namespace Nova.Client {

  // The editor (docs/architecture.md §9; proto/nova_control.proto, "The
  // editor"). The craft being built is a document on the server. Assembly
  // stays in stock's editor, and this is the whole of the client's part in
  // it:
  //
  // - After every change the editor makes, it sends the structure the
  //   editor then holds (StructureChanged): the craft, and the subtrees the
  //   player has pulled off and holds or has put down. Never a difference,
  //   and nothing about staging or configuration, which only the server has.
  // - It writes the part ids the server answers with into
  //   Part.persistentId (D18). A part is known to the server by the id this
  //   keeps for the Part object, whatever stock does to persistentId.
  // - Stock's launch button asks the server to launch the document.
  // - The parts list shows only parts Nova has a definition for, and
  //   stock's staging stack is not shown: staging is the server's, drawn by
  //   Nova's UI from the EDITOR_CRAFT topic.
  //
  // One report is in flight at a time: a part created by a change has no id
  // until that change's report is answered, and a second report naming it
  // "new" again would have the server replace the ids it had just minted.
  public sealed partial class NovaClient {
    // The server's id for each Part object of the editor.
    readonly Dictionary<Part, uint> editorIds = new Dictionary<Part, uint>();
    // The ids the server has given in this document.
    readonly HashSet<uint> editorGranted = new HashSet<uint>();
    // A persistentId stock gave a part, to the server's id for that part:
    // how a part stock rebuilds from one of its own snapshots (undo, the
    // editor reloading its craft after a revert) is recognised when the
    // snapshot was taken before the server had answered.
    readonly Dictionary<uint, uint> editorAliases = new Dictionary<uint, uint>();

    bool editorHooked;
    bool editorStarted;
    bool editorDirty;
    bool editorNewCraftPending;
    // The parts of the report in flight, in its order; null when none is.
    List<Part> editorInFlight;
    // The launch site the player asked to launch to, until the document is
    // in line with the editor and the launch can be asked for.
    string editorLaunchSite;
    int editorReports;
    ulong editorRevision;
    string editorLastRefusal = "";

    void SubscribeEditor() {
      if (editorHooked) return;
      editorHooked = true;
      GameEvents.onEditorStarted.Add(OnEditorStarted);
      GameEvents.onEditorRestart.Add(MarkEditorDirty);
      GameEvents.onEditorShipModified.Add(OnEditorShip);
      GameEvents.onEditorUndo.Add(OnEditorShip);
      GameEvents.onEditorRedo.Add(OnEditorShip);
      GameEvents.onEditorPodDeleted.Add(MarkEditorDirty);
      GameEvents.onEditorPartEvent.Add(OnEditorPartEvent);
      GameEvents.onPartPersistentIdChanged.Add(OnPartIdChanged);
      GameEvents.onGameSceneLoadRequested.Add(OnLeavingScene);
    }

    void MarkEditorDirty() => editorDirty = true;
    void OnEditorShip(ShipConstruct ship) => editorDirty = true;

    void OnEditorPartEvent(ConstructionEventType type, Part part) {
      // Fired every frame while a part is dragged or a gizmo is held: the
      // structure has not changed until the gesture ends.
      if (type == ConstructionEventType.PartDragging || type == ConstructionEventType.PartOffsetting || type == ConstructionEventType.PartRotating) return;
      editorDirty = true;
    }

    // Stock gave a part another persistentId (it does when it rebuilds a
    // craft whose ids it thinks are taken). The part is the same part.
    void OnPartIdChanged(uint vessel, uint from, uint to) {
      if (!HighLogic.LoadedSceneIsEditor) return;
      uint known = editorGranted.Contains(from) ? from : editorAliases.TryGetValue(from, out uint a) ? a : 0;
      if (known != 0) editorAliases[to] = known;
    }

    void OnLeavingScene(GameScenes next) {
      if (!HighLogic.LoadedSceneIsEditor) return;
      editorStarted = false;
      editorInFlight = null;
      editorDirty = false;
      editorIds.Clear();
    }

    // The editor's scene is up. Empty: a new document. Holding a craft
    // (stock reloaded the one that was launched, after a revert to the
    // editor): the server has that document, and the first report puts the
    // two side by side.
    void OnEditorStarted() {
      if (!Active) return;
      editorStarted = true;
      editorInFlight = null;
      editorLaunchSite = null;
      editorIds.Clear();
      EditorLogic editor = EditorLogic.fetch;
      bool empty = editor == null || editor.ship == null || editor.ship.parts.Count == 0;
      if (empty) {
        editorGranted.Clear();
        editorAliases.Clear();
        editorNewCraftPending = true;
        Send("new_craft", new P.Command { NewCraft = new P.NewCraft() }, result => {
          editorNewCraftPending = false;
          if (result.Editor != null) editorRevision = result.Editor.Revision;
        });
      }
      editorDirty = true;
      HideUndefinedParts();
      HideStockStaging();
      Log.Info("the editor started " + (empty ? "empty: a new craft document" : "with the craft that was launched (" + editor.ship.parts.Count + " parts)"));
    }

    // ---- What the editor shows ---------------------------------------------

    public const string PartFilterId = "NovaDefined";

    // Nothing has an identity in Nova unless it has been designed: a part
    // with no definition is not offered.
    void HideUndefinedParts() {
      EditorPartList list = EditorPartList.Instance;
      if (list == null) return;
      var defined = new HashSet<string>(Install.Simulated);
      list.ExcludeFilters.RemoveFilter(PartFilterId);
      list.ExcludeFilters.AddFilter(new EditorPartListFilter<AvailablePart>(PartFilterId, part => defined.Contains(part.name)));
      list.Refresh();
    }

    // Stock's staging stack has nothing of Nova's in it (no part Nova
    // simulates has a stock staging icon) and is not the surface staging is
    // edited on. Its list is switched off; StageManager itself is left
    // alone. Patches.ShowHideStageStack keeps stock from showing it again.
    static void HideStockStaging() {
      StageManager stages = StageManager.Instance;
      if (stages == null) return;
      var anchor = HarmonyLib.AccessTools.Field(typeof(StageManager), "mainListAnchor")?.GetValue(stages) as Component;
      if (anchor != null) anchor.gameObject.SetActive(false);
    }

    // ---- Reporting the structure -------------------------------------------

    // Called every frame in the editor.
    void SyncEditor() {
      if (!Active || !editorStarted || !HighLogic.LoadedSceneIsEditor || EditorLogic.fetch == null) return;
      if (editorNewCraftPending || editorInFlight != null) return;
      if (editorDirty) {
        editorDirty = false;
        SendStructure();
        return;
      }
      if (editorLaunchSite != null) {
        string site = editorLaunchSite;
        editorLaunchSite = null;
        LaunchDocument(site);
      }
    }

    static bool Exists(Part part) => part != null && part.gameObject != null;

    static void Walk(Part part, List<Part> into) {
      if (!Exists(part)) return;
      into.Add(part);
      foreach (Part child in part.children) Walk(child, into);
    }

    // Every loose subtree: what the player holds, and what was put down
    // unattached. Not the translucent copies stock shows for the other
    // sides of a symmetric placement while it is still being placed: those
    // exist only until the click.
    static List<Part> LooseRoots(EditorLogic editor) {
      var roots = new List<Part>();
      Part held = EditorLogic.SelectedPart;
      if (Exists(held) && held.parent == null && !editor.ship.Contains(held)) roots.Add(held);
      foreach (Part part in Part.allParts) {
        if (!Exists(part) || part.parent != null || !part.frozen || editor.ship.Contains(part) || part == held) continue;
        if (Exists(held) && held.symmetryCounterparts.Contains(part)) continue;
        roots.Add(part);
      }
      return roots;
    }

    uint ClaimedId(Part part) {
      if (editorIds.TryGetValue(part, out uint id)) return id;
      if (editorGranted.Contains(part.persistentId)) return part.persistentId;
      return editorAliases.TryGetValue(part.persistentId, out uint alias) ? alias : 0;
    }

    static S.Vec3 Vec(Vector3 v) => new S.Vec3 { X = v.x, Y = v.y, Z = v.z };

    static int NodeIndex(Part part, AttachNode node) {
      if (node == null || part.partInfo == null || part.partInfo.partPrefab == null) return -1;
      return part.partInfo.partPrefab.attachNodes.FindIndex(n => n.id == node.id);
    }

    static S.Attachment Attachment(Part part) {
      Part parent = part.parent;
      if (parent == null) return null;
      AttachNode mine = part.FindAttachNodeByPart(parent);
      AttachNode theirs = parent.FindAttachNodeByPart(part);
      bool surface = part.attachMode == AttachModes.SRF_ATTACH || mine == null || mine == part.srfAttachNode;
      var attachment = new S.Attachment {
        ParentNodeIndex = surface ? -1 : NodeIndex(parent, theirs),
        ChildNodeIndex = surface ? -1 : NodeIndex(part, mine),
      };
      if (surface) {
        // Where on the parent, and facing which way, in the parent's axes.
        attachment.SrfAttachPos = Vec(parent.transform.InverseTransformPoint(part.transform.position));
        Vector3 outward = part.srfAttachNode != null ? part.transform.TransformDirection(part.srfAttachNode.orientation) : part.transform.position - parent.transform.position;
        attachment.SrfAttachNormal = Vec(parent.transform.InverseTransformDirection(-outward).normalized);
      }
      return attachment;
    }

    // Height of the craft root's origin above the lowest point of any
    // collider of the craft: where stock would rest it on the ground
    // (ShipConstruction.PutShipToGround reads the same bounds).
    static double RootHeight(Part root, List<Part> craft) {
      Physics.SyncTransforms();
      float lowest = float.MaxValue;
      foreach (Part part in craft) {
        foreach (Collider collider in part.GetComponentsInChildren<Collider>()) {
          if (!collider.enabled || collider.gameObject.layer == 21) continue;
          lowest = Mathf.Min(lowest, collider.bounds.min.y);
        }
      }
      if (lowest == float.MaxValue) return 0.0;
      float height = root.transform.position.y - lowest;
      return float.IsNaN(height) || float.IsInfinity(height) || height < 0f ? 0.0 : height;
    }

    void SendStructure() {
      EditorLogic editor = EditorLogic.fetch;
      var parts = new List<Part>();
      var treeRoot = new List<Part>();
      var report = new P.StructureChanged { Name = editor.ship.shipName ?? "" };

      Part root = EditorLogic.RootPart;
      int craftCount = 0;
      if (Exists(root) && editor.ship.Contains(root)) {
        Walk(root, parts);
        craftCount = parts.Count;
        for (int i = 0; i < craftCount; i++) treeRoot.Add(root);
        report.RootHeight = RootHeight(root, parts);
      }
      foreach (Part loose in LooseRoots(editor)) {
        int before = parts.Count;
        Walk(loose, parts);
        for (int i = before; i < parts.Count; i++) treeRoot.Add(loose);
      }

      var index = new Dictionary<Part, int>();
      for (int i = 0; i < parts.Count; i++) index[parts[i]] = i;
      for (int i = 0; i < parts.Count; i++) {
        Part part = parts[i];
        // The id is the server's whatever stock has done to the field.
        if (editorIds.TryGetValue(part, out uint mine) && part.persistentId != mine) SetPartId(part, mine);
        var symmetry = new List<uint>();
        foreach (Part other in part.symmetryCounterparts)
          if (other != null && index.TryGetValue(other, out int at) && at != i) symmetry.Add((uint)at);
        bool isRoot = part.parent == null || !index.ContainsKey(part.parent);
        Quaternion r = part.transform.rotation;
        report.Parts.Add(new P.EditorPart {
          Id = ClaimedId(part),
          PartName = part.partInfo != null ? part.partInfo.name : part.name,
          Parent = isRoot ? -1 : index[part.parent],
          Loose = isRoot && i >= craftCount,
          Position = Vec(part.transform.position - treeRoot[i].transform.position),
          Rotation = new S.Quat { X = r.x, Y = r.y, Z = r.z, W = r.w },
          Attachment = isRoot ? null : Attachment(part),
          Symmetries = symmetry.ToArray(),
          Mirror = part.symMethod == SymmetryMethod.Mirror,
        });
      }

      editorInFlight = parts;
      editorReports++;
      Send("structure_changed", new P.Command { StructureChanged = report }, result => OnStructureAnswer(parts, result));
    }

    void OnStructureAnswer(List<Part> parts, P.CommandResult result) {
      if (editorInFlight == parts) editorInFlight = null;
      if (result.Status != P.Status.StatusOk || result.Editor == null || result.Editor.PartIds == null && parts.Count > 0) {
        editorLastRefusal = result.Status + " " + result.Message;
        Log.Error("the server did not take the editor's structure: " + result.Status + " " + result.Message);
        return;
      }
      editorRevision = result.Editor.Revision;
      uint[] ids = result.Editor.PartIds ?? new uint[0];
      if (ids.Length != parts.Count) {
        Log.Error("the server answered " + ids.Length + " part ids for a report of " + parts.Count + " parts");
        return;
      }
      for (int i = 0; i < parts.Count; i++) {
        Part part = parts[i];
        editorGranted.Add(ids[i]);
        if (!Exists(part)) continue;
        editorIds[part] = ids[i];
        if (part.persistentId != ids[i]) {
          editorAliases[part.persistentId] = ids[i];
          SetPartId(part, ids[i]);
        }
      }
    }

    // Write the server's id into KSP's own id field, and into the table
    // stock checks ids against, so that it neither gives the id to another
    // part nor takes it from this one.
    static void SetPartId(Part part, uint id) {
      uint old = part.persistentId;
      if (FlightGlobals.PersistentLoadedPartIds != null) {
        if (FlightGlobals.PersistentLoadedPartIds.TryGetValue(old, out Part holder) && holder == part) FlightGlobals.PersistentLoadedPartIds.Remove(old);
        FlightGlobals.PersistentLoadedPartIds.Add(id, part);
      }
      part.persistentId = id;
    }

    // ---- Launch ------------------------------------------------------------

    // Stock's launch button (Patches.EditorLaunch). The launch is asked for
    // once the document is in line with what the editor holds.
    internal void LaunchFromEditor(string site) {
      editorLaunchSite = string.IsNullOrEmpty(site) ? "LaunchPad" : site;
      editorDirty = true;
      Log.Info("launch to " + editorLaunchSite + " asked for in the editor; requesting it from the server");
    }

    void LaunchDocument(string site) {
      EditorLogic editor = EditorLogic.fetch;
      // STAND-IN for rebuilding the editor's craft from the document (the
      // client cannot yet): stock's own in-memory snapshot of the craft,
      // taken now that every part carries the server's id, is what the
      // editor reloads if the player reverts to it.
      try {
        launchedCraft = editor.ship.SaveShip();
      } catch (Exception e) {
        launchedCraft = null;
        Log.Warn("could not keep the craft for a revert to the editor: " + e.Message);
      }
      launchRequestedAt = Time.realtimeSinceStartup;
      Send("launch", new P.Command { Launch = new P.Launch { Craft = "", Site = site } }, result => {
        if (result.Status != P.Status.StatusOk) Tell("Cannot launch: " + result.Message);
      });
    }

    // Stock's snapshot of the craft that was last launched from the editor
    // (see LaunchDocument).
    ConfigNode launchedCraft;

    // How the editor scene starts (ChangeScene): on a timeline KSP was not
    // on (a revert to the editor) with the craft that was launched, which
    // the document restored there is; otherwise empty. Called twice round
    // Game.Start, which reads the start-up mode and forgets stock's cached
    // craft.
    void PrepareEditorStart(Game game, bool newTimeline, bool started) {
      bool reload = newTimeline && launchedCraft != null;
      if (!started) game.Parameters.Editor.startUpMode = (int)(reload ? EditorDriver.StartupBehaviours.LOAD_FROM_CACHE : EditorDriver.StartupBehaviours.START_CLEAN);
      else ShipConstruction.ShipConfig = reload ? launchedCraft : null;
    }
  }
}
