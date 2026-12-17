# Command

How a vessel is commanded: by a pilot at its flight controls, or by a probe core's store of commands, which the ground and remote consoles fill; what spends the store, and what a vessel can no longer do without authority. How rules are written and kept: [`README.md`](README.md). The link that carries commands is [`comms.md`](comms.md); who sits where is [`crew.md`](crew.md); what a vessel without authority does to its engines is [`engines.md`](engines.md) ENG-12.

Units: bytes, and bytes per second.

This spec names no part. Each core's store figures and each Remote Console's rate are in the part definitions (`specs/part-data.md`). Examples use hypothetical parts.

## 1. The store

**CMD-1.** A probe core is a command part with no seats. One whose definition gives it a store of commands holds up to that many bytes of commands; one without is commanded without limit. A crewed command part has no store.

**CMD-2.** The store fills at what the communications network delivers to it from home or a remote console (COMM-13 to COMM-15, COMM-19), together up to the core's receive ceiling. With no path to either nothing arrives over the network.

**CMD-3.** The store loses its decay rate all the time. It is never below empty or above its capacity: what would take it past either is lost.

A store of 2000 bytes with a ceiling of 100 bytes a second and a decay of 0.5 refills from empty in about 20 s over a link that carries the full ceiling; with no link it empties from full in about 67 minutes.

**CMD-4.** While the vessel's authority comes from its store (CMD-5), the player's control inputs spend it: a change of throttle costs the core's input cost times the size of the change (a whole change, from zero to full, costs the input cost), and attitude input costs the input cost times its magnitude for each second it is held. The magnitude is the largest of its six axes, rotation and translation together ([`control.md`](control.md) CTL-6): full pitch held for 2 s costs twice the input cost, with or without half translation held beside it. What the vessel does by itself (SAS holding or steering, a solid motor burning, staging) spends nothing, and nor does anything while a pilot commands it. Input that has no effect (CMD-5, CTL-1) spends nothing. An input that costs more than the store holds spends what it holds.

**CMD-9.** A vessel with a kerbal who can fly at a Remote Console (CREW-11) generates commands at the sum of those seats' rates. If it has a store, the store takes from them first, aboard, with no link and no path home: up to the core's receive ceiling while below its capacity, and only what holds it full against its decay once full. The rest is broadcast from the vessel for other vessels' stores (COMM-19); a vessel that broadcasts takes nothing from the network itself. A Remote Console never commands anything by itself: commands are carried out only by a probe core.

A console of 200 bytes a second on a vessel whose core has a ceiling of 100 and a decay of 0.5: 100 into its own store and 100 broadcast while the store fills; 0.5 and 199.5 once it is full.

## 2. Authority

**CMD-5.** A vessel has authority while a kerbal who can fly sits at its Flight Controls (CREW-10), while its store holds commands or they are arriving, or while it has a probe core commanded without limit. A crewed command part gives none by itself. Without authority its liquid engines take a throttle of zero whatever the player sets (ENG-12), and the player's attitude and translation input is dropped: it asks attitude control for nothing. Staging, SAS and solid motors are not affected: SAS goes on holding, with every actuator attitude control has (CTL-9). Authority returns as soon as commands arrive or a pilot sits at the controls. A vessel with nothing to command it from (no command part and no seat at a console: wreckage, a dropped stage) is not held to this: its engines keep the throttle they had (ENG-9).

**CMD-6.** A vessel's store is that of its core with the largest store; the stores of its other cores do nothing.

**CMD-7.** A store starts full at launch, and is saved and loaded with what it holds.

**CMD-10.** A vessel can be controlled when a kerbal who can fly sits at its Flight Controls or it has a probe core, with a store or without. A crewed pod nobody can fly from cannot be. Only a vessel that can be controlled is chosen to be flown (VES-1); one with no kerbal aboard that cannot be controlled is debris.

## 3. What there is to know

**CMD-8.** For each store: what it holds against its capacity, what arrives now, its decay, what the player's inputs spend, the net, and the time to empty or full. For the vessel: whether it has authority, and where it comes from (a pilot, the store, a core without limit). For its Remote Consoles: what they generate, what its own store takes of that, and what is broadcast, offered and delivered.
