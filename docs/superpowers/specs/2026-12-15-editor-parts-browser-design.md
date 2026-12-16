# Nova's editor parts browser

Date: 2026-12-15. Decisions are the owner's unless marked *(my call)*.

## Intent

In the editor the player chooses parts from Nova's own parts list, drawn by Nova's UI, in place of stock's. Stock's list sorts parts by stock's categories and shows stock's tooltip, with stock's figures; under Nova a part is what its Nova definition says, and the list should be in Nova's terms and read only the server's catalogue. This is the first piece of the editor journey (choosing parts, reading about them, opening and saving crafts) feeling like Nova's.

The UI is a copy of KAD's parts browser (`~/dev/kad`, `ui/apps/kad/src/PartBrowser.svelte` and `palette/`), the browser alone. KAD stays a stock-KSP mod and the two diverge: copy, do not share a core.

## Goals

- A column at the left edge of the editor (layout A of the mockup, `/home/alx/dev/nova/target/mockups/parts-browser.html`, untracked), where stock's list was. The rack stays at the right.
- Categories down the side, the chosen category's parts in collapsible sections and subsections of tiles, and a search field. A tile is the part's still picture and its title.
- Pointing at a tile shows the part's card (EDIT-36, ENG-22) beside the browser, with the part turning in it.
- Clicking a tile puts the part in the player's hand; stock's editor attaches it as it does today. While a part (or a subtree taken off the craft) is held, clicking anywhere in the browser, a tile included, throws it away and picks nothing up, as stock's list does (`EditorLogic.OnPartListIconTap`). *(My call: KAD's replace-in-one-click is not copied, since one click would then end a carried subtree's ids, configuration and staging places.)*
- The categories, the groups and which part is in which are designed data in Nova's definition files, served on `CATALOG`. The UI draws whatever the catalogue gives; no group (diameter included) is special to it.
- Stock's parts list and its tooltip are hidden where Nova's UI is installed.

## Non-goals

- KAD's hotbar, command palette, radial swap and dockable palettes (Favorites, Recent).
- Subassemblies, choosing a part's variant from the list, stock's sort orders.
- Facts the catalogue does not carry yet (manufacturer, description, cost): the card shows what `CATALOG` has.

## Anti-goals

