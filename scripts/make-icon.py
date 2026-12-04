#!/usr/bin/env python3
"""Render the SentFinder app icon from the Lil Finder mascot.

Outputs (all under src-tauri/icons/):
  source/icon-master-1024.png   macOS-grid master: 824x824 squircle body, 100px fully transparent margin (-> icon.icns)
  source/icon-tight-1024.png    same artwork, body fills the whole canvas, transparent corners (-> png/ico/Square*/Store)
  source/icon-ios-1024.png      opaque full-bleed square, no alpha (-> ios/; the OS applies its own mask)
  source/icon-composer/mascot.png  1024x1024 transparent mascot layer for AppIcon.icon
  AppIcon.icon/                 Icon Composer package (icon.json + Assets/mascot.png)

Usage (repo root):  python scripts/make-icon.py [--tauri]
Requires Pillow.  --tauri additionally runs `npx tauri icon` for each master and assembles
src-tauri/icons/ (icns from the macOS-grid master, iOS from the opaque master, the rest from the tight one;
the Android set `tauri icon` also emits is discarded because the project has no Android target).
"""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
MASCOT = ROOT / "public" / "lil-finder.png"
ICONS = ROOT / "src-tauri" / "icons"
SOURCE = ICONS / "source"
PACKAGE = ICONS / "AppIcon.icon"

CANVAS = 1024
BODY = 824                 # standard macOS icon grid: 824x824 body ...
INSET = (CANVAS - BODY) // 2  # ... inset 100px on every side
SQUIRCLE_N = 5.0           # superellipse exponent ~ Apple's continuous-corner mask (corner "radius" ~185px)
SS = 4                     # supersampling factor for the mask
MASCOT_FRACTION = 0.70     # mascot height as a share of the body

# Soft white -> sky gradient (top -> bottom), sRGB.
SKY_TOP = (252, 254, 255)
SKY_BOTTOM = (150, 205, 250)


def squircle_mask(size: int) -> Image.Image:
    """Anti-aliased superellipse |x|^n + |y|^n <= 1 filling a size x size square (L mode)."""
    big = size * SS
    half = big / 2
    # Build the outline from polar samples, then fill: cheap and exact enough at 4x.
    import math

    pts = []
    steps = 2048
    for i in range(steps):
        t = 2 * math.pi * i / steps
        c, s = math.cos(t), math.sin(t)
        x = math.copysign(abs(c) ** (2 / SQUIRCLE_N), c)
        y = math.copysign(abs(s) ** (2 / SQUIRCLE_N), s)
        pts.append((half + x * (half - 0.5), half + y * (half - 0.5)))
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).polygon(pts, fill=255)
    return mask.resize((size, size), Image.LANCZOS)


def vertical_gradient(size: int, top: tuple, bottom: tuple) -> Image.Image:
    grad = Image.new("RGB", (1, size))
    for y in range(size):
        t = y / (size - 1)
        # ease so the sky tint stays near the bottom
        t = t * t * (3 - 2 * t)
        grad.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)))
    return grad.resize((size, size), Image.NEAREST)


def load_mascot() -> Image.Image:
    im = Image.open(MASCOT).convert("RGBA")
    bbox = im.getchannel("A").point(lambda v: 255 if v > 8 else 0).getbbox()
    if not bbox:
        sys.exit(f"{MASCOT} has no visible pixels")
    return im.crop(bbox)


