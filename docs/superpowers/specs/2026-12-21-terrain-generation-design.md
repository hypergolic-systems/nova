# Terrain generation: proof of concept

Branch `terrain-generation`, for a go/no-go decision. The owner approved the shape in conversation on 2026-12-21 and asked for an autonomous build; choices marked *(call)* were made by the builder.

## Intent

Terrain becomes something Nova owns and can build gameplay on: dramatic landforms, distinct zones for science, caves, terrain that changes. Better-looking planets are a consequence, not the aim.

## What would make it a no-go

The owner's three criteria. Every checkpoint reports against them.

1. **It cannot make interesting enough terrain at the speed needed.** Stock's is boring. Wanted: mountain faces, cliffs, archipelagos, real volcanoes, steppes, river valleys, within the frame budget.
2. **KSP cannot draw it**: Unity 2019.4 limits us too much.
3. **It looks worse than stock KSP.**

## Goals

1. A pipeline that models Kerbin, the Mun and Duna.
2. One surface from orbit to the ground: what is seen from far is what is there close up.
3. The tracking station's globes are these planets.
4. The KSC stands at its usual place on Kerbin. No other terrain need match stock's.
5. The Mun is Moon-like, with craters and geology that make scientific sense.
6. Duna is Mars-like in the variety of its terrain.
7. A cave on the Mun.
8. The server sends a patch to the terrain and KSP integrates it smoothly.
9. Terrain texturing makes sense, from existing textures or generated ones.

## Non-goals

Ground scatter, science reading the zones, planet packs, and fallback to stock's terrain. The zones themselves are generated and can be queried.

## Beyond the first three

Kerbin, the Mun and Duna prove the pipeline; they are not its limit.

- **The other planets and moons** get ground of Nova's own, each with a character that follows from what the body is.
- **Seas are Nova's**, drawn with waves and a shore, on every body that has one.
- **Jool** has no ground, but its look is Nova's too.
- **Cinder** is a new planet, not one of stock's: young, with moving plates and a great volcano that erupts. It has a design of its own.
- **Changes to the ground are saved with the world**, and only they: the ground itself is always made again.

## Approaches

- **Feed stock's PQS from our generator** (a `PQSMod` that sets heights). Cheapest, and keeps stock's level of detail and shaders. A PQS vertex is a height, so there are no caves or overhangs, and its per-vertex C# build is the speed limit. Rejected: it cannot meet goal 7 or the wish for cliffs.
- **Volumetric everywhere** (a density field, meshed at every level). Uniform, and anything can be carved. Many times the cost per surface point, and seams between levels are hard. Rejected for a frame budget.
- **Our own renderer over a displaced surface, with local volumes** *(chosen)*. The planet is a quadtree of surface patches; where a cave or overhang is wanted, a bounded volume replaces the patch's surface and joins it at its rim. Costs a renderer of our own, which is the riskiest part and is proven first.

## Design

**`server/nova-terrain`**: pure and deterministic, with no IO. A planet is a recipe and a seed. At any direction it gives height, material weights and geological zone. Features have a size, and a coarse level leaves out only what is smaller than its spacing, so levels agree. Transcendental functions come from one portable source, so Linux and Mac give the same bits.

**Two customers.** KSP loads it as a native library through a C ABI and builds meshes on worker threads. `nova-server` links it and builds collision meshes only, at the finest level, near vessels. Both hold the same recipe and patches; no terrain quads are sent.

**Ground rule.** The server knows the real surface everywhere, so `BelowTerrain` goes away.

**KSP side.** Stock's PQS stays alive, invisible and without colliders, because the KSC and stock's height queries hang off it; its height query is answered by our generator. Our patches are drawn relative to the floating origin. Levels are joined without cracks and changed without visible pops. Globes are baked from the same generator.

**The KSC.** The ground blends to stock's site height around the buildings and keeps its coast.

**Patches.** An edit is a small record (shape, place, size, order) applied by the generator on both sides. Only touched meshes are rebuilt. An edit that would leave too thin a roof over a cave is refused: the ground pushes up what is in it and the roof pushes it down, and in a roof thinner than both reach nothing has a place to be.

**Shaders.** Custom ones where the Unity toolchain allows, built through Unity's own CLI for Linux, macOS and Windows. Stock's shaders are the fallback. Triplanar mapping, so that cliffs are not smeared.

## Order and checkpoints

1. **Generator core and offline viewer.** Images of globes and close-ups without KSP.
2. **Speed and drama.** A cliff, a volcano, an archipelago and a river valley, with the cost of a patch measured. Checkpoint for no-go 1.
3. **Renderer.** The Mun in KSP from orbit to the ground, the server colliding with the same surface. Checkpoint for no-go 2.
4. **Three planets**, then texturing and globes. Side-by-side pictures with stock: checkpoint for no-go 3.
5. **Cave, then patches.**
6. **Findings**: a recommendation, pictures, measurements and known faults.

A checkpoint that fails is reported as failing, and work goes on only where the answer is still useful.

## How it is judged

- Invariants tested in Rust: the same bits on any thread count; a coarse level within its stated error of a fine one; no cracks between neighbours; a volume's rim meets the surface; a patch changes nothing outside its reach.
- The server's collision surface and KSP's drawn surface compared at the same places in a running KSP.
- Measured: time per patch, patches needed on a descent and at orbital speed, main-thread time per frame, memory.
- This box draws KSP in software, so **frame rate and smoothness are not established until the owner's Mac runs it**. The findings say so.

## Constraints

- KSP 1.12.5, Unity 2019.4.18f1, Mono.
- The `contacts` branch is changing how the ground is met; changes to `nova-physics` are kept small.
- Nothing is installed into the laptop's synced GameData while the owner is away.
