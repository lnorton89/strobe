# The README's moving hero

`docs/images/hero-reel.webp` is five scenes from `scenes/`, rendered by
`strobe-bench` and cut on the bar. Nothing in it is mocked up: the frames
are the engine's own, a pure function of time against the bench's
synthetic 120 BPM track.

Each clip is 128 frames at 60 Hz. `--start 13.8667 --warmup 120` makes frame
8 the first beat of bar 8 (time 16 s), so frames 0 to 7 are the lead-in the
crossfade uses. Windows has no headless EGL device, so these runs use `--context window`.

```bash
cargo build --profile release-fast -p strobe-bench
for f in 03-kaleido 18-vr-neon 15-neon-ribbon 21-vr-laser 14-electric; do
  target/release-fast/strobe-bench --context window --size 1280x720 --warmup 120 \
    --start 13.8667 --frames 128 --filter $f --sequence --out target/reel
done
python -I tools/hero-reel/make_reel.py target/reel/sequence docs/images/hero-reel.webp 720 55 \
  03-kaleido-tunnel 18-vr-neon-horizon 15-neon-ribbon-flow 21-vr-laser-hall 14-electric-bloom
```

`make_reel.py` needs Pillow with WebP. It plays 24 frames a second (every
2.5th source frame), crossfades each clip into the next over the last eight
source frames so every cut lands on a downbeat, and fades the last clip
into the first so the loop has no seam. Pick scenes by cost: flat hard-edged
art (`03`, `16`) costs several times the bytes of soft scenes in WebP.
