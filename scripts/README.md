# scripts

| Script | What it does |
|---|---|
| `check-linux.sh` | Debian and Ubuntu, WSL2 included: installs the packages, builds the app and the bench, then runs `--diagnose`, the bench headless and on a window, and a control-plus-output screenshot on the default, X11 and Wayland backends, printing PASS, FAIL or SKIP and writing `target/linux-check.txt` (D295). |
| `remote-relay.mjs` | Node 18 or later: serves the working tree's phone page (`controller.html`, read on every request) on `127.0.0.1:8787` and relays its WebSocket to a running Strobe, rewriting only the upgrade's Host and Origin, so a page change can be tried against a live show without rebuilding that Strobe. `node scripts/remote-relay.mjs 192.168.1.20:47812 [--port N] [--lan]` (D764). |
| `fetch-angle.ps1` | Downloads ANGLE (from a pinned, hash-checked Electron release) and copies `libEGL.dll`, `libGLESv2.dll` and `d3dcompiler_47.dll` beside the built executables in `target\release` and `target\debug`. Run it once on Windows before trying `--gl angle`. |
| `check-angle-pin.sh` | `check-angle-pin.sh PINNED LATEST [MAX_BEHIND]`: exits 1 when the pinned Electron major is more than three (or `MAX_BEHIND`) majors behind the latest; the weekly `native-pin` job runs it with `native-deps.json`'s pin (D934). |
