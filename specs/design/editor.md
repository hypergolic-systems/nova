# The editor's craft

The craft in the editor as the player experiences it: what a craft is, building it, its name and description, undo and redo, craft files and whether the craft is saved, launching, reverting to the editor, and what the old editor offered that the new one does not yet. How rules are written and kept: [`README.md`](README.md). The staging stack in the editor is in [`staging.md`](staging.md) §7; the tank loadout editor in [`tanks.md`](tanks.md) §5 to §7; the editor's power budget is POW-28 in [`power.md`](power.md).

Paths, unless written in full:
- *old code*: `legacy/Nova/…` and `legacy/Nova.Core/…`
- *old UI*: branch `main`, `ui/apps/nova/src/…` (`git show main:<path>`)
- *stock*: decompiled KSP 1.12.5, `~/dev/ksp-src/Assembly-CSharp/…`
- *server*: `server/nova-server/src/…`; *tests*: `server/nova-server/tests/editor.rs` unless written in full
- *new UI*: `ui/apps/nova/src/…`; *client*: `plugins/Nova.Client/…`

In the old mod the editor was stock KSP's. The old mod replaced the craft file (`.nvc`, a binary file holding Nova's part state, in place of `.craft`), fed stock's craft browser from it, and added a vessel panel (tanks, power, staging), a part-info popup and a right-click menu; undo, redo, New, the unsaved-changes question, the name and description fields, crew assignment and the launch checks were stock's. Rules marked Inherited below describe what the player had under that arrangement, with the stock code that did it where the old mod left it to stock. Under the new architecture the craft is a document on the server (`specs/architecture.md` §9) and stock's editor only assembles parts; most of what is new was chosen while building it, and is Provisional.

## 1. What a craft is

**EDIT-1 · Designed · Ported.** The craft is the parts joined to its root, with each part's configuration and the craft's staging order. Parts the player has pulled off (held on the pointer, or put down unattached) are not part of the craft: they are not counted, listed, saved or launched. They keep their configuration and their place in the staging order until they are deleted, and have both again when re-attached.
Source: owner (DEC-9); TANK-31, STAGE-34. Port: `craft.rs` `CraftDoc` (`craft_parts`, loose subtrees), `craft_only`; test `a_detached_subtree_keeps_its_ids_and_configuration_and_a_deleted_part_loses_them`; `specs/topic-protocol.md` §5.4 ("Detached parts are not in the craft").

**EDIT-2 · Inherited · Ported.** Entering the editor starts an empty craft, except by a revert to the editor (EDIT-35) or by loading a game saved in the editor (EDIT-27).
Source: stock (the editor starts clean unless it is given a craft to load); the old mod did not change it. Port: `core.rs` `op_request_scene` ("Entering the editor from elsewhere starts a new craft").

## 2. Building

**EDIT-3 · Inherited · Ported.** Parts are placed as in stock: picked from the parts list, attached on a node or to a surface, placed in radial or mirror symmetry, moved, offset, rotated, re-rooted, copied with Alt-click, deleted. Nova changes none of it.
Source: stock `EditorLogic`; the old mod patched nothing in assembly. Port: assembly stays in KSP's editor, which reports everything it holds after each change (`specs/architecture.md` §9; client `Editor.cs`).

**EDIT-4 · Designed · Ported.** The parts list offers only parts Nova has a definition for. (The old editor offered every stock part the old data had not removed; a part with no Nova design flew with its stock modules.)
Source: owner, 2026-12-10 (DEC-6). Port: client `Editor.cs` `HideUndefinedParts`, `PartFilterId`.

**EDIT-5 · Inherited · Not ported.** A part that has variants in stock (a different shroud, colour or mount) can be switched between them in the editor. The old data left stock's variant module on the parts it patched.
Source: old data (`ModulePartVariants` left in place, for example on the Mk1 pod: `data/Parts/Stock/mk1pod.v2.toml` header); stock `ModulePartVariants`. Port: the client takes every stock module off a simulated part, the variant module with them (client `Install.cs` `TakeOver`); the server reads variants' attach nodes only (`Install.cs` `Describe`). `specs/architecture.md` §9: "Out of this slice: … part variants".

