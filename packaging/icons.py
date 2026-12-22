"""Draws the app icon and writes every size of it. Needs Pillow: python packaging/icons.py"""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
CANVAS = 1024


def draw(size):
    image = Image.new("RGBA", (CANVAS, CANVAS))
    pen = ImageDraw.Draw(image)
    pen.rounded_rectangle((32, 32, 991, 991), radius=224, fill="#f6f1e7")
    pen.rounded_rectangle((34, 34, 989, 989), radius=222, outline="#d8cfbd", width=8)
    # A line of text with the caret at its end, and a longer line below it.
    pen.rounded_rectangle((200, 342, 560, 438), radius=48, fill="#2b2b33")
    pen.rounded_rectangle((632, 240, 720, 540), radius=44, fill="#2f6fde")
    pen.rounded_rectangle((200, 624, 824, 720), radius=48, fill="#2b2b33")
    return image.resize((size, size), Image.LANCZOS)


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

    draw(256).save(ROOT / "site/icon.png")


if __name__ == "__main__":
    main()
