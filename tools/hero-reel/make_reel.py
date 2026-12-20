"""Cut the README's moving hero from strobe-bench frame sequences.

Each clip is one scene's `--sequence` folder: 128 frames at 60 Hz whose
frame 8 is a bar line of the bench's synthetic 120 BPM track (see
README.md here). The reel plays frames 8..119 of a clip, then crossfades
its frames 120..127 against the next clip's frames 0..7, so every cut
lands on a downbeat and the last clip fades into the first: no seam.
Output is every 2.5th frame (24 fps) as an animated WebP.

    python -I make_reel.py <sequence-root> <out.webp> <width> <quality> <scene>...
"""
import sys
from pathlib import Path

from PIL import Image

PRE, BAR, FADE = 8, 120, 8


def load(folder, index, size):
    image = Image.open(folder / f"{index:06d}.png").convert("RGB")
    return image.resize(size, Image.LANCZOS)


def main():
    root, out, width, quality, *scenes = sys.argv[1:]
    width, quality = int(width), int(quality)
    size = (width, width * 9 // 16)
    folders = [Path(root) / name for name in scenes]
    frames = []
    for i, folder in enumerate(folders):
        following = folders[(i + 1) % len(folders)]
        for step in range(BAR * 24 // 60):
            index = PRE + round(step * 2.5)
            if index < PRE + BAR - FADE:
                frames.append(load(folder, index, size))
            else:
                k = index - (PRE + BAR - FADE)
                a = load(folder, index, size)
                b = load(following, k, size)
                frames.append(Image.blend(a, b, (k + 1) / (FADE + 1)))
    frames[0].save(
        out,
        save_all=True,
        append_images=frames[1:],
        duration=42,
        loop=0,
        quality=quality,
        method=4,
    )
    print(len(frames), "frames,", len(frames) / 24, "s")


main()
