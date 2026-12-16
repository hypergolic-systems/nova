"""CAD-space animation builders for KSP ``.mu`` ``Animation`` components.

Converts build123d right-handed Z-up rotations and translations into Unity
left-handed Y-up ``MuAnimationCurve`` tracks (ensuring shortest-arc quaternion
continuity across keyframes so Unity never flips 360° mid-interpolation).
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from typing import Sequence

from .mu import (
    AnimationType,
    MuAnimation,
    MuAnimationClip,
    MuAnimationCurve,
    MuKeyframe,
    Quat,
    Vec3,
    WrapMode,
)
from .tessellate import cad_to_unity_dir, cad_to_unity_point


def cad_axis_angle_to_unity_quat(axis_cad: Vec3, angle_deg: float) -> Quat:
    """Convert a right-handed CAD rotation ``(axis_cad, angle_deg)`` to a Unity quaternion.

    Because ``T(x, y, z) = (x, z, y)`` has ``det(T) = -1``, a right-handed
    rotation by ``+theta`` around ``u_cad`` equals Unity's quaternion rotation
    by ``-theta`` around ``T(u_cad)``.
    """
    ux, uy, uz = cad_to_unity_dir(*axis_cad)
    length = math.sqrt(ux * ux + uy * uy + uz * uz)
    if length < 1e-12:
        return (0.0, 0.0, 0.0, 1.0)
    ux, uy, uz = ux / length, uy / length, uz / length
    half = math.radians(-angle_deg) * 0.5
    s = math.sin(half)
    c = math.cos(half)
    return (ux * s, uy * s, uz * s, c)


def _auto_tangents(times: list[float], values: list[float]) -> list[MuKeyframe]:
    """Build smooth clamped-slope keyframes (zero slope at endpoints)."""
    n = len(times)
    keys: list[MuKeyframe] = []
    for i in range(n):
        if n == 1 or i == 0 or i == n - 1:
            slope = 0.0
        else:
            dt = times[i + 1] - times[i - 1]
            slope = (values[i + 1] - values[i - 1]) / dt if abs(dt) > 1e-9 else 0.0
        keys.append(MuKeyframe(time=times[i], value=values[i], in_tangent=slope, out_tangent=slope))
    return keys


def rotation_curves(
    path: str,
    axis_cad: Vec3,
    keyframes_deg: Sequence[tuple[float, float]],
    *,
    wrap: WrapMode = WrapMode.CLAMP_FOREVER,
) -> list[MuAnimationCurve]:
    """Build Unity ``localRotation.{x,y,z,w}`` curves from ``(time_s, angle_deg)`` pairs."""
    if not keyframes_deg:
        raise ValueError("rotation_curves requires at least one keyframe")
    times = [float(t) for t, _ in keyframes_deg]
    quats: list[Quat] = []
    for _t, deg in keyframes_deg:
        q = cad_axis_angle_to_unity_quat(axis_cad, deg)
        # Ensure hemisphere continuity (q and -q represent the same rotation)
        if quats:
            prev = quats[-1]
            if prev[0] * q[0] + prev[1] * q[1] + prev[2] * q[2] + prev[3] * q[3] < 0.0:
                q = (-q[0], -q[1], -q[2], -q[3])
        quats.append(q)

    props = ("localRotation.x", "localRotation.y", "localRotation.z", "localRotation.w")
    return [
        MuAnimationCurve(
            path=path,
            property=prop,
            anim_type=AnimationType.TRANSFORM,
            pre_wrap_mode=wrap,
            post_wrap_mode=wrap,
            keys=_auto_tangents(times, [q[comp] for q in quats]),
        )
        for comp, prop in enumerate(props)
    ]


def translation_curves(
    path: str,
    keyframes_cad: Sequence[tuple[float, Vec3]],
    *,
    scale: float = 1.0,
    wrap: WrapMode = WrapMode.CLAMP_FOREVER,
) -> list[MuAnimationCurve]:
    """Build Unity ``localPosition.{x,y,z}`` curves from ``(time_s, (x, y, z)_cad)`` pairs."""
    if not keyframes_cad:
        raise ValueError("translation_curves requires at least one keyframe")
    times = [float(t) for t, _ in keyframes_cad]
    pts = [cad_to_unity_point(*p, scale=scale) for _, p in keyframes_cad]
    props = ("localPosition.x", "localPosition.y", "localPosition.z")
    return [
        MuAnimationCurve(
            path=path,
            property=prop,
            anim_type=AnimationType.TRANSFORM,
            pre_wrap_mode=wrap,
            post_wrap_mode=wrap,
            keys=_auto_tangents(times, [pt[comp] for pt in pts]),
        )
        for comp, prop in enumerate(props)
    ]


@dataclass(frozen=True)
class AnimationClipSpec:
    """Named KSP animation clip (e.g. ``Deploy`` for solar panels or radiators)."""

    name: str
    curves: tuple[MuAnimationCurve, ...]
    wrap_mode: WrapMode = WrapMode.CLAMP_FOREVER


@dataclass(frozen=True)
class AnimationSpec:
    """Unity ``Animation`` component specification attached to a part root."""

    clips: tuple[AnimationClipSpec, ...] = field(default_factory=tuple)
    default_clip: str = ""
    play_automatically: bool = False

    def to_mu(self, bounds_center: Vec3, bounds_size: Vec3) -> MuAnimation:
        return MuAnimation(
            clips=[
                MuAnimationClip(
                    name=c.name,
                    curves=list(c.curves),
                    bounds_center=bounds_center,
                    bounds_size=bounds_size,
                    wrap_mode=c.wrap_mode,
                )
                for c in self.clips
            ],
            default_clip=self.default_clip or (self.clips[0].name if self.clips else ""),
            play_automatically=self.play_automatically,
        )
