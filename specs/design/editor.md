# The editor's craft

The craft in the editor as the player experiences it: what a craft is, building it, its name and description, undo and redo, craft files and whether the craft is saved, launching, reverting to the editor, part information, the part menu and parts' starting poses. How rules are written and kept: [`README.md`](README.md). The staging stack in the editor is in [`staging.md`](staging.md) §7; the tank loadout editor in [`tanks.md`](tanks.md) §5 to §7; the editor's power budget is POW-28 in [`power.md`](power.md).

Paths, unless written in full:
- *old code*: `legacy/Nova/…` and `legacy/Nova.Core/…`
- *old UI*: commit `e18fcaa` (the old design, before the monorepo), `ui/apps/nova/src/…` (`git show e18fcaa:<path>`)
- *stock*: decompiled KSP 1.12.5, `~/dev/ksp-src/Assembly-CSharp/…`

In the old mod the editor was stock KSP's. The old mod replaced the craft file (`.nvc`, a binary file holding Nova's part state, in place of `.craft`), fed stock's craft browser from it, and added a vessel panel (tanks, power, staging), a part-info popup and a right-click menu; undo, redo, New, the unsaved-changes question, the name and description fields, crew assignment and the launch checks were stock's. Rules marked Inherited below describe what the player had under that arrangement, with the stock code that did it where the old mod left it to stock. Under Nova's architecture the craft is a document on the server (`specs/architecture.md` §9) and stock's editor only assembles parts; much of the behaviour beyond stock's is Provisional.

## 1. What a craft is

**EDIT-1 · Designed.** The craft is the parts joined to its root, with each part's configuration and the craft's staging order. Parts the player has pulled off (held on the pointer, or put down unattached) are not part of the craft: they are not counted, listed, saved or launched. They keep their configuration and their place in the staging order until they are deleted, and have both again when re-attached.
Source: owner (DEC-9); TANK-31, STAGE-34; `specs/topic-protocol.md` §5.4 ("Detached parts are not in the craft").

**EDIT-2 · Inherited.** Entering the editor starts an empty craft, except by a revert to the editor (EDIT-35) or by loading a game saved in the editor (EDIT-27).
Source: stock (the editor starts clean unless it is given a craft to load); the old mod did not change it.

## 2. Building

**EDIT-3 · Inherited.** Parts are placed as in stock: picked from the parts list, attached on a node or to a surface, placed in radial or mirror symmetry, moved, offset, rotated, re-rooted, copied with Alt-click, deleted. Nova changes none of it.
Source: stock `EditorLogic`; the old mod patched nothing in assembly. Assembly is KSP's editor's, which reports everything it holds after each change (`specs/architecture.md` §9).

**EDIT-4 · Designed.** The parts list offers only parts Nova has a definition for. (The old editor offered every stock part the old data had not removed; a part with no Nova design flew with its stock modules.)
Source: owner, 2026-12-10 (DEC-6).

**EDIT-5 · Inherited.** A part that has variants in stock (a different shroud, colour or mount) can be switched between them in the editor. The old data left stock's variant module on the parts it patched.
Source: old data (`ModulePartVariants` left in place, for example on the Mk1 pod: `data/Parts/Stock/mk1pod.v2.toml` header); stock `ModulePartVariants`.

**EDIT-6 · Designed.** A part pulled off and held keeps its configuration and its place in the staging order (EDIT-1).
Source: owner (DEC-9). See TANK-31, STAGE-34.

