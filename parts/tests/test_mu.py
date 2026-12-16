"""Tests for the KSP .mu binary writer and reader."""

from __future__ import annotations

from pathlib import Path

import pytest

from nova_parts.mu import (
    MU_VERSION,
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
    WrapMode,
    dumps_mu,
    loads_mu,
    read_mu,
    summarize_mu,
)


def _unit_tri_mesh() -> MuMesh:
    return MuMesh(
        verts=[(0.0, 0.0, 0.0), (0.0, 0.0, 1.0), (1.0, 0.0, 0.0)],
        normals=[(0.0, 1.0, 0.0)] * 3,
        uvs=[(0.0, 0.0), (0.0, 1.0), (1.0, 0.0)],
        tangents=[(1.0, 0.0, 0.0, 1.0)] * 3,
        colors=[(255, 128, 64, 255)] * 3,
        submeshes=[[0, 1, 2]],
    )


def test_mu_v4_roundtrip_all_components() -> None:
    long_name = "part_" + "x" * 160  # exercises multi-byte 7-bit string length
    mesh = _unit_tri_mesh()
    model = MuModel(
        name=long_name,
        root=MuObject(
            name=long_name,
            tag_and_layer=MuTagAndLayer(tag="Untagged", layer=0),
            children=[
                MuObject(
                    name="visual",
                    position=(1.0, 2.0, 3.0),
                    rotation=(0.0, 0.0, 0.0, 1.0),
                    scale=(1.0, 1.0, 1.0),
                    tag_and_layer=MuTagAndLayer(tag="Untagged", layer=0),
                    mesh=mesh,
                    renderer=MuRenderer(materials=[0], cast_shadows=True, receive_shadows=False),
                ),
                MuObject(
                    name="colliders",
                    colliders=[
                        MuBoxCollider(size=(1.0, 2.0, 3.0), center=(0.0, 0.5, 0.0), is_trigger=False),
                        MuSphereCollider(radius=0.5, center=(0.1, 0.2, 0.3), is_trigger=True),
                        MuCapsuleCollider(radius=0.25, height=1.5, direction=1, center=(0.0, 0.0, 0.0)),
                        MuMeshCollider(mesh=mesh, convex=True, is_trigger=False),
                    ],
                ),
            ],
        ),
        materials=[
            MuMaterial(
                name="test_mat",
                shader="KSP/Bumped Specular",
                properties=[
                    MuShaderProperty("_MainTex", ShaderPropertyType.TEX_ENV, MuTexEnv(index=0, scale=(2.0, 2.0), offset=(0.5, 0.25))),
                    MuShaderProperty("_BumpMap", ShaderPropertyType.TEX_ENV, MuTexEnv(index=1)),
                    MuShaderProperty("_Color", ShaderPropertyType.COLOR, (0.8, 0.9, 1.0, 1.0)),
                    MuShaderProperty("_Shininess", ShaderPropertyType.RANGE, 0.5),
                    MuShaderProperty("_FloatProp", ShaderPropertyType.FLOAT, 1.25),
                    MuShaderProperty("_VecProp", ShaderPropertyType.VECTOR, (1.0, 2.0, 3.0, 4.0)),
                ],
            )
        ],
        textures=[
            MuTexture(name="albedo.png", tex_type=TextureType.TEXTURE),
            MuTexture(name="albedo_NRM.png", tex_type=TextureType.NORMAL_MAP),
        ],
    )

    raw = dumps_mu(model)
    parsed = loads_mu(raw)

    assert parsed.version == MU_VERSION
    assert parsed.name == long_name
    assert parsed.root.name == long_name
    assert len(parsed.root.children) == 2

    vis = parsed.root.children[0]
    assert vis.name == "visual"
    assert vis.position == pytest.approx((1.0, 2.0, 3.0))
    assert vis.mesh is not None
    assert len(vis.mesh.verts) == 3
    assert len(vis.mesh.normals) == 3
    assert len(vis.mesh.uvs) == 3
    assert len(vis.mesh.tangents) == 3
    assert vis.mesh.colors == [(255, 128, 64, 255)] * 3
    assert vis.mesh.submeshes == [[0, 1, 2]]
    assert vis.renderer == MuRenderer(materials=[0], cast_shadows=True, receive_shadows=False)

    cols = parsed.root.children[1].colliders
    assert len(cols) == 4
    assert isinstance(cols[0], MuBoxCollider) and cols[0].size == pytest.approx((1.0, 2.0, 3.0))
    assert isinstance(cols[1], MuSphereCollider) and cols[1].is_trigger is True
    assert isinstance(cols[2], MuCapsuleCollider) and cols[2].height == pytest.approx(1.5)
    assert isinstance(cols[3], MuMeshCollider) and cols[3].convex is True

    assert len(parsed.materials) == 1
    assert parsed.materials[0].shader == "KSP/Bumped Specular"
    assert len(parsed.materials[0].properties) == 6
    assert parsed.textures == model.textures
    assert "visual" in summarize_mu(parsed)


