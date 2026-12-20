# Test machines

[↑ Docs index](../README.md)

Strobe is checked on real hardware, and each machine has a page that logs what
was run on it and what it showed. Before claiming something works on a machine,
read its page and [STATUS_AUDIT.md](../STATUS_AUDIT.md).

| Page | Machine | What it covers |
|---|---|---|
| [T480.md](T480.md) | ThinkPad T480, Intel UHD 620 | The old-laptop floor Strobe is built for, and its evidence. |
| [AMD.md](AMD.md) | LIGHTNING, AMD desktop, RX 580 | AMD's OpenGL driver, and the machine most benchmark runs and WSL checks use. |
| [TORNADO.md](TORNADO.md) | TORNADO, the owner's NVIDIA desktop | NVIDIA's GLSL compiler, ANGLE on a discrete card and the top of the load ladder. |
| [MINIPC.md](MINIPC.md) | The venue's AZW SER3 mini-PC, Ryzen 3 3200U, Vega 3 | The projector machine; the target for the 1080p scene budget. |

Measured frame costs by machine are in [BENCHMARKS.md](../BENCHMARKS.md), and
what each machine supports in [COMPATIBILITY.md](../COMPATIBILITY.md).
