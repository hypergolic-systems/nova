"""Test data for `ksp-mu`, written with Nova's own `.mu` writer
(`parts/nova_parts/mu.py`). Run again to regenerate:

    uv run --project parts python server/ksp-mu/tests/fixtures/make.py

`tests/fixtures.rs` states every value written here; change both together.
"""

from __future__ import annotations

import math
from pathlib import Path

from nova_parts.mu import (
    AnimationType,
    MuAnimation,
    MuAnimationClip,
    MuAnimationCurve,
    MuBoxCollider,
    MuCapsuleCollider,
    MuKeyframe,
    MuMaterial,
    MuMesh,
    MuMeshCollider,
    MuModel,
    MuObject,
    MuRenderer,
    MuShaderProperty,
    MuSphereCollider,
    MuTagAndLayer,
    MuTexEnv,
    MuTexture,
    ShaderPropertyType,
    TextureType,
    write_mu,
)

HERE = Path(__file__).resolve().parent
H = math.sqrt(0.5)

# A unit cube about the origin; its twelve triangles in two submeshes.
CUBE_VERTS = [
    (-0.5, -0.5, -0.5), (0.5, -0.5, -0.5), (0.5, 0.5, -0.5), (-0.5, 0.5, -0.5),
    (-0.5, -0.5, 0.5), (0.5, -0.5, 0.5), (0.5, 0.5, 0.5), (-0.5, 0.5, 0.5),
]
CUBE_SUBMESHES = [
    [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4],
    [3, 6, 2, 3, 7, 6, 1, 2, 6, 1, 6, 5, 0, 4, 7, 0, 7, 3],
]

# A tetrahedron, for the mesh collider.
TETRA = MuMesh(
    verts=[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)],
    submeshes=[[0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2]],
)


def hierarchy() -> MuModel:
    grandchild = MuObject(
        name="b",
        position=(0.5, -1.0, 0.25),
        rotation=(0.0, H, 0.0, H),  # 90 degrees about y
        scale=(-1.0, 1.0, 0.5),
        mesh=MuMesh(verts=[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0)], submeshes=[[0, 1, 2]]),
    )
    a = MuObject(
        name="a",
        position=(1.0, 2.0, 3.0),
        rotation=(H, 0.0, 0.0, H),  # 90 degrees about x
        scale=(1.0, 2.0, 3.0),
        tag_and_layer=MuTagAndLayer(tag="Untagged", layer=1),
        mesh=MuMesh(verts=CUBE_VERTS, submeshes=CUBE_SUBMESHES),
        renderer=MuRenderer(materials=[0]),
        colliders=[
            MuMeshCollider(mesh=TETRA, convex=False, is_trigger=False),
            MuBoxCollider(size=(1.0, 2.0, 3.0), center=(0.1, 0.2, 0.3), is_trigger=True),
            MuSphereCollider(radius=0.75, center=(0.0, 1.0, 0.0)),
            MuCapsuleCollider(radius=0.25, height=1.5, direction=2, center=(0.0, 0.0, -0.5)),
        ],
        animation=MuAnimation(
            clips=[
                MuAnimationClip(
                    name="spin",
                    curves=[
                        MuAnimationCurve(
                            path="b",
                            property="m_LocalRotation.y",
                            anim_type=AnimationType.TRANSFORM,
                            keys=[MuKeyframe(0.0, 0.0), MuKeyframe(1.0, 1.0)],
                        )
                    ],
                )
            ],
            default_clip="spin",
        ),
        children=[grandchild],
    )
    # A second object named "b", after the first in file order.
    b = MuObject(name="b", position=(0.0, 0.0, -2.0))
    root = MuObject(
        name="root",
        # The root's own transform, which `to_root` leaves out.
        position=(10.0, 20.0, 30.0),
        rotation=(0.0, 0.0, H, H),
        scale=(2.0, 2.0, 2.0),
        children=[a, b],
    )
    return MuModel(
        name="hierarchy",
        root=root,
        materials=[
            MuMaterial(
                name="mat",
                shader="KSP/Specular",
                properties=[
                    MuShaderProperty("_MainTex", ShaderPropertyType.TEX_ENV, MuTexEnv(index=0)),
                    MuShaderProperty("_Color", ShaderPropertyType.COLOR, (1.0, 1.0, 1.0, 1.0)),
                    MuShaderProperty("_Shininess", ShaderPropertyType.FLOAT, 0.5),
                ],
            )
        ],
        textures=[MuTexture(name="tex", tex_type=TextureType.TEXTURE)],
    )


if __name__ == "__main__":
    write_mu(hierarchy(), HERE / "hierarchy.mu")