def test_mu_v4_roundtrip_animation() -> None:
    anim = MuAnimation(
        clips=[
            MuAnimationClip(
                name="Deploy",
                bounds_center=(0.0, 0.5, 0.0),
                bounds_size=(2.0, 1.0, 0.5),
                wrap_mode=WrapMode.CLAMP_FOREVER,
                curves=[
                    MuAnimationCurve(
                        path="hinge/wing",
                        property="localRotation.y",
                        anim_type=AnimationType.TRANSFORM,
                        pre_wrap_mode=WrapMode.CLAMP_FOREVER,
                        post_wrap_mode=WrapMode.CLAMP_FOREVER,
                        keys=[
                            MuKeyframe(time=0.0, value=0.0, in_tangent=0.0, out_tangent=0.5),
                            MuKeyframe(time=2.0, value=0.70710677, in_tangent=0.5, out_tangent=0.0),
                        ],
                    )
                ],
            )
        ],
        default_clip="Deploy",
        play_automatically=False,
    )
    model = MuModel(
        name="deployable",
        root=MuObject(name="deployable", animation=anim),
    )
    parsed = loads_mu(dumps_mu(model))
    assert parsed.root.animation is not None
    assert parsed.root.animation.default_clip == "Deploy"
    assert parsed.root.animation.play_automatically is False
    assert len(parsed.root.animation.clips) == 1
    clip = parsed.root.animation.clips[0]
    assert clip.name == "Deploy"
    assert clip.bounds_size == pytest.approx((2.0, 1.0, 0.5))
    assert len(clip.curves) == 1
    assert clip.curves[0].path == "hinge/wing"
    assert clip.curves[0].keys[1].value == pytest.approx(0.70710677, abs=1e-5)
    assert "anim=['Deploy']" in summarize_mu(parsed)


def test_renderer_rejects_multiple_materials() -> None:
    model = MuModel(
        name="bad",
        root=MuObject(
            name="bad",
            mesh=_unit_tri_mesh(),
            renderer=MuRenderer(materials=[0, 1]),
        ),
        materials=[MuMaterial(name="a"), MuMaterial(name="b")],
    )
    with pytest.raises(ValueError, match="one material per MeshRenderer"):
        dumps_mu(model)


def test_parse_real_stock_mu_if_present() -> None:
    # Stock KSP install may live at repo root ./game (not present in CI)
    repo_root = Path(__file__).resolve().parents[2]
    candidates = [
        repo_root / "game/GameData/Squad/Parts/FuelTank/Size1_Tanks/Size1Tank_02.mu",
        repo_root.parent.parent / "game/GameData/Squad/Parts/FuelTank/Size1_Tanks/Size1Tank_02.mu",
    ]
    stock_mu = next((p for p in candidates if p.is_file()), None)
    if stock_mu is None:
        pytest.skip("local stock KSP install not present")
    m = read_mu(stock_mu)
    assert len(m.materials) >= 1
    assert len(m.textures) >= 1