**EDIT-7 · Provisional.** A copy (Alt-click, or a symmetry counterpart) starts as its source is configured: its tank loadout with its starting amounts, its feed marks, and its source's stage. In the old editor a copy started with its definition's defaults: each part's Nova components were made from its definition whenever the part started in the editor, and nothing carried them to a copy.
Source: chosen while building. Old: `Nova/Components/NovaPartModule.cs` `OnStartEditor` (components from the prefab's module config; `Components` is not serialised, so a clone has none). Open: DEC-41; TANK-32, STAGE-36.

**EDIT-8 · Inherited.** A part added to the craft gets a place in the staging order by stock's rule, and a tank joins empty to be loaded for its engine. These are STAGE-6, STAGE-7 and TANK-22 to TANK-28; they are not restated here.

## 3. Name and description

**EDIT-9 · Inherited.** A craft has a name and a description. The player types them in stock's name and description fields or in Nova's craft bar (Rename, Describe). Both are saved with the craft and shown in the list of craft files.
Source: stock `EditorLogic` (`shipNameField`, `shipDescriptionField`); old `Nova/Patches/CraftFilePatches.cs` `BuildCraftFile` (`Name`, `Description` in the file's metadata), `Persistence/NovaCraftLoader.cs`.

**EDIT-10 · Provisional.** A name is at most 120 characters, does not begin or end with a space, and has no control characters; any other character is allowed. A description is at most 2000 characters, and a line break is the only control character it may hold. A name or description that breaks these is refused with the reason.
Source: chosen while building. Open: DEC-104.

**EDIT-11 · Provisional.** Renaming the craft or changing its description is not a step of undo: neither is undone. Renaming the craft does not rename its file.
Source: `specs/topic-protocol.md` §5.4. Open: DEC-96.

## 4. Configuration through edits

**EDIT-12 · Provisional.** A part's configuration (tank loadout and starting amounts, feed marks, stage) lasts as long as the part: through being moved, pulled off and re-attached, undo and redo, saving and opening, a launch and a revert to the editor. Only deleting the part ends it. In the old editor it survived moves, re-attaching, saving and opening (the craft file held each part's Nova state), but not undo (EDIT-14) or copying (EDIT-7).
Source: chosen while building. Old: `Nova/Persistence/NovaVesselBuilder.cs` `BuildFromParts` (every component's `Save` into the file). Open: DEC-103.

## 5. Undo and redo

**EDIT-13 · Provisional.** Every change to the craft is one step the player can undo and redo: a part placed, moved, attached, detached from the craft or deleted; a staging change; a loadout or a feed mark. It is the same history whichever way the change was made, and Ctrl-Z and Ctrl-Y in KSP's editor walk it as the craft bar's Undo and Redo do; the bar says how many steps each way.
Source: chosen while building. Open: DEC-103.

**EDIT-14 · Provisional.** An undo gives back exactly the craft as it was: the same parts, their configuration, the same stages in the same order. Parts lying loose are left as they are, except one that the restored craft has again, which is then gone. Where only configuration or staging changed, the craft in the scene is not rebuilt. In the old editor undo was stock's: it rebuilt the parts from stock's snapshot of the craft, which holds no Nova state, so every part came back with its definition's defaults, tank loadouts included.
Source: chosen while building. Old: stock `EditorLogic.SetBackup`, `ShipConstruction.RestoreBackup`; `NovaPartModule.cs` (`OnSave` writes nothing; `OnStartEditor` builds components from the definition). Open: DEC-103.

**EDIT-15 · Provisional.** What is not a step: picking a part from the list and holding it, putting a loose part down, deleting a loose part, the craft's name and description, and a report from KSP's editor that restates the craft (EDIT-17).
Source: chosen while building. Open: DEC-103, DEC-96.

**EDIT-16 · Provisional.** The history holds the last 64 steps. When one more is recorded the oldest is forgotten; an undo with no step left is refused. A new change after an undo discards what could have been redone. (Stock's history, which the old editor had, held 32 snapshots of the craft, so 31 steps, and also dropped the oldest.)
Source: chosen while building. Old: stock `EditorLogic.SetBackup` (`undoLimit` = `GameSettings.EDITOR_UNDO_REDO_LIMIT`, 32 by default; `ShiftAndCreateBackup` at the limit). Open: DEC-39.

**EDIT-17 · Provisional.** A report from KSP's editor whose parts are all within 0.1 mm of where the craft has them (1 mm for the root's height, and within a small angle) changes nothing: no step, no new revision.
Source: chosen while building. Open: DEC-38.

**EDIT-18 · Provisional.** The history is not saved. New, Open, a loaded game and entering the editor start it afresh. A revert to the editor brings the craft back with the history it had at launch.
Source: chosen while building. Open: DEC-39.

## 6. Craft files

**EDIT-19 · Inherited.** Save writes the craft to a craft file under its name, replacing a file of that name. The old editor saved through stock's Save button, into the game's own folder (`saves/<game>/Ships/VAB` or `SPH`), and took a thumbnail picture of the craft as it did.
Source: old `Nova/Patches/CraftFilePatches.cs` `SaveShipToPath_Prefix`, `SaveNvcWithThumbnail` (stock's `CaptureThumbnail`, a 256 × 256 picture in the file). Where craft files live, and whether they carry a picture: DEC-107.

**EDIT-20 · Provisional.** Save as asks for a name, starting from the craft's own, and says before anything is written whether that name will replace a saved craft or make a new file. Saved under another name, the file takes that name and the craft in the editor keeps its own; the editor's craft then counts as saved, against that file. The bar then says what was written ("Saved as …").
Source: `specs/ui-design.md` §19.1. Open: DEC-105.

**EDIT-21 · Inherited.** A craft file holds the craft as built: its parts, how they are attached and posed, each part's Nova configuration, and the staging. With it, for the list of files: name, description, part count, stage count, mass. The old file also held the craft's cost, whether it was built in the VAB or the SPH, its kind (vessel type), its size, and a picture.
Source: old `CraftFilePatches.cs` `BuildCraftFile` (`CraftMetadata`: name, description, facility, part and stage counts, total cost, total mass, vessel type, thumbnail, size; `Vessel` with every part's state; the editor position and rotation). The file's format is `proto/nova.proto` (`CraftFile`, `CraftMetadata`). A file holds no part ids: its parts are numbered 1 to n, and opening it gives each a new id.

**EDIT-22 · Inherited.** The player opens a saved craft from a list of craft files. In the old editor this was stock's craft browser fed from the files' metadata: a picture, name, part and stage counts, mass, cost and description of each, tabs for the VAB and the SPH, the crafts of other games, and Delete; stock's own sample crafts were left out.
Source: old `Nova/Patches/CraftBrowserPatches.cs` (`GetPlayerCraftFiles_Prefix`, `BuildStockCraftList_Prefix`: "Stock craft are excluded entirely"; `DirectoryControllerPatches`: player save directories only). Nova's craft browser, which replaces stock's, is `specs/ui-design.md` §19.2, §19.3. Opening a file gives every part a new id and starts the history afresh (EDIT-18).

**EDIT-23 · Inherited.** Before New or Open replaces a craft that has changes not saved, the player is asked. Stock asked only when there were such changes.
Source: stock `EditorLogic.NewShip` (asks when `undoIndexAtLastSave != undoLevel`). What counts as changes not saved is EDIT-26. Open: DEC-93.

**EDIT-24 · Provisional.** A craft file can be deleted, after being asked in place. Deleting is not undone. The craft in the editor is not touched; if that was the file it was last saved to or opened from, it counts as unsaved from then on.
Source: chosen while building. Open: DEC-96.

**EDIT-25 · Provisional.** A craft file can be renamed. It keeps its craft, its description and when it was saved; a rename never replaces another file. The craft in the editor is not renamed, and if it was saved to that file it stays saved, against the new name.
Source: `specs/topic-protocol.md` §5.6. Open: DEC-96.

**EDIT-26 · Provisional.** The craft is *unsaved* when it has parts and is not what it was when last saved or opened: its parts (the same parts, posed as they were), their configuration, the staging order, its name or its description. Loose parts do not count. It is a comparison, not a mark set by a change: undoing back to the saved craft clears it. A craft that has never been saved or opened since it began (a new craft, entering the editor, a new or loaded game) is unsaved as soon as it has a part; so is one whose file has been deleted. A revert to the editor keeps what was saved, since files are not rewound. An empty editor is never unsaved. The craft bar says "Not saved".
Source: chosen while building. "The same parts" means the same part ids: a craft rebuilt from new parts to look the same is still unsaved. Stock's own test, which the old editor had, compared the position in its history with the position at the last save (`EditorLogic.undoIndexAtLastSave`), so undoing back to the save cleared it too. Open: DEC-96.

**EDIT-27 · Provisional.** A game saved while the editor is open keeps the craft that is open; loading that game brings the craft back, with no history and counting as never saved.
Source: chosen while building. Open: DEC-96.

## 7. Launch

**EDIT-28 · Provisional.** A craft cannot be launched when it has no parts, or when it uses a part that has no Nova definition (which a craft file can hold though the parts list does not offer one). The editor then says "Cannot launch" and why.
Source: chosen while building; STAGE-38. Open: DEC-45, DEC-52.

**EDIT-29 · Designed.** A tank nobody has loaded launches empty; that does not stop the launch (TANK-30).
Source: owner, 2026-12-11 (DEC-11).

**EDIT-30 · Provisional.** Nothing else stops a launch: a craft with no command part, no stages, or no power launches.
Source: chosen while building; STAGE-38. Open: DEC-45.

**EDIT-31 · Inherited.** Before a launch, stock's checks ran, and the old editor kept them: whether the launch site is clear (a vessel already there is recovered or the launch abandoned); whether the craft has a control source (a warning the player can launch past); in career, the part count, mass and size the launch facility allows, whether every part has been bought, and whether the launch can be paid for.
Source: stock `EditorLogic.GetStockPreFlightCheck` (`LaunchSiteClear`, `NoControlSources`, `CraftWithinPartCountLimit`, `CraftWithinMassLimits`, `CraftWithinSizeLimits`, `ExperimentalPartsAvailable`, `CanAffordLaunchTest`, `FacilityOperational`); the old mod did not patch `launchVessel`. Which return, and as refusals or warnings: DEC-106.

**EDIT-32 · Inherited.** A craft is launched from the VAB to the launch pad and from the SPH to the runway, or to another site chosen in stock's site picker.
Source: stock `EditorLogic.launchVessel` (the site); old `CraftFilePatches.cs` (the facility kept in the file).

**EDIT-33 · Inherited.** The craft launches as it was built: each tank with its starting amounts (TANK-41), batteries full (POW-3), standing on the site as it stood in the editor. Loose parts are not launched. The craft stays open in the editor's document and can be launched again.
Source: old `CraftFilePatches.cs` `SaveShip_Name_Prefix` (the launch re-serialises the live craft, "so editor-time mutations … flow through to the .nvc that flight will actually load").

**EDIT-34 · Inherited.** Before launching a crewed craft the player assigns kerbals to its seats in stock's crew panel.
Source: stock (`CrewAssignmentDialog`); the old mod kept stock's ship manifest (`CraftFilePatches.cs` `LoadShip_Prefix`: "sets ShipConfig so the editor's crew assignment and backup systems still work").

## 8. Revert to the editor

**EDIT-35 · Inherited.** From a flight the player can revert to the editor: the editor opens with the craft as it was launched.
Source: stock `FlightDriver.RevertToPrelaunch` (the old mod patched only the revert to launch: `Nova/Patches/RevertPatches.cs`). What comes back with it (the history, what counts as saved) is EDIT-18 and EDIT-26.

## 9. Part information, the part menu and starting poses

**EDIT-36 · Inherited.** Pointing at a part in the parts list shows Nova's popup in place of stock's tooltip: what the part is and its Nova figures (ENG-22 for an engine), with a picture of the part turning in it.
Source: `Nova/Patches/PartListTooltipPatches.cs` (stock's tooltip suppressed; a hover published on `NovaPartInfoTopic`); `Nova/Telemetry/NovaPartPreviewCapture.cs` ("Live rotating 3-D part preview"); `Nova.Core/Telemetry/PartInfoFormatter.cs`; old UI `components/editor/PartInfoPopup.svelte`. For an engine the figures are ENG-22, and an engine is named by its class (ENG-26). The same information for a part already on the craft is EDIT-60.

**EDIT-37 · Inherited.** Right-clicking a part in the editor opens Nova's menu of what can be set on that part (a decoupler's Full Separation), in place of stock's part window, and opens that part's row in the tanks list.
Source: old UI `EditorHud.svelte` (`buildItems`; the menu built from the part's `NovaPartTopic` frame); TANK-34 (the tank row). The menu also offers "Part information" (EDIT-60). Full Separation is STAGE-12.

**EDIT-60 · Provisional.** The right-click menu on a part offers "Part information" for any part the server has a definition of; it opens the part's card (EDIT-36) in the rack under the craft bar, until closed or another part's is opened.
Source: chosen while building. Open: DEC-143.

**EDIT-38 · Inherited.** In the editor the player sets how some parts start: a landing leg can be set to launch extended, and to wait for staging before it can move.
Source: `Nova/Telemetry/NovaPartTopic.cs` ops `setLandingLegStartsDeployed`, `setLandingLegRequiresStaging` (editor only); `Nova.Core/Components/Structural/LandingLeg.cs` (`StartsDeployed`, `RequiresStaging`, saved).

## 10. Noted, not rules

- **The editor's vessel view** is the flight view in "design" mode: name, part count, staging with each stage's delta-v and thrust-to-weight (STAGE-29), propellant and tank loadouts, engines, the power budget (POW-28), and comms.
- **Stock's save confirmation.** Stock's Save asks before replacing a file of the same name, but checks for a `.craft` file (`EditorLogic.saveShip`, `ShipConstruction.GetSavePath`); under the old mod, which wrote `.nvc` files, it is not clear the question was ever asked. Save as says beforehand that a name is taken (EDIT-20); plain Save replaces the craft's own file without asking.
- **Subassemblies.** Stock's subassemblies were not looked at for this extraction; the old mod did nothing with them.
