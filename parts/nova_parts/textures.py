"""Deterministic procedural texture generation for KSP part materials.

KSP's ``KSP/Specular`` and ``KSP/Bumped Specular`` shaders read:
  - ``_MainTex`` RGB: diffuse albedo
  - ``_MainTex`` A: specular gloss/intensity mask (0 = matte, 255 = glossy)
  - ``_BumpMap``: tangent-space normal map (KSP converts PNG normal maps on load)

All generators use an explicit seed so repeated builds produce identical bytes.
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

import numpy as np
from PIL import Image


@dataclass(frozen=True)
class TextureSpec:
    """Procedural texture specification."""

    name: str  # filename stem, e.g. "truss_frame" -> writes truss_frame.png
    style: str = "anodized_metal"  # anodized_metal | brushed_aluminum | white_paint | solid
    base_rgb: tuple[int, int, int] = (72, 78, 86)
    specular: int = 110  # 0..255 alpha channel gloss for KSP/Specular
    grain: float = 0.06  # subtle directional surface variation
    size: int = 256
    seed: int = 42
    normal_map: bool = False  # if True, also emit <name>_NRM.png
    bump_strength: float = 0.35


def _tileable_grain(size: int, seed: int, anisotropic: bool) -> np.ndarray:
    """Generate a smooth tileable heightfield in [-1, 1]."""
    rng = np.random.default_rng(seed)
    noise = rng.standard_normal((size, size))

    # Build a low-pass / anisotropic frequency filter via FFT so the result tiles seamlessly.
    fy = np.fft.fftfreq(size)[:, None]
    fx = np.fft.fftfreq(size)[None, :]
    if anisotropic:
        # Fine horizontal brush streaks
        r2 = (fx * 18.0) ** 2 + (fy * 2.5) ** 2
    else:
        r2 = (fx * 6.0) ** 2 + (fy * 6.0) ** 2
    filt = np.exp(-r2)
    smooth = np.fft.ifft2(np.fft.fft2(noise) * filt).real
    # Add fine micro-grain
    micro = rng.standard_normal((size, size)) * 0.18
    combined = smooth / (np.std(smooth) + 1e-9) * 0.82 + micro
    return np.clip(combined / 3.0, -1.0, 1.0)


def generate_albedo_and_height(spec: TextureSpec) -> tuple[Image.Image, np.ndarray]:
    """Generate an RGBA albedo+gloss ``PIL.Image`` and matching heightfield."""
    size = spec.size
    if spec.style == "solid":
        height = np.zeros((size, size), dtype=np.float64)
    elif spec.style == "brushed_aluminum":
        height = _tileable_grain(size, spec.seed, anisotropic=True)
    elif spec.style == "anodized_metal":
        height = 0.65 * _tileable_grain(size, spec.seed, anisotropic=True) + 0.35 * _tileable_grain(
            size, spec.seed + 101, anisotropic=False
        )
    elif spec.style == "white_paint":
        height = _tileable_grain(size, spec.seed, anisotropic=False)
    else:
        raise ValueError(f"Unknown procedural texture style: {spec.style!r}")

    # Subtle machined seam lines near tile borders for aerospace panel feel
    if spec.style in ("anodized_metal", "brushed_aluminum"):
        seam = np.zeros((size, size), dtype=np.float64)
        seam[0:2, :] = -0.35
        seam[:, 0:2] = -0.35
        height = np.clip(height + seam, -1.0, 1.0)

    mod = 1.0 + height * spec.grain
    rgb = np.empty((size, size, 4), dtype=np.uint8)
    for c in range(3):
        channel = np.clip(spec.base_rgb[c] * mod, 0, 255)
        rgb[:, :, c] = channel.astype(np.uint8)

    spec_mod = np.clip(spec.specular * (1.0 + height * (spec.grain * 1.5)), 0, 255)
    rgb[:, :, 3] = spec_mod.astype(np.uint8)
    return Image.fromarray(rgb, mode="RGBA"), height


def height_to_normal_map(height: np.ndarray, strength: float = 0.35) -> Image.Image:
    """Convert a tileable heightfield in [-1, 1] into an RGB tangent-space normal map."""
    dx = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) * 0.5 * strength
    dy = (np.roll(height, -1, axis=0) - np.roll(height, 1, axis=0)) * 0.5 * strength
    nx = -dx
    ny = -dy
    nz = np.ones_like(height)
    inv_len = 1.0 / np.sqrt(nx * nx + ny * ny + nz * nz)
    nx *= inv_len
    ny *= inv_len
    nz *= inv_len

    out = np.empty((height.shape[0], height.shape[1], 3), dtype=np.uint8)
    out[:, :, 0] = np.clip((nx * 0.5 + 0.5) * 255.0, 0, 255).astype(np.uint8)
    out[:, :, 1] = np.clip((ny * 0.5 + 0.5) * 255.0, 0, 255).astype(np.uint8)
    out[:, :, 2] = np.clip((nz * 0.5 + 0.5) * 255.0, 0, 255).astype(np.uint8)
    return Image.fromarray(out, mode="RGB")


def write_procedural_textures(spec: TextureSpec, out_dir: Path) -> tuple[str, str | None]:
    """Write ``<name>.png`` (and optionally ``<name>_NRM.png``) into ``out_dir``.

    Returns ``(albedo_filename, normal_filename_or_None)``.
    """
    out_dir.mkdir(parents=True, exist_ok=True)
    img, height = generate_albedo_and_height(spec)
    albedo_name = f"{spec.name}.png"
    img.save(out_dir / albedo_name, format="PNG", optimize=False)

    normal_name: str | None = None
    if spec.normal_map:
        normal_name = f"{spec.name}_NRM.png"
        nrm = height_to_normal_map(height, strength=spec.bump_strength)
        nrm.save(out_dir / normal_name, format="PNG", optimize=False)

    return albedo_name, normal_name
