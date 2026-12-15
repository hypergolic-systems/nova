# The editor's craft

The craft in the editor: what a craft is, building it, its name and description, undo and redo, craft files and whether the craft is saved, launching, reverting to the editor, part information, part options and parts' starting poses. How rules are written and kept: [`README.md`](README.md). Staging is in [`staging.md`](staging.md), except where a part added in the editor first goes in the firing order (STAGE-6, STAGE-7, below); tank loadouts in [`tanks.md`](tanks.md) §5 to §7; the editor's power budget is POW-28 in [`power.md`](power.md). How any of it is shown is `specs/ui-design.md` §19 to §21.

Paths, unless written in full:
- *old code*: `legacy/Nova/…` and `legacy/Nova.Core/…`
- *stock*: decompiled KSP 1.12.5, `~/dev/ksp-src/Assembly-CSharp/…`

## 1. What a craft is

**EDIT-1 · Designed.** The craft is the parts joined to its root, with each part's configuration and the craft's staging order. Parts the player has pulled off (held, or put down unattached) are not part of the craft: they are not counted, listed, saved or launched. They keep their configuration and their place in the staging order until they are deleted, and have both again when re-attached.
Source: owner (DEC-9); TANK-31; `specs/topic-protocol.md` §5.4.

**EDIT-2 · Inherited.** Entering the editor starts an empty craft, except by a revert to the editor (EDIT-35) or by loading a game saved in the editor (EDIT-27).
Source: stock `EditorLogic`.

## 2. Building

**EDIT-3 · Inherited.** The player builds the craft by picking parts, attaching them on a node or to a surface, placing them in radial or mirror symmetry, moving, offsetting, rotating, re-rooting, copying and deleting them.
Source: stock `EditorLogic`; `specs/architecture.md` §9.

**EDIT-4 · Designed.** The player can build only with parts Nova has a definition for.
Source: owner, 2026-12-10 (DEC-6).

**EDIT-5 · Inherited.** A part that has variants (a different shroud, colour or mount) can be switched between them in the editor.
Source: old data (`ModulePartVariants`, for example on the Mk1 pod: `data/Parts/Stock/mk1pod.v2.toml`); stock `ModulePartVariants`.

**EDIT-6 · Designed.** A part pulled off and held keeps its configuration and its place in the staging order (EDIT-1).
Source: owner (DEC-9). See TANK-31.

**EDIT-7 · Provisional.** A copy (a part the player copies, or a symmetry counterpart) starts as its source is configured: its tank loadout with its starting amounts, its feed marks, and its source's stage.
Source: chosen while building. Open: DEC-41; TANK-32.

**EDIT-8 · Inherited.** A part added to the craft gets a place in the staging order (STAGE-6, STAGE-7), and a tank joins empty, to be loaded for its engine (TANK-22 to TANK-28).
Source: STAGE-6, STAGE-7, TANK-22 to TANK-28.

**STAGE-6 · Inherited.** A part is given a place in the firing order when it joins the craft. With *k* decouplers between the part and the root, and counting back from the stage that fires last (which is 0 back): an engine is placed 2*k* stages back, and a decoupler 2*k* + 1. So an engine fires before the decoupler above it drops it. A consequence: a core engine with radial boosters on decouplers is placed in the stage that fires last, after the boosters have fired and been dropped, and the player has to move it to light it at lift-off.
Source: `Nova/Telemetry/NovaStageTopic.cs` `BuildStageDefinitions` (`Part.inverseStage`); KSP `StageManager.FindStageIndices`. Open: DEC-47.

**STAGE-7 · Provisional.** A part gets its default place (STAGE-6) once, the first time it is part of the craft. After that only the player moves it: re-attaching it elsewhere does not restage it.
Source: chosen in building the editor. Open: DEC-161.

## 3. Name and description

**EDIT-9 · Inherited.** A craft has a name and a description, which the player can set at any time in the editor. Both are saved in the craft file and are part of what the save's list of craft files tells of it (EDIT-21).
Source: stock `EditorLogic` (`shipNameField`, `shipDescriptionField`); old `Nova/Patches/CraftFilePatches.cs` `BuildCraftFile`, `Persistence/NovaCraftLoader.cs`.

**EDIT-10 · Provisional.** A name is at most 120 characters, does not begin or end with a space, and has no control characters; any other character is allowed. A description is at most 2000 characters, and a line break is the only control character it may hold. A name or description that breaks these is refused with the reason.
Source: chosen while building. Open: DEC-104.

