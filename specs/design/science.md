# Science

Instruments, the observations they make, where those are kept, how they go home, and the archive. How rules are written and kept: [`README.md`](README.md). Sending files home is a job on the communications network ([`comms.md`](comms.md) COMM-13 to COMM-15); an instrument's power draw is in [`power.md`](power.md).

Units: bytes, metres, seconds.

This spec names no part. Each storage's capacity and each instrument's draw are in its part definition (`specs/part-data.md`). Examples use hypothetical bodies and parts.

## 1. Subjects and files

**SCI-1.** An observation is of a *subject*: an experiment at a body, and within it a variant (an atmospheric layer, a situation and a slice of the body's year). The archive keeps one record per subject.

**SCI-2.** An observation is kept as a *file* in a data storage on the vessel. A file has the size its experiment gives it (an atmospheric profile 1000 bytes, a long-term study 5000, a goo sample 2000), reserved whole when the file is made, and a fidelity from 0 to 1: how much of its subject it covers. A file at full fidelity is complete and takes no more.

**SCI-3.** A new file goes into the storage that already holds its subject, else into the first with room for it. With no room it is not made.

## 2. The atmospheric profile

**SCI-4.** A thermometer runs the atmospheric profile. The player switches it on and off; while it is on it draws its definition's power.

**SCI-5.** A body with an atmosphere has layers, each from the top of the one below it to its own top; the lowest starts at a floor of 1000 m above the surface, below which no profile is taken. While its thermometer is on, a vessel in a layer widens that layer's file to the lowest and highest altitudes it has been at in it; the file's fidelity is that span over the layer's depth. Crossing from one layer into another counts as reaching the boundary in both. A file that has covered its whole layer is complete.

A troposphere from 1 km to 18 km flown from 2 km up to 9.5 km is 7.5 km of 17: 44 %.

**SCI-6.** A profile is one unbroken observation: switching the thermometer on again discards what was begun, and not completed, of the layer it is in.

## 3. Long-term study

**SCI-10.** A thermometer also runs a long-term study: a body's year (the orbital period of its ancestor that orbits the star) is divided into twelve slices, and a subject is a situation at a body in one slice. While it is on, a file grows with the time spent in its slice and situation, its fidelity the share of the slice covered; at the end of a slice the file is complete and the next slice's begins. A file begun partway through a slice can never be complete.
Open: which situations count (landed, splashed, flying low and high, in space low and high).

## 4. Mystery Goo

**SCI-11.** A goo chamber holds samples of kinds its definition allows, each with a mass and an exposure time. The player opens and closes its cover. Opening exposes the first pristine sample; kept open for its exposure time, the sample is exposed and a complete file is made of the subject (the body, the situation and the sample's kind). Closing it early spoils the sample. A sample keeps its mass whatever becomes of it.

## 5. Going home

**SCI-7.** A complete file goes home over the communications network, one at a time from each vessel, at the rate the network gives it. Received at home, it leaves its storage. A file not complete is not sent.

**SCI-8.** The archive keeps the best record of each subject it has received: a file replaces the record only if its fidelity is higher. A record says when it was received and from which vessel, by name. The archive is the game's, and is saved with it.

## 6. What there is to know

**SCI-9.** For each instrument: whether it is on, where the vessel is (the body and the layer), and for each layer of the body what is aboard and what is at home. For each storage: what its files take of its capacity, and its files. For the vessel: the file on its way home and how much of it has gone.
