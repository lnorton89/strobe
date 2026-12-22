# GPU hang probes

[↑ Docs index](../../docs/README.md)

Two shaders that **hang the GPU on purpose** from 23.5 s after they start, for
checking on a test machine that a show survives it (D1170). Every program on
that machine loses its graphics for a few seconds, and some do not come back.
Never run them on a machine somebody is using. They are not in `scenes/`, so no
library, corpus or benchmark finds them.

| Scene | What it does |
|---|---|
| `zz_gpu_hang` | about 4e9 iterations a pixel in every frame from 23.5 s |
| `zz_gpu_once` | the same for half a second, then healthy again |

`hang.toml` and `once.toml` play each for 25 s, then two library scenes. Copy
the two scene folders beside `01-aurora-gradient.synScene` and
`02-plasma-pulse.synScene` in a scratch library folder and run, in a scratch
`STROBE_DIAG_DIR`:

```bash
strobe --library <scratch> --no-synesthesia --no-resume --playlist tools/gpu-hang/hang.toml --gl native                # output hidden
strobe --library <scratch> --no-synesthesia --no-resume --playlist tools/gpu-hang/hang.toml --gl native --show-output  # shown
```

and both again with `--gl angle-d3d11`, and with `once.toml`. Expect a
`CONTEXT` record with `phase=lost` within seconds of the stall, a rebuild, and
the later cues playing. `STROBE_FAULT=stuck-gpu@N` and `silent-loss@N`
([`DEBUGGING.md`](../../docs/DEBUGGING.md)) drive the same path on any machine
without hanging anything.
