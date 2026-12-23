"""The fixture parts' models, written with Nova's own `.mu` writer
(`parts/nova_parts/mu.py`). Test data, not measured from anything: each
part is a closed mesh of simple shapes (cylinders, frusta, boxes, a thin
tapered plate) about the size its definition and the tests'
`FIXTURE_BOUNDS` (`tests/common/mod.rs`) suggest, with a `MeshRenderer`
and one collider shaped like it. Run again to regenerate:

    uv run --project parts python server/nova-server/fixtures/make_models.py

It writes `GameData/NovaFixture/Models/<part>.mu` and nothing else; each
fixture `PART` config names its model in a `MODEL` node, and
`src/catalog.rs` (`FIXTURE_MODELS`) compiles them into the server.

Axes are KSP's: +Y up the stack, a part's origin at its middle.
"""

from __future__ import annotations

import math
from pathlib import Path

from nova_parts.mu import (
    MuBoxCollider,
    MuMesh,
    MuMeshCollider,
    MuModel,
    MuObject,
    MuRenderer,
    write_mu,
)

OUT = Path(__file__).resolve().parent / "GameData" / "NovaFixture" / "Models"

# Segments of a ring: the renderer's, and its mesh collider's.
SEGMENTS = 32
COLLIDER_SEGMENTS = 16


def revolve(profile: list[tuple[float, float]], segments: int) -> MuMesh:
    """A closed body of revolution about +Y, as nova-aero's `revolve`:
    `profile` is (radius, y) bottom to top, a radius of 0 a pole, an end
    with a radius closed by a flat cap."""
    verts: list[tuple[float, float, float]] = []
    tris: list[int] = []
    rings: list[tuple[int, bool]] = []
    for r, y in profile:
        first = len(verts)
        if r > 0.0:
            for j in range(segments):
                a = 2.0 * math.pi * j / segments
                verts.append((r * math.cos(a), y, r * math.sin(a)))
            rings.append((first, True))
        else:
            verts.append((0.0, y, 0.0))
            rings.append((first, False))

    def at(ring: tuple[int, bool], j: int) -> int:
        first, is_ring = ring
        return first + j % segments if is_ring else first

    r0, y0 = profile[0]
    if r0 > 0.0:
        c = len(verts)
        verts.append((0.0, y0, 0.0))
        for j in range(segments):
            tris += [c, at(rings[0], j), at(rings[0], j + 1)]
    r1, y1 = profile[-1]
    if r1 > 0.0:
        c = len(verts)
        verts.append((0.0, y1, 0.0))
        for j in range(segments):
            tris += [c, at(rings[-1], j + 1), at(rings[-1], j)]
    for lower, upper in zip(rings, rings[1:]):
        for j in range(segments):
            a, b = at(lower, j), at(lower, j + 1)
            d, c = at(upper, j), at(upper, j + 1)
            if lower[1] and upper[1]:
                tris += [a, d, c, a, c, b]
            elif lower[1]:
                tris += [a, d, b]
            elif upper[1]:
                tris += [a, d, c]
    return MuMesh(verts=verts, submeshes=[tris])


def box(center: tuple[float, float, float], size: tuple[float, float, float]) -> MuMesh:
    """A box as nova-aero's `box_mesh`: vertex k has x from bit 0, y from
    bit 1, z from bit 2."""
    verts = []
    for k in range(8):
        verts.append(
            tuple(center[i] + (0.5 if k & (1 << i) else -0.5) * size[i] for i in range(3))
        )
    quads = [[1, 3, 7, 5], [0, 4, 6, 2], [2, 6, 7, 3], [0, 1, 5, 4], [4, 5, 7, 6], [0, 2, 3, 1]]
    tris: list[int] = []
    for a, b, c, d in quads:
        tris += [a, b, c, a, c, d]
    return MuMesh(verts=verts, submeshes=[tris])


def fin(span: float, root: float, tip: float, sweep_deg: float, thickness: float) -> MuMesh:
    """A closed tapered plate laid as a `[wing]` is: span along −X from the
    root at the origin, leading edge toward +Y, the root chord centred,
    the quarter-chord line swept back by `sweep_deg`, `thickness` along Z."""
    root_qc = root / 2.0 - root / 4.0
    tip_qc = root_qc - span * math.tan(math.radians(sweep_deg))
    outline = [
        (0.0, root / 2.0),  # root leading edge
        (-span, tip_qc + tip / 4.0),  # tip leading edge
        (-span, tip_qc - 3.0 * tip / 4.0),  # tip trailing edge
        (0.0, -root / 2.0),  # root trailing edge
    ]
    h = thickness / 2.0
    verts = [(x, y, -h) for x, y in outline] + [(x, y, h) for x, y in outline]
    # Each face of the prism as a quad: the two sides, then the four edges.
    quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]]
    tris: list[int] = []
    for a, b, c, d in quads:
        tris += [a, b, c, a, c, d]
    return MuMesh(verts=verts, submeshes=[tris])


def revolved(name: str, profile: list[tuple[float, float]]) -> MuModel:
    """A part of revolution: the renderer's mesh and a coarser mesh
    collider of the same profile."""
    root = MuObject(
        name=name,
        mesh=revolve(profile, SEGMENTS),
        renderer=MuRenderer(),
        colliders=[MuMeshCollider(mesh=revolve(profile, COLLIDER_SEGMENTS))],
    )
    return MuModel(name=name, root=root)