**EDIT-11 · Provisional.** Renaming the craft or changing its description is not a step of undo: neither is undone. Renaming the craft does not rename its file.
Source: `specs/topic-protocol.md` §5.4. Open: DEC-96.

## 4. Configuration through edits

**EDIT-12 · Provisional.** A part's configuration (tank loadout and starting amounts, feed marks, stage) lasts as long as the part: through being moved, pulled off and re-attached, undo and redo, saving and opening, a launch and a revert to the editor. Only deleting the part ends it.
Source: chosen while building. Open: DEC-103.

## 5. Undo and redo

**EDIT-13 · Provisional.** Every change to the craft is one step the player can undo and redo: a part placed, moved, attached, detached from the craft or deleted; a staging change; a loadout or a feed mark. There is one history, whichever way the change was made. How many steps can be undone and how many redone is known at every moment.
Source: chosen while building. Open: DEC-103.

**EDIT-14 · Provisional.** An undo gives back exactly the craft as it was: the same parts, their configuration, the same stages in the same order. Parts lying loose are left as they are, except one that the restored craft has again, which is then gone. Where only configuration or staging changed, the craft in the scene is not rebuilt.
Source: chosen while building. Open: DEC-103.

**EDIT-15 · Provisional.** What is not a step: picking up a new part and holding it, putting a loose part down, deleting a loose part, the craft's name and description, and a report from KSP's editor that restates the craft (EDIT-17).
Source: chosen while building. Open: DEC-103, DEC-96.

**EDIT-16 · Provisional.** The history holds the last 64 steps. When one more is recorded the oldest is forgotten; an undo with no step left is refused. A new change after an undo discards what could have been redone.
Source: chosen while building. Open: DEC-39.

**EDIT-17 · Provisional.** A report from KSP's editor whose parts are all within 0.1 mm of where the craft has them (1 mm for the root's height, and within a small angle) changes nothing: no step, no new revision.
Source: chosen while building. Open: DEC-38.

**EDIT-18 · Provisional.** The history is not saved. Starting a new craft, opening a craft file, loading a game and entering the editor start it afresh. A revert to the editor brings the craft back with the history it had at launch.
Source: chosen while building. Open: DEC-39.

## 6. Craft files

**EDIT-61 · Designed.** Craft files belong to a save. A save's craft files are its own: the crafts of other saves are never listed or opened. A save has one list of crafts, whichever building they were made in.
Source: owner, 2026-12-14 (DEC-107).

**EDIT-62 · Designed.** There are no subassemblies. Building from reusable pieces is a later, Nova-designed feature.
Source: owner, 2026-12-14.

**EDIT-19 · Inherited.** The player can save the craft to a craft file of the save under the craft's name. Saving under the craft's own name replaces the save's file of that name without asking.
Source: old `Nova/Patches/CraftFilePatches.cs` `SaveShipToPath_Prefix`; owner, 2026-12-14 (DEC-107).

**EDIT-20 · Provisional.** The player can save the craft under another name, and knows before anything is written whether that name will replace a craft file of the save or make a new one. Saved under another name, the file takes that name and the craft in the editor keeps its own; the editor's craft then counts as saved, against that file.
Source: `specs/ui-design.md` §19.1. Open: DEC-105.

**EDIT-21 · Inherited.** A craft file holds the craft as built: its parts, how they are attached and posed, each part's Nova configuration, the staging order, and the craft's name and description. It holds no part identities: opening it gives every part a new one. With the craft it holds a summary, for the save's list of craft files: part count, stage count, mass, and when it was saved.
Source: old `CraftFilePatches.cs` `BuildCraftFile` (`CraftMetadata`); `proto/nova.proto` (`CraftFile`, `CraftMetadata`). Open: DEC-93, DEC-168.

**EDIT-22 · Inherited.** The player can open any of the save's craft files. Opening one replaces the craft in the editor (EDIT-23), gives every part a new identity, and starts the history afresh (EDIT-18). Stock's sample crafts are never offered.
Source: old `Nova/Patches/CraftBrowserPatches.cs` (`BuildStockCraftList_Prefix`); owner, 2026-12-14 (EDIT-61).

**EDIT-23 · Inherited.** Before starting a new craft or opening a craft file replaces a craft that is unsaved (EDIT-26), the player is asked to confirm; a craft that is not unsaved is replaced at once.
Source: stock `EditorLogic.NewShip`. Open: DEC-93.

