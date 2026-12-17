"""Puts the browser demo together: the terminal (VHS) on the left, the browser's frames on the right.

    python3 browser-compose.py <terminal.mp4> <frames dir> <out.mp4>

The frames are <ms>.jpg since the recorder's t0; <frames dir>/term-t0 is when the terminal was shown.
Each frame is drawn in a browser window (a tab and the address bar) and held until the next one.
"""

import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

term, frames_dir, out = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
W, H = 760, 700  # the panel: as high as the terminal
BAR = 74

shift = int((frames_dir / "t0").read_text()) - int((frames_dir / "term-t0").read_text())
frames = sorted((int(p.stem) + shift, p) for p in frames_dir.glob("*.jpg"))
if not frames:
    sys.exit(f"no frames in {frames_dir}")


def font(size):
    for name in ("/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc"):
        try:
            return ImageFont.truetype(name, size)
        except OSError:
            pass
    return ImageFont.load_default()


def panel(page):
    img = Image.new("RGB", (W, H), "#1e1e1e")
    d = ImageDraw.Draw(img)
    d.rectangle([0, 0, W, BAR], fill="#dee1e6")
    for i, c in enumerate(("#ff5f57", "#febc2e", "#28c840")):
        d.ellipse([14 + i * 20, 13, 26 + i * 20, 25], fill=c)
    d.rounded_rectangle([84, 6, 300, 34], radius=8, fill="#ffffff")
    d.rounded_rectangle([90, 12, 104, 26], radius=3, fill="#2ec4b6")  # kleene's tab group
    d.text((112, 12), "Shop · Cart", fill="#1c1d21", font=font(14))
    d.rounded_rectangle([12, 40, W - 12, 66], radius=13, fill="#ffffff")
    d.text((30, 45), "localhost:3000/cart", fill="#1c1d21", font=font(14))
    img.paste(page.crop((0, 0, W, H - BAR)), (0, BAR))
    return img


work = frames_dir / "panels"
work.mkdir(exist_ok=True)
lines = []
name = work / "00000.png"
for i, (at, path) in enumerate(frames):
    name = work / f"{i:05d}.png"
    panel(Image.open(path).convert("RGB")).save(name)
    nxt = frames[i + 1][0] if i + 1 < len(frames) else at + 200
    start = max(at, 0)
    if i == 0 and at > 0:
        start = 0  # the first frame stands from the start
    if nxt <= start:
        continue
    lines += [f"file '{name}'", f"duration {(nxt - start) / 1000:.3f}"]
lines.append(f"file '{name}'")
(work / "list.txt").write_text("\n".join(lines) + "\n")

subprocess.run(
    ["ffmpeg", "-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", str(work / "list.txt"),
     "-vf", "fps=20,format=yuv420p", str(work / "browser.mp4")],
    check=True,
)
subprocess.run(
    ["ffmpeg", "-v", "error", "-y", "-i", term, "-i", str(work / "browser.mp4"),
     "-filter_complex", "[0:v]scale=-2:700,setsar=1[t];[1:v]setsar=1[b];[t][b]hstack=inputs=2:shortest=1",
     "-r", "20", str(out)],
    check=True,
)
