"""Draws every size of the app icon from its SVGs. Needs: pip install pillow resvg-py"""

from io import BytesIO
from pathlib import Path

import resvg_py
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent


def draw(size):
    # The stars, wings and antennae blur at small sizes, so those have a simpler drawing.
    name = "minching-small.svg" if size <= 24 else "minching.svg"
    svg = (ROOT / "assets" / name).read_text(encoding="utf-8")
    png = resvg_py.svg_to_bytes(svg_string=svg, width=size, height=size)
    return Image.open(BytesIO(bytes(png))).convert("RGBA")


def main():
    sizes = [16, 20, 24, 32, 40, 48, 64, 256]
    images = [draw(size) for size in sizes]
    images[-1].save(
        ROOT / "assets/minching.ico",
        sizes=[(size, size) for size in sizes],
        append_images=images[:-1],
    )

    assets = ROOT / "packaging/msix/Assets"
    for name, base in [("StoreLogo", 50), ("Square44x44Logo", 44), ("Square150x150Logo", 150)]:
        for scale in (100, 200):
            draw(base * scale // 100).save(assets / f"{name}.scale-{scale}.png")
    for size in (16, 24, 32, 48, 256):
        draw(size).save(assets / f"Square44x44Logo.targetsize-{size}_altform-unplated.png")


if __name__ == "__main__":
    main()
