# scripts

| Script | What it does |
|---|---|
| `check-linux.sh` | Debian and Ubuntu, WSL2 included: installs the packages, builds the app and the bench, then runs `--diagnose`, the bench headless and on a window, and a control-plus-output screenshot on the default, X11 and Wayland backends, printing PASS, FAIL or SKIP and writing `target/linux-check.txt` (D295). |
| `remote-relay.mjs` | Node 18 or later: serves the working tree's phone page (`controller.html`, read on every request) on `127.0.0.1:8787` and relays its WebSocket to a running Strobe, rewriting only the upgrade's Host and Origin, so a page change can be tried against a live show without rebuilding that Strobe. `node scripts/remote-relay.mjs 192.168.1.20:47812 [--port N] [--lan]` (D764). |
| `fetch-angle.ps1` | Downloads ANGLE (a zip built from Google's source and attached to a release of this repository, hash-checked) and copies `libEGL.dll`, `libGLESv2.dll`, `d3dcompiler_47.dll` and `vulkan-1.dll` beside the built executables in `target\release` and `target\debug`. `-ArchivePath` uses a zip you built yourself. Run it once on Windows before trying `--gl angle` (D972). |
| `build-angle.ps1` | Builds ANGLE from the commit `angle-build.json` pins (depot_tools, gn, ninja; Visual Studio 2022 and the Windows SDK 10.0.26100) and packs the zip `fetch-angle.ps1` reads. `.github/workflows/angle.yml` runs it (D972). |
| `check-angle-pin.sh` | `check-angle-pin.sh PINNED_MILESTONE LATEST [MAX_BEHIND]`: exits 1 when the pinned ANGLE's Chromium milestone is more than six (or `MAX_BEHIND`) behind Chrome's stable; the weekly `native-pin` job runs it with `native-deps.json`'s pin (D973). |
| `ci-changes.sh` | Reads the paths a pull request changed, one a line, and prints which of `ci.yml`'s jobs it needs (`code=`, `site=`, `package=`, `macos=`); the `changes` job runs it (D1148). |
| `release-checksums.sh` | `release-checksums.sh BODY SHA256_FILE... > NEW_BODY`: puts the hashes under the notes' checksums marker, replacing an earlier run's; `release.yml`'s `stage` job runs it (D1148). |
| `ci-rerun.sh` | Runs again the jobs of a CI run that GitHub never gave a runner, when nothing else in it failed; `ci-rerun.yml` runs it. `--decide < jobs.json` only answers (D1162). |
| `install-script-analyzer.ps1` | Installs the pinned PSScriptAnalyzer for Windows PowerShell, checked by hash, trying a failed download five times; CI's Windows job runs it (D541, D1162). |
