# Where the staging stack lives, in the editor and in flight

## Intent

In both scenes the staging stack and the vessel rack share the right edge, and the stack wins: it is bottom-anchored, grows to half the screen, and the rack's bottom stops at its top (`StagerDock` publishes `--nova-stager-h`, `SideRack` clears it). With four stages the rack has about 60 % of the height, and a tank's loadout editor scrolls inside that. The stack itself is about 80 px wide at two-thirds size, so its text is barely legible, and the screen to its left, under a cramped rack, is empty.

The two scenes need different things from staging:

- **Editor:** setting staging up. The stack is an editing surface on a par with the tanks, and the two refer to each other (a tank's feed marks name stages, STAGE-43; a stage's card names the tanks it drops).
- **Flight:** knowing which stage the craft is on and what comes next, at a glance, without hunting for it.

The scenes may differ, but they must read as views of one system, not two independent things.

## Goals

- In the editor, staging and the rack's other sections never squeeze each other, and the stack's cards are readable.
- In flight, the next stage is always in view, and the stack's height is bounded, so the rack above it keeps a predictable share of the screen.
- Consistency: the same card (stage number badge, part icons by kind, ΔV / TOT / TWR, the "drops ..." line), the same order (first to fire at the bottom, STAGE-27), the same commands (drag and right-click, STAGE-30) in both scenes.

## Non-goals

- No change to what staging does or to any server command or topic.
- No floating windows, and no divider for the player to drag between panes.

## Anti-goals

- In flight, the next stage must not be scrollable out of view or collapsible away.
- In the editor, staging must not lose any editing ability it has today (STAGE-30 to STAGE-35, "Not staged", the messages above the stack).

## Approaches considered

1. **Editor: staging is a section of the vessel rack. Flight: a compact, capped instrument at the bottom right.** Chosen. Each scene gets the form its job needs. In the editor the cards are full rack width, staging sits beside the tanks it cross-references, and one scroll holds everything. In flight the stack stays where stock's stager is, and its height has a cap. Costs: in the editor staging is not where KSP players expect it, and dragging a card has to scroll the rack at its edges.
2. **Both scenes: one docked column with two collapsible panes and a divider.** Familiar and uniform, but it adds the chore of managing the divider and keeps the stack a narrow strip still fighting over height.
3. **Editor: staging as a second full-height column beside the rack.** Wide cards and full height, but it takes about another 200 px off the editor's view of the craft.

Also rejected: **the vessel window floats** (option B). It would cover the craft in the editor, it adds window management, and it does nothing for the stack's legibility.

## Design

### Editor

- The editor's rack (`EditorVesselPanel`) gains a **STAGING** section, an accordion section like TANKS and POWER, with its open state kept like theirs. Order: STAGING, TANKS, POWER. *(My call: staging is the craft's shape, and the tanks' feed marks read in its terms.)*
- `StagerDock` is not used in the editor, and the rack runs to the bottom of the screen.
- The section holds everything the stack holds today: + STAGE, the cards with the first-firing stage at the bottom, "Not staged" under them, and the lines above them (No Δv, refusals, detached counts, "Sent. Waiting for nova-server.").
- The cards are drawn at full size and full rack width: the badge, icons and figures share one header row where they fit, with "drops ..." under them. It is the same card as in flight, laid out for the width. *(Details are left to the builder, within the existing look: §1 to §3 of `specs/ui-design.md`.)*
- A drag inside the section scrolls the rack when the pointer nears its top or bottom edge.
- Pointing at a stage still lights its parts. Right-clicking a part still opens its TANKS row (TANK-34).

### Flight

- The stack stays bottom-right where stock's stager is (`StagerDock`), and the rack still docks above it.
- **Capped by default:** it shows the stage that fires next (lit) and at most two stages after it. Above them, one "+N more" row stands for the rest. *(My call on the number: three cards cover "now and what's coming up" without growing.)*
- "+N more" expands the stack to every remaining stage, with today's limit (half the screen, scrolling beyond). Collapsing returns it to the cap. Whether it is expanded is kept per scene, like the rack's width.
- Editing in flight (STAGE-41) works on whatever cards are shown. Moving a part to a stage hidden behind the cap means expanding first.
- Because the cap bounds the stack's height, the rack keeps at least the height left above three cards.

### Consistency between the scenes

One card component, with a compact layout in flight and a wide one in the editor. Both scenes have the same order, the same badges and figures, the same drag and menu operations, and the same messages. A player who has set up stages in the editor recognises the same cards in flight.

## Constraints

- `specs/ui-design.md` changes in the same piece of work: §6's placement paragraph (two placements, one per scene, and the flight cap as a rule), the §7 diagram and intro (no stack under the rack), §7.4 (the rack's sections now include STAGING). Any gap this leaves between spec and code gets a `porting` issue.
- `StagingStack` and `StageCard` stay the one implementation of the stack: the editor and flight differ by layout props, not by forked components.
- The stack's drags keep their own pointer handling (document listeners, rectangles read when the drag begins); scrolling during a drag must not make a drop land on the wrong card.

## Left to the builder

- The wide card's exact layout, and the compact card's within the cap.
- The rule ids for the new placement rules and the flight cap.
- How the flight cap is shown when there are three or fewer stages left (no "+N more" row).
