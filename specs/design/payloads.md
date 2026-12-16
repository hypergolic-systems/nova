# Payloads

Launchers and the spacecraft they carry: the Payload part a launcher is designed around, the Payload Adapter that marks where a spacecraft is mounted, the contract between them, and how the two are put together into one vessel at launch. How rules are written and kept: [`README.md`](README.md). Launching in general (what refuses a launch, the one launch site, crew) is in [`editor.md`](editor.md) §7; setting a part's dimensions is a part option (EDIT-37); how stages fire is in [`staging.md`](staging.md). How any of it is shown is `specs/ui-design.md` §7.6 and §7.8.

## 1. Launchers and payloads

**PAY-1.** Launchers and spacecraft are designed apart, the way a launch provider and its customers work: a launcher is built once for a class of payload and flown many times with different spacecraft on it. A launcher carries a Payload part, a stand-in for what it will carry, sized and weighed like a contract. A spacecraft carries a Payload Adapter, which marks where it is mounted. At launch the player chooses a spacecraft for each Payload part, and the two are put together into one vessel (PAY-9).

**PAY-2.** A craft is a *launcher* when it has at least one Payload part. Each Payload part is a *slot*, numbered from 1 in the craft's part order (parents before children). A craft is a *payload craft* when it has exactly one Payload Adapter and no Payload part. A launcher cannot be a payload: there is no nesting.

## 2. The Payload part

**PAY-3.** A Payload part is a body of revolution: a cylinder of a diameter and a length, with a taper at each end, from the full diameter down to a smaller end diameter over a length of up to half the part's; and a mass. The player sets each of them in the editor, within the ranges its definition gives, as a part option (EDIT-37); a new Payload part has its definition's defaults. A change of dimension is a change to the craft, undone and redone like any other (EDIT-13), and kept with the part like the rest of its configuration (EDIT-12).

**PAY-4.** A Payload part has one attach node, at the centre of its bottom face. It is attached to the launcher by that node, on a stack node (normally a decoupler's) or to a surface, and nothing is attached to it. Changing a dimension moves neither that node nor any other part.

**PAY-5.** In every figure of the craft (its mass, each stage's delta-v and thrust-to-weight) a Payload part counts at the mass the player set, all of it dry, with no resources and nothing else.

**PAY-6.** A Payload part never flies: composition removes it (PAY-9), and a launch that would carry one is refused (PAY-13).

## 3. The Payload Adapter

**PAY-7.** A Payload Adapter is a marker, not a real part: a ring of one diameter, set in the editor (EDIT-37) within its definition's range, fitted to the spacecraft's part where the spacecraft is to be mounted (often under its engine). The node of that part it is attached to, the *mounting node*, is the one that meets the launcher. The ring's diameter is the interface the launcher's node must match (PAY-17). It has one attach node.

**PAY-8.** A Payload Adapter has no mass, no resources and no behaviour. It counts in no figure of the craft it is on: mass, delta-v, thrust-to-weight, power. It never flies: composition removes it, and so does a launch of the payload craft by itself (PAY-14).

## 4. Composition at launch

**PAY-9.** A launcher is launched with a payload craft in each of its slots, put together into one vessel. In each slot the payload craft goes without its adapter, from its mounting part outward: its mounting node is placed where the Payload part's node was, facing the same way, and the mounting part is attached by it to the part the Payload part was attached to. About that axis the payload keeps the orientation it was built in, relative to the Payload part's pose on the launcher. The Payload parts are removed. The result is one vessel, launched like any craft (EDIT-33).

**PAY-10.** The payloads' stages are kept as they were built and come after the launcher's: the launcher's stages fire first, then each payload's first stage together, then each payload's second, and so on, level by level. Feed marks keep their stages. The decoupler under a payload is the launcher's, so once it has fired the payload is a vessel of its own with exactly the stages it was built with.

**PAY-11.** Every part keeps the configuration its own craft gave it: tank loadouts and starting amounts, feed marks, starting poses, antenna modes.

**PAY-12.** Putting the craft together for a launch changes neither the launcher's craft nor any payload craft: what flies is composed for that launch only.

**PAY-13.** A launcher with a slot that has no payload craft cannot be launched; the refusal names the slot ("Payload 2 has no craft"). No vessel is launched with a Payload part or a Payload Adapter in it.

**PAY-14.** A payload craft launched by itself, as the vehicle, flies without its adapter, as the spacecraft alone. A payload craft has exactly one Payload Adapter: a craft with more than one is not offered for a slot and cannot be launched. (A launcher's several *slots* are a different matter: each Payload part takes its own payload, PAY-9.)

Open: a spacecraft with several adapters, each one way it can be held, the player choosing at launch which of them mates with the slot.

**PAY-15.** The launched vessel is named by the mission's name. By default that is the launcher's name, and with one payload "*payload* on *launcher*" ("Mun Lander II on Kerbal X"); the player can name it otherwise.

**PAY-16.** Reverting to the launch gives back the vessel as it was composed and launched. Reverting to the editor opens the launcher the mission came from (EDIT-35). A launcher launched from a craft file outside the editor becomes the editor's craft at launch, as if that file had been opened (EDIT-22), so that reverting to the editor opens it.

## 5. The contract

**PAY-17.** A Payload part is a contract with whatever goes in its slot. For each slot with a payload craft chosen, three checks say how the craft meets it. They warn and never refuse a launch.
- **Mass.** The payload craft's mass at launch (dry mass and what its tanks start with, without its adapter) against the Payload part's mass. It warns when the craft is heavier, by how much.
- **Envelope.** Each part of the payload craft, as its bounding box under its variant, placed as it is composed (PAY-9), against the Payload part's body of revolution. It warns for each part that sticks out, naming it and by how far. A bounding box is larger than its part, so a part that only grazes the envelope may be warned about.
- **Interface.** The adapter's diameter against the size of the node the Payload part is attached by. It warns when the two are not the same size.

## 6. Setting up a launch

**PAY-18.** A launch is set up before it is made: the vehicle; a payload craft for each of its slots; the mission's name (PAY-15); and its crew (EDIT-34). Launched from the editor, the vehicle is the craft in the editor; from the space centre's launch pad, any of the save's craft files, a payload craft or a craft with no slot included. Every vehicle is launched onto the launch pad (EDIT-32).

**PAY-19.** Only payload crafts (PAY-2) can be chosen for a slot.

**PAY-20.** While a launch is set up the player sees the vehicle as it would be composed: its mass at launch, and each stage's delta-v and thrust-to-weight from the same burn the editor's figures come from (STAGE-29), with the slots' checks (PAY-17).
Open: which piece of the composed vehicle do the figures follow once a decoupler has fired?

**PAY-21.** Setting up a launch of a launcher fills each of its slots with the payload craft last launched in it from that launcher, until the player chooses another. A launcher is known by its craft file, or, for the craft in the editor, by its name. This is remembered for the session and is not saved.
