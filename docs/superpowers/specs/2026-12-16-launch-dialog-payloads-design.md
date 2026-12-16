# Launch dialog and payloads

Date: 2026-12-16. Status: design, approved in conversation; not built.

## Intent

Launchers and spacecraft are designed separately, the way a launch provider and its customers work: a launcher is built once for a class of payload, and flown many times with different spacecraft on it. A launcher carries a **Payload** part, a stand-in for whatever it will carry, sized and weighed like a contract. A spacecraft carries a **Payload Adapter**, a marker that says "this craft is mounted at this attach node"; it is not a real part and never flies. At launch the player chooses, in a new **Launch dialog**, which spacecraft goes in each Payload slot; the server composes the two into one vessel.

This needs three things Nova does not have: procedural parts (a part whose shape the player sets), Nova's own parts (both new parts are Nova's, not stock's), and a launch dialog (today the editor's LAUNCH goes straight to the pad, and the space centre's pad does nothing of Nova's).

## Goals

- A **Payload** part: a cylinder with a radius and a length, a taper at each end, and a mass, all set by the player in the editor. The launcher's previews (delta-v, thrust-to-weight) count it at that mass.
- A **Payload Adapter** part: a marker ring of one diameter the player sets, fitted to a spacecraft at its mounting interface (often under its engine). It has no mass, counts in none of the spacecraft's figures, and never flies.
- A **Launch dialog**, tabbed, reached from the launch pad in the space centre and from the editor's LAUNCH: the launcher, the mission's name, the payload in each slot, crew (a placeholder).
- **Composition at launch**: each Payload part is replaced by the chosen craft, attached by the node its adapter marks to the node the Payload part was on (normally a decoupler's); both stand-ins are removed and the result is one vessel.
- **The Payload part is a contract**: a payload outside its envelope, heavier than its mass, or with an adapter of another diameter is launched with a warning, never refused.
- **Procedural parts** as general infrastructure: a definition declares a shape and the ranges of its dimensions; the server holds each part's dimensions and works out its geometry.

## Non-goals

- **Nesting.** A craft that has Payload parts cannot be chosen as a payload. (Can be added later without undoing anything.)
- **Flying a launcher with an empty slot.** A Payload part with no craft chosen refuses the launch. A *mass simulator* part, an inert flying mass for qualifying a launcher, is a later piece of work.
- **Crew assignment.** The Crew tab is a placeholder; seating stays as it is (`World::seat_crew`, the available kerbals).
- **Choosing a launch site.** One site, the launch pad (EDIT-32).
- **Fairings.** Nothing encloses the payload; the Payload part's envelope is the contract, not a shroud.
- **Real drag cubes for either part.** Neither flies.
- **A physical payload adapter** (a flying cone or truss with mass). The mating hardware is the launcher's own decoupler.

## Anti-goals

- A Payload part or a Payload Adapter reaching KSP's physics in any vessel. Composition removes every one of them, or the launch is refused.
- The adapter changing any figure of the spacecraft it is on (mass, delta-v, thrust-to-weight, power).
- Geometry of a procedural part worked out in C#, or the same dimension in two places. The server owns the dimensions and everything derived from them (CLAUDE.md: "Do not ... work it out in C#").
- The payload's choice changing the launcher's craft document. The launcher document stays a launcher; what flies is composed for the launch only.
- A second rule for reach, drain order, staging or decoupling for composed vessels: the composed craft goes through `World::launch_craft`, `staging.rs` and the existing rules like any other.

## Constraints from the project

- Configuration is the server's, keyed by part id, never a `KSPField` (architecture §9). A part's dimensions are configuration.
- Attach nodes come from KSP's report (`ReportInstall`) for every part today. **For a procedural part this changes:** its nodes move with its dimensions, so the server computes them from the shape and sends them; KSP moves the part's nodes to match. `specs/architecture.md` §5.6's table of sources gets a row for this.
- The UI never acts on the game through Dragonglass; actions go to the server (`specs/ui-design.md` §3). A click on the pad is KSP's visual state and may come to the UI over Dragonglass, like `NovaVesselPointer`; the launch itself is a topic command to the server.
- Nova's space centre scene has no UI route today (`SceneRoutes` registers MAINMENU, FLIGHT, EDITOR).
- Headless KSP cannot render drag cubes (CLAUDE.md, Fast boot). Neither new part flies, so a placeholder cube serves both.
- Specs: a new mechanics spec `specs/design/payloads.md` (rule ids `PAY-n`), changes to `design/editor.md` §7 (launch goes through the dialog; refusals), `ui-design.md` (the dialog, the space centre), `topic-protocol.md`, `architecture.md` §5.6, `part-data.md` (procedural definitions). Gaps go to `porting` issues as usual.

## Approaches considered

1. **The server composes the vessel at launch** (chosen). The server builds one `CraftDef` from the launcher and the chosen craft files, and launches it through `World::launch_craft`; KSP materialises it like any launch. Structure stays the server's; no new path through KSP.
2. **Compose in stock's editor and launch from there.** Rejected: there is no editor in the space centre, and it would put a payload into the launcher's document and its history.
3. **Launch two vessels and join them in KSP.** Rejected: KSP would be deciding structure, against architecture §5.5.

For procedural geometry:

1. **The server computes geometry from the definition's shape and the part's dimensions** (chosen); KSP builds a mesh and moves nodes to what it is sent.
2. **A C# shape module computes geometry and reports nodes back.** Rejected: the contract's numbers would live in two places, and Nova data would be worked out in C#.

For the envelope check: **KSP reports each part's bounding box** (per variant) in `ReportInstall`, and the server checks the payload craft against the Payload part's shape (chosen). Checking only mass and adapter diameter was rejected: "outside the envelope" would never be caught.

## Design

### 1. Procedural parts

- A definition may carry a `[shape]` table: `kind` (`"payload"` or `"adapter"` for now) and, for each dimension the kind has, its range and default, units in the key names (`diameter_m`, `length_m`, `top_taper_m`, `bottom_taper_m`, `mass_kg`, ...). `defs.rs` documents and strictly reads it, like every other table.
- A part's dimensions are configuration in the craft document (`PartConfig`, a new `shape` field), set by a topic command (working name `SetPartShape`: part id, dimension values), checked against the definition's ranges, undoable like any edit (EDIT-18), saved in the craft file. A new part has the definition's defaults.
- From the dimensions the server derives: the attach nodes (positions and sizes), the part's bounding volume, its mass (the Payload's configured mass; the adapter's is zero). These replace what KSP's report would give for such a part.
- KSP: one part module for procedural shapes (in `Nova.Client`) builds the mesh and colliders from the shape kind and dimensions it is sent, and moves the part's attach nodes to the positions sent. It holds no state of its own and renders from what the server last sent (architecture: modules render from current server state). Dimensions reach it with the part's data in `SetEditorCraft` (editor) and `Reconcile` (flight).
- When a dimension changes in the editor, parts attached to the moved node move with it (as stock's own procedural-part mods do); the structure report that follows restates the document and changes nothing (`placement_close`).
- The player sets dimensions in the part menu (EDIT-37, part options; `ui-design.md` §7.6).
- These are Nova's first own parts: `PART` configs in `GameData/Nova/Parts/` (a minimal model, the module above), definitions in `data/Parts/Nova/`.

### 2. The Payload part

- Shape: a cylinder of a diameter and a length, with a taper at each end (a frustum to a smaller radius over a set length); and a mass, kg. The mass is all dry mass, no resources.
- Design numbers (agreed 2026-12-16):

  | Dimension | Range | Default |
  |---|---|---|
  | Diameter | 0.625–10 m | 2.5 m |
  | Length | 0.25–20 m | 4 m |
  | Each taper | length 0 to half the part's length, to an end radius ≥ 0 | none |
  | Mass | 10 kg–200 t | 2 t |
- One attach node, at the bottom face centre, size from the bottom radius. It stack-attaches by it (normally to a decoupler's top node) and may surface-attach by the same face. Nothing attaches to it. *(My call: a stand-in with children would raise what happens to them at composition; a single node removes the question.)*
- In the editor it counts in every preview at its mass, and draws as a translucent volume so it reads as a placeholder.
- It is never launched: a launch whose composed craft still holds a Payload part is refused (§4).
- Drag cubes: a placeholder cube is enough, since it never flies; nothing has to be rendered.

### 3. The Payload Adapter part

- A marker, not a real part. It says "this craft is mounted at this attach node": the node of the spacecraft part it is attached to (normally its engine's bottom node) is the one that will meet the launcher's decoupler.
- Shape: a thin ring of one diameter, 0.3125–10 m, default 1.25 m (agreed 2026-12-16); the diameter is the interface the launcher's decoupler must match. Its thickness is fixed and drawn only. One attach node.
- No mass, no resources, no behaviour. It counts in none of the spacecraft's figures: mass, delta-v, thrust-to-weight, power. The editor's previews leave it out entirely.
- It never flies. Composition removes it (§4). Launching a payload craft on its own (no launcher) removes it too: it marks something and is nothing, so it does not stop a test flight of the spacecraft. *(My call.)* A placeholder drag cube is enough.
- A craft is a **payload craft** if it has exactly one Payload Adapter and no Payload part. A craft with two adapters is not offered, and the dialog's list says why if the player looks for it. *(My call.)*

### 4. Composition at launch

The server, given the launcher (the editor's document or a craft file) and a craft file for each Payload part:

1. Checks the launcher as today (EDIT-28) and that every Payload part has a craft chosen; otherwise refuses, naming the empty slot by its title and position.
2. For each slot: removes the adapter from the payload craft and re-roots the payload's tree at the part the adapter was attached to (the *mounting part*). It places the payload so that the mounting part's node that held the adapter coincides with the node the Payload part was attached by, facing it, and attaches the mounting part by that node to the Payload part's parent in the Payload part's place. Roll about that axis: the payload keeps the orientation it was built in, relative to the Payload part's pose on the launcher. *(My call.)*
3. Removes the Payload parts.
4. Staging: the payload's stages are kept as they are and merged above the launcher's stack (agreed 2026-12-16). The decoupler under the payload is the launcher's, so it fires first; once it has, the payload is an independent vessel with its own staging stack, exactly the stages it was built with (`Vessel::restage`). With several payloads, their stages are merged level by level above the launcher's (each payload's first stage together, then each one's second); this only shows before separation. Feed marks keep their stages. One rule for both (`staging.rs`), as when parts join a craft.
5. Tank loadouts, starting amounts, solar and radiator starting states, antenna modes: each part keeps what its own document said.
6. Launches the result through `World::launch_craft`. The vessel is named by the mission name (§5).

Revert to launch reverts to the composed vessel. Revert to the editor opens the launcher's document (the one the launch came from), as EDIT-35.

The launcher's document is not changed by any of this.

### 5. Checks: the contract

Computed by the server for each slot as soon as a craft is chosen, shown in the dialog beside the slot, never refusing:

- **Mass.** The payload craft's launch mass (dry plus starting amounts) against the Payload part's mass. Warns when heavier; shows both always.
- **Envelope.** Each part of the payload craft as its bounding box (from KSP's report, under its variant, at its placement), in the mated frame, against the Payload part's solid of revolution. Warns when any part sticks out, naming the part and by how much. *(Bounding boxes are conservative; a warning on a part that only grazes the envelope is acceptable.)*
- **Interface.** The adapter's diameter against the size of the node the Payload part was attached by (the launcher's decoupler). Warns when they differ.

### 6. The Launch dialog

```
┌ LAUNCH ─────────────────────────────────────────────┐
│ [ Vehicle ] [ Payloads ] [ Crew ]                   │
├─────────────────────────────────────────────────────┤
│ Payload 1  (top, Ø 2.5 m × 6.0 m, ≤ 4.2 t)          │
│   [ Mun Lander II            ▾ ]                    │
│   ⚠ 4.6 t: 0.4 t over this payload's mass           │
│ Payload 2  (side, Ø 1.25 m × 2.0 m, ≤ 0.8 t)        │
│   [ choose a craft…          ▾ ]                    │
├─────────────────────────────────────────────────────┤
│ Mission  [ Mun Lander II on Kerbal X ]              │
│ Payload 2 has no craft          [ LAUNCH ] (dim)    │
└─────────────────────────────────────────────────────┘
```

- **Reached** from the launch pad in the space centre (stock's `LaunchSiteFacility.OnClicked` patched to open it instead of stock's `VesselSpawnDialog`) and from the editor's LAUNCH (which now opens it instead of launching). The same Svelte component in both scenes; the space centre gets a UI route (`SPACECENTER` → `@nova/spacecenter`).
- **Vehicle tab.** From the space centre: the launcher, chosen from the save's craft files (payload crafts are listed too; any craft can be launched alone if it has no Payload part). From the editor: the open document, not changeable. Under it the composed vehicle's figures: mass at launch and each stage's delta-v and thrust-to-weight, from the server's burn of the composed craft (`preview.rs`, never a second rule). *(My call; cheap given the preview exists, and it is what the player needs to judge the combination.)*
- **Payloads tab.** One row per Payload part, labelled by position and its contract (diameter, length, mass). Each offers the save's payload crafts; the checks of §5 under the row. With no Payload parts the tab says so.
- **Crew tab.** A placeholder: "Crew is assigned automatically." (EDIT-34 stays a porting gap.)
- **Mission name.** The launched vessel's name. Default: the launcher's name; with one payload, "<payload> on <launcher>". Editable.
- **LAUNCH** is lit when the server would accept the launch; otherwise the reason is beside it (EDIT-28 and the empty slot). The launch is a topic command (working name `LaunchMission`: launcher = document or a craft file, a craft file per Payload part id, the name); the server launches and directs KSP into flight.
- **The last launch is remembered** for the server session: opening the dialog for a launcher (by its craft file, or the editor's document by its name) fills each slot with the payload last launched in it. Not saved (agreed 2026-12-16).
- **Without Nova's UI** (no Dragonglass): the pad does nothing of Nova's, and the editor's LAUNCH launches the document directly, as today. A craft with Payload parts launches with its slots empty: the Payload parts are removed and the launcher flies free (agreed 2026-12-16). The refusal of an empty slot is the dialog's alone.

### 7. Data the server needs that it lacks

- KSP's install report gains each part's bounding box, per variant (`LoadedPart`).
- `CRAFT_FILES` rows gain what the dialog needs: whether a craft is a payload craft, has Payload parts (and their contracts), its adapter's diameter, its launch mass.
- The dialog's checks and composed figures: a topic for the launch being set up (working name `LAUNCH_SETUP`), recomputed when a choice changes.

## Left to the builder

- Proto shapes and names (`SetPartShape`, `LaunchMission`, `LAUNCH_SETUP`, the `ReportInstall` bounding boxes), and protocol version bumps.
- How the server tells KSP to enter flight after a launch from the space centre (today KSP asks for the launch from the editor and loads the scene itself).
- The mesh and collider construction, the minimal `PART` configs and models, and moving attached children when a node moves.
- Exact taper parameterisation (end radius and length, or angle).
- How the dialog gets the click from the space centre (a Dragonglass topic from `Nova.Client.Dragonglass`, like `NovaVesselPointer`).
- Harness coverage: a launcher with a Payload part and a payload craft composed and flown from the space centre's pad; the editor's LAUNCH through the dialog; a refusal for an empty slot.
- Rule ids and wording in the specs.
