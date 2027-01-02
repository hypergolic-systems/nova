"""The seed models of Nova's procedural parts, the Payload and the Payload Adapter.

Both are drawn by the client from the dimensions the server sends
(``plugins/Nova.Client/Shapes.cs``, ``NovaShapeModule``). What is built here
is what KSP loads the part with: the part at its definition's default shape,
for its picture and for a part in hand that the server has not seen yet, and
the material every later shape is drawn in. The default dimensions are read
from ``data/Parts/Nova``, where they are written.

The origin is at the one attach node: the Payload's bottom face, its body up
(+Z here, +Y in KSP); the Adapter's top face, its ring down.
"""

from __future__ import annotations

import tomllib
from pathlib import Path

from build123d import Align, Compound, Cone, Cylinder, Location, Shape

from nova_parts import AttachNode, KspPart, MeshColliderSpec, MeshPart, materials, model_only

DEFINITIONS = Path(__file__).resolve().parents[2] / "data/Parts/Nova"

# The adapter's ring, drawn only: the same figures as NovaShapeModule's
# AdapterThickness, AdapterWall (of the radius) and TextureTile.
ADAPTER_THICKNESS = 0.05
ADAPTER_WALL = 0.08
TEXTURE_TILE = 0.5

_UP = (Align.CENTER, Align.CENTER, Align.MIN)
_DOWN = (Align.CENTER, Align.CENTER, Align.MAX)


def default_shape(part: str) -> dict[str, float]:
    """A procedural part's default dimensions, from its Nova definition."""
    shape = tomllib.loads((DEFINITIONS / f"{part}.toml").read_text(encoding="utf-8"))["shape"]
    return {key: float(value["default"]) for key, value in shape.items() if isinstance(value, dict)}


def _envelope(dims: dict[str, float]) -> Shape:
    """The Payload's solid: a cylinder with a taper at each end, standing on the origin."""
    r, length = dims["diameter_m"] / 2.0, dims["length_m"]
    bottom = dims["bottom_taper_fraction"] * length
    top = dims["top_taper_fraction"] * length
    solid: Shape = Cylinder(r, length - bottom - top, align=_UP).move(Location((0.0, 0.0, bottom)))
    if bottom > 0.0:
        solid += Cone(r * dims["bottom_taper_end_fraction"], r, bottom, align=_UP)
    if top > 0.0:
        solid += Cone(r, r * dims["top_taper_end_fraction"], top, align=_UP).move(Location((0.0, 0.0, length - top)))
    return solid


def make_payload() -> KspPart:
    solid = _envelope(default_shape("NovaPayload"))
    return model_only(
        "NovaPayload",
        meshes=(
            MeshPart(
                "payload",
                solid,
                materials.PAYLOAD_ENVELOPE,
                angular_deflection=0.1,
                cast_shadows=False,
            ),
        ),
        colliders=(MeshColliderSpec("col_payload", solid),),
        attach_nodes=(
            AttachNode("stack_bottom", (0.0, 0.0, 0.0), (0.0, 0.0, -1.0), size=2),
            AttachNode("attach", (0.0, 0.0, 0.0), (0.0, 0.0, -1.0), size=2),
        ),
    )


def make_payload_adapter() -> KspPart:
    r = default_shape("NovaPayloadAdapter")["diameter_m"] / 2.0
    disc = Cylinder(r, ADAPTER_THICKNESS, align=_DOWN)
    hole = Cylinder(r * (1.0 - ADAPTER_WALL), ADAPTER_THICKNESS * 3.0).move(Location((0.0, 0.0, -ADAPTER_THICKNESS / 2.0)))
    return model_only(
        "NovaPayloadAdapter",
        meshes=(
            MeshPart(
                "adapter",
                Compound(children=[disc - hole]),
                materials.BRUSHED_ALUMINUM,
                uv_scale=TEXTURE_TILE,
                angular_deflection=0.1,
            ),
        ),
        colliders=(MeshColliderSpec("col_adapter", disc),),
        attach_nodes=(AttachNode("stack_top", (0.0, 0.0, 0.0), (0.0, 0.0, 1.0), size=1),),
    )


PARTS = {"NovaPayload": make_payload, "NovaPayloadAdapter": make_payload_adapter}