**EDIT-24 · Provisional.** A craft file can be deleted, once the player confirms. Deleting is not undone. The craft in the editor is not touched; if that was the file it was last saved to or opened from, it counts as unsaved from then on.
Source: chosen while building. Open: DEC-96.

**EDIT-25 · Provisional.** A craft file can be renamed. It keeps its craft, its description and when it was saved; a rename never replaces another file. The craft in the editor is not renamed, and if it was saved to that file it stays saved, against the new name.
Source: `specs/topic-protocol.md` §5.6. Open: DEC-96.

**EDIT-26 · Provisional.** The craft is *unsaved* when it has parts and is not what it was when last saved or opened: its parts (the same parts, posed as they were), their configuration, the staging order, its name or its description. "The same parts" means the same part identities: a craft rebuilt from new parts to look the same is still unsaved. Loose parts do not count. It is a comparison, not a mark set by a change: undoing back to the saved craft clears it. A craft that has never been saved or opened since it began (a new craft, entering the editor, a new or loaded game) is unsaved as soon as it has a part; so is one whose file has been deleted. A revert to the editor keeps what was saved, since files are not rewound. An empty editor is never unsaved.
Source: chosen while building. Open: DEC-96.

**EDIT-27 · Provisional.** A game saved while the editor is open keeps the craft that is open; loading that game brings the craft back, with no history and counting as never saved.
Source: chosen while building. Open: DEC-96.

## 7. Launch

**EDIT-28 · Provisional.** A craft cannot be launched when it has no parts, or when it uses a part that has no Nova definition (which a craft file can hold though no such part can be added in the editor). A refused launch gives the reason.
Source: chosen while building. Open: DEC-45, DEC-52.

**EDIT-29 · Designed.** A tank nobody has loaded launches empty; that does not stop the launch (TANK-30).
Source: owner, 2026-12-11 (DEC-11).

**EDIT-30 · Provisional.** Nothing else stops a launch: nothing about staging, nor a missing command part or power. A craft with no command part, no stages, or no power launches.
Source: chosen while building. Open: DEC-45.

**EDIT-31 · Inherited.** A launch is checked against the craft (EDIT-28 to EDIT-30) and against Nova's own state of the game. Stock's career state (a facility's limits, parts bought, funds) plays no part in it.
Source: `specs/architecture.md` D7. Open: DEC-106.

**EDIT-32 · Designed.** There is one launch site, the launch pad, and every craft is launched onto it. The player does not choose a site.
Source: owner, 2026-12-14 (DEC-107).

**EDIT-33 · Inherited.** The craft launches as it was built: each tank with its starting amounts (TANK-41), batteries full (POW-3), standing on the site as it stood in the editor. Loose parts are not launched. The craft stays open in the editor and can be launched again.
Source: old `CraftFilePatches.cs` `SaveShip_Name_Prefix`.

**EDIT-34 · Designed.** Before launching a crewed craft the player assigns kerbals to its seats. Crew assignment is Nova's: it works from Nova's parts and seats, not stock's.
Source: owner, 2026-12-14.

## 8. Revert to the editor

**EDIT-35 · Inherited.** From a flight the player can revert to the editor: the editor opens with the craft as it was launched, with the history it had at launch (EDIT-18) and counting as saved or unsaved against the save's files as they are (EDIT-26).
Source: stock `FlightDriver.RevertToPrelaunch`.

## 9. Part information, part options and starting poses

**EDIT-36 · Inherited.** Every part the player can build with has information the player can read before placing it: what the part is and its Nova figures (ENG-22 for an engine; an engine is named by its class, ENG-26).
Source: old `Nova.Core/Telemetry/PartInfoFormatter.cs`; `Nova/Patches/PartListTooltipPatches.cs`.

**EDIT-60 · Provisional.** The same information (EDIT-36) can be read for any part already on the craft that has a Nova definition.
Source: chosen while building. Open: DEC-143.

**EDIT-37 · Inherited.** In the editor the player can set the options a part has, such as a stack decoupler's full separation (STAGE-12).
Source: old `Nova/Telemetry/NovaPartTopic.cs`; STAGE-12.

**EDIT-38 · Inherited.** In the editor the player sets how some parts start: a landing leg can be set to launch extended, and to wait for staging before it can move.
Source: old `Nova/Telemetry/NovaPartTopic.cs` ops `setLandingLegStartsDeployed`, `setLandingLegRequiresStaging`; `Nova.Core/Components/Structural/LandingLeg.cs` (`StartsDeployed`, `RequiresStaging`).
