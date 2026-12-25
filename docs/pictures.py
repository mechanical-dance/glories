"""Turn `glories --shot` dumps into PNGs, or remake the README's pictures from the demo.

    uv run --with pillow python docs/pictures.py shots/a [shots/b …]
    uv run --with pillow python docs/pictures.py --readme
"""
import glob, os, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageDraw, ImageFont

DOCS = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(DOCS)
FONTS = [f for d in ("~/Library/Fonts", "/Library/Fonts") for f in glob.glob(os.path.expanduser(d) + "/*JetBrains*Mono*Regular*.ttf")]
ICONS = os.path.join(ROOT, "shots/SymbolsNerdFont-Regular.ttf")  # from Nerd Fonts, for the eye; optional


def picture(dump, k=1):
    text = ImageFont.truetype(FONTS[0] if FONTS else "/System/Library/Fonts/Menlo.ttc", 16 * k)
    icons = ImageFont.truetype(ICONS, 16 * k) if os.path.exists(ICONS) else text
    cjk = ImageFont.truetype("/System/Library/Fonts/Hiragino Sans GB.ttc", 17 * k)
    W, H = 10 * k, 20 * k
    lines = dump.splitlines()
    w, h = map(int, lines[0].split())
    cells = [l.split() for l in lines[1:]]
    im = Image.new("RGB", (w * W, h * H))
    d = ImageDraw.Draw(im)
    for i, (_, _, a, b, _) in enumerate(cells):
        x, y = i % w * W, i // w * H
        d.rectangle([x, y, x + W, y + H // 2], fill="#" + a)
        d.rectangle([x, y + H // 2, x + W, y + H], fill="#" + b)
    for i, (ch, fg, _, _, bold) in enumerate(cells):
        c = int(ch)
        if c in (0, 32):
            continue
        font = icons if 0xE000 <= c < 0xF900 else cjk if c > 0x2E00 else text
        d.text((i % w * W, i // w * H), chr(c), font=font, fill="#" + fg, stroke_width=0 if bold == "0" else 0.4 * k)
    return im


def play(keys, w=140, h=42):
    """The demo after these keys. A dot is a tenth of a second; see `shot` in src/main.rs for the rest."""
    with tempfile.TemporaryDirectory() as t:
        out = os.path.join(t, "shot")
        subprocess.run([os.path.join(ROOT, "target/release/glories"), "--shot", str(w), str(h), out, keys, "demo"], check=True)
        return open(out).read()


def readme():
    start = "." * 8
    stills = {"main": start, "card": start + "E" + start, "gimme": start + "g" + "." * 22, "notes": start + "T" + start, "bye": start + "=3;" + "." * 9}
    # A short tour: turn the deck, then finish something small.
    tour = "." * 14 + ">" + "." * 9 + ">" + "." * 9 + "<" + "." * 6 + "<" + "." * 9 + "S" + "." * 26
    with ThreadPoolExecutor(8) as pool:
        list(pool.map(lambda s: picture(play(s[1]), 2).save(f"{DOCS}/{s[0]}.png", optimize=True), stills.items()))
        frames = list(pool.map(lambda n: picture(play(tour[:n], 120, 36)), range(1, len(tour) + 1)))
    times = [100] * (len(frames) - 1) + [1500]
    frames[0].save(f"{DOCS}/tour.webp", save_all=True, append_images=frames[1:], duration=times, loop=0, quality=82, method=3)


if sys.argv[1:] == ["--readme"]:
    readme()
else:
    for src in sys.argv[1:]:
        picture(open(src).read()).save(src + ".png")