**EDIT-6 · Designed · Ported.** A part pulled off and held keeps its configuration and its place in the staging order (EDIT-1).
Source: owner (DEC-9). Port: as TANK-31, STAGE-34.

**EDIT-7 · Provisional · Ported.** A copy (Alt-click, or a symmetry counterpart) starts as its source is configured: its tank loadout with its starting amounts, its feed marks, and its source's stage. In the old editor a copy started with its definition's defaults: each part's Nova components were made from its definition whenever the part started in the editor, and nothing carried them to a copy.
Source: `craft.rs` `apply` (`copy_of`); client `Patches.cs` 25e (`Part.OnCopy`); test `a_copied_part_starts_with_its_sources_configuration_and_place_in_the_order`. Old: `Nova/Components/NovaPartModule.cs` `OnStartEditor` (components from the prefab's module config; `Components` is not serialised, so a clone has none). Open: DEC-41; TANK-32, STAGE-36.

**EDIT-8 · Inherited · Ported.** A part added to the craft gets a place in the staging order by stock's rule, and a tank joins empty to be loaded for its engine. These are STAGE-6, STAGE-7 and TANK-22 to TANK-28; they are not restated here.

## 3. Name and description

**EDIT-9 · Inherited · Ported.** A craft has a name and a description. The player types them in stock's name and description fields or in Nova's craft bar (Rename, Describe). Both are saved with the craft and shown in the list of craft files.
Source: stock `EditorLogic` (`shipNameField`, `shipDescriptionField`); old `Nova/Patches/CraftFilePatches.cs` `BuildCraftFile` (`Name`, `Description` in the file's metadata), `Persistence/NovaCraftLoader.cs`. Port: `craft.rs` `rename`, `describe`; `core.rs` `op_craft_info` (KSP's fields are told, `SetCraftInfo`); stock's fields are read with every report; new UI `components/craft/CraftBar.svelte`; test `unsaved_means_the_craft_differs_from_what_was_last_saved_or_opened`.

**EDIT-10 · Provisional · Ported.** A name is at most 120 characters, does not begin or end with a space, and has no control characters; any other character is allowed. A description is at most 2000 characters, and a line break is the only control character it may hold. A name or description that breaks these is refused with the reason.
Source: `craft.rs` `file_stem`, `describe` (`MAX_DESCRIPTION`); test `craft_files_refuse_what_cannot_be_a_name_and_a_file_that_is_not_a_craft`. Open: DEC-104.

**EDIT-11 · Provisional · Ported.** Renaming the craft or changing its description is not a step of undo: neither is undone. Renaming the craft does not rename its file.
Source: `craft.rs` `History::record` (`craft_only` leaves out name and description); `specs/topic-protocol.md` §5.4; test `unsaved_means_the_craft_differs_from_what_was_last_saved_or_opened` ("are no steps"). Open: DEC-96.

## 4. Configuration through edits

**EDIT-12 · Provisional · Ported.** A part's configuration (tank loadout and starting amounts, feed marks, stage) lasts as long as the part: through being moved, pulled off and re-attached, undo and redo, saving and opening, a launch and a revert to the editor. Only deleting the part ends it. In the old editor it survived moves, re-attaching, saving and opening (the craft file held each part's Nova state), but not undo (EDIT-14) or copying (EDIT-7).
Source: `craft.rs` (configuration keyed by part id; `History`, `to_file`, `from_file`); tests `starting_amounts_and_an_emptied_tank_are_the_players_and_survive_undo_copy_balance_and_files`, `a_craft_saved_and_opened_again_is_the_same_craft_under_new_ids`, `the_document_launches_and_reverting_to_the_editor_gives_it_back`. Old: `Nova/Persistence/NovaVesselBuilder.cs` `BuildFromParts` (every component's `Save` into the file). Open: DEC-103.

## 5. Undo and redo

**EDIT-13 · Provisional · Ported.** Every change to the craft is one step the player can undo and redo: a part placed, moved, attached, detached from the craft or deleted; a staging change; a loadout or a feed mark. It is the same history whichever way the change was made, and Ctrl-Z and Ctrl-Y in KSP's editor walk it as the craft bar's Undo and Redo do; the bar says how many steps each way.
Source: `craft.rs` `History`; client `Patches.cs` 25a (`EditorLogic.RestoreState`); new UI `CraftBar.svelte`; tests `undo_and_redo_walk_the_history_and_restore_ids_staging_and_loadouts_exactly`, `history_works_from_either_channel_and_survives_a_revert_to_the_editor`. Open: DEC-103.

**EDIT-14 · Provisional · Ported.** An undo gives back exactly the craft as it was: the same parts, their configuration, the same stages in the same order. Parts lying loose are left as they are, except one that the restored craft has again, which is then gone. Where only configuration or staging changed, the craft in the scene is not rebuilt. In the old editor undo was stock's: it rebuilt the parts from stock's snapshot of the craft, which holds no Nova state, so every part came back with its definition's defaults, tank loadouts included.
Source: `craft.rs` `History::undo`, `CraftDoc::restored`; client `Editor.cs` (a directive the editor already holds is not rebuilt); test `undo_and_redo_walk_the_history_and_restore_ids_staging_and_loadouts_exactly`. Old: stock `EditorLogic.SetBackup`, `ShipConstruction.RestoreBackup`; `NovaPartModule.cs` (`OnSave` writes nothing; `OnStartEditor` builds components from the definition). Open: DEC-103.

**EDIT-15 · Provisional · Ported.** What is not a step: picking a part from the list and holding it, putting a loose part down, deleting a loose part, the craft's name and description, and a report from KSP's editor that restates the craft (EDIT-17).
Source: `craft.rs` `History::record` ("A change that leaves those alone … is not a step"); test `loose_parts_are_outside_history_and_a_restatement_is_no_step`. Open: DEC-103, DEC-96.

**EDIT-16 · Provisional · Ported.** The history holds the last 64 steps. When one more is recorded the oldest is forgotten; an undo with no step left is refused. A new change after an undo discards what could have been redone. (Stock's history, which the old editor had, held 32 snapshots of the craft, so 31 steps, and also dropped the oldest.)
Source: `craft.rs` `MAX_HISTORY`, `History::record`; test `history_holds_the_last_64_steps_and_forgets_the_oldest`. Old: stock `EditorLogic.SetBackup` (`undoLimit` = `GameSettings.EDITOR_UNDO_REDO_LIMIT`, 32 by default; `ShiftAndCreateBackup` at the limit). Open: DEC-39.

**EDIT-17 · Provisional · Ported.** A report from KSP's editor whose parts are all within 0.1 mm of where the craft has them (and within a small angle) changes nothing: no step, no new revision.
Source: `craft.rs` `POSITION_TOLERANCE` (10⁻⁴ m), `ROTATION_TOLERANCE`, `HEIGHT_TOLERANCE` (1 mm for the root's height), `placement_close`. Open: DEC-38.

**EDIT-18 · Provisional · Ported.** The history is not saved. New, Open, a loaded game and entering the editor start it afresh. A revert to the editor brings the craft back with the history it had at launch.
Source: `core.rs` (`history`, `prelaunch_history`, `op_revert_to_editor`, `replace_world`, `op_new_craft`, `op_open_craft`); test `history_works_from_either_channel_and_survives_a_revert_to_the_editor`. Open: DEC-39.

## 6. Craft files

**EDIT-19 · Inherited · Differs.** Save writes the craft to a craft file under its name, replacing a file of that name. The old editor saved through stock's Save button, into the game's own folder (`saves/<game>/Ships/VAB` or `SPH`), and took a thumbnail picture of the craft as it did.
Source: old `Nova/Patches/CraftFilePatches.cs` `SaveShipToPath_Prefix`, `SaveNvcWithThumbnail` (stock's `CaptureThumbnail`, a 256 × 256 picture in the file). Port: stock's Save button and the craft bar's Save both save on the server, under the craft's own name, to one directory for every game (`<data directory>/crafts/<name>.nvc`; `core.rs` `op_save_craft`; client `Patches.cs` 25c). A craft with no parts is refused. Different: there is no thumbnail, no VAB or SPH, and no folder per game (DEC-107).

**EDIT-20 · Provisional · Ported.** Save as asks for a name, starting from the craft's own, and says before anything is written whether that name will replace a saved craft or make a new file. Saved under another name, the file takes that name and the craft in the editor keeps its own; the editor's craft then counts as saved, against that file. The bar then says what was written ("Saved as …").
Source: `core.rs` `op_save_craft` (the file's metadata and document take the given name; `SavedCraft::of` keeps the craft's own); new UI `CraftBar.svelte`; `specs/ui-design.md` §19.1. Open: DEC-105.

**EDIT-21 · Inherited · Differs.** A craft file holds the craft as built: its parts, how they are attached and posed, each part's Nova configuration, and the staging. With it, for the list of files: name, description, part count, stage count, mass. The old file also held the craft's cost, whether it was built in the VAB or the SPH, its kind (vessel type), its size, and a picture.
Source: old `CraftFilePatches.cs` `BuildCraftFile` (`CraftMetadata`: name, description, facility, part and stage counts, total cost, total mass, vessel type, thumbnail, size; `Vessel` with every part's state; the editor position and rotation). Port: `proto/nova.proto` `CraftFile.document` and `CraftMetadata` (name, description, part and stage counts, loaded mass and dry mass); a file holds no part ids: its parts are numbered 1 to n, and opening it gives each a new id (`craft.rs` `to_file`, `from_file`). Not written: cost, VAB or SPH, vessel type, size, picture (`specs/architecture.md` §9, "Not built").

**EDIT-22 · Inherited · Differs.** The player opens a saved craft from a list of craft files. In the old editor this was stock's craft browser fed from the files' metadata: a picture, name, part and stage counts, mass, cost and description of each, tabs for the VAB and the SPH, the crafts of other games, and Delete; stock's own sample crafts were left out.
Source: old `Nova/Patches/CraftBrowserPatches.cs` (`GetPlayerCraftFiles_Prefix`, `BuildStockCraftList_Prefix`: "Stock craft are excluded entirely"; `DirectoryControllerPatches`: player save directories only). Port: stock's Load button and browser are hidden (client `Editor.cs` `HideStockCraftFiles`; `Patches.cs` 25d); Nova's browser opens in the editor's rack and lists each file's name, parts, stages, dry mass, loaded mass, description and when it was saved, marks the file of the craft in the editor, filters by name past a dozen files, and offers Open, Delete and Rename on each (new UI `components/craft/CraftBrowser.svelte`; `specs/ui-design.md` §19.2, §19.3). Not there: a picture, cost, VAB or SPH, other games' crafts. Opening a file gives every part a new id and starts the history afresh (EDIT-18); test `a_craft_saved_and_opened_again_is_the_same_craft_under_new_ids`.

**EDIT-23 · Inherited · Differs.** Before New or Open replaces a craft that has changes not saved, the player is asked. Stock asked only when there were such changes.
Source: stock `EditorLogic.NewShip` (asks when `undoIndexAtLastSave != undoLevel`). Port: Nova's craft bar and browser ask only when the craft has changes no file holds (`EditorCraft.unsaved`), as stock did; with an empty or saved craft they do not ask (new UI `CraftBar.svelte` `askNew`, `CraftBrowser.svelte`; `craft/server-e2e.test.ts`). What still differs: Stock's New button still shows stock's own question, decided by stock's count of its own snapshots, before asking the server (client `Patches.cs` 25b). Open: DEC-93.

**EDIT-24 · Provisional · Ported.** A craft file can be deleted, after being asked in place. Deleting is not undone. The craft in the editor is not touched; if that was the file it was last saved to or opened from, it counts as unsaved from then on.
Source: `core.rs` `op_delete_craft_file`; test `craft_files_are_deleted_and_renamed_and_what_cannot_be_done_is_refused_and_changes_nothing`; new UI `CraftBrowser.svelte`. Open: DEC-96.

**EDIT-25 · Provisional · Ported.** A craft file can be renamed. It keeps its craft, its description and when it was saved; a rename never replaces another file. The craft in the editor is not renamed, and if it was saved to that file it stays saved, against the new name.
Source: `core.rs` `op_rename_craft_file`; `specs/topic-protocol.md` §5.6; test `craft_files_are_deleted_and_renamed_and_what_cannot_be_done_is_refused_and_changes_nothing`. Open: DEC-96.

**EDIT-26 · Provisional · Ported.** The craft is *unsaved* when it has parts and is not what it was when last saved or opened: its parts (the same parts, posed as they were), their configuration, the staging order, its name or its description. Loose parts do not count. It is a comparison, not a mark set by a change: undoing back to the saved craft clears it. A craft that has never been saved or opened since it began (a new craft, entering the editor, a new or loaded game) is unsaved as soon as it has a part; so is one whose file has been deleted. A revert to the editor keeps what was saved, since files are not rewound. An empty editor is never unsaved. The craft bar says "Not saved".
Source: `core.rs` `SavedCraft::is`, `unsaved`, `replace_world`, `op_revert_to_editor`; test `unsaved_means_the_craft_differs_from_what_was_last_saved_or_opened`; new UI `CraftBar.svelte`. "The same parts" means the same part ids: a craft rebuilt from new parts to look the same is still unsaved. Stock's own test, which the old editor had, compared the position in its history with the position at the last save (`EditorLogic.undoIndexAtLastSave`), so undoing back to the save cleared it too. Open: DEC-96.

**EDIT-27 · Provisional · Ported.** A game saved while the editor is open keeps the craft that is open; loading that game brings the craft back, with no history and counting as never saved.
Source: `save.rs` (`SaveFile.editor_craft`); `core.rs` `replace_world` (history cleared, nothing saved). Open: DEC-96.

## 7. Launch

**EDIT-28 · Provisional · Ported.** A craft cannot be launched when it has no parts, or when it uses a part that has no Nova definition (which a craft file can hold though the parts list does not offer one). The editor then says "Cannot launch" and why.
Source: `craft.rs` `problem`; `core.rs` `op_launch`; client `Editor.cs` `LaunchDocument` ("Cannot launch: …"); STAGE-38. Open: DEC-45, DEC-52.

**EDIT-29 · Designed · Ported.** A tank nobody has loaded launches empty; that does not stop the launch (TANK-30).
Source: owner, 2026-12-11 (DEC-11).

**EDIT-30 · Provisional · Ported.** Nothing else stops a launch: a craft with no command part, no stages, or no power launches.
Source: `craft.rs` `problem` (no other check); STAGE-38. Open: DEC-45.

**EDIT-31 · Inherited · Differs.** Before a launch, stock's checks ran, and the old editor kept them: whether the launch site is clear (a vessel already there is recovered or the launch abandoned); whether the craft has a control source (a warning the player can launch past); in career, the part count, mass and size the launch facility allows, whether every part has been bought, and whether the launch can be paid for.
Source: stock `EditorLogic.GetStockPreFlightCheck` (`LaunchSiteClear`, `NoControlSources`, `CraftWithinPartCountLimit`, `CraftWithinMassLimits`, `CraftWithinSizeLimits`, `ExperimentalPartsAvailable`, `CanAffordLaunchTest`, `FacilityOperational`); the old mod did not patch `launchVessel`. Port: stock's launch is replaced whole and none of these runs (client `Patches.cs` 24: "Stock would save a craft file, run its pre-flight checks and start a flight from the file; instead the server is asked to launch"); the server checks only EDIT-28. Open: DEC-106.

**EDIT-32 · Inherited · Differs.** A craft is launched from the VAB to the launch pad and from the SPH to the runway, or to another site chosen in stock's site picker.
Source: stock `EditorLogic.launchVessel` (the site); old `CraftFilePatches.cs` (the facility kept in the file). Port: the server knows two sites, `LaunchPad` and `Runway` (`catalog.rs`), and refuses any other; the craft is launched from the editor's document to the site stock asked for (client `Editor.cs` `LaunchFromEditor`). `specs/architecture.md` §9 has the spaceplane hangar out of this slice. Whether the SPH and the runway work from the editor in the game was not checked.

**EDIT-33 · Inherited · Ported.** The craft launches as it was built: each tank with its starting amounts (TANK-41), batteries full (POW-3), standing on the site as it stood in the editor. Loose parts are not launched. The craft stays open in the editor's document and can be launched again.
Source: old `CraftFilePatches.cs` `SaveShip_Name_Prefix` (the launch re-serialises the live craft, "so editor-time mutations … flow through to the .nvc that flight will actually load"). Port: `core.rs` `op_launch`; `world.rs` `launch_craft`; tests `a_craft_is_launched_with_its_starting_amounts_and_its_engine_burns_exactly_those`, `launching_a_document_gives_the_same_vessel_as_the_equivalent_fixture`.

**EDIT-34 · Inherited · Not ported.** Before launching a crewed craft the player assigns kerbals to its seats in stock's crew panel.
Source: stock (`CrewAssignmentDialog`); the old mod kept stock's ship manifest (`CraftFilePatches.cs` `LoadShip_Prefix`: "sets ShipConfig so the editor's crew assignment and backup systems still work"). Port: crew is not simulated (`crew_capacity` unused, `defs.rs` `UNUSED_ATTRIBUTES`; `specs/architecture.md` §9, "Out of this slice: … crew assignment").

## 8. Revert to the editor

**EDIT-35 · Inherited · Ported.** From a flight the player can revert to the editor: the editor opens with the craft as it was launched.
Source: stock `FlightDriver.RevertToPrelaunch` (the old mod patched only the revert to launch: `Nova/Patches/RevertPatches.cs`). Port: `core.rs` `op_revert_to_editor` (the world as before the launch, the document in it); client `Patches.cs` (`RevertToPrelaunch`); test `the_document_launches_and_reverting_to_the_editor_gives_it_back`. What comes back with it (the history, what counts as saved) is EDIT-18 and EDIT-26.

## 9. What the old editor offered that the new one does not yet

Each of these is a rule of its own elsewhere, or here; this list is the porting gap in one place.

| What | Rule |
|---|---|
| ~~The power budget: rated generation against consumption, and battery capacity~~ (served and shown, 2026-12-13) | POW-28 |
| ~~Delta-v and thrust-to-weight per stage~~ (served and shown, 2026-12-13) | STAGE-29 |
| A decoupler's Full Separation | STAGE-12 |
| Staging anything but engines and decouplers (landing legs set to wait for staging) | STAGE-3 |
| What an engine is, on pointing at it in the parts list (the data is on `CATALOG` and the card is built; the client's hover report is not) | ENG-22, EDIT-36 |
| The part-info popup in place of stock's tooltip, with a turning 3-D picture of the part | EDIT-36 |
| The right-click menu on a part | EDIT-37 |
| Setting a part's starting pose in the editor (landing legs extended at launch, or waiting for staging) | EDIT-38 |
| Crew assignment | EDIT-34 |
| Part variants | EDIT-5 |
| A picture of each craft, its cost, VAB or SPH, other games' crafts | EDIT-21, EDIT-22 |
| Stock's launch checks | EDIT-31 |
| The editor's view of engines, power and comms, which reads the old mod's topics | §10 |

**EDIT-36 · Inherited · Not ported.** Pointing at a part in the parts list shows Nova's popup in place of stock's tooltip: what the part is and its Nova figures (ENG-22 for an engine), with a picture of the part turning in it.
Source: `Nova/Patches/PartListTooltipPatches.cs` (stock's tooltip suppressed; a hover published on `NovaPartInfoTopic`); `Nova/Telemetry/NovaPartPreviewCapture.cs` ("Live rotating 3-D part preview"); `Nova.Core/Telemetry/PartInfoFormatter.cs`; old UI `components/editor/PartInfoPopup.svelte`. Port: the card is built: what a part definition is, from the server's catalogue (`CATALOG.parts`, protocol 11; new UI `craft/part-info.ts` `partSheet`, `components/editor/PartInfoCard.svelte`): its kind in words (an engine by its class, ENG-26), up to three headline figures, dry mass, and a group for each thing it has (engine: thrust, specific impulse, gimbal, mass flow, propellants by volume; tank volume; battery capacity; each rated electrical figure; command; decoupler). It is reachable for a part on the craft from the part menu (EDIT-60). Not ported: what the pointer is on in stock's parts list does not reach the UI (the client reports no hover), so the card does not open there; the turning 3-D picture; and what the catalogue does not carry, which the card names in one line: manufacturer, description and cost, a battery's rate, a fuel cell's reactant rates, whether a panel tracks or unfolds, an RTG's half-life and heat, a wheel's torque, a decoupler's impulse and crossfeed, the tank's own loadout, antennas, radiators, crew seats, data storage, docking ports. Test: `vessel/adapters/power.test.ts` "part information from the catalogue …".

**EDIT-37 · Inherited · Not ported.** Right-clicking a part in the editor opens Nova's menu of what can be set on that part (a decoupler's Full Separation), in place of stock's part window, and opens that part's row in the tanks list.
Source: old UI `EditorHud.svelte` (`buildItems`; the menu built from the part's `NovaPartTopic` frame); TANK-34 (the tank row). Port: the new `EditorHud.svelte` builds the menu from the document and the catalogue; its one item is "Part information" (EDIT-60). Full separation waits on decoupler options (STAGE-12). Whether the tank row still opens on a right-click in the game was not checked.

**EDIT-60 · Provisional · Ported.** The right-click menu on a part offers "Part information" for any part the server has a definition of; it opens the part's card (EDIT-36) in the rack under the craft bar, until closed or another part's is opened.
Source: new UI `EditorHud.svelte` `itemsFor`. Open: DEC-143.

**EDIT-38 · Inherited · Not ported.** In the editor the player sets how some parts start: a landing leg can be set to launch extended, and to wait for staging before it can move.
Source: `Nova/Telemetry/NovaPartTopic.cs` ops `setLandingLegStartsDeployed`, `setLandingLegRequiresStaging` (editor only); `Nova.Core/Components/Structural/LandingLeg.cs` (`StartsDeployed`, `RequiresStaging`, saved). Port: landing legs are inert (`defs.rs` `INERT_COMPONENTS`) and the document has no field for either.

## 10. Noted, not rules

- **The editor's vessel view** is the flight view in "design" mode: name, part count, staging with each stage's delta-v and thrust-to-weight (STAGE-29), propellant and tank loadouts, engines, and the power budget (POW-28) come from the server; comms is named as not served.
- **Stock's save confirmation.** Stock's Save asks before replacing a file of the same name, but checks for a `.craft` file (`EditorLogic.saveShip`, `ShipConstruction.GetSavePath`); under the old mod, which wrote `.nvc` files, it is not clear the question was ever asked. The new Save as says beforehand that a name is taken (EDIT-20); plain Save replaces the craft's own file without asking.
- **Subassemblies.** Stock's subassemblies were not looked at for this extraction; nothing of Nova's handles them, old or new.
- **`specs/architecture.md` §9** still says an unloaded tank "says so in `notices`"; the field was removed in topic protocol 8 (TANK-30).
