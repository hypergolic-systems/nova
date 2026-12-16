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

GOLD_MLI = MaterialSpec(
    name="nova_gold_mli",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_gold_mli",
        style="white_paint",
        base_rgb=(196, 152, 54),
        specular=210,
        grain=0.14,
        size=256,
        seed=505,
        normal_map=True,
        bump_strength=0.55,
    ),
    spec_color=(0.88, 0.72, 0.30, 1.0),
    shininess=0.65,
)

DARK_COMPOSITE = MaterialSpec(
    name="nova_dark_composite",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_dark_composite",
        style="anodized_metal",
        base_rgb=(36, 40, 46),
        specular=95,
        grain=0.05,
        size=256,
        seed=606,
        normal_map=True,
        bump_strength=0.18,
    ),
    spec_color=(0.42, 0.44, 0.48, 1.0),
    shininess=0.38,
)

SOLAR_CELL = MaterialSpec(
    name="nova_solar_cell",
    shader="KSP/Specular",
    texture=TextureSpec(
        name="nova_solar_cell",
        style="anodized_metal",
        base_rgb=(24, 38, 68),
        specular=220,
        grain=0.04,
        size=256,
        seed=707,
        normal_map=False,
    ),
    spec_color=(0.55, 0.70, 0.95, 1.0),
    shininess=0.72,
)
