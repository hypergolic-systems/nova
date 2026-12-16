using System;
using System.Collections.Generic;
using KSP.UI.Screens;
using UnityEngine;
using P = Nova.Protocol.Control;
using S = Nova.Core.Persistence.Protos;

namespace Nova.Client {

  // The editor (specs/architecture.md §9; proto/nova_control.proto, "The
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
  // - What the editor holds when the server says so is the server's to
  //   say (SetEditorCraft): as the scene is entered (empty, or the craft of
  //   a reverted launch), a new craft, a craft file opened, an undo, a
  //   redo. The craft is built by stock's own craft loader from a craft
  //   node written from the directive (CraftNode), as a vessel is built
  //   from a VESSEL node in flight.
  // - Stock's undo and redo keys, its New and Save buttons ask the server
  //   (Patches, F); its Load button and craft browser are not shown, nor is
  //   the rest of its toolbar: Nova's UI draws the editor's toolbar, and
  //   what it asks of KSP comes as the EditorAction directive
  //   (EditorActions.cs).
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

    // A part stock made as a copy of another, to that other part, until
    // the copy has an id of its own.
    readonly Dictionary<Part, Part> editorCopies = new Dictionary<Part, Part>();

    // Stock copied `original` as `copy`, with everything on it: the two
    // trees are the same shape, part for part.
    internal void NoteCopy(Part copy, Part original) {
      if (copy == null || original == null || copy == original) return;
      editorCopies[copy] = original;
      int n = Math.Min(copy.children.Count, original.children.Count);
      for (int i = 0; i < n; i++) NoteCopy(copy.children[i], original.children[i]);
    }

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
    // SetEditorCraft.directive of the last directive the editor took up
    // (held, kept, or started the scene with): each report says it is
    // based on it (StructureChanged.based_on), and the server sets aside a
    // report based on an older one.
    uint editorHeldDirective;
    string editorLastRefusal = "";
    // What the server last said the editor is to hold, until it holds it.
    P.SetEditorCraft editorWanted;
    // The craft stock's editor is starting with (its craft loader was given
    // the node of this directive): its parts take their ids from it.
    P.SetEditorCraft editorStartingWith;
    // Counted for the tests: crafts built from a directive, and directives
    // the editor already held.
    int editorRebuilds;
    int editorKept;
    // Reports the server set aside as based on an older directive.
    int editorSuperseded;
    // A command on the document (undo, redo, new, open, save) is with the
    // server.
    int editorCommandsInFlight;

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
      // What the editor was to hold is of no interest to another scene.
      if (next != GameScenes.EDITOR) {
        editorWanted = null;
        Shapes.Clear();
      }
      pendingCraftSave = null;
      editorStarted = false;
      editorInFlight = null;
      editorDirty = false;
      editorIds.Clear();
    }

    // The server said what the editor is to hold. It is made to at the
    // next frame the editor is up and no report is in flight (SyncEditor),
    // or as the scene starts (PrepareEditorStart).
    void OnSetEditorCraft(P.SetEditorCraft craft) {
      editorWanted = craft;
      var shapes = new List<P.PartShape>();
      foreach (P.EditorPart part in craft.Parts)
        if (part.Shape != null) shapes.Add(part.Shape);
      Shapes.Set(shapes);
    }

    // The server says these parts of the editor have these shapes now: the
    // parts draw them (NovaShapeModule). Nothing else changes.
    void OnEditorShapes(P.EditorShapes shapes) => Shapes.Set(shapes.Shapes);

    // The editor's scene is up, or stock has started its editor over with
    // another craft (a load). What it holds is what the server said: the
    // craft stock's loader built from the directive's node takes its ids
    // from the directive.
    void OnEditorStarted() {
      if (!Active) return;
      editorStarted = true;
      editorInFlight = null;
      editorLaunchSite = null;
      editorIds.Clear();
      editorGranted.Clear();
      editorAliases.Clear();
      editorCopies.Clear();
      EditorLogic editor = EditorLogic.fetch;
      int count = editor == null || editor.ship == null ? 0 : editor.ship.parts.Count;
      if (editorStartingWith != null) {
        AdoptLoadedCraft(editor, editorStartingWith);
        editorStartingWith = null;
      } else if (count > 0) {
        Log.Warn("the editor started with a craft of " + count + " part(s) the server did not give it; it is reported as new");
      }
      editorDirty = true;
      HideUndefinedParts();
      HideStockStaging();
      HideStockCraftFiles();
      HideStockToolbar();
      HideStockPartsList();
      Log.Info("the editor started " + (count == 0 ? "empty" : "with the server's craft (" + count + " parts)"));
    }

    // ---- What the editor shows ---------------------------------------------

    public const string PartFilterId = "NovaDefined";

    // The names of the parts the editor offers (the NovaDefined filter's
    // set), read-only, for Nova.Client.Dragonglass's pictures of them.
    public static IReadOnlyList<string> DefinedParts => Install.Simulated;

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
    // edited or shown on: Nova's UI draws the server's staging, in the
    // editor and in flight. Its list is switched off; StageManager itself
    // is left alone. Patches.ShowHideStageStack keeps stock from showing it
    // again.
    static void HideStockStaging() {
      StageManager stages = StageManager.Instance;
      if (stages == null) return;
      var anchor = HarmonyLib.AccessTools.Field(typeof(StageManager), "mainListAnchor")?.GetValue(stages) as Component;
      if (anchor != null) anchor.gameObject.SetActive(false);
    }

    // Craft files are the server's. Stock's Load button opens stock's
    // browser of .craft files, of which there are none: it is switched off
    // outright, besides being on the toolbar Nova's replaces
    // (HideStockToolbar, EditorActions.cs). A craft is opened from Nova's
    // own list (the CRAFT_FILES topic).
    static void HideStockCraftFiles() {
      EditorLogic editor = EditorLogic.fetch;
      if (editor == null) return;
      if (editor.loadBtn != null) editor.loadBtn.gameObject.SetActive(false);
      var steam = HarmonyLib.AccessTools.Field(typeof(EditorLogic), "steamBtn")?.GetValue(editor) as Component;
      if (steam != null) steam.gameObject.SetActive(false);
    }

    // ---- Reporting the structure -------------------------------------------

    // Called every frame in the editor.
    void SyncEditor() {
      if (!Active || !editorStarted || !HighLogic.LoadedSceneIsEditor || EditorLogic.fetch == null) return;
      if (editorNewCraftPending || editorInFlight != null || editorCommandsInFlight > 0) return;
      if (editorWanted != null) {
        P.SetEditorCraft wanted = editorWanted;
        editorWanted = null;
        try {
          HoldCraft(wanted);
        } catch (Exception e) {
          Log.Error("could not make the editor hold the server's craft: " + (e.InnerException ?? e));
        }
        // What it now holds is reported, as after any change.
        editorDirty = true;
        return;
      }
      if (editorDirty) {
        editorDirty = false;
        SendStructure();
        return;
      }
      if (pendingCraftSave != null) {
        SaveCraftWhenSynced();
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
      var report = new P.StructureChanged { Name = ShipName(editor), Description = ShipDescription(editor), BasedOn = editorHeldDirective };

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

      if (craftCount > 0) report.RootPosition = Vec(root.transform.position);
      var index = new Dictionary<Part, int>();
      for (int i = 0; i < parts.Count; i++) index[parts[i]] = i;
      // The ids that Part objects of this report are known to hold. A part
      // with no id of its own that claims one of these (through the
      // persistentId stock copied onto it) is a copy of that part: an
      // Alt-click, or a symmetry counterpart.
      var held = new HashSet<uint>();
      foreach (Part part in parts) if (editorIds.TryGetValue(part, out uint own)) held.Add(own);
      for (int i = 0; i < parts.Count; i++) {
        Part part = parts[i];
        // The id is the server's whatever stock has done to the field.
        if (editorIds.TryGetValue(part, out uint mine) && part.persistentId != mine) SetPartId(part, mine);
        uint claimed = ClaimedId(part);
        bool copy = mine == 0 && claimed != 0 && held.Contains(claimed);
        // What stock said it copied the part from, where it said.
        if (mine == 0 && editorCopies.TryGetValue(part, out Part source) && Exists(source) && editorIds.TryGetValue(source, out uint from)) {
          copy = true;
          claimed = from;
        }
        var symmetry = new List<uint>();
        foreach (Part other in part.symmetryCounterparts)
          if (other != null && index.TryGetValue(other, out int at) && at != i) symmetry.Add((uint)at);
        bool isRoot = part.parent == null || !index.ContainsKey(part.parent);
        Quaternion r = part.transform.rotation;
        report.Parts.Add(new P.EditorPart {
          Id = copy ? 0 : claimed,
          CopyOf = copy ? claimed : 0,
          Editor = EditorState(part),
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
      // The server sent a directive after the one this report was based on
      // (another peer changed the document): the report changed nothing.
      // The editor takes up that directive at its next frame and reports
      // what it then holds; nothing has gone wrong.
      if (result.Status == P.Status.StatusSuperseded) {
        editorSuperseded++;
        Log.Info("the editor's report was superseded by a newer directive of the server's (" + result.Message + "); it reports again once it holds that");
        return;
      }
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
        editorCopies.Remove(part);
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
      launchRequestedAt = Time.realtimeSinceStartup;
      Send("launch", new P.Command { Launch = new P.Launch { Craft = "", Site = site } }, result => {
        if (result.Status != P.Status.StatusOk) Tell("Cannot launch: " + result.Message);
      });
    }

    // How the editor scene starts (ChangeScene): with the craft the server
    // said it is to hold (the document of a reverted launch, or of a save),
    // built by stock's craft loader from the directive's node; or empty.
    // Called twice round Game.Start, which reads the start-up mode and
    // forgets stock's cached craft.
    void PrepareEditorStart(Game game, bool newTimeline, bool started) {
      P.SetEditorCraft wanted = editorWanted;
      bool load = wanted != null && wanted.Parts.Count > 0;
      if (!started) {
        game.Parameters.Editor.startUpMode = (int)(load ? EditorDriver.StartupBehaviours.LOAD_FROM_CACHE : EditorDriver.StartupBehaviours.START_CLEAN);
        return;
      }
      ShipConstruction.ShipConfig = load ? CraftNode(wanted, EditorFacility.VAB) : null;
      editorStartingWith = load ? wanted : null;
      if (wanted != null) editorHeldDirective = wanted.Directive;
      editorWanted = null;
    }

    // ---- Holding what the server says (SetEditorCraft) -----------------------

    static Vector3 V(S.Vec3 v) => v == null ? Vector3.zero : new Vector3(v.X, v.Y, v.Z);
    static Quaternion Q(S.Quat q) => q == null || (q.X == 0f && q.Y == 0f && q.Z == 0f && q.W == 0f) ? Quaternion.identity : new Quaternion(q.X, q.Y, q.Z, q.W);

    // What stock's editor keeps about a part besides its pose
    // (nova.v1.EditorPlacement): the server stores it and hands it back.
    static S.EditorPlacement EditorState(Part part) {
      Quaternion r = part.attRotation, r0 = part.attRotation0;
      return new S.EditorPlacement {
        AttPos = Vec(part.attPos),
        AttPos0 = Vec(part.attPos0),
        AttRot = new S.Quat { X = r.x, Y = r.y, Z = r.z, W = r.w },
        AttRot0 = new S.Quat { X = r0.x, Y = r0.y, Z = r0.z, W = r0.w },
        Mirror = Vec(part.mirrorVector),
        SrfMesh = part.srfAttachNode != null && part.srfAttachNode.srfAttachMeshName != null ? part.srfAttachNode.srfAttachMeshName : "",
      };
    }

    // Where a craft's root stands when the editor has not said: where
    // stock puts the first part of a new craft.
    static Vector3 DefaultRootPosition() {
      EditorLogic editor = EditorLogic.fetch;
      return editor != null ? editor.initialPodPosition : new Vector3(0f, 15f, 0f);
    }

    // The craft of a directive as a stock craft node: what stock's own
    // craft loader (ShipConstruct.LoadShip) builds a ShipConstruct from.
    // One PART per part, in the directive's order, each with the server's
    // id as both its persistentId and its craft id; links, symmetry and
    // attach nodes by those ids. Nothing of Nova's is in it: no module
    // data, no resources, no staging.
    static ConfigNode CraftNode(P.SetEditorCraft craft, EditorFacility facility) {
      var c = System.Globalization.CultureInfo.InvariantCulture;
      var node = new ConfigNode();
      node.AddValue("ship", craft.Name ?? "");
      node.AddValue("version", Versioning.version_major + "." + Versioning.version_minor + "." + Versioning.Revision);
      node.AddValue("description", (craft.Description ?? "").Replace("\n", "¨"));
      node.AddValue("type", facility.ToString());
      node.AddValue("size", KSPUtil.WriteVector(Vector3.zero));
      node.AddValue("persistentId", "0");
      node.AddValue("rot", KSPUtil.WriteQuaternion(Quaternion.identity));
      node.AddValue("missionFlag", "");
      node.AddValue("vesselType", VesselType.Debris.ToString());
      Vector3 origin = craft.RootPosition != null ? V(craft.RootPosition) : DefaultRootPosition();
      var prefabs = new List<Part>();
      foreach (P.EditorPart p in craft.Parts) {
        AvailablePart info = PartLoader.getPartInfoByName(p.PartName);
        if (info == null || info.partPrefab == null) throw new InvalidOperationException("KSP has no part '" + p.PartName + "'");
        prefabs.Add(info.partPrefab);
      }
      Func<int, string> name = i => craft.Parts[i].PartName + "_" + craft.Parts[i].Id.ToString(c);
      for (int i = 0; i < craft.Parts.Count; i++) {
        P.EditorPart p = craft.Parts[i];
        S.EditorPlacement e = p.Editor ?? new S.EditorPlacement();
        ConfigNode part = node.AddNode("PART");
        part.AddValue("part", name(i));
        part.AddValue("partName", "Part");
        part.AddValue("persistentId", p.Id.ToString(c));
        part.AddValue("pos", KSPUtil.WriteVector(origin + V(p.Position)));
        part.AddValue("attPos", KSPUtil.WriteVector(V(e.AttPos)));
        part.AddValue("attPos0", KSPUtil.WriteVector(V(e.AttPos0)));
        part.AddValue("rot", KSPUtil.WriteQuaternion(Q(p.Rotation)));
        part.AddValue("attRot", KSPUtil.WriteQuaternion(Q(e.AttRot)));
        part.AddValue("attRot0", KSPUtil.WriteQuaternion(Q(e.AttRot0)));
        part.AddValue("mir", KSPUtil.WriteVector(e.Mirror != null ? V(e.Mirror) : Vector3.one));
        part.AddValue("symMethod", (p.Mirror ? SymmetryMethod.Mirror : SymmetryMethod.Radial).ToString());
        bool surface = p.Parent >= 0 && p.Attachment != null && p.Attachment.ChildNodeIndex < 0;
        part.AddValue("attm", ((int)(surface ? AttachModes.SRF_ATTACH : AttachModes.STACK)).ToString(c));
        for (int j = 0; j < craft.Parts.Count; j++) if (craft.Parts[j].Parent == i) part.AddValue("link", name(j));
        if (p.Symmetries != null) foreach (uint other in p.Symmetries) if (other < craft.Parts.Count) part.AddValue("sym", name((int)other));
        // The nodes this part is attached by: its own to its parent, and
        // those its children sit on.
        if (surface) {
          part.AddValue("srfN", "srfAttach," + name(p.Parent) + "," + (e.SrfMesh ?? ""));
        } else if (p.Parent >= 0 && p.Attachment != null) {
          string mine = NodeId(prefabs[i], p.Attachment.ChildNodeIndex);
          if (mine != null) part.AddValue("attN", mine + "," + name(p.Parent));
        }
        for (int j = 0; j < craft.Parts.Count; j++) {
          P.EditorPart child = craft.Parts[j];
          if (child.Parent != i || child.Attachment == null || child.Attachment.ChildNodeIndex < 0) continue;
          string theirs = NodeId(prefabs[i], child.Attachment.ParentNodeIndex);
          if (theirs != null) part.AddValue("attN", theirs + "," + name(j));
        }
      }
      return node;
    }

    static string NodeId(Part prefab, int index) =>
      index >= 0 && index < prefab.attachNodes.Count ? prefab.attachNodes[index].id : null;

    // The parts stock's loader built from a directive's node are the
    // directive's parts, in its order: each takes the server's id.
    void AdoptLoadedCraft(EditorLogic editor, P.SetEditorCraft craft) {
      if (editor == null || editor.ship == null) return;
      List<Part> parts = editor.ship.parts;
      if (parts.Count != craft.Parts.Count) {
        Log.Error("stock's editor loaded " + parts.Count + " part(s) of the server's craft of " + craft.Parts.Count + "; what it holds is reported as it is");
        return;
      }
      for (int i = 0; i < parts.Count; i++) {
        uint id = craft.Parts[i].Id;
        editorGranted.Add(id);
        editorIds[parts[i]] = id;
        if (parts[i].persistentId != id) SetPartId(parts[i], id);
      }
      editorRevision = craft.Revision;
    }

    // Whether the editor's craft already is the craft of the directive:
    // the same parts under the same ids on the same parents, where they
    // are. Then nothing is rebuilt (an undo of a staging change or of a
    // loadout costs the editor nothing).
    bool HoldsCraft(EditorLogic editor, P.SetEditorCraft craft) {
      var parts = new List<Part>();
      Part root = EditorLogic.RootPart;
      if (Exists(root) && editor.ship.Contains(root)) Walk(root, parts);
      if (parts.Count != craft.Parts.Count) return false;
      if (parts.Count == 0) return true;
      var byId = new Dictionary<uint, Part>();
      foreach (Part part in parts) {
        if (!editorIds.TryGetValue(part, out uint id) || byId.ContainsKey(id)) return false;
        byId[id] = part;
      }
      foreach (P.EditorPart p in craft.Parts) {
        if (!byId.TryGetValue(p.Id, out Part part)) return false;
        if ((part.partInfo != null ? part.partInfo.name : part.name) != p.PartName) return false;
        uint parent = p.Parent >= 0 ? craft.Parts[p.Parent].Id : 0;
        uint mine = part.parent != null && editorIds.TryGetValue(part.parent, out uint held) ? held : 0;
        if (parent != mine) return false;
        if ((part.transform.position - root.transform.position - V(p.Position)).magnitude > 1e-4f) return false;
        if (1f - Mathf.Abs(Quaternion.Dot(part.transform.rotation, Q(p.Rotation))) > 1e-6f) return false;
        bool surface = p.Parent >= 0 && p.Attachment != null && p.Attachment.ChildNodeIndex < 0;
        if (p.Parent >= 0 && surface != (part.attachMode == AttachModes.SRF_ATTACH)) return false;
        int group = 0;
        foreach (Part other in part.symmetryCounterparts) if (Exists(other) && parts.Contains(other)) group++;
        if (group != (p.Symmetries == null ? 0 : p.Symmetries.Length)) return false;
      }
      return true;
    }

    // Make stock's editor hold the craft of a directive.
    //
    // CHOICE: reuse or rebuild. Where the editor already holds that craft
    // nothing is touched. Otherwise the whole craft is rebuilt by stock's
    // craft loader, which is what stock itself does for every undo, redo
    // and load: no subtree of the old craft is kept, even where most of it
    // is unchanged. Flight reconciles the same way, vessel by vessel
    // (architecture §7).
    void HoldCraft(P.SetEditorCraft craft) {
      EditorLogic editor = EditorLogic.fetch;
      // Taken up whether it is kept, rebuilt or fails to build: what the
      // editor reports next answers this directive.
      editorHeldDirective = craft.Directive;
      bool held = HoldsCraft(editor, craft);
      if (held && (!craft.Fresh || LooseRoots(editor).Count == 0)) {
        editorKept++;
        editorRevision = craft.Revision;
        SetShipText(editor, craft.Name, craft.Description);
        return;
      }
      editorRebuilds++;
      bool empty = craft.Parts.Count == 0;
      Part root = EditorLogic.RootPart;
      bool nothingToUndoOnto = !Exists(root) || !editor.ship.Contains(root);
      if (craft.Fresh || empty || nothingToUndoOnto) {
        // Another craft, or none: stock's editor starts over with it, the
        // way it does when a craft is loaded from its browser or New is
        // pressed. Everything it held, loose parts too, is destroyed.
        if (FlightGlobals.fetch != null && editor.ship != null) FlightGlobals.PersistentVesselIds.Remove(editor.ship.persistentId);
        EditorDriver.StartupBehaviour = empty ? EditorDriver.StartupBehaviours.START_CLEAN : EditorDriver.StartupBehaviours.LOAD_FROM_CACHE;
        ShipConstruction.ShipConfig = empty ? null : CraftNode(craft, EditorDriver.editorFacility);
        editorStartingWith = empty ? null : craft;
        HarmonyLib.AccessTools.Method(typeof(EditorLogic), "StartEditor").Invoke(editor, new object[] { true });
        if (!empty) GameEvents.onEditorLoad.Fire(editor.ship, CraftBrowserDialog.LoadType.Normal);
        editorRevision = craft.Revision;
        Log.Info("the editor holds the server's craft: " + (empty ? "none" : craft.Parts.Count + " part(s)") + ", started over");
        return;
      }

      // The same craft at another point of its history: what stock's own
      // undo does (EditorLogic.RestoreState), with the craft node written
      // from the directive in place of stock's backup.
      var wanted = new HashSet<uint>();
      foreach (P.EditorPart p in craft.Parts) wanted.Add(p.Id);
      // A part lying loose, or held, that the craft has again is in the
      // craft: the loose one goes (and what hangs on it, with its object).
      Part selected = EditorLogic.SelectedPart;
      foreach (Part loose in LooseRoots(editor)) {
        var tree = new List<Part>();
        Walk(loose, tree);
        foreach (Part part in tree) {
          if (!Exists(part) || !wanted.Contains(ClaimedId(part))) continue;
          if (part == selected) {
            editor.DestroySelectedPart();
          } else {
            if (part.parent != null) part.parent.removeChild(part);
            UnityEngine.Object.DestroyImmediate(part.gameObject);
          }
        }
      }
      foreach (Part part in new List<Part>(editorIds.Keys)) if (!Exists(part)) editorIds.Remove(part);

      ConfigNode node = CraftNode(craft, EditorDriver.editorFacility);
      foreach (Part part in new List<Part>(editor.ship.parts)) editorIds.Remove(part);
      UnityEngine.Object.DestroyImmediate(root.gameObject);
      if (editor.ship.vesselDeltaV != null) editor.ship.vesselDeltaV.gameObject.DestroyGameObject();
      var ship = new ShipConstruct();
      if (!ship.LoadShip(node)) throw new InvalidOperationException("stock's craft loader refused the server's craft");
      foreach (Part part in ship.parts) part.gameObject.SetLayerRecursive(0, 2097154);
      editor.ship = ship;
      EditorField("rootPart").SetValue(editor, ship.parts[0].localRoot);
      ShipConstruction.ShipType = ship.shipFacility;
      AdoptLoadedCraft(editor, craft);
      ShipConstruction.ShipConfig = ship.SaveShip();
      SetShipText(editor, craft.Name, craft.Description);
      GameEvents.onEditorRestoreState.Fire();
      GameEvents.onEditorShipModified.Fire(ship);
      GameEvents.onEditorUndo.Fire(ship);
      EditorRun("on_undoRedo");
      Log.Info("the editor holds the server's craft: " + craft.Parts.Count + " part(s), rebuilt");
    }

    // The craft's name and description are the document's: written into
    // the ship and into stock's two text fields.
    static void SetShipText(EditorLogic editor, string name, string description) {
      if (editor.ship != null) editor.ship.shipName = name ?? "";
      if (editor.shipNameField != null && editor.shipNameField.text != (name ?? "")) editor.shipNameField.text = name ?? "";
      if (editor.ship != null) editor.ship.shipDescription = description ?? "";
      if (editor.shipDescriptionField != null && editor.shipDescriptionField.text != (description ?? "")) editor.shipDescriptionField.text = description ?? "";
    }

    // The craft's name as stock holds it. Stock names a new craft
    // "Untitled Space Craft" (#autoLOC_900530) on its own; that is not a
    // name anybody gave it, and the document's name stays empty.
    static string ShipName(EditorLogic editor) {
      string name = editor.ship.shipName ?? "";
      return name == KSP.Localization.Localizer.Format("#autoLOC_900530") ? "" : name;
    }

    // What stock's description field holds: stock copies it to the ship
    // only as it saves (EditorLogic.SetBackup), so the field is read.
    static string ShipDescription(EditorLogic editor) {
      if (editor.shipDescriptionField != null) return editor.shipDescriptionField.text ?? "";
      return editor.ship != null ? editor.ship.shipDescription ?? "" : "";
    }

    // SetCraftInfo: Nova's UI renamed or described the craft. Nothing of
    // the parts is touched; the report that follows restates both.
    void OnSetCraftInfo(P.SetCraftInfo info) {
      if (!HighLogic.LoadedSceneIsEditor || EditorLogic.fetch == null) return;
      SetShipText(EditorLogic.fetch, info.Name, info.Description);
      editorDirty = true;
    }

    // ---- History and craft files: the server's -------------------------------

    void EditorCommand(string what, P.Command command, Action<P.CommandResult> done = null) {
      editorCommandsInFlight++;
      uint sent = Send(what, command, result => {
        editorCommandsInFlight--;
        if (done != null) done(result);
      });
      if (sent == 0) editorCommandsInFlight--;
    }

    // Stock's undo and redo (Ctrl-Z, Ctrl-Y; Patches.EditorRestoreState):
    // one step along the document's history. The server answers with what
    // the editor is to hold.
    internal void EditorHistory(bool back) {
      if (!editorStarted) return;
      EditorCommand(back ? "undo" : "redo", back ? new P.Command { Undo = new P.Undo() } : new P.Command { Redo = new P.Redo() }, result => {
        // Nothing to undo is not worth a message.
        if (result.Status != P.Status.StatusOk && result.Status != P.Status.StatusRefused) Tell((back ? "Cannot undo: " : "Cannot redo: ") + result.Message);
      });
    }

    // Stock's New button, once the player has confirmed it.
    internal void EditorNewCraft() {
      EditorCommand("new_craft", new P.Command { NewCraft = new P.NewCraft() }, result => {
        if (result.Status != P.Status.StatusOk) Tell("Cannot start a new craft: " + result.Message);
      });
    }

    // Stock's Save button: the craft is saved by the server, under the
    // name in the editor's name field.
    internal void EditorSaveCraft(string name) {
      // The document has the name the editor reported; the report of a
      // name just typed goes first.
      editorDirty = true;
      pendingCraftSave = name ?? "";
    }

    string pendingCraftSave;

    void SaveCraftWhenSynced() {
      if (pendingCraftSave == null) return;
      string name = pendingCraftSave;
      pendingCraftSave = null;
      EditorCommand("save_craft", new P.Command { SaveCraft = new P.SaveCraft { Name = name } }, result => {
        editorLastSave = result.Status == P.Status.StatusOk ? name : "";
        Tell(result.Status == P.Status.StatusOk ? "Saved " + name : "Cannot save the craft: " + result.Message);
      });
    }

    string editorLastSave = "";

    // Open a craft file as the document. (Nova's craft list asks the
    // server itself, over the topic channel; this is for the tests.)
    internal void EditorOpenCraft(string name, Action<P.CommandResult> done) =>
      EditorCommand("open_craft", new P.Command { OpenCraft = new P.OpenCraft { Name = name } }, done);
  }
}
