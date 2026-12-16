"""Deterministic procedural texture generation for KSP part materials.

KSP's ``KSP/Specular`` and ``KSP/Bumped Specular`` shaders read:
  - ``_MainTex`` RGB: diffuse albedo
  - ``_MainTex`` A: specular gloss/intensity mask (0 = matte, 255 = glossy)
  - ``_BumpMap``: tangent-space normal map (PNG converted by KSP or pre-swizzled DXT5nm DDS)

Supported styles:
  - ``anodized_metal``: satin directional anodized aluminum/titanium
  - ``brushed_aluminum``: bright machined brushed metal
  - ``white_paint``: matte thermal spacecraft paint
  - ``panel_sheet``: riveted aerospace hull panels with recessed seams & optional paint stripes
  - ``solar_grid``: dark photovoltaic silicon cells with silver busbars & cell grooves
  - ``crinkled_foil``: multi-octave faceted Voronoi crinkle for gold/silver MLI blankets
  - ``carbon_weave``: 2x2 twill carbon-fiber composite weave
  - ``solid``: uniform color + specular alpha
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

import numpy as np
from PIL import Image


@dataclass(frozen=True)
class TextureSpec:
    """Procedural texture specification."""

    name: str  # filename stem, e.g. "nova_anodized_charcoal"
    style: str = "anodized_metal"
    base_rgb: tuple[int, int, int] = (72, 78, 86)
    specular: int = 110  # 0..255 alpha channel gloss for KSP/Specular
    grain: float = 0.06
    size: int = 256
    seed: int = 42
    normal_map: bool = False
    bump_strength: float = 0.35
    # Optional parameters for `panel_sheet`:
    panels_x: int = 4
    panels_y: int = 4
    rivets: bool = True
    # Optional horizontal paint bands: ((v_min, v_max, (r, g, b)), ...) in [0, 1]
    stripe_bands: tuple[tuple[float, float, tuple[int, int, int]], ...] = ()


def _tileable_grain(size: int, seed: int, anisotropic: bool) -> np.ndarray:
    """Generate a smooth tileable heightfield in [-1, 1]."""
    rng = np.random.default_rng(seed)
    noise = rng.standard_normal((size, size))

    fy = np.fft.fftfreq(size)[:, None]
    fx = np.fft.fftfreq(size)[None, :]
    if anisotropic:
        r2 = (fx * 18.0) ** 2 + (fy * 2.5) ** 2
    else:
        r2 = (fx * 6.0) ** 2 + (fy * 6.0) ** 2
    filt = np.exp(-r2)
    smooth = np.fft.ifft2(np.fft.fft2(noise) * filt).real
    micro = rng.standard_normal((size, size)) * 0.18
    combined = smooth / (np.std(smooth) + 1e-9) * 0.82 + micro
    return np.clip(combined / 3.0, -1.0, 1.0)


def _voronoi_crinkle(size: int, seed: int, n_cells: int) -> np.ndarray:
    """Tileable faceted Voronoi ridge heightfield for MLI thermal foil."""
    rng = np.random.default_rng(seed)
    pts = rng.uniform(0.0, 1.0, size=(n_cells, 2))
    coords = (np.arange(size, dtype=np.float64) + 0.5) / size
    gx, gy = np.meshgrid(coords, coords)

    d1 = np.full((size, size), 1e9, dtype=np.float64)
    d2 = np.full((size, size), 1e9, dtype=np.float64)
    for px, py in pts:
        # Toroidal wrap distance so the texture tiles seamlessly
        dx = np.abs(gx - px)
        dx = np.minimum(dx, 1.0 - dx)
        dy = np.abs(gy - py)
        dy = np.minimum(dy, 1.0 - dy)
        dist = np.sqrt(dx * dx + dy * dy)
        closer = dist < d1
        d2 = np.where(closer, d1, np.minimum(d2, dist))
        d1 = np.where(closer, dist, d1)

    # Sharp facet creases where d2 - d1 is small
    ridge = np.clip((d2 - d1) * np.sqrt(n_cells) * 2.2, 0.0, 1.0)
    return ridge * 2.0 - 1.0


def _generate_panel_sheet(spec: TextureSpec) -> tuple[Image.Image, np.ndarray]:
    """Aerospace hull skin with panel seams, rivets, tonal variation, and optional stripes."""
    size = spec.size
    rng = np.random.default_rng(spec.seed)
    base_grain = _tileable_grain(size, spec.seed, anisotropic=False)

    px = max(1, spec.panels_x)
    py = max(1, spec.panels_y)
    cell_w = size / px
    cell_h = size / py

    yy, xx = np.mgrid[0:size, 0:size]
    cell_ix = np.floor(xx / cell_w).astype(np.int32) % px
    cell_iy = np.floor(yy / cell_h).astype(np.int32) % py

    # Subtle per-panel tone jitter
    panel_tone = rng.uniform(-0.045, 0.045, size=(py, px))
    tone_map = panel_tone[cell_iy, cell_ix]

    # Distance to nearest horizontal / vertical seam in pixels
    lx = (xx % cell_w)
    ly = (yy % cell_h)
    dx_seam = np.minimum(lx, cell_w - lx)
    dy_seam = np.minimum(ly, cell_h - ly)
    d_seam = np.minimum(dx_seam, dy_seam)

    seam_w = max(1.2, size / 220.0)
    seam_groove = np.clip(1.0 - d_seam / seam_w, 0.0, 1.0)

    height = base_grain * 0.25 - seam_groove * 0.85

    # Optional rivets along panel perimeters
    rivet_bump = np.zeros((size, size), dtype=np.float64)
    if spec.rivets and cell_w >= 24 and cell_h >= 24:
        inset = max(4.0, size / 64.0)
        spacing = max(8.0, size / 28.0)
        riv_r = max(1.1, size / 240.0)
        # Near top/bottom edges of each panel
        near_h = (np.abs(ly - inset) <= riv_r * 1.4) | (np.abs((cell_h - ly) - inset) <= riv_r * 1.4)
        rx_h = np.minimum(lx % spacing, spacing - (lx % spacing))
        ry_h = np.minimum(np.abs(ly - inset), np.abs((cell_h - ly) - inset))
        r_dist_h = np.sqrt(rx_h * rx_h + ry_h * ry_h)
        rivet_bump = np.maximum(rivet_bump, np.where(near_h, np.clip(1.0 - r_dist_h / riv_r, 0.0, 1.0), 0.0))

        # Near left/right edges of each panel
        near_v = (np.abs(lx - inset) <= riv_r * 1.4) | (np.abs((cell_w - lx) - inset) <= riv_r * 1.4)
        ry_v = np.minimum(ly % spacing, spacing - (ly % spacing))
        rx_v = np.minimum(np.abs(lx - inset), np.abs((cell_w - lx) - inset))
        r_dist_v = np.sqrt(rx_v * rx_v + ry_v * ry_v)
        rivet_bump = np.maximum(rivet_bump, np.where(near_v, np.clip(1.0 - r_dist_v / riv_r, 0.0, 1.0), 0.0))

    height = np.clip(height + rivet_bump * 0.45, -1.0, 1.0)

    # Base albedo RGB + optional horizontal paint stripe bands (V=0 bottom -> row size-1)
    albedo = np.empty((size, size, 3), dtype=np.float64)
    for c in range(3):
        albedo[:, :, c] = float(spec.base_rgb[c])

    if spec.stripe_bands:
        v_coord = 1.0 - (yy + 0.5) / size  # V=0 at bottom, V=1 at top
        for v0, v1, col in spec.stripe_bands:
            mask = (v_coord >= v0) & (v_coord <= v1)
            for c in range(3):
                albedo[:, :, c] = np.where(mask, float(col[c]), albedo[:, :, c])

    # Apply subtle grain, panel variation, darkened seam occlusion, and rivet highlights
    mod = 1.0 + tone_map + base_grain * spec.grain - seam_groove * 0.24 - rivet_bump * 0.08
    rgba = np.empty((size, size, 4), dtype=np.uint8)
    for c in range(3):
        rgba[:, :, c] = np.clip(albedo[:, :, c] * mod, 0, 255).astype(np.uint8)

    spec_map = spec.specular * (1.0 - seam_groove * 0.65 + tone_map * 0.8)
    rgba[:, :, 3] = np.clip(spec_map, 0, 255).astype(np.uint8)
    return Image.fromarray(rgba, mode="RGBA"), height


def _generate_solar_grid(spec: TextureSpec) -> tuple[Image.Image, np.ndarray]:
    """Photovoltaic cell array with silicon cells, silver busbars, and dark inter-cell gaps."""
    size = spec.size
    yy, xx = np.mgrid[0:size, 0:size]
    cells_x = max(2, spec.panels_x)
    cells_y = max(2, spec.panels_y * 2)
    cw = size / cells_x
    ch = size / cells_y
    lx = xx % cw
    ly = yy % ch

    gap = max(1.5, size / 140.0)
    in_gap = (lx < gap) | (lx > cw - gap) | (ly < gap) | (ly > ch - gap)

    # Fine silver collector fingers & main busbars
    busbar = (np.abs(lx - cw * 0.25) < max(0.8, size / 300.0)) | (np.abs(lx - cw * 0.75) < max(0.8, size / 300.0))
    finger = ((ly % max(4.0, ch / 8.0)) < 0.9) & (~in_gap)

    grain = _tileable_grain(size, spec.seed, anisotropic=False) * 0.05
    rgba = np.empty((size, size, 4), dtype=np.uint8)
    for c in range(3):
        base = np.full((size, size), float(spec.base_rgb[c]), dtype=np.float64) * (1.0 + grain)
        base = np.where(finger, base * 0.75 + 45.0, base)
        base = np.where(busbar & (~in_gap), 185.0, base)
        base = np.where(in_gap, 16.0, base)
        rgba[:, :, c] = np.clip(base, 0, 255).astype(np.uint8)

    gloss = np.full((size, size), float(spec.specular), dtype=np.float64)
    gloss = np.where(busbar, 210.0, gloss)
    gloss = np.where(in_gap, 25.0, gloss)
    rgba[:, :, 3] = np.clip(gloss, 0, 255).astype(np.uint8)

    height = np.where(in_gap, -0.8, np.where(busbar, 0.15, 0.05))
    return Image.fromarray(rgba, mode="RGBA"), height


def _generate_carbon_weave(spec: TextureSpec) -> tuple[Image.Image, np.ndarray]:
    """2x2 twill carbon-fiber composite weave."""
    size = spec.size
    yy, xx = np.mgrid[0:size, 0:size]
    pitch = max(4, size // 32)
    tx = (xx // pitch)
    ty = (yy // pitch)
    # 2x2 twill phase
    twill = ((tx + ty) % 4) < 2
    fx = (xx % pitch) / pitch
    fy = (yy % pitch) / pitch
    # Fiber pillow curvature along warp vs weft
    warp = np.sin(fx * np.pi)
    weft = np.sin(fy * np.pi)
    height = np.where(twill, warp, weft) * 0.7 - 0.35
    grain = _tileable_grain(size, spec.seed, anisotropic=False) * 0.15
    height = np.clip(height + grain, -1.0, 1.0)

    mod = 1.0 + height * max(spec.grain, 0.14)
    rgba = np.empty((size, size, 4), dtype=np.uint8)
    for c in range(3):
        rgba[:, :, c] = np.clip(spec.base_rgb[c] * mod, 0, 255).astype(np.uint8)
    rgba[:, :, 3] = np.clip(spec.specular * (0.85 + 0.3 * np.where(twill, warp, weft)), 0, 255).astype(np.uint8)
    return Image.fromarray(rgba, mode="RGBA"), height


def generate_albedo_and_height(spec: TextureSpec) -> tuple[Image.Image, np.ndarray]:
    """Generate an RGBA albedo+gloss ``PIL.Image`` and matching heightfield."""
    if spec.style == "panel_sheet":
        return _generate_panel_sheet(spec)
    if spec.style == "solar_grid":
        return _generate_solar_grid(spec)
    if spec.style == "carbon_weave":
        return _generate_carbon_weave(spec)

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
    elif spec.style == "crinkled_foil":
        coarse = _voronoi_crinkle(size, spec.seed, n_cells=28)
        fine = _voronoi_crinkle(size, spec.seed + 17, n_cells=90)
        height = np.clip(0.68 * coarse + 0.32 * fine, -1.0, 1.0)
    else:
        raise ValueError(f"Unknown procedural texture style: {spec.style!r}")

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


def write_procedural_textures(
    spec: TextureSpec,
    out_dir: Path,
    *,
    fmt: str = "png",
) -> tuple[str, str | None]:
    """Write albedo (and optional normal map) for ``spec`` into ``out_dir``.

    ``fmt`` may be ``"png"`` or ``"dds"`` (DXT5 albedo+gloss + DXT5nm normal map).
    Returns ``(albedo_filename, normal_filename_or_None)``.
    """
    out_dir.mkdir(parents=True, exist_ok=True)
    img, height = generate_albedo_and_height(spec)
    ext = fmt.lower()
    if ext == "png":
        albedo_name = f"{spec.name}.png"
        img.save(out_dir / albedo_name, format="PNG", optimize=False)
        normal_name: str | None = None
        if spec.normal_map:
            normal_name = f"{spec.name}_NRM.png"
            nrm = height_to_normal_map(height, strength=spec.bump_strength)
            nrm.save(out_dir / normal_name, format="PNG", optimize=False)
        return albedo_name, normal_name
    if ext == "dds":
        from .dds import write_dds

        albedo_name = f"{spec.name}.dds"
        write_dds(img, out_dir / albedo_name, normal_map=False)
        normal_name = None
        if spec.normal_map:
            normal_name = f"{spec.name}_NRM.dds"
            nrm = height_to_normal_map(height, strength=spec.bump_strength)
            write_dds(nrm, out_dir / normal_name, normal_map=True)
        return albedo_name, normal_name
    raise ValueError(f"Unsupported texture format: {fmt!r} (expected 'png' or 'dds')")