def panelled(name: str, base: tuple[float, float, float], panel: tuple[float, float, float]) -> MuModel:
    """A base block on the part's origin and a thin panel standing off its
    +Z face, a child object of its own; one box collider round both."""
    stand_off = base[2] / 2.0 + panel[2] / 2.0
    child = MuObject(
        name="panel",
        position=(0.0, 0.0, stand_off),
        mesh=box((0.0, 0.0, 0.0), panel),
        renderer=MuRenderer(),
    )
    lo = [min(-base[i] / 2.0, -panel[i] / 2.0) for i in range(2)] + [-base[2] / 2.0]
    hi = [max(base[i] / 2.0, panel[i] / 2.0) for i in range(2)] + [stand_off + panel[2] / 2.0]
    collider = MuBoxCollider(
        size=tuple(hi[i] - lo[i] for i in range(3)),
        center=tuple((hi[i] + lo[i]) / 2.0 for i in range(3)),
    )
    root = MuObject(
        name=name,
        mesh=box((0.0, 0.0, 0.0), base),
        renderer=MuRenderer(),
        colliders=[collider],
        children=[child],
    )
    return MuModel(name=name, root=root)


def cylinder(r: float, half: float) -> list[tuple[float, float]]:
    return [(r, -half), (r, half)]


# The fixture chute's canopy: a disc of its definition's `canopy_area_m2`
# (Nova/Data/Parts/fixtureChute.toml), this far above the pack's middle.
CANOPY_AREA_M2 = 50.0
CANOPY_HEIGHT = 3.0


def parachute(name: str, pack: list[tuple[float, float]]) -> MuModel:
    """A pack of revolution with its mesh collider, and a child object
    `canopy` above it: a thin disc of the canopy's area with a renderer and
    no collider, as a stock chute's canopy is a mesh of its model. The
    definition names it (`canopy_transform`), and the server leaves it out
    of the part's shape."""
    model = revolved(name, pack)
    radius = math.sqrt(CANOPY_AREA_M2 / math.pi)
    model.root.children.append(
        MuObject(
            name="canopy",
            position=(0.0, CANOPY_HEIGHT, 0.0),
            mesh=revolve(cylinder(radius, 0.02), SEGMENTS),
            renderer=MuRenderer(),
        )
    )
    return model


def models() -> dict[str, MuModel]:
    fin_mesh = fin(span=1.0, root=1.0, tip=0.5, sweep_deg=30.0, thickness=0.06)
    return {
        # FIXTURE_BOUNDS: (half-height, diameter).
        "probeCore": revolved("probeCore", cylinder(0.3125, 0.2)),
        "boosterTank": revolved("boosterTank", cylinder(0.625, 1.5)),
        "boosterEngine": revolved(
            "boosterEngine", [(0.5, -0.6), (0.3, 0.0), (0.625, 0.2), (0.625, 0.6)]
        ),
        "decoupler": revolved("decoupler", cylinder(0.625, 0.1)),
        "vacEngine": revolved(
            "vacEngine", [(0.3125, -0.4), (0.15, 0.0), (0.3125, 0.15), (0.3125, 0.4)]
        ),
        # The rest, of the size their tanks suggest.
        "cryoTank": revolved("cryoTank", cylinder(0.625, 1.1)),
        "monoTank": revolved("monoTank", cylinder(0.3125, 0.4)),
        "serviceTank": revolved("serviceTank", cylinder(0.625, 0.2)),
        "solidBooster": revolved("solidBooster", cylinder(0.625, 0.7)),
        "fuelCell": revolved("fuelCell", cylinder(0.3125, 0.15)),
        "rtg": revolved("rtg", cylinder(0.2, 0.3)),
        "hotRtg": revolved("hotRtg", cylinder(0.2, 0.3)),
        "radiator": panelled("radiator", (0.3, 0.3, 0.1), (0.6, 1.2, 0.02)),
        "evaporator": MuModel(
            name="evaporator",
            root=MuObject(
                name="evaporator",
                mesh=box((0.0, 0.0, 0.0), (0.3, 0.3, 0.2)),
                renderer=MuRenderer(),
                colliders=[MuBoxCollider(size=(0.3, 0.3, 0.2), center=(0.0, 0.0, 0.0))],
            ),
        ),
        "solarPanel": panelled("solarPanel", (0.2, 0.2, 0.1), (1.0, 0.5, 0.02)),
        "fixtureNoseCone": revolved(
            "fixtureNoseCone", [(0.625, -0.2), (0.625, 0.0), (0.0, 1.0)]
        ),
        "fixtureFin": MuModel(
            name="fixtureFin",
            root=MuObject(
                name="fixtureFin",
                mesh=fin_mesh,
                renderer=MuRenderer(),
                colliders=[MuMeshCollider(mesh=fin_mesh)],
            ),
        ),
        "fixtureChute": parachute("fixtureChute", cylinder(0.3125, 0.15)),
        # The attitude and crew fixtures.
        "crewPod": revolved("crewPod", [(0.625, -0.5), (0.35, 0.5)]),
        "gimbalEngine": revolved(
            "gimbalEngine", [(0.3125, -0.4), (0.15, 0.0), (0.3125, 0.15), (0.3125, 0.4)]
        ),
        "wheelCore": revolved("wheelCore", cylinder(0.3125, 0.2)),
        "rcsBlock": MuModel(
            name="rcsBlock",
            root=MuObject(
                name="rcsBlock",
                mesh=box((0.0, 0.0, 0.0), (0.2, 0.2, 0.2)),
                renderer=MuRenderer(),
                colliders=[MuBoxCollider(size=(0.2, 0.2, 0.2), center=(0.0, 0.0, 0.0))],
            ),
        ),
    }


def main() -> None:
    for name, model in models().items():
        write_mu(model, OUT / f"{name}.mu")


if __name__ == "__main__":
    main()
