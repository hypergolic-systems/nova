# Crew

The space programme's kerbals: who there is, where they sit, who flies, and what becomes of them. How rules are written and kept: [`README.md`](README.md). A crewed part's seats, and what each faces, are in its definition (`specs/part-data.md`). What a pilot gives a vessel is in [`command.md`](command.md).

## 1. The roster

**CREW-1.** A game has a roster of kerbals, each with a name (unique), a trait (pilot, engineer, scientist, tourist), and whether they are a veteran. A new game starts with four veterans: two pilots, an engineer and a scientist.
Open: hiring, experience and levels, and further attributes of a kerbal.

**CREW-9.** What a kerbal can do in a seat comes from their attributes, today their trait alone. A kerbal who can fly is a pilot.

## 2. Seats

**CREW-8.** A crewed part has seats, in order. Each faces at most one console: Flight Controls, an Engineering Console or a Remote Console; a seat with none is a plain seat. What a seat does depends on its console and on the kerbal in it, never on its title.

**CREW-10.** A kerbal who can fly at Flight Controls commands the vessel (CMD-5).

**CREW-11.** A kerbal who can fly at a Remote Console generates stored commands at the seat's rate (CMD-9).

**CREW-12.** An Engineering Console gives the vessel what an engineer at it can do.
Open: what that is. Until it is designed, a seat at one is a plain seat.

**CREW-13.** In a craft each seat has a title, the designer's plan for who sits there: any text, not necessarily unique; Pilot, Engineer, Scientist and Passenger are offered. An untitled seat is a Passenger. A part's seats start titled by their console: Flight Controls and a Remote Console "Pilot", an Engineering Console "Engineer", a plain seat untitled. A title goes with its part, into flight too, and is saved with it. It never stops a kerbal from sitting in the seat or a craft from launching.

## 3. Flying

**CREW-2.** A launch seats the kerbals the player chooses, seat by seat, in any seat of the vehicle, its payloads' included. A seat may stay empty, and so may every seat. A kerbal who is unknown, flying or dead, or who is chosen for two seats, cannot be chosen: a launch that does is refused and nothing is launched.

**CREW-14.** Until the player chooses, the crew is the game's suggestion: each seat titled with a trait (Pilot, Engineer, Scientist) gets the first available kerbal of that trait in roster order, and then each other titled seat gets the first kerbal still left; Passenger seats stay empty, and so does a seat titled with a trait no kerbal left has. When a payload is changed, the player's choices are kept wherever their seat is still in the vehicle, and the new payload's seats are suggested again from the kerbals left.

**CREW-15.** A launch is warned about, never refused: a kerbal in a seat titled with another trait; a kerbal who cannot fly at Flight Controls; a vehicle that has something to command it from but no pilot at Flight Controls and no probe core (CMD-10), which cannot be flown; and each payload that, once separated, could not be flown for the same reason.

**CREW-3.** A kerbal sits in one seat of one part, and goes wherever that part goes: through staging, a break-up and docking. A vessel with a kerbal aboard is a ship.

**CREW-16.** A kerbal has mass, the same for every kerbal, and adds it to the part they sit in, so to the vessel and its every figure; the mass goes where the kerbal goes, and leaves with them. What a kerbal carries (EVA kit, jetpack, parachute) adds nothing.

**CREW-4.** A kerbal is available when alive and in no vessel. A recovered vessel's kerbals are available again.

**CREW-5.** A kerbal dies with the part they sit in, and is lost with a vessel that is terminated. A dead kerbal never flies again.
The exception is immortal crew, a rule relaxed for test flights (`specs/architecture.md` §4): a kerbal who would die is available at once, and the dead of a game that is loaded live again and are available.

**CREW-6.** The roster, who sits in which seat, and each seat's title are saved and loaded with the game.

## 4. What there is to know

**CREW-7.** For a vessel: each part with seats, and each of its seats in order, empty ones included: its title (Passenger when untitled), its console, and the kerbal in it with their trait.
