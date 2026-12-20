# The README's moving hero

`docs/images/hero-reel.webp` is six scenes from `scenes/`, rendered by
`strobe-bench` and cut on the bar. Nothing in it is mocked up: the frames
are the engine's own, a pure function of time against the bench's
synthetic 120 BPM track.

Each clip is 128 frames at 60 Hz. `--start 13.8667 --warmup 120` makes frame
8 the first beat of bar 8 (time 16 s), so frames 0 to 7 are the lead-in the
crossfade uses. Windows has no headless EGL device, so these runs use `--context window`.

```bash
cargo build --profile release-fast -p strobe-bench
for f in 26-event 15-neon-ribbon 27-leviathan 28-paper 18-vr-neon; do
  target/release-fast/strobe-bench --context window --size 1280x720 --warmup 120 \
    --start 13.8667 --frames 128 --filter $f --sequence --out target/reel
done
# The ink needs time to spread, so it warms up for fifteen seconds to the same moment.
target/release-fast/strobe-bench --context window --size 1280x720 --warmup 900 \
  --start 0.8667 --frames 128 --filter 25-ink --sequence --out target/reel
python -I tools/hero-reel/make_reel.py target/reel/sequence docs/images/hero-reel.webp 720 55 \
  26-event-horizon 15-neon-ribbon-flow 27-leviathan 28-paper-theatre 18-vr-neon-horizon 25-ink-bloom
```

`make_reel.py` needs Pillow with WebP. It plays 24 frames a second (every
2.5th source frame), crossfades each clip into the next over the last eight
source frames so every cut lands on a downbeat, and fades the last clip
into the first so the loop has no seam. Pick scenes by cost: flat hard-edged
art (`03`, `16`) costs several times the bytes of soft scenes in WebP.
