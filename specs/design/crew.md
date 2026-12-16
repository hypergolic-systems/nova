# Crew

The space programme's kerbals: who there is, who flies, where they sit, and what becomes of them. How rules are written and kept: [`README.md`](README.md). Seats are a part's crew capacity, in its definition (`specs/part-data.md`).

## 1. The roster

**CREW-1.** A game has a roster of kerbals, each with a name (unique), a trait (pilot, engineer, scientist, tourist), and whether they are a veteran. A new game starts with four veterans: two pilots, an engineer and a scientist.
Open: hiring, experience and levels, and what a trait changes.

## 2. Flying

**CREW-2.** A launch seats the kerbals the player names, in the seats of the craft's command parts first and then its other crewed parts, in part order. With none named it fills every seat of the command parts from the kerbals available, in roster order. A kerbal who is flying, or dead, cannot be named; a launch that names one, or more kerbals than it has seats, is refused and nothing is launched.

**CREW-3.** A kerbal sits in one seat of one part, and goes wherever that part goes: through staging, a break-up and docking. A vessel with a kerbal aboard is a ship.

**CREW-4.** A kerbal is available when alive and in no vessel. A recovered vessel's kerbals are available again.

**CREW-5.** A kerbal dies with the part they sit in, and is lost with a vessel that is terminated. A dead kerbal never flies again.

**CREW-6.** The roster, and who sits where, are saved and loaded with the game.

## 3. What there is to know

**CREW-7.** For a vessel: each part with seats, how many, and the kerbals in them in seat order, with their traits.