def place_mascot(canvas_size: int, height: int, y_offset: int = 0) -> Image.Image:
    """Transparent canvas_size square with the mascot (cropped to its alpha bbox) centred, `height` px tall."""
    m = load_mascot()
    scale = height / m.height
    m = m.resize((max(1, round(m.width * scale)), height), Image.LANCZOS)
    layer = Image.new("RGBA", (canvas_size, canvas_size), (0, 0, 0, 0))
    layer.alpha_composite(m, ((canvas_size - m.width) // 2, (canvas_size - m.height) // 2 + y_offset))
    return layer


def drop_shadow(layer: Image.Image, blur: int, dy: int, opacity: float) -> Image.Image:
    alpha = layer.getchannel("A")
    shadow_a = ImageChops.offset(alpha, 0, dy).filter(ImageFilter.GaussianBlur(blur)).point(lambda v: int(v * opacity))
    shadow = Image.new("RGBA", layer.size, (22, 70, 130, 0))
    shadow.putalpha(shadow_a)
    return shadow


def render_tile(size: int, masked: bool = True) -> Image.Image:
    """The icon artwork at size x size: gradient tile + mascot. masked=False leaves a full opaque square."""
    body = vertical_gradient(size, SKY_TOP, SKY_BOTTOM).convert("RGBA")
    # Gentle top highlight so the tile reads as a lit surface (white, fades out by ~45% height).
    hl = Image.new("L", (1, size))
    for y in range(size):
        hl.putpixel((0, y), max(0, round(70 * (1 - y / (size * 0.45)))))
    hl = hl.resize((size, size), Image.NEAREST)
    body.alpha_composite(Image.merge("RGBA", (*Image.new("RGB", (size, size), (255, 255, 255)).split(), hl)))

    # Mascot + its contact shadow.
    mascot = place_mascot(size, round(size * MASCOT_FRACTION), y_offset=round(size * 0.01))
    body.alpha_composite(drop_shadow(mascot, blur=round(size * 0.017), dy=round(size * 0.017), opacity=0.28))
    body.alpha_composite(mascot)

    if not masked:
        return body.convert("RGB").convert("RGBA")

    body_mask = squircle_mask(size)
    # Hairline inner edge for definition on white backgrounds (inside the mask only).
    edge = ImageChops.subtract(body_mask, body_mask.filter(ImageFilter.MinFilter(3)))
    ring = Image.new("RGBA", (size, size), (70, 140, 210, 0))
    ring.putalpha(edge.point(lambda v: int(v * 0.35)))
    body.alpha_composite(ring)
    body.putalpha(ImageChops.multiply(body.getchannel("A"), body_mask))
    return body


def render_master() -> Image.Image:
    master = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    master.alpha_composite(render_tile(BODY), (INSET, INSET))
    return master


def write_icon_composer() -> None:
    assets = PACKAGE / "Assets"
    assets.mkdir(parents=True, exist_ok=True)
    # Icon Composer's canvas is the whole 1024pt icon (the system applies the mask), so the mascot
    # keeps the same 70% height ratio against the full canvas.
    layer = place_mascot(CANVAS, round(CANVAS * MASCOT_FRACTION), y_offset=10)
    layer.save(assets / "mascot.png", optimize=True)
    (SOURCE / "icon-composer").mkdir(parents=True, exist_ok=True)
    layer.save(SOURCE / "icon-composer" / "mascot.png", optimize=True)

    def srgb(rgb: tuple) -> str:
        return "srgb:" + ",".join(f"{c / 255:.5f}" for c in rgb) + ",1.00000"

    doc = {
        "fill": {
            "linear-gradient": [srgb(SKY_TOP), srgb(SKY_BOTTOM)],
            "orientation": {"start": {"x": 0.5, "y": 0}, "stop": {"x": 0.5, "y": 1}},
        },
        "groups": [
            {
                "name": "Lil Finder",
                "layers": [{"name": "Lil Finder", "image-name": "mascot.png"}],
                "shadow": {"kind": "neutral", "opacity": 0.4},
                "translucency": {"enabled": False, "value": 0.5},
                "specular": True,
                "lighting": "individual",
            }
        ],
        "supported-platforms": {"squares": "shared"},
    }
    (PACKAGE / "icon.json").write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")


def run_tauri_icon(src: Path, out: Path) -> None:
    npx = shutil.which("npx") or "npx"
    subprocess.run([npx, "tauri", "icon", str(src), "--output", str(out)], cwd=ROOT, check=True)


def assemble_with_tauri(master: Path, tight: Path, ios: Path) -> None:
    tmp = Path(tempfile.mkdtemp(prefix="sf-icons-"))
    try:
        for name, src in (("mac", master), ("tight", tight), ("ios", ios)):
            run_tauri_icon(src, tmp / name)
        for f in (tmp / "tight").iterdir():
            if f.is_file() and f.name != "icon.icns":
                shutil.copy2(f, ICONS / f.name)
        shutil.copy2(tmp / "mac" / "icon.icns", ICONS / "icon.icns")
        shutil.rmtree(ICONS / "ios", ignore_errors=True)
        shutil.copytree(tmp / "ios" / "ios", ICONS / "ios")
        for f in (ICONS / "ios").glob("*.png"):  # App Store rejects icons that carry an alpha channel
            Image.open(f).convert("RGB").save(f, optimize=True)
        shutil.rmtree(ICONS / "android", ignore_errors=True)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> None:
    SOURCE.mkdir(parents=True, exist_ok=True)
    master_p = SOURCE / "icon-master-1024.png"
    tight_p = SOURCE / "icon-tight-1024.png"
    ios_p = SOURCE / "icon-ios-1024.png"
    render_master().save(master_p, optimize=True)
    render_tile(CANVAS).save(tight_p, optimize=True)
    render_tile(CANVAS, masked=False).save(ios_p, optimize=True)
    write_icon_composer()
    print(f"wrote {master_p.relative_to(ROOT)}, {tight_p.name}, {ios_p.name} and {PACKAGE.relative_to(ROOT)}")
    if "--tauri" in sys.argv:
        assemble_with_tauri(master_p, tight_p, ios_p)
        print("regenerated src-tauri/icons/*")


if __name__ == "__main__":
    main()
