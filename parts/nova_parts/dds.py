"""Pure-Python / numpy DDS (DXT1 / DXT5 / DXT5nm) texture encoder for KSP.

Written directly against KSP 1.12.5's ``DatabaseLoaderTexture_DDS.cs``:
  - Vertical flip applied before compression so row 0 matches Unity's bottom-up
    ``Texture2D.LoadRawTextureData`` layout.
  - Full mipmap chain generated down to 1x1 (each level padded to 4x4 blocks).
  - ``normal_map=True`` writes DXT5nm (``R=G=B=ny``, ``A=nx``) with
    ``ddspf.dwFlags = DDPF_FOURCC | DDPF_NORMAL (0x80000004)`` so KSP sets
    ``isNormalMap = true`` on load without CPU swizzling.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from pathlib import Path

import numpy as np
from PIL import Image

DDS_MAGIC = b"DDS "
DDSD_CAPS = 0x1
DDSD_HEIGHT = 0x2
DDSD_WIDTH = 0x4
DDSD_PIXELFORMAT = 0x1000
DDSD_MIPMAPCOUNT = 0x20000
DDSD_LINEARSIZE = 0x80000

DDPF_FOURCC = 0x4
DDPF_NORMAL = 0x80000000  # KSP DatabaseLoaderTexture_DDS.cs checks 0x80000000 or 0x80000

DDSCAPS_COMPLEX = 0x8
DDSCAPS_TEXTURE = 0x1000
DDSCAPS_MIPMAP = 0x400000


def _rgb888_to_rgb565(rgb: np.ndarray) -> np.ndarray:
    """Pack ``(..., 3)`` uint8 RGB into uint16 RGB565."""
    r = (rgb[..., 0].astype(np.uint16) >> 3) << 11
    g = (rgb[..., 1].astype(np.uint16) >> 2) << 5
    b = rgb[..., 2].astype(np.uint16) >> 3
    return r | g | b


def _rgb565_to_rgb888(c565: np.ndarray) -> np.ndarray:
    """Unpack uint16 RGB565 into ``(..., 3)`` float32 RGB in [0, 255]."""
    r = ((c565 >> 11) & 0x1F) * (255.0 / 31.0)
    g = ((c565 >> 5) & 0x3F) * (255.0 / 63.0)
    b = (c565 & 0x1F) * (255.0 / 31.0)
    return np.stack([r, g, b], axis=-1).astype(np.float32)


def _pad_to_blocks(arr: np.ndarray) -> np.ndarray:
    """Pad an ``(H, W, C)`` image to multiples of 4 by edge clamping."""
    h, w = arr.shape[0], arr.shape[1]
    ph = (4 - (h % 4)) % 4
    pw = (4 - (w % 4)) % 4
    if ph == 0 and pw == 0:
        return arr
    return np.pad(arr, ((0, ph), (0, pw), (0, 0)), mode="edge")


def _encode_bc1_color_blocks(rgb: np.ndarray) -> bytes:
    """Vectorized BC1/DXT1 4x4 RGB block encoder (8 bytes per block)."""
    padded = _pad_to_blocks(rgb)
    h, w, _ = padded.shape
    bh, bw = h // 4, w // 4
    # (N, 16, 3) float32 blocks
    blocks = padded.reshape(bh, 4, bw, 4, 3).transpose(0, 2, 1, 3, 4).reshape(-1, 16, 3).astype(np.float32)
    n_blocks = blocks.shape[0]

    # Bounding-box endpoints shrunk slightly toward mean (standard fast high-quality BC1)
    c_min = blocks.min(axis=1)
    c_max = blocks.max(axis=1)
    inset = (c_max - c_min) * (1.0 / 16.0)
    ep_max = np.clip(np.round(c_max - inset), 0, 255).astype(np.uint8)
    ep_min = np.clip(np.round(c_min + inset), 0, 255).astype(np.uint8)

    c0 = _rgb888_to_rgb565(ep_max)
    c1 = _rgb888_to_rgb565(ep_min)

    # Ensure 4-color mode (c0 > c1) whenever endpoints differ
    swap = c0 < c1
    c0_fixed = np.where(swap, c1, c0)
    c1_fixed = np.where(swap, c0, c1)
    c0, c1 = c0_fixed, c1_fixed

    p0 = _rgb565_to_rgb888(c0)
    p1 = _rgb565_to_rgb888(c1)
    p2 = (2.0 * p0 + p1) / 3.0
    p3 = (p0 + 2.0 * p1) / 3.0

    # Palette: (N, 4, 3)
    palette = np.stack([p0, p1, p2, p3], axis=1)
    # Squared distances: (N, 16, 4)
    diff = blocks[:, :, None, :] - palette[:, None, :, :]
    dist2 = np.sum(diff * diff, axis=-1)
    idx = np.argmin(dist2, axis=-1).astype(np.uint32)  # (N, 16) in 0..3
    # When c0 == c1, use index 0
    idx = np.where((c0 == c1)[:, None], 0, idx)

    # Pack 16 x 2-bit indices into uint32 per block
    shifts = (np.arange(16, dtype=np.uint32) * 2)[None, :]
    bits = np.bitwise_or.reduce(idx << shifts, axis=1)

    out = np.empty((n_blocks, 8), dtype=np.uint8)
    out[:, 0:2] = c0.view(np.uint8).reshape(n_blocks, 2)
    out[:, 2:4] = c1.view(np.uint8).reshape(n_blocks, 2)
    out[:, 4:8] = bits.view(np.uint8).reshape(n_blocks, 4)
    return out.tobytes()


def _encode_bc3_alpha_blocks(alpha: np.ndarray) -> np.ndarray:
    """Vectorized BC3/DXT5 4x4 alpha block encoder -> ``(N, 8)`` uint8."""
    padded = _pad_to_blocks(alpha[:, :, None])[:, :, 0]
    h, w = padded.shape
    bh, bw = h // 4, w // 4
    blocks = padded.reshape(bh, 4, bw, 4).transpose(0, 2, 1, 3).reshape(-1, 16)
    n_blocks = blocks.shape[0]

    a0 = blocks.max(axis=1).astype(np.uint8)
    a1 = blocks.min(axis=1).astype(np.uint8)

    # 8-level interpolated palette (a0 > a1)
    fa0 = a0.astype(np.float32)
    fa1 = a1.astype(np.float32)
    palette = np.stack(
        [
            fa0,
            fa1,
            (6.0 * fa0 + 1.0 * fa1) / 7.0,
            (5.0 * fa0 + 2.0 * fa1) / 7.0,
            (4.0 * fa0 + 3.0 * fa1) / 7.0,
            (3.0 * fa0 + 4.0 * fa1) / 7.0,
            (2.0 * fa0 + 5.0 * fa1) / 7.0,
            (1.0 * fa0 + 6.0 * fa1) / 7.0,
        ],
        axis=1,
    )  # (N, 8)

    diff = np.abs(blocks.astype(np.float32)[:, :, None] - palette[:, None, :])
    idx = np.argmin(diff, axis=-1).astype(np.uint64)  # (N, 16) in 0..7
    idx = np.where((a0 == a1)[:, None], 0, idx)

    # Pack 16 x 3-bit indices into 48 bits (6 bytes little-endian)
    shifts = (np.arange(16, dtype=np.uint64) * 3)[None, :]
    bits48 = np.bitwise_or.reduce(idx << shifts, axis=1)
    bits_bytes = bits48.view(np.uint8).reshape(n_blocks, 8)[:, :6]

    out = np.empty((n_blocks, 8), dtype=np.uint8)
    out[:, 0] = a0
    out[:, 1] = a1
    out[:, 2:8] = bits_bytes
    return out


def _encode_dxt5_level(rgba: np.ndarray) -> bytes:
    alpha_blocks = _encode_bc3_alpha_blocks(rgba[:, :, 3])
    color_blocks = np.frombuffer(_encode_bc1_color_blocks(rgba[:, :, :3]), dtype=np.uint8).reshape(-1, 8)
    combined = np.concatenate([alpha_blocks, color_blocks], axis=1)
    return combined.tobytes()


def _generate_mipmaps(img: Image.Image) -> list[Image.Image]:
    mips = [img]
    w, h = img.size
    while w > 1 or h > 1:
        w = max(1, w // 2)
        h = max(1, h // 2)
        mips.append(mips[-1].resize((w, h), Image.Resampling.BOX))
    return mips


def write_dds(
    img: Image.Image,
    path: str | Path,
    *,
    normal_map: bool = False,
    dxt1_opaque: bool = False,
    mipmaps: bool = True,
) -> Path:
    """Encode ``img`` to KSP-compatible DDS (DXT5, DXT5nm, or DXT1) and write to ``path``."""
    w, h = img.size
    if w == 0 or h == 0:
        raise ValueError("Cannot write empty image to DDS")

    use_dxt1 = dxt1_opaque and not normal_map
    fourcc = b"DXT1" if use_dxt1 else b"DXT5"
    block_bytes = 8 if use_dxt1 else 16

    if normal_map:
        src = img.convert("RGB")
        # KSP DXT5nm swizzle: R=G=B=ny (src G), A=nx (src R)
        r_ch, g_ch, _b_ch = src.split()
        work = Image.merge("RGBA", (g_ch, g_ch, g_ch, r_ch))
    else:
        work = img.convert("RGBA")

    levels = _generate_mipmaps(work) if mipmaps else [work]
    payload_chunks: list[bytes] = []
    for mip in levels:
        # Flip vertically for Unity's bottom-up Texture2D raw DDS data
        arr = np.flipud(np.asarray(mip, dtype=np.uint8))
        if use_dxt1:
            payload_chunks.append(_encode_bc1_color_blocks(arr[:, :, :3]))
        else:
            payload_chunks.append(_encode_dxt5_level(arr))

    top_linear_size = max(1, (w + 3) // 4) * max(1, (h + 3) // 4) * block_bytes
    dw_flags = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT | DDSD_LINEARSIZE
    dw_caps = DDSCAPS_TEXTURE
    if mipmaps and len(levels) > 1:
        dw_flags |= DDSD_MIPMAPCOUNT
        dw_caps |= DDSCAPS_COMPLEX | DDSCAPS_MIPMAP

    pf_flags = DDPF_FOURCC | (DDPF_NORMAL if normal_map else 0)

    # 124-byte DDS_HEADER
    header = struct.pack(
        "<4s7I11I2I4s5I5I",
        DDS_MAGIC,
        124,  # dwSize
        dw_flags,
        h,
        w,
        top_linear_size,
        0,  # dwDepth
        len(levels),  # dwMipMapCount
        *([0] * 11),  # dwReserved1[11]
        32,  # ddspf.dwSize
        pf_flags,
        fourcc,
        0, 0, 0, 0, 0,  # RGBBitCount + masks
        dw_caps,
        0, 0, 0, 0,  # caps2..4, reserved2
    )
    out = Path(path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(header + b"".join(payload_chunks))
    return out


@dataclass(frozen=True)
class DdsHeaderInfo:
    width: int
    height: int
    mipmaps: int
    fourcc: str
    is_normal_map: bool
    payload_bytes: int


def inspect_dds(path: str | Path) -> DdsHeaderInfo:
    """Parse a DDS file header for verification."""
    data = Path(path).read_bytes()
    if len(data) < 128 or data[:4] != DDS_MAGIC:
        raise ValueError(f"Not a DDS file: {path}")
    fields = struct.unpack_from("<7I", data, 4)
    height, width, mipmaps = fields[2], fields[3], fields[6]
    pf_flags = struct.unpack_from("<I", data, 80)[0]
    fourcc = data[84:88].decode("ascii", errors="replace")
    is_norm = bool((pf_flags & DDPF_NORMAL) or (pf_flags & 0x80000))
    return DdsHeaderInfo(
        width=width,
        height=height,
        mipmaps=mipmaps,
        fourcc=fourcc,
        is_normal_map=is_norm,
        payload_bytes=len(data) - 128,
    )
