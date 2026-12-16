# Command

How an uncrewed vessel is commanded: a probe core's store of commands, how the ground fills it, what spends it, and what a vessel can no longer do when it is empty. How rules are written and kept: [`README.md`](README.md). The link that carries commands is [`comms.md`](comms.md); what an empty store does to engines is [`engines.md`](engines.md) ENG-12.

Units: bytes, and bytes per second.

This spec names no part. Each core's store figures are in its part definition (`specs/part-data.md`). Examples use hypothetical parts.

## 1. The store

**CMD-1.** A probe core whose definition gives it a store of commands holds up to that many bytes of commands from the ground. A core without one is commanded without limit.

**CMD-2.** The store fills at what the communications network delivers to it from home (COMM-13 to COMM-15), up to the core's receive ceiling. With no path home nothing arrives.

**CMD-3.** The store loses its decay rate all the time. It is never below empty or above its capacity: what would take it past either is lost.

A store of 2000 bytes with a ceiling of 100 bytes a second and a decay of 0.5 refills from empty in about 20 s over a link that carries the full ceiling; with no link it empties from full in about 67 minutes.

**CMD-4.** The player's control inputs spend it: a change of throttle costs the core's input cost times the size of the change (a whole change, from zero to full, costs the input cost), and attitude input costs the input cost times its magnitude for as long as it is held. What the vessel does by itself (SAS holding, a solid motor burning, staging) spends nothing. An input that costs more than the store holds spends what it holds.

## 2. Authority

**CMD-5.** While its store is empty a vessel has no authority: its liquid engines take a throttle of zero whatever the player sets (ENG-12), and attitude input has no effect. Staging, SAS and solid motors are not affected. Authority returns as soon as commands arrive.

**CMD-6.** A vessel's store is that of its core with the largest store; the stores of its other cores do nothing.

**CMD-7.** A store starts full at launch, and is saved and loaded with what it holds.

**CMD-8.** For each store: what it holds against its capacity, what arrives now, its decay, what the player's inputs spend, the net, and the time to empty or full. For the vessel: whether it has authority.

Open: does a crewed vessel need its store at all, and does a pilot change any of this?