- **No new look.** The mockup was drawn in the abandoned redesign's look (B612, the white palette); only its layout is taken. The browser is drawn with the restored theme and the old shared pieces (`specs/ui-design.md`: `theme/nova-overrides.css`, IBM Plex, `components/common/`), and KAD's components are restyled into it.
- **The plugin never knows what a part is.** It renders pictures and picks up a part by name; every fact the player reads comes from the server.
- **No stock categories, `PartClassifier` or stock `GetInfo` text** (KAD's catalogue layer is not copied).
- **No game action through Dragonglass.** Picking a part up changes the game and goes through nova-server.

## Constraints

- Layering (CLAUDE.md, refined by the owner for this work): an action in the game goes UI → nova-server → KSP. Visual composition is between the UI and the C# layer, over Nova's Dragonglass topics, with no server involved: the still pictures of parts, and which part the card's camera shows.
- Part definitions are hand-owned TOML (`server/nova-server/src/defs.rs`); a definition file that is wrong refuses every game, naming file, line and column.
- Specs: `specs/ui-design.md` (EDIT-4, EDIT-36, §EDITOR's layout sketch) currently says KSP's parts list stays and gets rewritten in the same work; any gap left goes in a `porting` issue (#39, EDIT-36, and #50, ENG-22, are closed by this if met).
- Protocol: `nova_topics.proto` changes bump `PROTOCOL_VERSION_CURRENT`; no compatibility code.
- KSP-in-the-loop tests run headless, where there is no graphics device: pictures cannot be checked there (blank pictures are acceptable headless; the picking and hiding are testable).

## Approaches

1. **Nova's own list drawn in the UI, copied from KAD** (chosen). The list is entirely Nova's: its categories, its card, its search. Costs a copy of KAD's UI and three thin editor operations.
2. **Keep stock's list and patch it**: hide stock's tooltip, report the hover, show Nova's card beside it. Cheaper now, but the categories, search and layout stay stock's and every further change is another patch on stock's UI.
3. **Split KAD into a shared core.** Rejected: KAD and Nova will diverge (stock-fed vs server-fed), and every parts-list change would cross three repositories.

For the turning part: the part camera lives in Nova (`Nova.Client.Dragonglass`), not Dragonglass, using Dragonglass's existing public stream API. Putting it in Dragonglass was considered and dropped: it needs no change there, and Nova would otherwise wait on Dragonglass landing first.

## Design

### Data: categories and groups

- The hierarchy is KAD's (owner's decision): a category list down the side; inside a category, collapsible sections; inside a section, optional collapsible subsections; then the tiles.
- One file, `data/Parts/groups.toml`, declares the categories, their sections and any subsections, in display order, each with a key and a title. Its format is documented in `defs.rs` with the rest.
- Every part definition names its full path with one key: `group = "avionics.communication"`, or with a subsection `group = "propulsion.vacuum.hydrolox"`. A part with no `group`, or one naming a path that is not declared, is an error in that file (refuses the game). The fixtures under `server/nova-server/fixtures` get groups too. A category or section with no part in the catalogue is not shown.
- The taxonomy (owner-approved; the builder places all 223 definitions in it and the owner corrects placements at review):
  - **Avionics:** Probe cores · Attitude (reaction wheels, RCS) · Communication (antennas)
  - **Crew:** Command (pods, cockpits) · Living (cupola) · Airlocks
  - **Propulsion:** by class (booster, sustainer, vacuum, solid, ion), subsections by propellant
  - **Tanks:** by size (0.625 m, 1.25 m, 1.875 m, 2.5 m, 3.75 m, 5 m, Mk2, Mk3, radial, adapters), plus monopropellant and xenon for the tanks whose contents are fixed. *(Controller's ruling at build: the owner's line was "by contents, subsections by size", but every general tank's default loadout is kerolox, and a general tank is loaded for whatever engine it feeds, so "by contents" put every general tank in one section.)*
  - **Power:** Storage (batteries) · Generation (solar, RTG, fuel cells) · Heat (radiators)
  - **Aeronautics:** declared, nothing designed yet
  - **Structural:** Coupling (decouplers, docking ports) · Landing (legs) · Lights
  - **Science:** Instruments (thermometer, Mystery Goo) · Data storage
- `data/Parts` is hand-maintained from now on: the `port` command and `just port-parts`, its stale check, the test holding definitions to the converter's output and the header / `# Hand-ported` requirement are removed. `legacy/configs/overrides` is deleted (owner's decision), and with it everything in `tools/stock-census` that reads it: `port.rs`'s comparison code, the census README's tables built from the port (removed, dropped, patch counts) and the tests comparing definitions with the converter's output. The census keeps what it learns from KSP's parts and Nova's definitions. CLAUDE.md and `specs/part-data.md` change with it.
- The taxonomy is drafted by the builder for all 223 definitions and corrected by the owner at review. Starting proposal *(my call)*: Command (pods, probe cores, reaction wheels), Engines (by class then propellant: booster kerolox, booster hypergolic, sustainer, vacuum methalox, vacuum hydrolox, solid, ionic), Tanks (by size: 0.625 m, 1.25 m, 2.5 m, 3.75 m, radial, Mk2/Mk3 as they exist), Power (batteries, solar, RTG, fuel cells), Coupling (decouplers, docking ports), Utility (RCS, antennas, legs, lights, radiators, science).

### Server

- `CATALOG` gains the declared tree in order (key, title per node) and each `PartInfo` gains its group path. The browser shows the parts the catalogue lists. Two of them are parts stock hides from its own list (`Size2LFB`, `HighGainAntenna5`: `TechHidden`, `category = none`); they have a Nova design, so Nova's browser shows them like any other *(my call)*.
- Two new `EditorActionKind`s (with a new string field for the part name; `arg` is a `uint32`; both protocol versions bump): pick a part up by name, and throw away the held part. The server refuses a pick for a part not in the catalogue (message names the part by title where it has one) and passes the rest to KSP as the existing `EditorAction` directive. Neither touches the craft document: a part enters the document when stock's editor attaches it and the structure report says so, as today.

### Plugin (`Nova.Client`)

- Carry out the two actions on stock's editor through stock's `OnPartListIconTap` / `OnPartListBackgroundTap`, as KAD's `pickPart` and `dropHeldPart` do (`~/dev/kad/mod/Kad/src/Catalog/KadPartCatalogTopic.cs`), without KAD's drop-then-pick replace. The UI sends throw-away, not pick, while something is held; a pick that arrives while something is held does what stock's icon tap does (throws away only).
- Where `NovaUiPresent`, hide stock's parts list, its category bar and tooltip (stock's Parts/Actions/Crew/Cargo tabs are already hidden with its toolbar) (KAD's `EditorUiHider.cs` shows which objects), keeping stock's list alive since the `NovaDefined` filter and stock's own code reference it. Without Nova's UI, stock's filtered list stays, as the toolbar does.
- The test hooks gain a way to pick and throw away through the new actions, and report whether stock's list is shown (`parts_list_shown` exists).

### Plugin (`Nova.Client.Dragonglass`): pictures

- The project references `Dragonglass.Hud.dll` (stream push) as well as `Dragonglass.Telemetry`. Porting references: the old mod's turning part, `legacy/Nova/Telemetry/NovaPartPreviewCapture.cs` (editor-scoped, already rendering to a `PunchThrough`), and its tooltip patch, `legacy/Nova/Patches/PartListTooltipPatches.cs`.
- **Still pictures:** a capture copied from Dragonglass's internal `PartIconCapture` (as KAD copied it), one still per catalogue part, served on a Nova Dragonglass topic keyed by part name. Captured lazily on entering the editor and kept for the KSP process.
- **The turning part:** the UI tells the C# side which part the card shows (on Nova's Dragonglass topic, an op such as `showPart(name)` and `showPart("")` to stop). The C# side holds an off-screen camera on that part's icon model, turns it, reads the frame back and pushes it with `NativeBridge.DgHudNative_PushStreamFrame` under one stream, `nova-part-preview` (ids hashed FNV-1a as Dragonglass documents), removing the stream when the card closes or the scene changes. The topic's data says which part the stream shows, and the card mounts `<PunchThrough id="nova-part-preview">` only while that is its part.
- Headless, no picture exists; the card shows the still placeholder.

### UI (`ui/apps/nova`)

- `components/editor/parts/` *(my call)*: the browser copied from KAD's `PartBrowser` / `PartPalette` / `PartCard`, restyled to Nova's theme, fed by `CATALOG` (categories, groups, parts) and the pictures topic. Search matches title and group title.
- The card is the existing `PartInfoPopup` content (also used by the part menu), with the turning picture at its head.
- Clicking a tile sends the pick action over the topic channel; clicking the browser's background while the editor state says a part is held sends the throw-away action. What is held is read from `NovaEditorState`, which gains the held part's name.
- `EditorHud` places the browser at the left edge, under Nova's toolbar.
- The `dev.ts` editor scene shows the browser against the topic-client mock (pictures absent).

### Specs and docs

`specs/ui-design.md` (the editor's layout, EDIT-4, EDIT-36), `specs/architecture.md` (what the editor offers), `specs/topic-protocol.md` (CATALOG, editor actions), `specs/part-data.md` and CLAUDE.md (groups, hand-maintained data, the layering refinement, the browser) are updated; #39 and #50 are closed or updated with what is left.

## Tests

- Server: a definition with no group or an undeclared group refuses with file, line, column; the catalogue serves groups in declared order and every part's group; a pick for an unknown part is refused; both actions reach the client as directives (through the protocol, `tests/`).
- Shipped data: every definition in `data/` has a declared group (the existing definitions test).
- UI: the browser's grouping, search and click/throw-away logic as pure functions with vitest; the topic-client mock serves groups.
- KSP in the loop (`nova-editor-*`): with `NOVA_UI=1`, stock's list is hidden; a part picked through the action is in hand, attached, and appears in the document; throw-away empties the hand.
- Pictures and the turning part are checked by eye on the laptop.

## Left to the builder

Placing each part in the taxonomy (the owner corrects at review), file and component names, how the camera is lit and framed (stock's tooltip camera is the reference), the frame rate of the turning stream, the topic shape of the pictures, and the order of work (the pictures and the turning part depend on nothing else and can go in parallel with the data and server work).
