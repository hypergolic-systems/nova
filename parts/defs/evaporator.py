"""The Coolant Evaporator (specs/design/thermal.md THERM-8): a boiler for ammonia on a mounting plate.

A box 0.4 m square and 0.11 m high, mounted by its underside: a finned
boiler between two headers, the coolant's line along one side, and a manifold
over the fins with the two vents the vapour leaves by.
"""

from __future__ import annotations

from build123d import Align, Axis, Box, Compound, Cone, Cylinder, Location, Shape

from nova_parts import AttachNode, BoxColliderSpec, KspPart, MeshPart, materials, model_only, primitives

SIDE = 0.40
HEIGHT = 0.11
_BOTTOM = -HEIGHT / 2.0
_TOP = HEIGHT / 2.0
_UP = (Align.CENTER, Align.CENTER, Align.MIN)


def _pipe(radius: float, length: float, axis: Axis, at: tuple[float, float, float]) -> Shape:
    pipe = Cylinder(radius, length)
    return pipe.rotate(Axis.Y if axis == Axis.X else Axis.X, 90.0).move(Location(at))


def make_evaporator() -> KspPart:
    # Thick enough to stand out of a ribbed tank it is mounted on.
    plate_h = 0.022
    plate_top = _BOTTOM + plate_h
    plate = primitives.panel_plate(SIDE, SIDE, plate_h, bevel=0.004).move(Location((0.0, 0.0, _BOTTOM + plate_h / 2.0)))

    # The boiler: fins across Y between the headers.
    fins, fin_w, fin_h, core_l = 15, 0.25, 0.050, 0.26
    core_z = plate_top + 0.004
    fin_shapes: list[Shape] = [
        Box(0.0035, fin_w, fin_h, align=_UP).move(Location((-core_l / 2.0 + core_l * i / (fins - 1), 0.0, core_z)))
        for i in range(fins)
    ]
    # The tubes the fins are on, and the feet that hold the boiler.
    for y in (-0.075, 0.0, 0.075):
        fin_shapes.append(_pipe(0.008, core_l + 0.04, Axis.X, (0.0, y, core_z + fin_h * 0.45)))

    # Headers along Y at both ends, with end caps on feet.
    header_r, header_x, header_z = 0.021, core_l / 2.0 + 0.026, core_z + fin_h * 0.45
    hardware: list[Shape] = []
    for side in (-1.0, 1.0):
        hardware.append(_pipe(header_r, 0.29, Axis.Y, (side * header_x, 0.0, header_z)))
        for end in (-1.0, 1.0):
            hardware.append(_pipe(header_r * 1.18, 0.014, Axis.Y, (side * header_x, end * 0.145, header_z)))
            hardware.append(
                Box(0.026, 0.016, header_z - plate_top, align=_UP).move(Location((side * header_x, end * 0.115, plate_top)))
            )
    hardware.append(primitives.bolt_ring(0.245, 4, bolt_radius=0.010, bolt_height=0.008, z_center=plate_top + 0.004, angle_offset_deg=45.0))

    # The coolant's line, along the plate's edge into one header.
    line_y, line_r = 0.180, 0.0075
    line_z = plate_top + 0.014
    hardware += [
        _pipe(line_r, 2.0 * header_x, Axis.X, (0.0, line_y, line_z)),
        primitives.strut_between((header_x, line_y, line_z), (header_x, 0.15, header_z), line_r),
        primitives.strut_between((-header_x, line_y, line_z), (-header_x, 0.15, header_z), line_r),
        primitives.collar(0.016, 0.022, (0.0, line_y, line_z)),
    ]

    # The manifold over the fins, and its vents, which reach the top.
    hood_z = core_z + fin_h
    hood = primitives.panel_plate(core_l + 0.02, 0.11, 0.014, bevel=0.004).move(Location((0.0, 0.0, hood_z + 0.007)))
    vents: list[Shape] = []
    vent_h = _TOP - (hood_z + 0.014)
    for x in (-0.07, 0.07):
        bell = Cone(0.018, 0.032, vent_h, align=_UP) - Cone(0.012, 0.028, vent_h + 0.001, align=_UP).move(Location((0.0, 0.0, 0.003)))
        vents.append(bell.move(Location((x, 0.0, hood_z + 0.014))))

    mesh = dict(linear_deflection=0.0008, angular_deflection=0.3, uv_scale=0.25)
    return model_only(
        "NovaEvaporator",
        meshes=(
            MeshPart("evaporator_plate", plate, materials.ANODIZED_CHARCOAL, **mesh),
            MeshPart("evaporator_fins", Compound(children=fin_shapes), materials.BRUSHED_ALUMINUM, **mesh),
            MeshPart("evaporator_hardware", Compound(children=hardware), materials.TITANIUM, **mesh),
            MeshPart("evaporator_hood", hood, materials.WHITE_THERMAL, **mesh),
            MeshPart("evaporator_vents", Compound(children=vents), materials.NOZZLE_CARBON, **mesh),
        ),
        colliders=(BoxColliderSpec("col_evaporator", (0.0, 0.0, 0.0), (SIDE, SIDE, HEIGHT)),),
        attach_nodes=(AttachNode("attach", (0.0, 0.0, _BOTTOM), (0.0, 0.0, -1.0)),),
    )


PARTS = {"NovaEvaporator": make_evaporator}
