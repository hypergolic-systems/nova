"""Shared Nova aerospace material palette.

All palette materials reference shared texture names in ``GameData/Nova/Parts/Assets/``
so every Nova part reusing a material shares the exact same texture in KSP GPU memory
with zero duplication and zero ``Texture not found`` warnings.
"""

from __future__ import annotations

from .part import MaterialSpec
from .textures import TextureSpec

ANODIZED_CHARCOAL = MaterialSpec(
    name="nova_anodized_charcoal",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_anodized_charcoal",
        style="anodized_metal",
        base_rgb=(64, 70, 78),
        specular=125,
        grain=0.07,
        size=256,
        seed=101,
        normal_map=True,
        bump_strength=0.25,
    ),
    spec_color=(0.55, 0.58, 0.62, 1.0),
    shininess=0.45,
)

BRUSHED_ALUMINUM = MaterialSpec(
    name="nova_brushed_aluminum",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_brushed_aluminum",
        style="brushed_aluminum",
        base_rgb=(156, 162, 170),
        specular=145,
        grain=0.07,
        size=256,
        seed=202,
        normal_map=True,
        bump_strength=0.22,
    ),
    spec_color=(0.60, 0.63, 0.68, 1.0),
    shininess=0.48,
)

TITANIUM = MaterialSpec(
    name="nova_titanium",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_titanium",
        style="brushed_aluminum",
        base_rgb=(122, 120, 118),
        specular=150,
        grain=0.06,
        size=256,
        seed=303,
        normal_map=True,
        bump_strength=0.20,
    ),
    spec_color=(0.62, 0.60, 0.58, 1.0),
    shininess=0.50,
)

WHITE_THERMAL = MaterialSpec(
    name="nova_white_thermal",
    shader="KSP/Specular",
    texture=TextureSpec(
        name="nova_white_thermal",
        style="white_paint",
        base_rgb=(208, 210, 212),
        specular=75,
        grain=0.03,
        size=256,
        seed=404,
        normal_map=False,
    ),
    spec_color=(0.35, 0.36, 0.38, 1.0),
    shininess=0.30,
)

HULL_WHITE_PANELS = MaterialSpec(
    name="nova_hull_white_panels",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_hull_white_panels",
        style="panel_sheet",
        base_rgb=(210, 212, 214),
        specular=85,
        grain=0.03,
        size=512,
        seed=410,
        normal_map=True,
        bump_strength=0.45,
        panels_x=4,
        panels_y=4,
        rivets=True,
    ),
    spec_color=(0.42, 0.44, 0.46, 1.0),
    shininess=0.35,
)

HULL_ORANGE_FOAM = MaterialSpec(
    name="nova_hull_orange_foam",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_hull_orange_foam",
        style="panel_sheet",
        base_rgb=(188, 102, 46),
        specular=40,
        grain=0.09,
        size=512,
        seed=420,
        normal_map=True,
        bump_strength=0.40,
        panels_x=4,
        panels_y=3,
        rivets=False,
    ),
    spec_color=(0.32, 0.24, 0.18, 1.0),
    shininess=0.22,
)

GOLD_MLI = MaterialSpec(
    name="nova_gold_mli",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_gold_mli",
        style="crinkled_foil",
        base_rgb=(204, 158, 52),
        specular=220,
        grain=0.14,
        size=256,
        seed=505,
        normal_map=True,
        bump_strength=0.90,
    ),
    spec_color=(0.90, 0.74, 0.30, 1.0),
    shininess=0.68,
)

DARK_COMPOSITE = MaterialSpec(
    name="nova_dark_composite",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_dark_composite",
        style="carbon_weave",
        base_rgb=(44, 48, 54),
        specular=110,
        grain=0.16,
        size=256,
        seed=606,
        normal_map=True,
        bump_strength=0.32,
    ),
    spec_color=(0.45, 0.48, 0.52, 1.0),
    shininess=0.42,
)

SOLAR_CELL = MaterialSpec(
    name="nova_solar_cell",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_solar_cell",
        style="solar_grid",
        base_rgb=(24, 42, 78),
        specular=225,
        grain=0.04,
        size=256,
        seed=707,
        normal_map=True,
        bump_strength=0.30,
        panels_x=4,
        panels_y=4,
    ),
    spec_color=(0.55, 0.72, 0.96, 1.0),
    shininess=0.75,
)

NOZZLE_CARBON = MaterialSpec(
    name="nova_nozzle_carbon",
    shader="KSP/Emissive/Bumped Specular",
    texture=TextureSpec(
        name="nova_nozzle_carbon",
        style="anodized_metal",
        base_rgb=(50, 52, 56),
        specular=115,
        grain=0.08,
        size=256,
        seed=808,
        normal_map=True,
        bump_strength=0.25,
    ),
    spec_color=(0.50, 0.50, 0.52, 1.0),
    shininess=0.42,
    emissive_color=(0.0, 0.0, 0.0, 1.0),
)

# What stands for a payload: seen through, so that what is behind it shows.
PAYLOAD_ENVELOPE = MaterialSpec(
    name="nova_payload_envelope",
    shader="KSP/Alpha/Translucent",
    color=(0.55, 0.85, 0.80, 0.35),
)
