# Backlog ledger

[↑ Docs index](../README.md) · [Open work](../IMPLEMENTATION_BACKLOG.md)

Every finished backlog item: find it in the table, follow the link for its full
entry below. Rows and entries are in ID order, not by date, so two branches that
finish different items rarely touch the same line (D1376). Entries keep the words
they were closed with.

**Epic R — Reliability, Windows, release**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [R-02](#r-02-investigate-the-minute-six-performanceresource-step) | Investigate the minute-six performance/resource step |  |  |
| [R-05](#r-05-tagged-release-supply-chain-and-provenance) | Tagged release, supply chain and provenance | 2026-10-14 |  |
| [R-09](#r-09-small-findings-from-the-packaged-run) | Small findings from the packaged run | 2026-12-18 |  |
| [R-10](#r-10-move-off-chrono) | Move off `chrono` | 2026-12-01 | [D566](../decisions/D566.md) |
| [R-11](#r-11-a-scene-that-kills-the-process-or-the-gpu-is-not-reopened) | A scene that kills the process or the GPU is not reopened | 2026-12-18 | [D881](../decisions/D881.md), [D954](../decisions/D954.md) |
| [R-12](#r-12-an-exit-with-no-crash-report-is-told-from-a-clean-one) | An exit with no crash report is told from a clean one | 2026-12-18 | [D898](../decisions/D898.md) |
| [R-14](#r-14---diagnose-sees-native-gl-audio-displays-and-midi-and-survives-a-bad-driver) | `--diagnose` sees native GL, audio, displays and MIDI, and survives a bad driver | 2026-12-19 | [D900](../decisions/D900.md), [D955](../decisions/D955.md) |
| [R-15](#r-15-helper-runs-do-not-rotate-the-shows-logs) | Helper runs do not rotate the show's logs | 2026-12-18 | [D899](../decisions/D899.md) |
| [R-16](#r-16-the-session-log-says-what-the-machine-was-and-when-it-hitched) | The session log says what the machine was and when it hitched | 2026-12-19 | [D956](../decisions/D956.md) |
| [R-17](#r-17-a-support-bundle-and-the-logs-one-click-away) | A support bundle, and the logs one click away | 2026-12-18 | [D900](../decisions/D900.md), [D956](../decisions/D956.md) |
| [R-18](#r-18-an-older-build-keeps-a-newer-settings-files-version) | An older build keeps a newer settings file's version | 2026-12-18 |  |
| [R-19](#r-19-release-hygiene-protected-tags-an-ageing-angle-pin-an-update-notice) | Release hygiene: protected tags, an ageing ANGLE pin, an update notice | 2026-12-20 | [D934](../decisions/D934.md), [D972](../decisions/D972.md), [D973](../decisions/D973.md), [D1001](../decisions/D1001.md) |
| [R-20](#r-20-quitting-mid-show-asks-first) | Quitting mid-show asks first | 2026-12-18 | [D881](../decisions/D881.md) |
| [R-21](#r-21-the-output-is-paced-even-when-the-driver-ignores-vsync) | The output is paced even when the driver ignores vsync | 2026-12-18 | [D881](../decisions/D881.md) |
| [R-24](#r-24-mesas-shader-compiler-overflows-its-stack-on-one-enormous-expression) | Mesa's shader compiler overflows its stack on one enormous expression | 2026-12-22 | [D1215](../decisions/D1215.md) |
| [R-25](#r-25-a-freezes-report-names-the-wrong-scene-when-something-is-being-prepared) | A freeze's report names the wrong scene when something is being prepared | 2026-12-23 | [D1210](../decisions/D1210.md) |

**Epic U — Performer UI and app workflows**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [U-04](#u-04-performance-macro-editor-and-pinning) | Performance Macro editor and pinning | 2026-10-13 | [D713](../decisions/D713.md), [D210](../decisions/D210.md), [D227](../decisions/D227.md), [D228](../decisions/D228.md) |
| [U-06](#u-06-named-layouts-density-favourites-and-scene-thumbnails) | Named layouts, density, favourites and scene thumbnails | 2026-12-17 |  |
| [U-12](#u-12-show-keys-work-after-a-library-search-and-chords-work-while-typing) | Show keys work after a library search, and chords work while typing | 2026-12-18 | [D885](../decisions/D885.md) |
| [U-13](#u-13-the-cue-keys-work-after-a-click-on-a-slider-or-a-card) | The cue keys work after a click on a slider or a card | 2026-12-20 | [D885](../decisions/D885.md), [D971](../decisions/D971.md), [D1090](../decisions/D1090.md), [D1091](../decisions/D1091.md) |
| [U-14](#u-14-blackout-is-unmistakable-in-every-view) | Blackout is unmistakable in every view | 2026-12-18 | [D902](../decisions/D902.md) |
| [U-15](#u-15-hint-text-and-daylights-chips-reach-451) | Hint text and Daylight's chips reach 4.5:1 | 2026-12-18 | [D902](../decisions/D902.md) |
| [U-16](#u-16-a-stray-click-or-a-browser-import-does-not-end-a-running-playlist) | A stray click or a browser import does not end a running playlist | 2026-12-18 | [D881](../decisions/D881.md), [D969](../decisions/D969.md) |
| [U-18](#u-18-a-fade-for-hand-loads-and-for-blackout) | A fade for hand loads and for blackout | 2026-12-18 | [D948](../decisions/D948.md) |
| [U-19](#u-19-learn-from-the-control-itself-visibly-and-no-one-click-mapping-delete) | Learn from the control itself, visibly, and no one-click mapping delete | 2026-12-18 | [D922](../decisions/D922.md), [D928](../decisions/D928.md) |
| [U-20](#u-20-a-safety-net-for-a-look-undo-a-modified-mark-a-backup-on-replace) | A safety net for a look: undo, a modified mark, a backup on Replace | 2026-12-18 | [D931](../decisions/D931.md), [D968](../decisions/D968.md) |
| [U-21](#u-21-a-filter-for-the-controls-view) | A filter for the Controls view | 2026-12-18 | [D923](../decisions/D923.md), [D949](../decisions/D949.md) |
| [U-22](#u-22-next-and-previous-follow-what-the-browser-shows) | Next and Previous follow what the browser shows | 2026-12-18 | [D928](../decisions/D928.md) |
| [U-23](#u-23-cues-from-the-keyboard-and-the-palette-and-the-palettes-missing-targets) | Cues from the keyboard and the palette, and the palette's missing targets | 2026-12-18 | [D925](../decisions/D925.md), [D929](../decisions/D929.md), [D970](../decisions/D970.md) |
| [U-24](#u-24-warnings-stay-until-seen) | Warnings stay until seen | 2026-12-18 | [D881](../decisions/D881.md), [D971](../decisions/D971.md) |
| [U-25](#u-25-an-interface-size-setting) | An interface size setting | 2026-12-18 | [D947](../decisions/D947.md) |
| [U-26](#u-26-the-side-panel-keeps-six-controls-in-view-at-1366x768) | The side panel keeps six controls in view at 1366x768 | 2026-12-18 | [D924](../decisions/D924.md) |
| [U-27](#u-27-settings-rows-speak-one-grammar) | Settings rows speak one grammar | 2026-12-18 | [D902](../decisions/D902.md), [D950](../decisions/D950.md) |
| [U-28](#u-28-empty-states-offer-the-next-step-and-show-no-phantom-scrollbar) | Empty states offer the next step, and show no phantom scrollbar | 2026-12-18 | [D924](../decisions/D924.md) |
| [U-29](#u-29-the-cue-list-and-the-time-readout-can-be-read-from-a-metre-away) | The cue list and the time readout can be read from a metre away | 2026-12-18 | [D926](../decisions/D926.md), [D949](../decisions/D949.md) |
| [U-30](#u-30-the-renderer-line-can-be-read-whole-and-copied) | The renderer line can be read whole and copied | 2026-12-18 | [D947](../decisions/D947.md) |
| [U-31](#u-31-several-scenes-at-once-into-a-playlist-and-fav-slots-that-ask-before-overwriting) | Several scenes at once into a playlist, and fav slots that ask before overwriting | 2026-12-18 | [D927](../decisions/D927.md), [D930](../decisions/D930.md), [D970](../decisions/D970.md) |
| [U-32](#u-32-a-second-live-slot-stage-the-next-look-then-mix-it-in) | A second live slot: stage the next look, then mix it in | 2026-12-19 | [D974](../decisions/D974.md) |
| [U-33](#u-33-the-staged-scene-mixed-in-over-a-running-playlist) | The staged scene mixed in over a running playlist | 2026-12-19 | [D975](../decisions/D975.md), [D977](../decisions/D977.md) |
| [U-34](#u-34-the-staged-scene-has-its-own-controls) | The staged scene has its own controls | 2026-12-19 | [D976](../decisions/D976.md) |

**Epic C — SSF, scripting and shader compatibility**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [C-03](#c-03-synesthesia-corpus-compatibility) | Synesthesia corpus compatibility |  |  |
| [C-04](#c-04-texturefinalpass-validation) | textureFinalPass validation | 2026-10-13 | [D245](../decisions/D245.md) |
| [C-05](#c-05-benchmark-scripting-limitation) | Benchmark scripting limitation | 2026-10-13 | [D239](../decisions/D239.md) |
| [C-06](#c-06-metacontrolpreset-compatibility-matrix) | Meta/control/preset compatibility matrix | 2026-10-13 | [D247](../decisions/D247.md) |
| [C-08](#c-08-the-tilt-shift-blur-as-synesthesias-engine-draws-it) | The tilt-shift blur as Synesthesia's engine draws it | 2026-10-26 | [D494](../decisions/D494.md) |
| [C-09](#c-09-a-scenes-pictures-includes-and-startup-preset-stay-inside-what-the-operator-chose) | A scene's pictures, includes and startup preset stay inside what the operator chose | 2026-12-18 | [D910](../decisions/D910.md) |
| [C-10](#c-10-a-script-slowed-by-the-machine-is-not-switched-off-for-good) | A script slowed by the machine is not switched off for good | 2026-12-18 | [D911](../decisions/D911.md) |
| [C-11](#c-11-preset-files-flushed-before-the-rename-and-no-device-names) | Preset files: flushed before the rename, and no device names | 2026-12-18 | [D912](../decisions/D912.md) |
| [C-12](#c-12-a-control-named-like-a-script-global-does-not-stop-the-script) | A control named like a script global does not stop the script | 2026-12-18 | [D912](../decisions/D912.md) |
| [C-13](#c-13-scenejson-values-of-the-wrong-json-type-do-not-refuse-the-whole-scene) | `scene.json` values of the wrong JSON type do not refuse the whole scene | 2026-12-20 | [D1021](../decisions/D1021.md), [D912](../decisions/D912.md) |
| [C-14](#c-14-seeded-mathrandom-for-the-harnesses) | Seeded `Math.random` for the harnesses | 2026-12-18 | [D912](../decisions/D912.md) |
| [C-15](#c-15-a-library-scan-says-when-it-stopped-early-and-skips-staging-folders) | A library scan says when it stopped early and skips staging folders | 2026-12-18 | [D912](../decisions/D912.md) |
| [C-16](#c-16-a-budget-for-a-scenes-render-targets) | A budget for a scene's render targets | 2026-12-18 | [D908](../decisions/D908.md), [D962](../decisions/D962.md) |
| [C-17](#c-17-a-preset-save-waits-for-the-disk-on-the-frame-thread) | A preset save waits for the disk on the frame thread | 2026-12-22 | [D1213](../decisions/D1213.md) |

**Epic I — Import and auto-controls**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [I-04](#i-04-import-pipeline-reliability) | Import pipeline reliability | 2026-10-13 | [D242](../decisions/D242.md) |
| [I-06](#i-06-shadertoy-inputs-passes-and-the-needs-work-bin) | Shadertoy inputs, passes and the Needs-work bin | 2026-12-19 | [D553](../decisions/D553.md) |
| [I-08](#i-08-a-host-summed-itime-for-shadertoy-imports) | A host-summed `iTime` for Shadertoy imports | 2026-12-02 | [D701](../decisions/D701.md) |
| [I-09](#i-09-the-analysers-real-rate-as-shadertoys-isamplerate) | The analyser's real rate as Shadertoy's `iSampleRate` | 2026-12-04 |  |
| [I-10](#i-10-imported-buffers-the-precision-shadertoy-gives-and-one-target-where-one-is-enough) | Imported buffers: the precision Shadertoy gives, and one target where one is enough | 2026-12-20 | [D935](../decisions/D935.md) |
| [I-11](#i-11-replace-keeps-what-the-user-added-and-never-trades-textures-for-black) | Replace keeps what the user added, and never trades textures for black | 2026-12-18 | [D919](../decisions/D919.md), [D1149](../decisions/D1149.md) |
| [I-12](#i-12-the-converters-name-aliases-end-with-the-pass) | The converter's name aliases end with the pass | 2026-12-18 | [D920](../decisions/D920.md) |
| [I-13](#i-13-import-housekeeping-bad-cache-entries-renamed-shaders-the-clis-default-folder) | Import housekeeping: bad cache entries, renamed shaders, the CLI's default folder | 2026-12-18 | [D921](../decisions/D921.md), [D962](../decisions/D962.md) |
| [I-14](#i-14-imouse-as-shadertoy-gives-it-with-a-control-behind-it) | `iMouse` as Shadertoy gives it, with a control behind it | 2026-12-18 | [D936](../decisions/D936.md) |
| [I-15](#i-15-per-channel-sampler-settings-on-one-buffer) | Per-channel sampler settings on one buffer | 2026-12-18 | [D940](../decisions/D940.md) |
| [I-16](#i-16-strobe-forge-make-retries-a-bill-and-no-overwriting-by-surprise) | `strobe-forge make`: retries, a bill, and no overwriting by surprise | 2026-12-18 | [D937](../decisions/D937.md) |

**Epic P — Playlist, audio timing and show control**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [P-09](#p-09-audio-clocks-that-carry-on-across-a-microphone-drop) | Audio clocks that carry on across a microphone drop | 2026-12-02 | [D701](../decisions/D701.md) |
| [P-10](#p-10-a-cues-30-s-survives-a-playlist-edit-and-a-restart) | A cue's +30 s survives a playlist edit and a restart | 2026-12-18 | [D887](../decisions/D887.md) |
| [P-11](#p-11-next-during-a-crossfade-does-not-pop) | Next during a crossfade does not pop | 2026-12-18 | [D943](../decisions/D943.md) |
| [P-12](#p-12-a-restart-returns-to-the-show-as-it-was-lenient-resume-blackout-and-hold) | A restart returns to the show as it was: lenient resume, blackout and hold | 2026-12-18 | [D889](../decisions/D889.md), [D890](../decisions/D890.md), [D957](../decisions/D957.md) |
| [P-13](#p-13-unsaved-playlist-edits-survive-a-crash-and-save-keeps-the-previous-file) | Unsaved playlist edits survive a crash, and Save keeps the previous file | 2026-12-18 | [D943](../decisions/D943.md), [D1142](../decisions/D1142.md) |
| [P-14](#p-14-previous-and-restart-work-after-the-last-cue) | Previous and Restart work after the last cue | 2026-12-18 | [D888](../decisions/D888.md), [D957](../decisions/D957.md) |
| [P-15](#p-15-a-note-on-a-cue) | A note on a cue | 2026-12-18 | [D958](../decisions/D958.md) |
| [P-16](#p-16-a-feedback-hosts-name-is-looked-up-off-the-ui-thread) | A feedback host's name is looked up off the UI thread | 2026-12-18 | [D915](../decisions/D915.md) |
| [P-17](#p-17-a-controller-that-connects-late-gets-its-lights-and-a-busy-port-is-retried) | A controller that connects late gets its lights, and a busy port is retried | 2026-12-18 | [D913](../decisions/D913.md) |
| [P-18](#p-18-audio-device-changes-levels-within-a-second-no-frozen-frame-more-formats-a-fresh-list) | Audio device changes: levels within a second, no frozen frame, more formats, a fresh list | 2026-12-18 | [D913](../decisions/D913.md), [D960](../decisions/D960.md) |
| [P-19](#p-19-encoders-14-bit-faders-velocity-and-pressure) | Encoders, 14-bit faders, velocity and pressure | 2026-12-18 | [D942](../decisions/D942.md) |
| [P-20](#p-20-tempo-from-midi-clock) | Tempo from MIDI clock | 2026-12-18 | [D915](../decisions/D915.md), [D959](../decisions/D959.md) |
| [P-21](#p-21-moving-two-controls-at-once-does-not-flood-the-log) | Moving two controls at once does not flood the log | 2026-12-18 | [D914](../decisions/D914.md) |
| [P-22](#p-22-choosing-input-channels-and-an-audio-delay) | Choosing input channels, and an audio delay | 2026-12-18 | [D914](../decisions/D914.md), [D960](../decisions/D960.md) |
| [P-23](#p-23-hold_on-and-hold_off) | `hold_on` and `hold_off` | 2026-12-18 | [D941](../decisions/D941.md) |
| [P-28](#p-28-a-play-once-anchored-show-left-running-does-not-start-again-the-next-day) | A play-once anchored show left running does not start again the next day | 2026-12-22 | [D1179](../decisions/D1179.md) |
| [P-30](#p-30-a-cc-39-learned-beside-a-14-bit-cc-7-gives-no-conflict-warning) | A CC 39 learned beside a 14-bit CC 7 gives no conflict warning | 2026-12-22 |  |

**Epic M — Media and transitions**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [M-02](#m-02-media-picker-and-playlist-media) | Media picker and playlist media | 2026-10-13 | [D217](../decisions/D217.md), [D223](../decisions/D223.md) |
| [M-03](#m-03-image-sequence-resource-management) | Image-sequence resource management | 2026-10-11 | [D225](../decisions/D225.md), [D186](../decisions/D186.md) |
| [M-09](#m-09-a-spout-or-ndi-sender-that-failed-comes-back-by-itself) | A Spout or NDI sender that failed comes back by itself | 2026-12-18 | [D891](../decisions/D891.md) |
| [M-10](#m-10-the-pointer-is-hidden-on-the-output) | The pointer is hidden on the output | 2026-12-18 | [D891](../decisions/D891.md) |
| [M-12](#m-12-sharing-keeps-the-machine-awake-and-ndis-rate-matches-what-it-says) | Sharing keeps the machine awake, and NDI's rate matches what it says | 2026-12-18 | [D891](../decisions/D891.md) |
| [M-13](#m-13-a-capped-ndi-sender-shows-a-blackout-two-of-its-own-frames-late) | A capped NDI sender shows a blackout two of its own frames late | 2026-12-22 | [D1180](../decisions/D1180.md) |

**Epic L — LAN remote and PWA**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [L-01](#l-01-finish-the-transport-independent-protocol) | Finish the transport-independent protocol | 2026-10-13 | [D232](../decisions/D232.md), [D236](../decisions/D236.md) |
| [L-06](#l-06-touch-first-controller-ui) | Touch-first controller UI | 2026-12-17 | [D253](../decisions/D253.md) |
| [L-12](#l-12-the-phone-page-never-sends-into-a-dead-link-or-calls-it-sent) | The phone page never sends into a dead link or calls it "Sent" | 2026-12-18 | [D894](../decisions/D894.md) |
| [L-13](#l-13-two-faders-at-once-do-not-disconnect-the-phone) | Two faders at once do not disconnect the phone | 2026-12-18 | [D894](../decisions/D894.md) |
| [L-14](#l-14-one-device-cannot-hold-every-connection-slot) | One device cannot hold every connection slot | 2026-12-18 | [D894](../decisions/D894.md) |
| [L-15](#l-15-token-rotation-tolerates-two-pages-of-one-phone) | Token rotation tolerates two pages of one phone | 2026-12-18 | [D894](../decisions/D894.md) |
| [L-16](#l-16-the-phones-lists-hold-still-and-a-jump-names-the-list-it-was-read-from) | The phone's lists hold still, and a jump names the list it was read from | 2026-12-18 | [D944](../decisions/D944.md), [D946](../decisions/D946.md), [D967](../decisions/D967.md) |
| [L-17](#l-17-a-pairing-request-is-seen-wherever-the-operator-is-looking) | A pairing request is seen wherever the operator is looking | 2026-12-18 | [D944](../decisions/D944.md) |
| [L-18](#l-18-remote-housekeeping-revoke-and-stop-off-the-frame-one-write-per-frame-fair-discovery-timed-taps) | Remote housekeeping: revoke and stop off the frame, one write per frame, fair discovery, timed taps | 2026-12-18 | [D894](../decisions/D894.md), [D965](../decisions/D965.md) |
| [L-21](#l-21-the-controller-bounds-what-a-host-sends-it) | The controller bounds what a host sends it | 2026-12-18 | [D916](../decisions/D916.md) |
| [L-23](#l-23-projector-power-on-waits-out-the-whole-cool-down-on-pjlink-and-on-the-fallback) | Projector power: On waits out the whole cool-down, on PJLink and on the fallback | 2026-12-18 | [D904](../decisions/D904.md) |
| [L-24](#l-24-the-projector-page-a-session-that-cannot-be-cracked-offline-a-throttle-a-safe-audit-log) | The projector page: a session that cannot be cracked offline, a throttle, a safe audit log | 2026-12-18 | [D904](../decisions/D904.md) |
| [L-25](#l-25-the-projector-page-service-does-not-block-or-spawn-powershell-every-30-s) | The projector page service does not block or spawn PowerShell every 30 s | 2026-12-18 | [D904](../decisions/D904.md) |
| [L-26](#l-26-a-paired-phones-socket-aborted-once-in-a-test) | A paired phone's socket aborted once in a test | 2026-12-21 | [D1143](../decisions/D1143.md), [D1159](../decisions/D1159.md) |

**Epic W — The website's shader sandbox**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [W-01](#w-01-sandbox-parity-with-the-app) | Sandbox parity with the app | 2026-12-10 | [D554](../decisions/D554.md), [D840](../decisions/D840.md), [D842](../decisions/D842.md) |
| [W-05](#w-05-a-share-link-is-bounded-like-an-upload) | A share link is bounded like an upload | 2026-12-18 | [D951](../decisions/D951.md) |
| [W-06](#w-06-opening-a-shared-link-does-not-overwrite-the-visitors-own-scene) | Opening a shared link does not overwrite the visitor's own scene | 2026-12-18 | [D951](../decisions/D951.md) |
| [W-07](#w-07-the-sandbox-says-when-the-engine-stopped-and-does-not-loop-on-a-scene-that-kills-the-gpu) | The sandbox says when the engine stopped, and does not loop on a scene that kills the GPU | 2026-12-18 | [D952](../decisions/D952.md) |
| [W-08](#w-08-a-shared-scenes-script-cannot-use-the-network-and-the-site-sends-a-content-policy) | A shared scene's script cannot use the network, and the site sends a content policy | 2026-12-18 | [D952](../decisions/D952.md) |
| [W-09](#w-09-worker-and-audio-loose-ends) | Worker and audio loose ends | 2026-12-18 | [D953](../decisions/D953.md) |
| [W-11](#w-11-one-very-large-message-from-a-shared-scenes-script-is-not-measured-before-it-arrives) | One very large message from a shared scene's script is not measured before it arrives | 2026-12-22 | [D1181](../decisions/D1181.md) |

**Epic G — Graphics backend research**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [G-01](#g-01-machine-readable-shader-compatibility-report) | Machine-readable shader compatibility report | 2026-10-13 | [D195](../decisions/D195.md) |
| [G-02](#g-02-renderer-seam-design) | Renderer seam design | 2026-10-13 | [D255](../decisions/D255.md) |
| [G-03](#g-03-wgpunaga-versus-direct-glsl-to-spir-v-spike) | wgpu/Naga versus direct GLSL-to-SPIR-V spike | 2026-10-13 | [D255](../decisions/D255.md) |
| [G-05](#g-05-angles-vulkan-backend-on-real-gpus) | ANGLE's Vulkan backend on real GPUs | 2026-12-20 | [D485](../decisions/D485.md) |
| [G-06](#g-06-choose-angles-backend-from---gl) | Choose ANGLE's backend from `--gl` | 2026-10-26 | [D485](../decisions/D485.md) |
| [G-09](#g-09-float-targets-are-filtered-only-where-the-driver-can-and-a-missing-float-pass-is-said) | Float targets are filtered only where the driver can, and a missing float pass is said | 2026-12-18 | [D908](../decisions/D908.md) |
| [G-11](#g-11-a-bad-media-frame-is-reported-once) | A bad media frame is reported once | 2026-12-18 | [D907](../decisions/D907.md) |
| [G-12](#g-12-small-per-frame-and-reload-waste-in-the-renderer) | Small per-frame and reload waste in the renderer | 2026-12-19 | [D908](../decisions/D908.md), [D963](../decisions/D963.md) |
| [G-13](#g-13-the-four-heaviest-library-scenes-skip-work-they-throw-away) | The four heaviest library scenes skip work they throw away | 2026-12-19 |  |
| [G-14](#g-14-compiled-programs-are-kept-on-disk-between-runs) | Compiled programs are kept on disk between runs | 2026-12-18 | [D938](../decisions/D938.md) |

**Epic D — Documentation, evidence and maintainability**

| Item | What | Finished | Decisions |
|---|---|---|---|
| [D-03](#d-03-featurecompatibility-matrix) | Feature/compatibility matrix | 2026-10-13 |  |
| [D-04](#d-04-ci-coverage-and-non-flaky-hardware-gates) | CI coverage and non-flaky hardware gates | 2026-10-13 | [D249](../decisions/D249.md) |
| [D-06](#d-06-benchmark-coverage) | Benchmark coverage | 2026-10-26 | [D496](../decisions/D496.md) |
| [D-08](#d-08-the-user-guide-catches-up-with-d878-and-d879) | The user guide catches up with D878 and D879 | 2026-12-18 | [D932](../decisions/D932.md), [D878](../decisions/D878.md), [D879](../decisions/D879.md) |
| [D-09](#d-09-the-register-reads-true-from-its-first-line) | The register reads true from its first line | 2026-12-18 | [D932](../decisions/D932.md), [D872](../decisions/D872.md), [D876](../decisions/D876.md), [D879](../decisions/D879.md) |
| [D-10](#d-10-strobe-remotes-readme-states-its-gaps) | `strobe-remote`'s README states its gaps | 2026-12-18 | [D932](../decisions/D932.md) |
| [D-11](#d-11-a-way-into-the-docs) | A way into the docs | 2026-12-18 | [D932](../decisions/D932.md) |
| [D-12](#d-12-the-websites-in-the-next-release-list-is-not-in-the-release-checklist) | The website's "In the next release" list is not in the release checklist | 2026-12-22 | [D1196](../decisions/D1196.md) |

## Epic R — Reliability, Windows, release

### R-02 Investigate the minute-six performance/resource step
- **Status:** Done, retired (T480 Tasks 20, 34 and 36). Task 17's step was not reproduced in four runs:
  - two 10-minute runs (Task 20);
  - 20 minutes fullscreen plus 20 windowed of a single scene (Task 34);
  - 20 minutes fullscreen on the same transition-demo playlist (Task 36). There, GPU time was 3.21-3.27 ms from minute 2 on (3.22 ms at minutes 5, 6 and 7), private bytes were within 0.4 MB after a 45 MB start-up release, handles held at 417, and there were 0 late frames.

  The before/after values of Task 17 match fullscreen against windowed output exactly, so the output had left fullscreen. The output window now logs resizes, fullscreen state and occlusion, so if it ever happens again the log says which.
- **Work:** repeat the same scene-switching soak with process memory, handle counts, GPU time, scale, scene and backend sampled at a fixed interval; compare a no-switch control run and native versus ANGLE. Identify whether the step is a one-time allocation/cache or a leak/regression.
- **Acceptance:** explain the step with evidence or file a narrowly scoped follow-up bug; no unexplained monotonic growth over the full soak.

### R-05 Tagged release, supply chain and provenance
- **Status:** Done (v0.1.0, 2026-10-14). `v0.1.0` was tagged on the release
  PR's merge commit (`a94ce33`) and published as the latest release by
  `release.yml` (run 38495718734). The workflow had first been run end to end
  on a throwaway public mirror (run 38494313118), whose release and tag were
  then deleted; Q12 is resolved by it. All six assets were downloaded from
  the release page and every `.sha256` verified; `gh attestation verify`
  returned 0 for build provenance and for the SBOM predicate; the zip
  contents, the matching `strobe.pdb` and the 279-component CycloneDX SBOM
  were inspected. The throwaway mirror repo
  `lnorton89/strobe-release-dryrun` could not be deleted from here (the
  token lacks `delete_repo`), and it served the D521 dry run below. Steps
  4-5 of [RELEASE_PLAN.md](../archive/RELEASE_PLAN.md) (the smoke test and
  symbolication from the downloaded archive) ran on the T480 with the
  v0.2.0 archive (Task 50; R-03, R-04). D521 (2026-10-28) gates
  publishing on all of `ci.yml` over the tagged commit, resolves the tag to
  one SHA, serialises runs per tag and refuses to rebuild a published
  release; that path ran end to end on the mirror on 2026-11-04 (v0.2.1, run
  41792295320, D544): the tag resolved to one commit, all of `ci.yml`
  passed on it, and the published archive's provenance names
  `refs/tags/v0.2.1` at the tagged commit. The dry-run release, tag and
  branches were deleted afterwards.
- **Work:** create a real release tag; inspect ZIP contents and layout; verify ANGLE DLL source and license/provenance; include matching PDBs, SBOM, checksums and build attestations; test the published artifact rather than only workflow outputs.
- **Acceptance:** reproducible release checklist completed, archive contents reviewed, checksums verified after download, attestations validate, and the release workflow is proven on an actual tag.

### R-09 Small findings from the packaged run
- **Status:** Done (2026-12-18): the packaged re-run on the T480 passed. A `release-fast` package of master b50a4a8, unzipped outside the checkout, ran two minutes on native GL and on ANGLE-D3D11. Neither log has the resume line out of order, an "Invalid PNG signature" or a refused crash-monitor connect (the connect line names its two tries), nor any WARN or ERROR. EnumWindows reads "Strobe" for the control window on both backends, and a second `--diagnose` kept `diagnose.previous.txt` (hardware/T480.md). Fixed or explained in code on 2026-11-05. Found by T480 Task 50 (2026-10-27; each in hardware/T480.md):
  - the resume message is logged only when the last session's scene was the one to reopen, not after a `--screenshot` or `--scene` chose another (62f7c6b);
  - the thumbnails are JPEGs named `.png`, now decoded by their bytes (D540);
  - the crash monitor's refusals in its first 500 ms are not logged, since the monitor is still starting; the connect line says how many tries it took, and a refusal that lasts past that is logged at once (`strobe_diag::crash`);
  - the title is not a bug: on this PC (LIGHTNING) both backends' control window is titled `Strobe` (EnumWindows, 2026-11-05). .NET's `MainWindowTitle`, which the T480's probe read, can pick winit's untitled "Winit Thread Event Target" window, which Windows reports as visible;
  - `--diagnose` keeps the run before as `diagnose.previous.txt`, one copy only (`a_second_report_keeps_the_first_as_the_previous_one`).

  The original findings:
  - The log says "the last session's scene `<name>` is not in the library" right after it logged loading that same scene, which then plays.
  - Two of Synesthesia's thumbnails fail to decode on every run ("Invalid PNG signature"): `SkaiWalkerOG.synScene\thumb.png` and `audio_indicators.synScene\audio_indicators.png`; each is logged every run.
  - The crash monitor logs a refused connection (os error 10061) and then connects about 31 ms later, every run, so the first line reads like a failure.
  - Under ANGLE the control window's title reads empty where native reads "Strobe".
  - `diagnose.txt` is one fixed path, so a second run overwrites the first.
  **From the xtask review (2026-12-02), all fixed:** `package-check` and `rc` take the scene list, DLL pins and licence files from the zip's own release tag, as the version check already did (D810), a dev package or an untagged candidate of the checkout's own version from the checkout, and any other untagged release is an error; the lint lane fails when `git ls-files` fails; a staging folder, old zip or `rc` output folder that cannot be removed fails the run; and `package-check`, `rc` and the package lane unpack into one unique folder per run, deleted by a drop guard even on error.
- **Work:** fix or explain each: the resume message's order, a bad thumbnail logged once and shown as missing, the monitor's first try retried before it is logged, the title set on both backends, and whether `diagnose.txt` keeps the previous one.
- **Acceptance:** a clean packaged run on the T480 logs none of the first three, and the title reads "Strobe" on both backends (read with EnumWindows or a screenshot, not `MainWindowTitle`).

### R-10 Move off `chrono`
- **Status:** Done (D566, 2026-11-21; the leftover ignore removed 2026-12-01). Both calls go through `jiff`: `strobe_app::localtime::system_offset_seconds` reads `TimeZone::system()`, and `strobe_projector::audit` formats the same `%Y-%m-%dT%H:%M:%S%z` line. `chrono` is gone from the lock file. D568's `deny.toml` ignore, written on a branch that crossed D566, outlived the move and is removed, so `cargo deny check advisories` passes with no `chrono` entry.
- **Work:** none left.
- **Acceptance:** `cargo deny check advisories` passes with no `chrono` entry (done). `localtime`'s tests and the projector's audit tests pass.

### R-11 A scene that kills the process or the GPU is not reopened
- **Status:** Done (#253, #279, D881, D954, 2026-12-18; review 2026-12-18). `launch_scene` reads a run marker (`run-marker.txt`, in `STROBE_DIAG_DIR` or the data folder) naming the scene being loaded, removed at a clean exit: a stale one skips that scene with a notice, and two unclean exits in a row start with no scene. `recovery::Culprits` quarantines a scene after a `Guilty` reset or a second lost context, marks it `Health::Failed` and leaves the output blank with a notice. `prune_crashes` keeps the first crash of the newest crash loop (three or more, each within 30 minutes) beyond the 20 limit, and `STROBE_FAULT=lose-context-guilty@N` fakes a guilty reset. The `crash@120` drill run twice under one `STROBE_DIAG_DIR` on LIGHTNING skipped the crashing scene the second time. No real driver reset has been seen (R-07).
- **Priority and effort:** P1, M.
- **Evidence:** `strobe-app/src/app.rs` reopens `ui_state.last_scene` at launch, and `launch_scene` takes no "the last run died" fact; `show/resume.rs` resumes the same cue. `recover` reloads the playing scene after a context loss whatever `ResetStatus` says (`Guilty` is only logged), and `recovery.rs` gives up after `MAX_REBUILDS = 4` in 60 s, which ends the app. D450's launcher restarts Strobe after a stop. `KEEP_CRASHES` is 20, so a loop prunes the first, causal dump.
- **Work:** none left (the marker naming the cue, so a playlist's death is not blamed on a scene, stays as D881 decided).
- **Acceptance:** a unit test on `launch_scene` (previous run died while playing X gives not-X); a `recovery.rs` policy test (two guilty losses for one scene quarantine it); the `STROBE_FAULT=crash@N` drill run twice under `STROBE_DIAG_DIR` does not reload the crashing scene the second time.

### R-12 An exit with no crash report is told from a clean one
- **Status:** Done (#256, D898, 2026-12-18; review 2026-12-18). The app says hello (session facts and log path) and, at a clean exit, goodbye on the monitor link; a link that closes with neither a goodbye nor a dump leaves `crash-<stamp>-unexplained.txt` with the start-up facts, the log tail and the last `perf:` line. `crash_pipeline.rs` runs real processes on Windows, `crash_demo` has `vanish` and `hang` modes, and an `abort` now leaves a `.txt`.
- **Priority and effort:** P1, M.
- **Evidence:** `strobe-diag/src/crash.rs` treats a monitor disconnect as "normal shutdown or death" and the app sends no goodbye. `abort()`, an allocation failure, End Task and a power cut leave nothing in `crashes/`; the session log just stops.
- **Work:** none left in code. The new `crash_pipeline.rs` tests have run on Windows only.
- **Acceptance:** in `strobe-diag/tests/crash_pipeline.rs`, an app that connects and exits without a goodbye leaves an `unexplained` report and one that says goodbye leaves none; the `crash_demo` example gains an `abort` mode that now yields a `.txt` on Windows.

### R-14 `--diagnose` sees native GL, audio, displays and MIDI, and survives a bad driver
- **Status:** Done (#256, #279, #285, D900, D955, 2026-12-18; T480 2026-12-19; review 2026-12-18): `--diagnose` is saved before the first probe and after each; headless GL, the display list, MIDI ports and the ANGLE window run in child processes (`--diagnose-probe <name>`, hidden) killed at 8 s with a `timed out` row; there are `gl.native`, `display` and `midi.input/output` rows and the audio inputs, and a real run on LIGHTNING takes 2 s. A test ends a hanging child at its deadline and saves the report whole. The Windows package step that twice reported `strobe --diagnose` still running after 60 s was fixed in #285 (a probe's leftover process held the output pipe); master's `windows` job has been green since (run 50579786573, ff24c30e). **T480 (UHD 620, build dbfaa4b1, 2026-12-19):** `--diagnose` names the native desktop GL 3.3 core context on Intel UHD 620, and ANGLE m159-a7c66904 with all four files matching, loaded on D3D11.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-app/src/diagnose.rs` `gl_rows` probes headless EGL only, and its own note says a WGL-only driver is invisible to it; `report()` has no audio, display or MIDI rows though the module docs promise the audio device; `run()` saves once at the end, and `main.rs` runs it before the crash monitor starts, so a hang or crash in a probe leaves no file.
- **Work:** none left.
- **Acceptance:** a unit test on the row builder; a test that a probe child killed at its deadline yields a "timed out" row and the file is still written; on the T480 the report names the native GL 3.3 context.

### R-15 Helper runs do not rotate the show's logs
- **Status:** Done (#256, D899, 2026-12-18; review 2026-12-18). `init_as(Role)`: helper runs (`--screenshot`, `--diagnose`, list flags, the generate worker, `--watch-perf`, `--make-remote-trust`) log to `logs/helper-<role>-*.log` with their own rotation of five, never prune show logs or crash files and start no system probe.
- **Priority and effort:** P2, S.
- **Evidence:** `main.rs` calls `strobe_diag::init()` before the command line is parsed, so each Generate controls worker (`generate.rs` spawns the app's own exe), `--screenshot`, `--diagnose`, `--watch-perf` and the list flags opens a session log, prunes to `KEEP_LOGS = 10`, prunes crash files and starts the PowerShell system probe. Ten helper runs during a show evict the show's own log (D397 counts on ten being enough).
- **Work:** none left.
- **Acceptance:** a `strobe-diag` test that fifteen helper inits leave ten show logs untouched and start no system probe.

### R-16 The session log says what the machine was and when it hitched
- **Status:** Done (#256, #279, D956, 2026-12-18; T480 2026-12-19; review 2026-12-18): a `system:` line when the probe finishes; a rate-limited `hitch:` line; working set, private bytes and handle count on the `perf:` line; a `displays:` line at start and on change (`strobe_diag::displays`) and an `audio:` line naming the capturable devices and the defaults. **T480 logs (build dbfaa4b1, 2026-12-19):** the 22-scene `g08` playlist run (125 s) logged the system line, the GL backend, the displays and the audio devices, with 15 `hitch:` lines (worst 628 ms) all in the first 8 s during the precompile (G-08); the 30-minute soak log `strobe-20261219-231317-7292.log` carries the memory fields on every minute (working set 216 MiB, private 120 MiB flat, handles 682 to 672).
- **Priority and effort:** P2, M (three small parts).
- **Evidence:** `system::info()` reaches only `--diagnose` and crash reports; the session log has the build line alone, never the OS, CPU, RAM, the display list with sizes, rates and scale, or a scale-factor change. The minute `perf:` line (`stats.rs`) has a worst gap and late counts with no time and no cause. Nothing samples process memory or handles, which R-02's work had to do from outside.
- **Work:** none left.
- **Acceptance:** unit tests for the display description and its change detection, the hitch limiter (a burst of 100 gaps gives one line and a count) and the memory sample's formatting; a T480 log showing all three.

### R-17 A support bundle, and the logs one click away
- **Status:** Done (#256, #279, D900, D956, 2026-12-18; review 2026-12-18). `strobe_diag::bundle` (a pure plan and redaction, size caps, a dependency-free stored zip), a Support card in Diagnostics, palette entries Open logs folder, Open crash reports folder and Export support bundle (never with a minidump), and an unclean-start notice that names the newest report file. Limit: a fast restart can start before the crash monitor has renamed its report into place, so the name is best effort. Since (#380, 2026-12-21): on Windows the bundle left out the running session's log as empty, the redaction let through names like `O'Brien` and IPv6 addresses, and a scene with a comma in its name was not skipped after a freeze; all three are fixed with tests. A warning is synced to the disk as it is written and a stderr nobody reads no longer stops the log file (D1171, #404, #410).
- **Priority and effort:** P2, L.
- **Evidence:** `ui/diagnostics.rs` has status cards, the Needs-work list and a console, with no action that opens the logs or crash folder, shows the latest report or exports anything. `docs/DEBUGGING.md` says reports hold the user name in paths and paired phones' LAN addresses.
- **Work:** none left.
- **Acceptance:** unit tests for the redaction (user paths, addresses, `key=`), that no `.dmp` is included unless asked, and that no file passes the size cap.

### R-18 An older build keeps a newer settings file's version
- **Status:** Done (#256, 2026-12-18; review 2026-12-18). A newer settings file keeps its version and a warning says so.
- **Priority and effort:** P3, S.
- **Evidence:** `prefs.rs` `migrate` ends with `self.version = VERSION` whatever the file said; the test that loads `version = 9` checks only that unknown keys survive (D780). After a rollback saves the file, the newer build runs its migrations again over migrated data.
- **Work:** none left.
- **Acceptance:** a `prefs.rs` round trip: version 9 in, version 9 out.

### R-19 Release hygiene: protected tags, an ageing ANGLE pin, an update notice
- **Status:** Done (#270, #283, #284, #309, D934, D972, D973, D1001, 2026-12-18 to 2026-12-20; review 2026-12-18): the `v*` tag ruleset is applied (`gh api repos/lnorton89/strobe/rulesets` lists `release tags`, id 29959192, active, beside `master`); `scripts/check-angle-pin.sh 159 170` exits 1 with the ANGLE-is-behind error and `159 160.0.1` exits 0 (run on LIGHTNING, 2026-12-20); the pin is ANGLE built from Google's source at M159 (#283, #284; `--diagnose` on the T480 names `m159-a7c66904`), compared by Chromium milestone in the weekly job; `strobe --check-for-updates` is the one opt-in update notice (#309, D1001, run live on LIGHTNING).
- **Priority and effort:** P3, S each.
- **Evidence:** the repository has one ruleset, for the default branch; `v*` tags can be moved or deleted, and `release.yml` relies on policy plus its SHA check. `scheduled.yml`'s native-pin job only writes a notice when a newer release of the same Electron major exists, and nothing fires when the pinned major leaves support, though imported shaders go through that ANGLE. No update check or version notice exists, and no decision says why not.
- **Work:** none left.
- **Acceptance:** `gh api repos/<owner>/<repo>/rulesets` lists the tag ruleset; the workflow fails on a fake old pin; the decision exists.

### R-20 Quitting mid-show asks first
- **Status:** Done (#253, D881, 2026-12-18; review 2026-12-18). Close asks once (`ui::guard`) when the output is shown, a playlist runs or anything is unsaved (Ctrl+Q and `--venue` stay immediate); while another Strobe controls this one the title bar has no window buttons and `host::window_commands_allowed` drops viewport commands; Esc in the output does nothing and Shift+Esc or F11 leaves fullscreen. Shell tests and `output_escape_leaves_fullscreen` cover it.
- **Priority and effort:** P1, S.
- **Evidence:** the title bar's close button pushes `Action::Quit` (`ui/chrome.rs`), `app.rs` sets `self.quit` with no check, and `CloseRequested` on the control window exits; nothing looks at a running show, a visible output, `playlist_ui.dirty` or an unsaved Editor document. A desktop controller sees the same drawn button (D870), and D275 accepts that it can quit the host; a controller's Minimise also leaves it on a paused picture with no way back. In the output window Esc leaves fullscreen before command dispatch, so a stray Esc drops the projector to a window.
- **Work:** none left.
- **Acceptance:** tests that `Action::Quit` with a dirty playlist or a running show raises the confirmation, that a remote pass yields no viewport command, and an `output_key` test for Esc.

### R-21 The output is paced even when the driver ignores vsync
- **Status:** Done (#253, D881, 2026-12-18; review 2026-12-18). `pacing::SwapPacer` takes the median of 120 swap intervals; under 0.6 of the display period the shown window is paced like a hidden one, logged once and re-checked each minute. Unit tests cover the 6.9 ms against 16.7 ms decision and the re-check.
- **Priority and effort:** P2, S.
- **Evidence:** `app.rs` sets `vsync = true` whenever `set_swap_interval` returns `Ok`, then re-requests a shown output's redraw every `OUTPUT_PERIOD` (6.9 ms) and relies on the swap to block. A control-panel "vertical sync off", or a compositor that does not block, returns `Ok` and renders at up to 144 fps on a 60 Hz projector: more than twice the GPU work and heat on an old laptop, with zero missed refreshes reported.
- **Work:** none left in code. The acceptance's run with the driver's vsync forced off, whose `perf:` lines show the display's rate, has not been done.
- **Acceptance:** a unit test of the pacing decision with 6.9 ms intervals against a 16.7 ms budget; a run with the driver's vsync forced off whose `perf:` lines show the display's rate.

### R-24 Mesa's shader compiler overflows its stack on one enormous expression
- **Status:** Done (D1215, 2026-12-22). On Linux a statement that chains more than 2,000 operations is a load error naming its file and line. Measured on Mesa 25.0.7 (WSL, 4 GB): a chain of 5,000 compiles in 3 s and 6,000 in 10 s, 8,000 takes all of the machine's memory and is killed, and 40,000 and up overflow the stack; with the build from D1215 a scene of 2,500, 6,000 or 400,000 terms is a load error in under two seconds and the scene library loads; nesting past ten thousand deep is already a compile error ("memory exhausted"). The longest statement in 158 real shaders chains 33. Windows is left alone: its drivers compile four million terms. Tests: `chain::tests`, `load::tests::a_statement_too_long_for_the_compiler_is_refused_by_line_where_it_matters`.
- **Priority and effort:** P3, S.
- **Evidence:** a scene whose `main.glsl` is one expression of 400,000 `+ 1.0` terms ends `strobe-bench` with `fatal runtime error: stack overflow` (exit 134) inside Mesa 25.0.7's GLSL compiler (llvmpipe, WSL Debian), in desktop GLSL and GLSL ES. Strobe's own passes over the same text run on a 2 MiB thread. On the RX 580 desktop (Windows, driver 26.5.2) the same scene compiles in 1.7 s on the native driver and in about 1 s on ANGLE's Direct3D 11, OpenGL and Vulkan backends, and one of 4,000,000 terms compiles in 15 s and 11 s: no crash on the shipping platform.
- **Work:** on Linux, find the number of terms Mesa survives, and refuse a statement past a limit well under it at load, naming the line, with a count that a table of constants does not reach (an initializer list is not nested).
- **Acceptance:** a render test with such a scene gets a load error on Mesa, and the corpus still loads.

### R-25 A freeze's report names the wrong scene when something is being prepared
- **Status:** Done (D1210, #434, 2026-12-23). Of several scenes at a freeze none is skipped and all are named; one alone is skipped, and so is one that was among several at two freezes. Tests in `restart::tests`; driven on the RX 580 and, at 00b8ac95, on the T480. Found by the T480's runs before v0.7.0 (#432, 2026-12-22).
- **Priority and effort:** P3, S.
- **Evidence:** after a freeze with a preview open and a scene being prepared, the report says the prepared scene "is skipped" though it is not, and does not name the previewed one. A freeze while a playlist compiles blames the scene being compiled, with a preview open or not. The live scene comes back and the preview stays closed (D1182).
- **Work:** none left.
- **Acceptance:** `restart::tests` with a preview open and a scene in preparation: the words name both, and "is skipped" is said only of a scene that is.


## Epic U — Performer UI and app workflows

### U-04 Performance Macro editor and pinning
- **Status:** Done (D713). Range (reach) and colour are edited in MAP, and the colour shows on the card. A control is pinned and unpinned from its name in the Inspector (D210). Each macro has a glide (D227) and a key (D228). A macro is reordered by its row's arrows, which the keyboard reaches, or by dragging its row in MAP, and the order is saved. Each row says what the macro reaches in the playing scene and through which name, or which names it tried. Two macros on one control are marked Conflict, with the other's name. A macro whose control is missing is kept, marked Unavailable, and resolves again when a scene that has the control plays. One this build cannot read is kept exactly as written and shown as Broken, and it no longer costs the rest of `show-control.json`. First use on the T480 (2026-12-18): pinning from the Inspector, dragging a row to reorder, and both surviving a restart all worked. But no button on a macro row answered a mouse click (the arrows, the pin, the disclosure): the row's drag area was laid over them after they were, and took their press. Fixed: the drag area stops where the buttons start, held by `a_mouse_click_on_a_macro_rows_buttons_reaches_them_past_the_drag`. Retested on the fix (2026-12-17, [T480.md](../hardware/T480.md#u-06-and-u-09-by-hand-2026-12-17-commit-b50a4a8)): every row button answers the mouse; range, colour, glide and key are edited through the opened row and survive a restart; the keyboard reaches the buttons and Enter on Move later reorders. Delete, the Tab stop beside Move later, now takes two presses (Delete, then Delete for good, or Keep), so a stray Enter cannot lose a macro.
- **Work:** edit range and colour, per-macro shortcut and smoothing, pin/unpin from Controls, reorder macros, inspect target resolution, and retain unavailable/broken/conflict states across launches.
- **Acceptance:** macro configuration survives restart; targets resolve only through documented stable identity rules; no silent fuzzy matches; all states have UI and tests.

### U-06 Named layouts, density, favourites and scene thumbnails
- **Status:** Done, and used on the T480 (2026-12-17, [T480.md](../hardware/T480.md#u-06-and-u-09-by-hand-2026-12-17-commit-b50a4a8)): favourites, layouts, density and a picture from the live frame persist across a restart, and the Library is usable at 1280 px wide. Layouts cannot be renamed, only saved again and deleted. Built: favourites (D211), thumbnails from a scene's own `IMAGE_PATH` (D212), named layouts in Settings and the palette (D215), density, Comfortable or Compact (D220), and a picture for any scene taken from its live frame (D222).
- **Work:** save/rename/delete named pane layouts; density options; scene favourites and tags; generate/cache thumbnails off the frame thread; show loading/failed states and invalidation when a scene changes.
- **Acceptance:** layout and favourites persist; thumbnails never compile/render during paint; cache is bounded; browser remains usable at 1280x720 without horizontal scrolling.

### U-12 Show keys work after a library search, and chords work while typing
- **Status:** Done (#255, D885, 2026-12-18; review 2026-12-18). Enter that loads a scene no longer takes the focus back and the query stays; `commands::dispatch_while_typing` lets chords with the command modifier through a text field except Ctrl+A, C, V, X, Z and Y; blackout has Ctrl+Shift+B (`CommandId::typing_chord`), shown on its row in Settings > Keyboard. Shell tests cover B, Space, the arrows and Ctrl+K after a search, and the chords from inside a text field.
- **Priority and effort:** P1, S.
- **Evidence:** `ui/browser.rs` `search_keys` loads the scene on Enter and then calls `response.request_focus()`, so the search field keeps the keyboard; `commands.rs` `dispatch_with` returns `None` for every command while a text field or a modal has focus, Ctrl chords included. After Ctrl+F, a name and Enter, B types a "b" into the search (and re-filters the library) instead of blacking out, and Space, T, the arrows and Ctrl+K do nothing, with nothing on screen saying why. D134's test stops at the Enter.
- **Work:** none left.
- **Acceptance:** shell tests: focus the search, Enter, press B, expect `SetBlackout(true)`; Ctrl+K opens the palette while the search has focus; the blackout chord fires from inside a text field.

### U-13 The cue keys work after a click on a slider or a card
- **Status:** Done (#255, #280, #295, D885, D971, D1090, D1091, 2026-12-20). A real window on LIGHTNING (Windows 10, RX 580) shows a click on a button, a drag or tap on a value bar and a click on a library card all leave Right, Left and Space with the cue commands, with `keys::surrender_pointer_focus` compiled out as well, so it is a guard and no failure was reproduced; a tap on a bar opens its number entry, which keeps the keys as a text field should. Tab onto a widget keeps the key and the notice appears (picture: `docs/images/key-hint/key-hint.png`); the hint's rules are in D1090: once per focused widget, never while typing or in a modal, gone as soon as the focus is. The Esc it names now only gives the keys back (before, it also closed the view).
- **Priority and effort:** P1, M.
- **Evidence:** `commands.rs` `yields_to_focused_widget` is true for Next, Previous, Hold and Skip section, and `ui/keys.rs` sets `focus.widget` from `egui_wants_keyboard_input()`. D134 recorded this for sliders and the one remedy is that a click on the preview surrenders the focus (`ui/perform.rs`). No test clicks a slider or a card and then presses Right.
- **Work:** none left. The deck fader (the one `egui::Slider`) was staged too: a click on it left Right with the cue commands. One Esc now does one thing, the innermost: out of a number entry, a text field or a select list it no longer also closes the view (D1090). A GL window cannot be captured with `PrintWindow`, so the real-window runs were read from the session log and the window's accessibility tree.
- **Acceptance:** a shell test: click a slider, press Right, expect `NextScene`; the Tab walk tests (`tab_walks_every_view_and_each_stop_is_named_and_ringed`) still pass.

### U-14 Blackout is unmistakable in every view
- **Status:** Done (#261, D902, 2026-12-18; review 2026-12-18). A danger-coloured Blackout chip in the title bar (`ui/chrome.rs` `health()`), and the preview dimmed under its border with an OUTPUT DARK label (`ui/perform.rs`).
- **Priority and effort:** P1, S.
- **Evidence:** with `--blackout` at 1366x768 the only signs are the transport button turning solid red ("BLACKOUT ON", about 130x36 px) and a thin red frame with a small pill on the preview, which still shows the full bright picture; the title bar still reads "Output hidden" and has no blackout chip. From two metres the control window looks live.
- **Work:** none left.
- **Acceptance:** a shell test that with blackout on the title bar paints the chip and the preview is drawn dimmed, at every size `the_layout_holds_at_size_NN` (a test for each size, D1136) covers.

### U-15 Hint text and Daylight's chips reach 4.5:1
- **Status:** Done (#261, D902, 2026-12-18; review 2026-12-18). `text_faint` is derived to read at 4.5:1 on app, panel, raised, hover and selection in every theme, Daylight's accent and warning are darkened so chip text passes, and new theme tests assert both.
- **Priority and effort:** P1, S.
- **Evidence:** `palette.rs` derives `text_faint` as `text_muted` mixed 42% into the panel, and the theme tests check only `text` and `text_muted`. Measured: the status-bar hint 3.65:1, the library card's source tag 3.02:1, the empty macro strip's hint 3.33:1, the command palette's category tags and footer about 1.8:1, and the same status bar on Daylight 2.39:1. On Daylight the "Show output" chip's text is 3.72:1 and the title bar's fps meter nearly vanishes. High contrast passes (4.9 to 5.3:1).
- **Work:** none left.
- **Acceptance:** the theme tests assert `text_faint` and chip text at 4.5:1 or more on each surface in each theme (the loop `every_text_role_reads_on_its_container_in_every_theme` uses).

### U-16 A stray click or a browser import does not end a running playlist
- **Status:** Done (#253, #280, D881, D969, 2026-12-18; review 2026-12-18). A card click, a preview "Load this scene" and a palette load ask once while a show is loaded, with Preview as the cancel button; MIDI, OSC, LAN and cues stay immediate. A setting (`hand_load_asks`) brings back the old hand-load behaviour, and a fav slot of another scene asks. An import that finishes while a show is loaded or a scene is live only adds the scene and posts a notice with Play. Shell tests cover the card click, `import_loads_scene` and the fav slot.
- **Priority and effort:** P1, S.
- **Evidence:** `app.rs` `load_from` calls `unload_show("a scene was loaded by hand")` with no question. One click on a library card (the default main view, D291), a fav slot, a palette "Load", and any single finished import, "Send to Strobe" from a browser tab included (`drain_imports` calls `show_imported`), all go through it. The only sign is a 12-second notice, and getting back means reopening the playlist and its whole precompile.
- **Work:** none left.
- **Acceptance:** shell tests that a card click with a show loaded raises the confirmation and no `Action::Load`; an app test that a listener import with a show loaded leaves `stack.show` and the live session unchanged and the library one longer.

### U-18 A fade for hand loads and for blackout
- **Status:** Done (#275, D948, 2026-12-18; review 2026-12-18). Settings > Output > Changes: Manual change (cut, crossfade, fade through black) and a Blackout fade length (default 0, so nothing changes); `blackout_fade_on` and `blackout_fade_off` commands. A hand load keeps the old scene rendering and mixes it through the compositor; the blackout dims the output window through a second post stage, so the preview is not dimmed. Render tests: `post.rs` `a_mid_fade_frame_lies_between_the_scene_and_black`, `share.rs` for the shared frame, and the compositor tests. A hand load was not driven live in a real window.
- **Priority and effort:** P2, L.
- **Evidence:** `load_from` and `install` cut; blackout is a hard clear after the post stage (D181). `strobe-playlist`'s `TransitionKind` (cut, crossfade, fade through black, shader) and the compositor exist but only the show clock drives them. The only fades by hand are the `master` meta fader and a cue's transition.
- **Work:** none left (a look at a live hand-load fade on a real window is an owner check).
- **Acceptance:** a render test of a mid-transition frame for a hand load (the style of `strobe-gfx/tests/compositor.rs`); a unit test of the blackout ramp and a render test that a mid-fade frame lies between the scene and black.

### U-19 Learn from the control itself, visibly, and no one-click mapping delete
- **Status:** Done (#266, #269, D922, D928, 2026-12-18; review 2026-12-18). "Map to MIDI or OSC" in a control's menu arms learn for that control; a LEARNING chip in the title bar in every view; learn ends after 20 s, on Esc, on a scene change or when MAP is left (`shell::show` runs `map::guard_learn` every frame); a mapping's delete asks twice, as a macro's does.
- **Priority and effort:** P1, M.
- **Evidence:** a control row's menu (`ui/controls.rs` `row_menu`) offers only Reset and Pin as a macro; mapping a slider means the Mappings view, Add, a kind, the control's name, Learn, the knob, and back. An armed Learn shows only inside `ui/map.rs`, never times out, and is not cancelled by leaving the pane, Esc or a scene change, so the next controller touch binds silently, and mappings are not driven meanwhile. A mapping's X (`ui/map.rs`) removes it at once, beside Learn, with its range, curve, invert and takeover; macros got two presses in #236.
- **Work:** none left.
- **Acceptance:** tests that the menu item arms the control's name, that `armed()` is `None` after the pane closes or the time passes, a shell test for the chip, and a delete test in the style of the macro delete tests.

### U-20 A safety net for a look: undo, a modified mark, a backup on Replace
- **Status:** Done (#269, #280, D931, D968, 2026-12-18; review 2026-12-18). A ring of five control states with a Controls row (changed count, Reset all, Randomise all, Undo); Ctrl+Z undoes the controls, a preset or fav recall and, with none left, the scene a hand load replaced; the active preset shows a dot and a Revert button (`ui/side.rs`) while the controls are off its look; Replace keeps the old file as `<name>.json.bak` (`strobe-scene/src/preset.rs`).
- **Priority and effort:** P2, M.
- **Evidence:** a group's Default and Random (`ui/inspector.rs`) change the bank at once from 20 pt buttons with no undo; a preset's Replace overwrites the file with no copy kept; `active_preset` stays set after the controls move, so nothing says "modified"; a fav slot stores the scene and a preset's name, not the tweaks; there is no Reset all or Randomise all in the UI or the palette.
- **Work:** none left.
- **Acceptance:** a session test that Random then Undo restores the bank bit for bit; a preset test that Replace leaves the previous file's contents recoverable.

### U-21 A filter for the Controls view
- **Status:** Done (#266, #275, D923, D949, 2026-12-18; review 2026-12-18). A name filter for scenes with eight or more controls, a Changed toggle in the Controls row, and Ctrl+F focuses the filter from the Controls view.
- **Priority and effort:** P2, M.
- **Evidence:** `ui/inspector.rs`, `ui/controls.rs` and `control_layout.rs` have no search; a scene with forty controls in eight groups is found by scrolling and collapsing.
- **Work:** none left.
- **Acceptance:** a `control_layout` unit test that a query keeps only matching items and their sections; a shell test that Ctrl+F in Controls focuses it.

### U-22 Next and Previous follow what the browser shows
- **Status:** Done (#269, D928, 2026-12-18; review 2026-12-18). Next and Previous follow the browser's order, search and filter when no playlist runs, and the strip says "as listed". The "Step through" choice the Work line imagined was not built: the browser's own view is the choice.
- **Priority and effort:** P3, M.
- **Evidence:** with no playlist, `step_scene` walks `library.entries` in library order whatever the browser's sort, search or favourites-only says (D135); the transport says "NEXT (library order)".
- **Work:** none left.
- **Acceptance:** an app test that with favourites only, Next lands on the next favourite.

### U-23 Cues from the keyboard and the palette, and the palette's missing targets
- **Status:** Done (#267, #269, #280, D925, D929, D970, 2026-12-18; review 2026-12-18). The palette lists Jump to cue N, Recall fav N, Reset and Randomise, Save preset, "Play next" (a clock command: queues a cue without cutting; also on the cue row menu) and the macros (they open MAP on them), and finds scenes by author and tag; Enter on a focused cue row jumps; +30 s is on the transport while a show is loaded; New playlist from favourites or from the search is in the palette.
- **Priority and effort:** P2, M.
- **Evidence:** only a double click on a cue row pushes `JumpToCue` (`ui/playlist.rs`); Enter on a focused row selects. +30 s, Restart and Skip section are buttons on the Playlist pane alone; the transport has Previous, Hold and Next. The palette's `Target` has commands, panes, layouts, scenes and presets, but no cue, fav slot, macro, Reset, Randomise or Save preset (UI_DESIGN section 25 lists them), and matches scenes on the title only while the library search also reads author and tags.
- **Work:** none left.
- **Acceptance:** a Tab walk plus Enter that yields `JumpToCue`; palette rank tests for a cue and a tagged scene.

### U-24 Warnings stay until seen
- **Status:** Done (#253, #280, D881, D971, 2026-12-18; review 2026-12-18). `warnings::Warnings` records every `say` and the context-rebuilt notice, the title bar shows "N warnings" until clicked, and a history of 30 is kept; the playlist's own notices (a resume, a refused resume, a skipped cue, and "Nothing in ... can play") are wired and stay until seen.
- **Priority and effort:** P1, M.
- **Evidence:** `app.rs` keeps one notice for 12 seconds (`NOTICE_SECONDS`) and `say` overwrites it, so "Saved" replaces a warning. In `show/run.rs` a skipped cue only logs, a resumed or refused resume only logs (the show silently starts at cue 1 when the playlist's cue order, scenes or enabled flags changed since the last run), and a playlist whose every scene failed says it "has ended". The per-scene failures do reach the failure store and the library row.
- **Work:** none left.
- **Acceptance:** tests that a failed cue raises an indicator that outlives 12 s and a second notice; `tests/show.rs` cases for the notice after a good and a refused resume and for a playlist with every scene missing.

### U-25 An interface size setting
- **Status:** Done (#275, D947, 2026-12-18; review 2026-12-18). Settings > Appearance "Interface size" (80 to 150%), one setting with egui's Ctrl+= and Ctrl+-, saved; the transport captions come from the theme; the at-any-size shell tests also run at 125% and 150%.
- **Priority and effort:** P2, M.
- **Evidence:** `ui/theme.rs` fixes the text sizes per density, `ui/transport.rs` draws the NOW and NEXT captions at a literal 10 pt, and no setting drives the zoom factor. On a 13-inch laptop in a dark booth the readouts cannot be enlarged.
- **Work:** none left.
- **Acceptance:** the at-any-size shell tests (`the_layout_holds_at_size_NN` (a test for each size, D1136), `the_layout_holds_at_size_NN`) pass at 125% and 150%.

### U-26 The side panel keeps six controls in view at 1366x768
- **Status:** Done (#266, D924, 2026-12-18; review 2026-12-18). A short side panel gives the preview less room and folds the FAV row into Presets; the FAV-in-reach shell test now expects the fold below 1080p.
- **Priority and effort:** P2, M.
- **Evidence:** at 1366x768 with the Library open, the side panel's preview (366x206), transport and FAV row take about 400 px, leaving the Controls tab about 230 px: two rows and a cut third, with a scrollbar. UI_DESIGN says the essentials never scroll.
- **Work:** none left.
- **Acceptance:** a shell test at 1366x768 with the Library open asserting at least six control rows fit the side Controls body.

### U-27 Settings rows speak one grammar
- **Status:** Done (#261, #275, D902, D950, 2026-12-18; review 2026-12-18). Settings > Remote's fields share the 220 px width; settings sliders are value bars; a pill that only repeats On/Off/Shown/Hidden is dropped; Appearance has its own icon; the Reduce motion hint no longer names an environment variable.
- **Priority and effort:** P3, S.
- **Evidence:** Settings > Audio's Reactivity and Audio speed sliders are the library's pill, gap and marker with a small dim value, where the Controls pane uses value bars. Settings > Remote's text fields are three widths (about 200, 200 and 100 px against Output's 220) and the Address placeholder is cut off. On Remote, Projectors, Mappings and Output a status pill with an info icon repeats what the switch beside it already says. Appearance uses the Presets tab's star icon, and its Reduce motion hint names an environment variable.
- **Work:** none left.
- **Acceptance:** the layout test that a field's right edge equals a dropdown's, extended to Remote; a shell test that a plain on/off row paints no pill; a painted-pixel test that a settings slider's fill reaches its marker.

### U-28 Empty states offer the next step, and show no phantom scrollbar
- **Status:** Done (#266, D924, 2026-12-18; review 2026-12-18). An Open library button on the empty Controls page, and the no-controls block no longer pushes the output controls under a blank viewport.
- **Priority and effort:** P3, S.
- **Evidence:** with no scene, the Controls page is an 840x560 card holding one 12 px sentence and no button, and the same "No scene playing" appears in four places. With a scene that has no controls, the pane shows a scrollbar thumb over the top 45% of its track beside empty content (`ui/inspector.rs`'s empty state).
- **Work:** none left.
- **Acceptance:** shell tests that the empty Controls page paints a button whose click opens the Library, and that a scene without controls gives content no taller than its viewport.

### U-29 The cue list and the time readout can be read from a metre away
- **Status:** Done (#267, #275, D926, D949, 2026-12-18; review 2026-12-18). A caption (SCENE TIME, REMAINING, ELAPSED, STARTS IN) over the transport time; cue rows are two lines with 12 pt meta and right-aligned length and clock columns; a NEXT chip on the library card the transport's NEXT slot names.
- **Priority and effort:** P3, M.
- **Evidence:** a cue row is one line of about 11 px text with three time formats and no headers ("at 9:38 · 1:30 · fade-through-black 0:02 · Afternoon · 09:09:37"), the same size at 1920x1080; the list scrolls to NOW so the first cues sit above the fold behind "Disabled cues". The transport's time has no caption and its sign switches meaning (`-` remaining, `+` elapsed). A library card is marked PLAYING, but the card the NEXT slot names is not marked.
- **Work:** none left.
- **Acceptance:** shell tests that cue meta text is at least 12 pt at 1920x1080, a unit test of the caption per cue kind, and a card painting test for NEXT.

### U-30 The renderer line can be read whole and copied
- **Status:** Done (#275, D947, 2026-12-18; review 2026-12-18). Diagnostics' fact rows wrap instead of cutting the renderer string, and "Copy system info" in Support copies it.
- **Priority and effort:** P3, S.
- **Evidence:** Diagnostics' Backend row is cut at the card's edge at 1366x768 and in Compact, losing the driver version a bug report needs.
- **Work:** none left.
- **Acceptance:** a test that the full renderer string is reachable from the row and that Copy puts it on the clipboard.

### U-31 Several scenes at once into a playlist, and fav slots that ask before overwriting
- **Status:** Done (#267, #269, #280, D927, D930, D970, 2026-12-18; review 2026-12-18). A filled fav slot asks (a second press of the same slot stores) before Store replaces it, and the Stored notice has Undo; Ctrl/Shift multi-select in the browser with "Add N scenes to playlist" and "New playlist from these"; New playlist from the favourites or from the search.
- **Priority and effort:** P3, M.
- **Evidence:** `ui/browser.rs` holds one `selected` scene and a drag carries one; Generate's pool is typed text. A click on an empty fav slot stores at once, and "Store the playing scene here" overwrites a filled slot with no question (`ui/presets.rs`).
- **Work:** none left.
- **Acceptance:** shell tests that a multi-select plus Add yields N insert edits, and that overwriting a filled slot needs a second press.

### U-32 A second live slot: stage the next look, then mix it in
- **Status:** Done (D974, #282, #298, 2026-12-18 to 2026-12-19; a feature). A scene staged in the preview shows as a STAGED strip under Perform's live picture, with a LIVE-to-STAGED fader that mixes it into the output through the compositor, Take (over the manual change length, installing the already-compiled session), Eject, the commands `stage_next`, `take_staged` and `eject_staged`, and the fader as a MIDI-learnable mapping target and the OSC address `/strobe/deck/mix`. Staging never unloads a playlist; U-33 and U-34 (#298) are built. Acceptance: the compositor mix at 0.5 and the staged-over-a-playing-show tests ran in CI's Linux lane (master is green) and locally on #298; the deck's cost is measured: RX 580 1080p `09` over `05` +0.75 ms native and +1.32 ms ANGLE (#298), T480 720p mix 0.5 `09`+`05` 18.59 to 21.07 ms native (+2.48) and 18.74 to 21.81 ANGLE (+3.07, p95 26.2), the cheap pair `02`+`03` +0.82 and +0.87 (T480, 141c8812; BENCHMARKS.md). The deck costs about the staged scene's own frame plus the mix. Not measured: an HD 4000 (no such machine here), and not an acceptance point. Since: a staged scene is given the operator's media as it is staged (D1157, #396; checked with `--preview`, `--stage-mix` and `--screenshot` on the RX 580 desktop, no automated test of the staging), an edit no longer drops it from the output (D1141, #389), and its strip is drawn under every view (D1153, #395).
- **Priority and effort:** P3, L.
- **Evidence:** the only way to try a scene on the output is to take it live; the browser's preview is a small separate player that cannot be tweaked or sent. The compositor already mixes two scenes during a playlist transition.
- **Work:** none left; U-33 and U-34 are Done.
- **Acceptance:** a compositor render test with a staged session at fader 0.5; an app test that staging does not unload the show.

### U-33 The staged scene mixed in over a running playlist
- **Status:** Done (#298, D975, D977, 2026-12-19): a second compositor target, built when a scene is staged over a show so the first fader move compiles nothing and kept shrunk at 0, mixes whatever the output shows (the show's scene or its mid-transition mix) with the staged scene; Take holds the staged scene over the show, which stays loaded, on its cue and running, and Eject or the fader returns to it. Tests: the mix over a mid-transition show, hold at 1 with the show still ready, engaging the deck compiles nothing (render and show tests; CI's Linux lane is green on master).
- **Priority and effort:** P3, M.
- **Evidence:** the fader is off while a playlist is loaded, because the live picture is then the show's, mid-transition at times, and the compositor is the show's. Take over a playlist is a hand load that stops it (D150).
- **Work:** a second compositor target for the deck's mix, fed by whatever the output shows (the show's frame or its own mix), so the fader works over a running show and Take hands the output to the staged scene without ending the playlist, or pauses it by choice.
- **Acceptance:** a render test of the mix over a show mid-transition; an app test that the playlist is still loaded and on its cue after a Take, if that is the chosen rule.

### U-34 The staged scene has its own controls
- **Status:** Done (#298, D976, 2026-12-19): a Controls toggle on the deck strip points the Controls pane at the staged session's bank; mappings, macros, meta controls, pins, learn, reload and generate stay on the live scene, and Take installs the same session, so values set while staged persist. Tests: a shell test that the staged pane writes its own bank, and an app test that a staged value is kept after Take. The toggle itself was checked by tests only (no CLI to flip it for a screenshot).
- **Priority and effort:** P3, M.
- **Evidence:** the Controls view, the macros and the mappings act on the live session only, so a staged scene cannot be tweaked before it is taken; it plays with its defaults.
- **Work:** a way to point the controls pane at the staged session (a toggle on the strip), with mappings and macros staying on the live scene until it is taken.
- **Acceptance:** a shell test that the pane shows the staged scene's controls and writes to its bank, and an app test that a value set on the staged scene is still set after Take.


## Epic C — SSF, scripting and shader compatibility

### C-03 Synesthesia corpus compatibility
- **Status:** Done (TORNADO T22, T24): COMPATIBILITY.md section 3 lists all 65 owner scenes with their native and ANGLE status, failure category and the constructs each uses.
  - 63 of 65 in both dialects.
  - The two failures are source bugs in the scenes themselves.
  - Of the rest, 3 are driver differences from undefined behaviour, 1 needs a user image, 1 names a picture that is missing locally, and none is a Strobe gap.
  - Int-to-float (23 scenes) and non-macro `#if` (2) pass on ANGLE since D199.
- **Work:** rerun the 65 owner-supplied scenes after D193/D194; resolve or document remaining failures for user-media scenes, implicit int-to-float, and non-macro #if on ANGLE; distinguish source incompatibility from unavailable local assets.
- **Acceptance:** publish a matrix with native/ANGLE status and failure category for every scene; no compatibility claim based only on a small synthetic corpus.

### C-04 textureFinalPass validation
- **Status:** Done. `strobe-bench --readback` (D245) runs the latency, cost, busy-GPU, resize and lost-context checks on any context, the window one included. It passes on llvmpipe in both dialects and on the T480's window context on both backends (Task 33):
  - native and ANGLE both have exactly 2 frames of latency, and cost +0.24 and +0.23 ms a frame;
  - with the GPU busy, ANGLE's data averages 2.3 frames old and `render()` takes 8.4 ms, which is queueing, still with no stall.
- **Work:** run latency, resize, context-loss and busy-GPU tests using window-owned contexts on T480 native and ANGLE; compare GPU cost and freshness.
- **Acceptance:** latency remains bounded and asynchronous; no synchronous GPU stall; documented behaviour across context loss and resize.

### C-05 Benchmark scripting limitation
- **Status:** Done (decided, D239): the bench stays script-free, and `results.md` now says so above the table and marks each scene with a `script.js` (`*`), so its numbers cannot be read as script-complete. Script cost is measured by the corpus harness, which runs scripts with a fixed `dt` and synthetic audio and reports `frame_ms`.
- **Work:** keep benchmark reports explicit that scripts are not executed; decide whether script-aware benchmarking is needed and, if so, define deterministic script time/audio inputs before implementation.
- **Acceptance:** output cannot be mistaken for script-complete performance results; any future script mode has reproducibility tests.

### C-06 Meta/control/preset compatibility matrix
- **Status:** Done (D247): COMPATIBILITY.md's "Synesthesia's preset, meta and control behaviours" classifies 16 documented behaviours with a test each. Built for it: default and random on a control, a group or a bank, over OSC and as a mapping target. Left as Unsupported, with reasons: lock, bank undo, the `/preset` suffix, `/presets/new`, and recalling one part of a preset.
- **Work:** verify presets and meta controls across scene changes, reset, script writes, audio gains, fav slots and playlist cue changes; clarify whether scene/meta/media channels are independently recallable and persistent.
- **Acceptance:** each documented Synesthesia behaviour is classified supported, intentionally degraded or unsupported with a fixture.

### C-08 The tilt-shift blur as Synesthesia's engine draws it
- **Status:** Done (D494). `_hBlurTiltShift` / `_vBlurTiltShift` follow the engine: `1 + 20 * blurAmt` taps each side, two output pixels apart (the vertical form's step measured in `RENDERSIZE.x`, as the engine does), coordinates mirrored, weights `exp(-d^2 / e)` with `e = 40 * taps * (0.01 + |uv.y - blurLoc|)^2.3`. The taps stop at 101 each side for GLSL ES's constant loop bounds, the engine's count at the default `blurAmt` 5. `render.rs` `the_tilt_shift_blur_is_the_engines` checks the engine's formula at a pixel in both dialects (Mesa, WSL2 on TORNADO).
- **Acceptance:** met: a fixture's pixel equals the engine's formula in both dialects; the cap is documented in `ssf.glsl` and the crate README.

### C-09 A scene's pictures, includes and startup preset stay inside what the operator chose
- **Status:** Done (#259, D910, 2026-12-18; review 2026-12-18). `IMAGES` paths must be folder-relative; `#include` refuses rooted names and anything resolving outside the scene or search folders (symlinks and `..` followed), with a 1 MiB cap; a startup preset's media applies at load only when folder-relative.
- **Priority and effort:** P1, S.
- **Evidence:** `strobe-scene/src/scene.rs` `image_def` stores an `IMAGES` path unchecked, where pass sources and `MEDIA` go through `is_folder_relative`; `strobe-gfx/src/player.rs` then joins it to the scene's folder, and a join with an absolute or UNC path replaces the base. `include.rs` `resolve` joins any quoted name the same way. A downloaded scene can make a load read any local file or touch an SMB path, which on Windows can send the user's credentials hash to another host. A scene folder's own `presets/default.json` can name `camera:`, a live source or a UNC path as its media, and `startup_media` applies it at load with no question (D223 stores a chosen path as chosen, which is right for the operator's own choice).
- **Work:** none left.
- **Acceptance:** `SceneDef::parse` tests that `../x.png`, a drive path and a UNC path are refused; `include.rs` tests (its scratch-folder helper) that an absolute include and an escaping `..` are left unexpanded while lygia's own `../` still works; a session test that a non-library scene's startup preset with `camera:` does not reach `startup_media`.

### C-10 A script slowed by the machine is not switched off for good
- **Status:** Done (#259, D911, 2026-12-18; review 2026-12-18). Over-budget frames are told from throws; three in a row pause the script (2 s, then 10 s) and retry; the banners get a Restart script button. A thrown error still disables (D911).
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-script/src/host.rs` counts a wall-clock budget interrupt (4 ms) like a thrown error; three in a row (`MAX_CONSECUTIVE_FAULTS`) set `disabled` for the life of the scene. The Inspector's banner says "Reload the scene to run it again" and passes a no-op action, though `Session::restart_script` exists. A power-saving state, a window drag or a virus scan on an old laptop can cost three slow frames.
- **Work:** none left in code. The 4 ms budget measured against real scripts on the T480 has not been done.
- **Acceptance:** a `conformance.rs` test that three over-budget frames then a quiet one leave the script running, or bring it back after the back-off; a shell test that the banner's button restarts it. Measure the 4 ms budget against real scripts on the T480.

### C-11 Preset files: flushed before the rename, and no device names
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). Preset writes are synced before the rename, device names are refused and stale `.tmp` files are cleared.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-scene/src/preset.rs` `save` and `rename` write a temporary file and rename it with no `sync_all`, where the Editor's and the settings' writers sync first; a power cut seconds after a save can leave a short file over the old preset. `valid_name` accepts `CON`, `NUL`, `COM1` and the like, which Windows treats as devices even with an extension (`strobe-shadertoy`'s `names.rs` already guards them).
- **Work:** none left.
- **Acceptance:** `preset.rs` tests that no `.tmp` is left after a save and a rename, and that `CON`, `nul.x`, `COM3` and `LPT9` are refused.

### C-12 A control named like a script global does not stop the script
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). A control named like an API, builtin or script function is not written as a global, with one warning.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-script/src/host.rs` `Globals::write` sets every scalar control as a global each frame, and `names.rs` `is_reserved` does not hold the script API's names. A slider called `update` replaces the script's `function update` with a number; `run` finds no function and the script stops with no fault. `print`, `inputs` and `uniforms` break in their own ways.
- **Work:** none left.
- **Acceptance:** a `conformance.rs` test that a slider named `update` beside `function update(){ setUniform('u', 1) }` still publishes `u` and warns once.

### C-13 `scene.json` values of the wrong JSON type do not refuse the whole scene
- **Status:** Done (#321, D1021, 2026-12-20): the Synesthesia probe ran on the T480 (S15) and `scene.json` now reads the wrong-typed values 1.25.4 accepts, one warning each. Before that (#259, D912, 2026-12-18): errors named the control and the key; no lenient readers were added. **2026-12-19, LIGHTNING:** Synesthesia 1.25.4's 89 installed `scene.json` files use no wrong-type control values (DEFAULT/MIN/MAX numbers or number lists, LABELS strings, pass flags booleans), so no real scene needs leniency, and its scene parser is JavaScript (duktape), so what it accepts cannot be read from files. 
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-scene/src/json.rs` types `DEFAULT`, `MIN`, `MAX` as numbers or number lists, `LABELS` as strings and pass flags as booleans, so `"DEFAULT": true`, `"LABELS": [1, 2, 4]`, `"MIN": "0"` or `"FLOAT": 1` fail the scene with serde's untagged-enum message. Elsewhere the loader is lenient (D196, D412, D704, D721).
- **Work:** none left.
- **Acceptance:** the probe's result recorded in OPEN_QUESTIONS; `json.rs` tests that the accepted forms load with a warning and that `"DEFAULT": "x"` still fails, naming its control.

### C-14 Seeded `Math.random` for the harnesses
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). A seeded `Math.random` and a `TIME`-derived `Date.now` for `--screenshot` or `STROBE_DETERMINISTIC`.
- **Priority and effort:** P3, S.
- **Evidence:** `Budget::seed` seeds only `randomizeControl` and `randomizeGroup`; the QuickJS context's own `Math.random` and `Date.now` are untouched, so a scene that randomises in its own script gives different frames on each corpus, forge or screenshot run (the library's script scene avoids `Math.random` for this reason).
- **Work:** none left.
- **Acceptance:** a `conformance.rs` test that two hosts with one seed give the same stream and another seed a different one.

### C-15 A library scan says when it stopped early and skips staging folders
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). Dot-prefixed folders are skipped in the scans and a truncation is reported for scene folders.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-scene/src/load.rs` `walk` returns at 20,000 entries and `scan_deep` reports nothing, so a scene folder pointed at a big tree lists part of it with no reason given. `scan` and `walk` accept dot-prefixed folders, so an import's `.name.importing`, `.name.replaced` (kept when its delete fails, D600) and a copy's `.copying` list as duplicate scenes; only `watch.rs` skips them.
- **Work:** none left.
- **Acceptance:** `load.rs` tests that a tree over the limit reports truncation and that a `.x.replaced` folder holding `main.glsl` is not listed.

### C-16 A budget for a scene's render targets
- **Status:** Done (#262, #276, D908, D962, 2026-12-18; review 2026-12-18). Load refuses more than 64 passes, or over 1 GiB of fixed-size pass targets at their worst storage format, naming the pass; `restart` and `reallocate` free the old targets before allocating and rebuild the old size if the new one fails. The render test `restarting_frees_the_old_targets_and_keeps_none_of_them` skips on Windows and ran in CI's Linux lane. Since (D1158, #397): a pass larger than the render size counts against the same 1 GiB as the fixed-size ones, and when they do not fit, what each asks beyond the render size is shrunk by the same share, with one log line. A test says nothing in the 29 shipped scenes changes at 640x360, 1080p or 4K.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-gfx/src/player.rs` `pass_size` and `check_absolute_sizes` clamp each side to the texture limit and nothing sums the bytes or counts the passes; two 16384-square float double-buffered passes, or hundreds of passes (a program each), are accepted and fail late in the driver, or page a 2 GB laptop. `resize` and `restart` allocate the new targets while the old are alive, by design ("on failure the player is unchanged"), so a 4K float feedback scene peaks at twice its size on each adaptive step.
- **Work:** none left.
- **Acceptance:** a render test in the style of `a_literal_pass_larger_than_the_texture_limit_is_a_load_error_naming_it` for two huge float passes and for 100 passes.

### C-17 A preset save waits for the disk on the frame thread
- **Status:** Done (D1213, 2026-12-22). A save, delete or rename changes the session's memory at once and hands the file work to one writer thread, in order; folder reads of presets and the quit wait for it; a failure comes back on the next frame and is reported. Not timed on a spinning disk: the frame no longer waits for any disk. Tests: `worker::tests`, `preset_writer::tests`.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-scene/src/preset.rs` `save` copies the old file to `.bak`, writes a `.tmp`, `sync_all`s it and renames it (D912, D968), and `strobe-app/src/app.rs` `save_preset` calls it from the frame loop. On the RX 580 desktop's NVMe SSD 200 such saves took 2.7 ms each at the median and 4.1 ms at worst (0.5 ms without the sync): a sixth to a quarter of a 60 Hz frame. A spinning disk, where a sync is a seek or more, was not measured.
- **Work:** time it on a laptop with a spinning disk. If a save is over a frame there, hand the write to a writer thread as `prefs` does for settings, and report a failure from it.
- **Acceptance:** a preset saved mid-show on that laptop shows no frame over the display's interval in `perf:`.


## Epic I — Import and auto-controls

### I-04 Import pipeline reliability
- **Status:** Done (audited, D242; every acceptance point is covered by the tests below). Already covered, with tests:
  - imports run one at a time on a bounded queue, and a full queue refuses;
  - a re-import asks Replace or Cancel, and the listener answers 409;
  - a failed import loads nothing;
  - the listener token and the REST key print as `***`, and the key is redacted from every URL and error;
  - downloads land under a temporary name and are renamed into place, and HTML, empty and oversized bodies are refused;
  - one failed texture reads black without failing the import, and an unreachable host stops the rest.

  Decided not to build: cache eviction, since the cache only ever holds Shadertoy's finite texture set, and cancelling a running job, since each one is bounded by its timeouts.
- **Work:** verify texture cache eviction and corrupt downloads, duplicate imports, missing assets, cancellation, concurrent import attempts, listener token handling, and import destination collisions.
- **Acceptance:** import errors do not replace the currently playing scene unless explicitly confirmed; credentials are not logged; repeated imports have deterministic replace/cancel behaviour.

### I-06 Shadertoy inputs, passes and the Needs-work bin
- **Status:** Done (D553, #297): on llvmpipe in both dialects, on the T480's Intel GPU, native and ANGLE-D3D11 (2026-12-18, hardware/T480.md), and on LIGHTNING's RX 580, native and ANGLE-D3D11 (2026-12-19, `docs/hardware/AMD.md`): the six labelled faces read upright and unmirrored with +Y overhead, the walls in GL's cube order, nothing black, and the keyboard fixture warned and drew all keys up. Every acceptance point is met (fixtures in both dialects, refusals name the pass and channel, no jump on a resize at Speed 2). A `cubemap` input is a scene `CUBEMAPS` entry behind `iChannelN`: its six faces are named as Shadertoy names them (the input's picture, then `_1` to `_5` before the extension), fetched, cached and pending like textures, uploaded +X, -X, +Y, -Y, +Z, -Z as decoded, and a sampler's `vflip` turns each face over and swaps +Y and -Y as Shadertoy's renderer does (the new `CUBEMAPS` `VFLIP`, done on the CPU); a cube with a face missing reads a black cube. Orientation was read from Shadertoy's own `effect.js` and `piLibs.js` (vendored copies on GitHub; the site itself answers 403) and checked by a render test against GL's cube-face rule. A `keyboard` input reads Shadertoy's 256x3 layout with every key up, and warns: Strobe gives a scene no key feed, by decision (the control window's keys are the operator's commands; interaction is controls, mapped over OSC and MIDI). Still refused, with reasons in D553: `cubemap` passes (and an input reading Cube A), `volume` inputs, `sound` passes (by design). `video` and `webcam` read black with a warning; `srgb` textures are not decoded (Q16). Since D495 `iTime` runs on through a resize at any Speed (`st_clock` is `KEEP_ON_RESIZE`; a new `st_frame` pass restarts `iFrame` with the wiped buffers). **The Needs-work bin is closed** (D553): a shader that cannot convert is refused before anything is written and says why (I-04), and one that converts but does not compile is already in the library's Needs work filter and the Diagnostics pane's Needs work card (D136, D483).
- **Work:** cube map inputs (the renderer has cube maps, D185); a keyboard texture; decide whether a Needs-work bin earns its place next to the Diagnostics pane's Needs work card (D483), or close it.
- **Acceptance:** each supported input has an original fixture rendering in both dialects (met: `cube_map.json` and `keyboard.json` beside the nine, D553); each refused one fails with Strobe's message naming it (met: `unsupported_things_are_errors_that_name_the_pass_and_channel`); a resize at Speed 2 shows no jump (met, D495).

### I-08 A host-summed `iTime` for Shadertoy imports
- **Status:** Done (2026-12-02), decided by the owner (D701, R28). The app sums an import's clock in f64 (`strobe_shadertoy::convert::ImportClock`, with `clock_rate`) and passes it as `strobe_ImportClock`; an import converted since reads it for `iTime`, and falls back to its clock pass where no host sets it (the bench, the browser). `the_host_import_clock_keeps_a_slow_speed_hours_in` checks four hours then st_speed 0.02, 0.05, 0.5 and 0.1. Existing imports keep their baked clock until re-imported.
- **Work:** sum the import clock (`TIME`, `st_speed`, `st_audio_time`) in `f64` on the host and pass it as a uniform the converter's `iTime` reads, in place of the `f32` clock pass (D393); new imports use it, existing ones keep their baked clock until re-imported.
- **Acceptance:** a test reads `iTime` four hours in at `st_speed` 0.02, 0.05 and 0.5, and after 4 h at `st_speed` 3 then 0.1, and finds each advancing at its set rate within a frame's step; a default import's frames are unchanged.

### I-09 The analyser's real rate as Shadertoy's `iSampleRate`
- **Status:** Done (2026-12-04). `AudioFrame::sample_rate` carries the analyser's rate, 0 on the synthetic track. The player uploads it as the built-in `strobe_SampleRate` (`ScenePlayer::set_sample_rate`). The converter's `iSampleRate` reads that uniform, or 44100 when it is 0, as Shadertoy's player gives without an AudioContext. A pass that reads `iSampleRate` in a `const` declaration, directly or through its own `#define`s, keeps the 44100 literal, because a uniform is not a constant expression there (macro following added 2026-12-10).
- **Work:** none left. Imports converted before this keep their literal until re-imported.
- **Acceptance:** met. `render.rs` `i_sample_rate_is_the_analysers_rate_and_44100_without_one` reads 48000 from the host and 44100 without one, in both dialects. `convert.rs` `i_sample_rate_reads_the_hosts_rate_except_in_a_const` checks the const case. The converter goldens are unchanged, since no fixture reads it.

### I-10 Imported buffers: the precision Shadertoy gives, and one target where one is enough
- **Status:** Done (#273, D935, 2026-12-18; the T480 cost recorded 2026-12-20, sha 4e5a745d): a buffer that a pass at or before it reads (itself included) gets `DOUBLE_BUFFER` and `FULL_PRECISION`, every other buffer neither; a "Half-float buffers" switch in the import pane (`[import] half_precision`, `strobe-import --half-precision`). On LIGHTNING's GPU a buffer adding 1/4096 a frame shows 156/255 as imported and 64/255 with the switch on; the goldens moved.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-shadertoy/src/convert/scene_json.rs` writes buffer passes with no `FULL_PRECISION` (only the clock and frame passes have it) and the app builds players with the default `FloatPrecision::Half`, so an imported buffer is RGBA16F where Shadertoy's is RGBA32F; `tests/render.rs` forces full precision, so the tests do not run the app's path. Accumulators such as `mix(prev, c, 1.0/float(iFrame+1))` stop moving near frame 2048, and counters kept in a channel lose integers above 2048. The same file sets `DOUBLE_BUFFER` on every buffer, though the player doubles a self-reading pass by itself (D203); a buffer only later passes read pays for two targets.
- **Work:** none left. **T480 (UHD 620, native), 2026-12-20:** imported fixtures, default against `--half-precision`, `strobe-bench --context window --gl native --frames 600 --warmup 120`, 4 alternating runs an arm on mains, median frame mean with glFinish: `buffer_feedback` 1.59 vs 1.20 ms at 720p (+0.39, +33%) and 2.82 vs 2.05 at 1080p (+0.77, +37%); `chain_four_buffers` 2.91 vs 2.26 (+0.65, +29%) and 5.52 vs 4.50 (+1.02, +23%). Each scene has one fed-back buffer, so about 0.4 to 1.0 ms a buffer. Flags match D935. Memory is calculated, not measured: 1080p feedback 63.3 against 31.6 MiB, chain 110.7 against 79.1.
- **Acceptance:** a render test with the app's default options: a buffer adding 1/4096 a frame still advances after 5000 frames; the goldens show `FULL_PRECISION` and `DOUBLE_BUFFER` only on feedback buffers and the four-buffer chain test's pixels are unchanged; the cost on the T480 recorded.

### I-11 Replace keeps what the user added, and never trades textures for black
- **Status:** Done (#264, D919, 2026-12-18; review 2026-12-18). A Replace import keeps what the user added (presets, `TAGS`, the `IMAGE_PATH` picture and other files) and keeps the old textures when the re-import is offline or gets a 403. Since (D1149, #386): a Replace takes the import itself and never a `-auto.synScene` copy of it, carries every file a person added at any depth, and fetches again an old texture that is not a PNG or JPEG. Edits to the converter's own files are still replaced, and the dialog says so (D1168). Generate controls never writes over an earlier copy (D1150).
- **Priority and effort:** P1, M.
- **Evidence:** `convert/write.rs` `swap_in` renames the old folder aside and deletes it whole: `presets/`, `TAGS`, the scene's picture and controls saved by Generate (D488) go with it, and the dialog says only that it "swaps its folder for a fresh import". I-08 and I-09 tell users to re-import to upgrade. `import_json` writes a Replace even when texture downloads failed, and never looks at the old folder's `images/`, so a re-import offline, or while the site answers 403, replaces working textures with black.
- **Work:** none left.
- **Acceptance:** a `tests/convert.rs` test: import, add a preset and tags, re-import with replace, both survive; a test that an offline Replace keeps its textures and adds no warning; an app test of the dialog's text.

### I-12 The converter's name aliases end with the pass
- **Status:** Done (#264, D920, 2026-12-18; review 2026-12-18). The converter's name aliases are `#undef`ed after the generated `renderMain`, so a shader with a local `vec2 _uv` compiles; one golden changes by a single `#undef PI` line.
- **Priority and effort:** P2, S.
- **Evidence:** `convert/shim.rs` emits `#define _uv strobe_user__uv` (and for `_xy`, `_uvc`, `RENDERSIZE` and the other assembler names) whenever the pass mentions the word, a local or a parameter included, and never undefines it; `strobe-scene/src/assemble.rs` then appends its epilogue, which assigns `_xy`, `_uv` and `_uvc`. A shader whose `mainImage` only has a local `vec2 _uv` fails to compile on the undeclared `strobe_user__uv`, though it runs on Shadertoy. The `name_collisions` fixture covers `PI` and `tanh` only.
- **Work:** none left.
- **Acceptance:** a fixture with `vec2 _uv`, `vec2 _xy` and `float RENDERSIZE` locals compiles and renders in both dialects.

### I-13 Import housekeeping: bad cache entries, renamed shaders, the CLI's default folder
- **Status:** Done (#264, #276, D921, D962, 2026-12-18; review 2026-12-18). A texture signature check on download and on a cache hit, an earlier import keeps its folder under a new title, `strobe-import --out` is required, `reads_in_const` uses a worklist, and the host import clock steps by the frame's `dt`.
- **Priority and effort:** P3, S each.
- **Evidence:** `acquire/assets.rs` `check` refuses only an empty body or one starting with `<`, and a cache hit is not checked, so a captive portal's 200 answer is cached under the texture's URL for good and every shader using that texture reads black. The folder is `slug(title)-id` and Exists is keyed on the folder, so a shader its author retitled imports as a duplicate. `strobe-import --out` defaults to the tracked `scenes/` folder, against D547. `reads_in_const` re-scans every `#define` to a fixpoint, super-linear in their count on a pass that mentions `iSampleRate`. The host import clock steps by differences of the f32 scene time, so its steps jitter by one ulp many hours in (no drift; I-08's test checks the average only).
- **Work:** none left.
- **Acceptance:** tests that a JSON body is refused and a poisoned cache file refetched; that the same id under a new title raises Exists for the old folder; that the CLI's default is not `scenes`; that 20,000 chained defines convert in under a second.

### I-14 `iMouse` as Shadertoy gives it, with a control behind it
- **Status:** Done (#273, D936, 2026-12-18; review 2026-12-18). `mouse::ShadertoyMouse`: `xy` moves only while a button is held and keeps the last drag, `z` positive while held, `w` positive on the press frame only; an import that reads `iMouse` gets `st_mouse_pad` and `st_mouse_click` in its Strobe group; COMPATIBILITY rows added. The render test `session.rs` mouse controls skips on Windows and ran in CI's Linux lane.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-app/src/mouse.rs`: `xy` follows the hovering pointer where Shadertoy updates it only while a button is down and keeps the last drag position, and `w` stays positive for the whole hold where Shadertoy's is positive on the click frame alone, so "on click" shaders fire every frame. The pointer works only over the output window, which on a projector is out of reach, and COMPATIBILITY's Shadertoy rows do not list the differences.
- **Work:** none left.
- **Acceptance:** `mouse.rs` unit tests for the `w` pulse and the held `xy`; a render test that the control drives `iMouse`.

### I-15 Per-channel sampler settings on one buffer
- **Status:** Done (#274, D940, 2026-12-18; review 2026-12-18). `ALIASES` on a pass: extra sampler names with their own wrap and filter, bound through sampler objects (`gl::Sampler`, set at load, no queries per draw); the Shadertoy importer emits them instead of `SamplerConflict`. Checked on the RX 580 in both dialects (clamp, repeat, mirror).
- **Priority and effort:** P3, L.
- **Evidence:** `convert/plan.rs` keeps one `target_sampling` per buffer, the first reader's, and a later channel with another filter or wrap only raises `SamplerConflict` ("usually harmless"); Shadertoy applies filter, wrap and mipmap per input channel.
- **Work:** none left.
- **Acceptance:** a render test of two channels reading one buffer with different wrap, each as Shadertoy reads it, in both dialects.

### I-16 `strobe-forge make`: retries, a bill, and no overwriting by surprise
- **Status:** Done (#273, D937, 2026-12-18; review 2026-12-18). Three retries on 429, 500, 502, 503, 529 and connect errors; tokens summed per provider, printed and logged; `--rounds` at most 8; a `--max-tokens` stop; a non-empty `--out` refused before anything is sent unless `--overwrite`; `forge-log.md` written on every way out. Changed by D1168 (#402): a request is tried again only when it cannot have been billed (the address not found, the connection refused or never opened, or 429, 503 or 529). A 500, a 502, a broken connection or a wait that ran out now end the loop, and the error says the provider may have billed it.
- **Priority and effort:** P3, M.
- **Evidence:** no provider client retries: a 429, 5xx or 529 on any round ends the run (`forge.rs` stops on the first send error) after the picture has been paid for. Token usage is parsed only in tests and never shown, and `--rounds` is an unbounded number. `write_candidate` writes `main.glsl` and `scene.json` straight into `--out` with no check for an existing scene, old `rounds/N` folders stay beside new ones, and an I/O error returns before `forge-log.md` is written.
- **Work:** none left.
- **Acceptance:** a loopback test where the first answer is 529 and the second succeeds; a test that usage is summed into the log; a fake-author test that an existing `main.glsl` refuses the run without the flag.


## Epic P — Playlist, audio timing and show control

### P-09 Audio clocks that carry on across a microphone drop
- **Status:** Done (2026-12-02), decided by the owner (D701, R29). `AudioInput` reads the synthetic track at its own run clock, advanced once a frame by the app's heard time, and `carry_clocks` keeps the six band clocks and the two beat clocks continuous across every switch of source, beat clocks by whole beats. `every_clock_carries_on_across_live_to_synthetic_to_live_an_hour_in` checks it. Not covered: the `syn_BPMSin`/`Tri` family follows the new source's beat phase, and the downbeat is the analyser's; a real device unplugged mid-show (R-01) is still to be seen.
- **Work:** move the synthetic track onto one run-wide clock instead of each scene's, then build D393's offsets in `AudioInput`: each clock continues from the value last shown, the beat clocks move by a whole number of beats (rounded up), and the downbeat offset by that number mod 4.
- **Acceptance:** a test switches live to synthetic to live an hour in and checks every clock moves less than a frame's step across each switch, the beat offset is whole, and the bars do not move.

### P-10 A cue's +30 s survives a playlist edit and a restart
- **Status:** Done (#254, D887, 2026-12-18; review 2026-12-18). `ResumePoint` has an optional `extend`; `restore_lenient` hands it to `begin_cue`, which counts it before clamping the offset, and it applies only when the point lands on the same cue. A clock test and `an_extended_cue_is_not_ended_by_an_edit_to_the_playlist` cover it.
- **Priority and effort:** P1, M.
- **Evidence:** `show/run.rs` `replace_playlist` builds a new `PlaylistClock` from `resume_point()`, which has no extension; `strobe-playlist/src/clock.rs` `begin_cue` zeroes the extension and clamps the offset to the cue's base length. A 2:00 cue extended twice and 2:30 in ends on the first tick after any edit in the Playlist pane or an external save, mid-song, and the same after a crash and resume.
- **Work:** none left.
- **Acceptance:** a clock test: extend twice, save the point, restore into a new clock, still playing 10 s later; a `tests/show.rs` test that `replace_playlist` on an extended cue does not end it.

### P-11 Next during a crossfade does not pop
- **Status:** Done (#272, D943, 2026-12-18; review 2026-12-18). `Compositor::keep_mix` keeps the mix when a transition is cut short and the next fade leaves it. Its tests (`tests/compositor.rs` kept-mix, the `show.rs` fade test) skip without headless GL: they ran in CI's Linux lane, not on the Windows machine that wrote them.
- **Priority and effort:** P2, M.
- **Evidence:** `begin_cue` aborts the running transition; `show/run.rs` parks the old outgoing scene at once and the half-faded incoming becomes the new outgoing at full strength. Forty per cent through a four-second A to B fade, Next jumps the picture to 100% B and then fades to C.
- **Work:** none left.
- **Acceptance:** a headless test that presses Next at progress 0.4 and bounds the mean pixel difference between the frames before and after.

### P-12 A restart returns to the show as it was: lenient resume, blackout and hold
- **Status:** Done (#254, #278, D889, D890, D957, 2026-12-18; review 2026-12-18). The resume point also saves `scene`, `blackout` and `held` as optional keys; `restore_following` finds the cue by scene on an identity mismatch and `restore_lenient` re-applies blackout and hold; `resume-controls.toml` beside the resume point holds the active scene's control and meta targets (written every 5 s, only on change) and puts them back once into the first resumed cue if it is the scene they were saved for.
- **Priority and effort:** P1, M.
- **Evidence:** the resume point holds the playlist's identity, section, cue, pass and offset. The identity hashes the name, the sections and each cue's scene and enabled flag, so swapping one scene at the venue refuses the resume and the show starts at cue 1 (told only to the log, U-24). Blackout and hold are not saved: a machine that crashes while blacked out between sets comes back showing the scene to a dark room.
- **Work:** none left.
- **Acceptance:** a `resume.rs` round trip with the new keys; a headless test that a show resumed from a blacked-out point presents a black first frame; a test that a one-cue edit still resumes at the same cue.

### P-13 Unsaved playlist edits survive a crash, and Save keeps the previous file
- **Status:** Done (#272, D943, 2026-12-18; review 2026-12-18). Save keeps one `.bak` of the previous file; a dirty playlist is written to `<file>.autosave.toml` 30 s after an edit (`show/autosave.rs`) and a newer autosave is offered back on load. Since (D1142, #389): whatever ends a show with unsaved edits (another playlist dropped on the window, a scene loaded by hand, quitting) writes the autosave first; the callers are read from the code, not tested.
- **Priority and effort:** P2, M.
- **Evidence:** `edit_cue` marks the playlist dirty and nothing reaches the disk until Save; no autosave, backup or recovery file exists, and Save replaces the file. Twenty minutes of re-timing are lost to a crash, and the resume is refused too when the order changed.
- **Work:** none left.
- **Acceptance:** a file test that two saves leave the first in `.bak`; a show test that 30 s after an edit the autosave parses to the edited playlist and a restart offers the recovery.

### P-14 Previous and Restart work after the last cue
- **Status:** Done (#254, #278, D888, D957, 2026-12-18; review 2026-12-18). The clock remembers the last cue and pass at `end()`; Previous and Restart replay it; the resume file is kept 10 s after the end (`EndGrace`) and a cue starting again cancels the deletion.
- **Priority and effort:** P3, S.
- **Evidence:** `previous_cue` and `restart_cue` return false unless the clock is playing, and the resume point is cleared when the playlist ends, so a stray Next on the last cue of a set cannot be taken back from a MIDI pad or the keyboard.
- **Work:** none left.
- **Acceptance:** clock tests: Next on the last cue then Previous plays it again; Next then Restart replays it.

### P-15 A note on a cue
- **Status:** Done (#254, #278, D958, 2026-12-18; review 2026-12-18). `Cue.note`, uninherited, parsed and written; drawn on the cue card (Note row), after the next cue's name beside NEXT, and on the phone page (`ServerMessage::State` gains `next_note`, skipped when absent so v1 bytes are unchanged); a shell test covers the card and NEXT.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-playlist`'s `Cue` has no note, and `RawCue` refuses unknown keys, so `note = "..."` is a parse error; a TOML comment is kept by a save but never shown.
- **Work:** none left.
- **Acceptance:** a parse and write round trip, and a shell test that the note is drawn.

### P-16 A feedback host's name is looked up off the UI thread
- **Status:** Done (#260, D915, 2026-12-18; review 2026-12-18). Host names are resolved off the caller's thread, the note updates when the lookup ends and an unchanged host is skipped.
- **Priority and effort:** P2, S.
- **Evidence:** `strobe-io/src/feedback.rs` `target()` calls `to_socket_addrs()`, a blocking lookup, from `FeedbackOut::configure`, which `Action::SetOsc` runs on the UI and frame thread for any change to an OSC row, and again at start. A tablet's name that does not answer stalls the window and the output for seconds. An address literal does no lookup.
- **Work:** none left.
- **Acceptance:** a test with a resolver that sleeps 3 s: `set_osc` returns within 50 ms and the note updates when the lookup ends.

### P-17 A controller that connects late gets its lights, and a busy port is retried
- **Status:** Done (#260, D913, 2026-12-18; review 2026-12-18). The sender resends on `DeviceFound`, retries a failed output port every 10 s, and a scripted-backend test covers it. Since: a feedback value that found the queue full has its device sent again, and a replugged fader picks its control up again (#383); a device that goes away lets go of its CC buttons, pressures and a bent pitch wheel, never its faders (D1161, #390). No controller has been used (P-04).
- **Priority and effort:** P1, S.
- **Evidence:** `MidiDiffer` marks a value sent when it queues it, `midi_out` quietly drops a message for a device with no open port, and `Status::DeviceFound` only logs (`resend_all` runs only when the sender starts). A controller powered on after Strobe, or replugged mid-show, stays dark until each control happens to change. A port that failed to open because another program held it is skipped until a replug or Rescan.
- **Work:** none left.
- **Acceptance:** a `remote.rs` test that `DeviceFound` after a settled differ re-emits every mapped value; a scripted-port test that a second open succeeds without a replug.

### P-18 Audio device changes: levels within a second, no frozen frame, more formats, a fresh list
- **Status:** Done (#260, #278, D913, D960, 2026-12-18; review 2026-12-18). `Analyzer::rebase_gain` on a new device; a decayed frame is published before a blocking open; fallback through `supported_input_configs`; I24, I8 and U8 are read; Settings > Audio lists the devices again each time the page opens (shell test: once), and a failing capture refreshes the list too (`AudioInput::refresh_on_failure` with `FailWatch`, unit-tested in `audio.rs`).
- **Priority and effort:** P2, M.
- **Evidence:** the analyser's `rms_peak` and `flux_peak` (10 s decay) are not rebased when the device changes, so a source 20 dB quieter reads near a tenth for about 25 s (D328 keeps the clocks and the tempo on purpose and says nothing of the gain). `device::open` runs inline in the capture worker before `analyze` and `publish`, so a slow or failing open (retried every 2 s) freezes the last published frame, a bass level included, instead of letting it decay. Only `default_input_config()` is tried, and a sample format outside F32, F64, I16, I32 and U16 fails without looking at the device's other configurations. The device list is read at start and on Refresh only.
- **Work:** none left.
- **Acceptance:** an analyser test: loud kicks, rebase, a tone at -30 dB reads above 0.5 within a second with the beat clocks continuous; a worker test that frames published during a one-second open decay; a unit test of the format choice; a shell test that opening the page refreshes once.

### P-19 Encoders, 14-bit faders, velocity and pressure
- **Status:** Done (#272, D942, 2026-12-18; review 2026-12-18). Mapping `encoder` (+ `step`), `wide` (14-bit) and `velocity`, and channel and key pressure sources; the hub sums encoder clicks per frame; mapping editor rows. MIDI feedback for encoder, velocity and pressure mappings is not built, for the reasons in D959.
- **Priority and effort:** P2, M.
- **Evidence:** in `strobe-io` every CC becomes an absolute 0 to 127 value and the hub keeps only the newest per source (D421), so a relative encoder (endless knobs, jog wheels) cannot be mapped and would lose its increments; CC pairs 0-31 with 32-63 are two 7-bit sources; a note-on's velocity is dropped and channel and key pressure (0xD0, 0xA0) are not parsed.
- **Work:** none left (feedback for those sources is declined in D959).
- **Acceptance:** engine tests: ten `+1` messages in one frame move a slider ten steps; `CC1=64, CC33=127` reads 0.5039; a note at velocity 64 drives a slider to 0.504 in velocity mode.

### P-20 Tempo from MIDI clock
- **Status:** Done (#260, #278, D915, D959, 2026-12-18; review 2026-12-18). `strobe_io::clock::ClockTracker` fed by `MidiClock` from the MIDI callbacks (midir opened with `Ignore::SysexAndActiveSense`), `Capture::set_external_bpm`, and Settings > Audio > Tempo source (audio or MIDI clock), saved. Start on the downbeat. No MIDI hardware has sent it a clock yet (P-04). Since: the tempo survives a pause with no Stop (#383), a MIDI Start's bar overrules the estimate (D1155, #384), and a clock lost without a Stop names no bar until told again, with ticks lost on the way made up (D1163). Tested from made-up ticks; no MIDI hardware has sent a clock (P-04).
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-io/src/message.rs` drops the real-time bytes (clock, start, stop) on purpose, to protect the queue; tempo comes from audio analysis or tap only, so a DJ mixer or a sequencer that sends clock cannot lock the beat.
- **Work:** none left.
- **Acceptance:** a unit test feeding 24 ticks a beat at 128 BPM reads 128 within 0.3, and stop clears it.

### P-21 Moving two controls at once does not flood the log
- **Status:** Done (#260, D914, 2026-12-18; review 2026-12-18). The activity log folds per source over the last eight lines, builds the description only for a new line and logs at trace.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-app/src/remote.rs` `Activity::note` folds a message only into the previous line; two faders moved together alternate, so each event builds two strings and writes an info line, about 120 a second.
- **Work:** none left.
- **Acceptance:** beside `the_activity_log_folds_a_sweep_into_one_line_and_is_bounded`: 100 alternating messages on two CCs give two lines.

### P-22 Choosing input channels, and an audio delay
- **Status:** Done (#260, #278, D914, D960, 2026-12-18; review 2026-12-18). `ChannelPick` downmix and `Capture::set_channels`; a Channels picker (all, input 1-8, pairs) and Audio sync (0-500 ms) in Settings > Audio, saved per device; the delay is a preallocated ring in `AudioInput` with a test that the frame is the one from `now - delay`.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-audio/src/capture/device.rs` averages every channel to mono, so the programme on inputs 1-2 of an 8-channel interface is diluted fourfold and an inverted pair cancels; Settings > Audio has no channel or trim. Nothing can delay or advance the audio's effect against the picture for a delayed PA or a capture chain (the beat grid's latency is a fixed 30 ms).
- **Work:** none left.
- **Acceptance:** a downmix test with a six-channel buffer and a chosen pair; a test that `frame_at` returns the frame from `now - delay` without allocating.

### P-23 `hold_on` and `hold_off`
- **Status:** Done (#272, D941, 2026-12-18; review 2026-12-18). `hold_on` and `hold_off` in the command table, OSC and MIDI targets and `RemoteCommand`; the phone page sends by its displayed state. Test: hold twice stays held.
- **Priority and effort:** P3, S.
- **Evidence:** hold has only `toggle_hold` in the command table and the remote protocol; two phones, or a tap delivered late (L-12), leave the cue held when the operator meant to release it.
- **Work:** none left.
- **Acceptance:** `every_remote_command_is_decided` updated; a test that `hold_on` twice leaves the show held.

### P-28 A play-once anchored show left running does not start again the next day
- **Status:** Done (D1179, 2026-12-22). It starts again each day: an ended show waits for a newer run of its schedule than the one it ended in. A show ended by hand stays ended that day, a cue put on by hand is not cut away, and an hour that repeats starts nothing. Three tests in `tests/show.rs` on Mesa's headless GL, over a simulated clock; no machine was left running overnight.
- **Priority and effort:** P3, S.
- **Evidence:** once a playlist that plays once has ended, `PlaylistClock::tick` returns at `ClockState::Ended`, `catch_up` returns `None` because no cue is current, and `Show::pace_anchor` asks the wall clock only while the show is waiting for its anchor. Strobe left open overnight would stay on the last scene at the next day's anchor.
- **Work:** none left.
- **Acceptance:** met by `an_anchored_show_that_has_ended_starts_again_the_next_day`.

### P-30 A CC 39 learned beside a 14-bit CC 7 gives no conflict warning
- **Status:** Done (2026-12-22). `find_conflict` and Replace count both controllers of a 14-bit row, on either side: CC 39 learned beside it, a 14-bit row taught CC 7 beside a CC 39, and 14-bit ticked on a row (the MAP pane's Conflict state). A mapping for any device overlaps as before; there is no "any channel". The banner says which controller is the second half.
- **Priority and effort:** P3, S.
- **Evidence:** a `wide` mapping on controller 7 also reads controller 39 (`Mapping::incoming_wide`, `LSB_OFFSET` 32), but `find_conflict` compares sources with `Source::overlaps`, which compares the controller numbers only. Learning CC 39 to something else therefore raises no conflict, and one controller drives both.
- **Work:** none left.
- **Acceptance:** met by `a_14_bit_faders_second_controller_is_taken` (`engine`) and `a_14_bit_pair_conflicts_on_its_second_controller` (`mapping`).


## Epic M — Media and transitions

### M-02 Media picker and playlist media
- **Status:** Done (D217, D223): the Inspector's Media row (what shows, where it comes from, Choose / Scene's own), a cue's `media` key edited from the LIST cue card, a preset's media channel, the precedence cue > operator > preset > scene, and choosing again for what already shows starts nothing. Verified on the T480 (Task 26).
- **Work:** add media selection to the UI; support scene media and cue overrides; include media in preset channel semantics; handle missing paths and replacement safely.
- **Acceptance:** media selection is asynchronous; the active scene remains live during decode; cue changes load the expected media without unbounded GPU memory; preset scene/meta/media channels behave independently.

### M-03 Image-sequence resource management
- **Status:** Done (D225, T480 Task 28): a sequence is bounded at 192 MiB of decoded frames and a long one is shrunk as a whole to fit (down to 256 px on its long side) instead of being cut; decoding stays off the frame thread with at most one upload a frame (D186). On the T480 a 475 MiB loop loads in about 4 s, costs about 280 MB, stays flat and plays at 60 fps.
- **Work:** measure sequence upload and resident memory on T480/shared memory; implement bounded frame cache or streaming if full sequence residency is unsafe; test resize, loop and decode errors.
- **Acceptance:** long sequence memory is bounded/documented; decoding stays off the frame thread; missed frames degrade gracefully.

### M-09 A Spout or NDI sender that failed comes back by itself
- **Status:** Done (#252, D891, 2026-12-18; review 2026-12-18). A Spout, clean-feed or NDI sender that is down is opened again on a 1 s doubling to 30 s backoff (`strobe_output::Backoff`) from `Sharing::frame` on the render thread; only the change of state is said, and receivers are recounted on recovery. Tests: the schedule, and a fake sink that fails three opens then recovers (retries at 1, 3, 7 and 15 s).
- **Priority and effort:** P1, M.
- **Evidence:** `strobe_output::Output::reopen` has no caller outside its tests; `strobe-app/src/output.rs` `Sharing::apply` opens a sender only when the asked name or options change, and a failed open is not retried either. One failed send after a resize or a driver blip, or a start before the network is up, leaves the feed to the mixer or OBS dead for the night with one line in Settings, while the show plays on.
- **Work:** none left in code. The real check on LIGHTNING (killing and restoring the NDI runtime's reach) has not been done.
- **Acceptance:** an `output::tests` case with a sink that fails N times: reopened on the schedule, said once, receivers counted again; then a real check on LIGHTNING by killing and restoring the NDI runtime's reach.

### M-10 The pointer is hidden on the output
- **Status:** Done (#252, D891, 2026-12-18; review 2026-12-18). `pointer::Pointer` hides the pointer over the output while fullscreen and after 2 s idle when windowed; moves still reach the scene's mouse. Tested on a fake window.
- **Priority and effort:** P1, S.
- **Evidence:** nothing in the app calls `set_cursor_visible`; a pointer resting where the fullscreen output opens, or dragged across to the projector, is drawn on the audience's picture.
- **Work:** none left in code. The check on a second display has not been done.
- **Acceptance:** a test of the hide rule on a fake window; a check on a second display.

### M-12 Sharing keeps the machine awake, and NDI's rate matches what it says
- **Status:** Done (#252, D891, 2026-12-18; review 2026-12-18). `KeepAwake::follow(fullscreen, sharing)` holds one request for either reason and logs which; NDI with no cap paces at the advertised 60 fps with fixed deadlines, so 144 Hz at 60 packs about 60.
- **Priority and effort:** P3, S.
- **Evidence:** `KeepAwake::follow` holds the display request only while the output is fullscreen, so a windowed or hidden output that feeds Spout or NDI can idle to sleep mid-set. `NdiSender::open` advertises 60 fps when the cap is 0 while the app sends at the display's rate, 75 or 144 on such outputs.
- **Work:** none left.
- **Acceptance:** an `awake` test that sharing with a windowed output holds one request; the synthetic-clock test extended: no cap on 144 Hz gives about 60 packs a second.

### M-13 A capped NDI sender shows a blackout two of its own frames late
- **Status:** Done (D1180, 2026-12-22). A dark show's frame is made without a read-back and the reads under way are dropped, so the next frame sent is black; reads are also collected on the frames between a slow sender's own, so the picture after a blackout is not late either. Spout was never late; the clean picture is not blacked out, by design (D574). With no stage to make the black, or a size the stage cannot take, Spout and NDI still get black and never the picture (D1180). Not timed at a real receiver.
- **Priority and effort:** P3, S.
- **Evidence:** the NDI path reads pictures back two frames behind, and with a frame-rate cap those are the sender's frames: at 15 fps a receiver gets a blackout about 130 ms after it is pressed.
- **Work:** none left.
- **Acceptance:** met by `a_capped_senders_next_frame_after_a_blackout_is_black` (15 fps on 60 Hz).


## Epic L — LAN remote and PWA

### L-01 Finish the transport-independent protocol
- **Status:** Done (D232, D236): command semantics aligned with the app's command ids; `negotiate` and `decode_client` bound and validate every client message (4 KiB, request ids, 128-byte secrets) and tell a client of another version `version_mismatch` even when its `hello` has fields this version does not know; every version-1 message is a golden test, read and written byte for byte.
- **Work:** keep message types versioned, strict, documented and allowlisted; align command semantics with app command IDs; add compatibility tests for older/newer protocol versions.
- **Acceptance:** unknown fields/commands fail closed; request IDs and message sizes are bounded; protocol contract is documented and tests pass in CI.

### L-06 Touch-first controller UI
- **Status:** Done (D253). First rendered and used in a real browser on the T480 (2026-12-17): Edge at 375x812 and 1600x1000 paired and drove Hold, blackout on and off, a preset, scene loads and a meta fader, each reaching Strobe within a second. Nothing was cut off at either size. The result toast covered BLACKOUT and the cue time, and now lays over the top bar instead (D873). One embedded file (`crates/strobe-remote/src/server/controller.html`) with current/next scene, cue time left, Hold, explicit Blackout on/off, Next/Previous, Restart, +30 s, Skip section, Tap tempo, output and audio status, a connection pill with reconnect and stale states, and the pairing flow; portrait and landscape layouts, safe areas, keyboard focus, `aria-live`/`aria-pressed`, high contrast, forced colours and reduced motion; no CDN, telemetry or live preview, served under a CSP that allows only its own hashed script and style. Tests in `server::page` check each property statically; the script passes `node --check`, and Node 22's WebSocket client interoperated with the listener. Since rebuilt as a tabbed app that never scrolls (D763): the playlist's cues, the library with search, presets, favourites, held macros and four meta faders, all through `act` messages checked by index or name; a picker of the Strobes on the LAN (D764); a 320-pixel output preview at about 6 fps, only while the Show tab is visible (D765); the performance feed on a Stats tab (D766); and scene pictures, asked for as rows come into view and made on a worker thread (D767). An older host gets version 1's transport alone. **Not built:** a QR code. **Not yet:** Android Chrome and iOS Safari on real devices, and the preview's cost measured on the T480.
- **Work:** responsive local HTML/CSS/JS for current/next scene, cue/time, hold, output/blackout, audio status, macros, connection state and reconnect; QR/pairing flow; no external CDN or telemetry.
- **Acceptance:** portrait/landscape, safe areas, keyboard accessibility, high contrast, reduced motion and stale/disconnected states tested; no live preview streaming in v1.

### L-12 The phone page never sends into a dead link or calls it "Sent"
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). The page refuses taps into a stalled link, shows no optimistic "Sent", toasts "no answer", pings every 2 s with a 5 s stale limit, dims when stale, and arms then confirms Skip section and Forget.
- **Priority and effort:** P1, M.
- **Evidence:** `controller.html` `send()` checks only that the socket is open and the click handler shows "Sent" at once; the stale mark comes after 12 s of silence with a ping every 5 s, and on becoming visible again the page reconnects only when it has no socket. Taps during a six-second Wi-Fi stall are buffered and can all arrive together: three Nexts at once, or a Skip section. Once disconnected, only buttons with `data-command` or `data-act` are disabled: preset and macro buttons stay live and do nothing silently, and the scene, time and BLACKOUT state keep their last values undimmed. Skip section is one tap, and Forget this device (36 px, beside Install) drops the token with no question.
- **Work:** none left in code. The acceptance's real phone walked out of Wi-Fi range has not been done.
- **Acceptance:** a Node WebSocket harness with a black-holed server: no frame is written after the stale mark and the toast says no answer; page tests that a tap while closed toasts and that Skip section needs a second tap. Then a real phone walked out of Wi-Fi range.

### L-13 Two faders at once do not disconnect the phone
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). A paired client over its rate gets Busy and keeps its connection (an unpaired one is still closed with 1008); the page sends all faders from one queue at 8 a second.
- **Priority and effort:** P1, S.
- **Evidence:** each fader on the phone page sends every 125 ms, eight a second; an authenticated phone's bucket refills at 10 a second with a burst of 20, and `session.rs` `spend()` closes the socket with 1008 when it is empty. Two thumbs on Master and Brightness send 16 a second, and with pings and picture requests the page drops to "Disconnected" after about three seconds, mid-gesture.
- **Work:** none left.
- **Acceptance:** a `tests/server.rs` case: an authenticated client sending 16 `act` messages a second for 6 s stays connected; `a_flood_is_cut_off` still holds for an unpaired client.

### L-14 One device cannot hold every connection slot
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). A per-address cap on unpaired connections, with eviction of the oldest.
- **Priority and effort:** P2, M.
- **Evidence:** `server/mod.rs` `accept_loop` counts eight connections in all with no per-address cap; a silent socket holds a slot for 5 s and one that says hello and pings for 120 s without ever pairing. A guest laptop on the venue's Wi-Fi looping connects keeps the operator's phone at 503.
- **Work:** none left.
- **Acceptance:** `tests/server.rs`: one address opens eight silent sockets and a paired client from another is still served; one address cannot hold more than its limit.

### L-15 Token rotation tolerates two pages of one phone
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). Two unused rotation tokens are kept.
- **Priority and effort:** P3, S.
- **Evidence:** `clients.rs` `authenticate_at` replaces the pending next token on every authentication, and the existing test asserts that an unused one is replaced. A home-screen app and a browser tab share one stored token; reconnecting together after a wake, the page that stores last can hold a token that is neither current nor pending, is refused, clears its tokens and needs approval again mid-show.
- **Work:** none left.
- **Acceptance:** a `clients.rs` test: authenticate twice with one token, then with the first rotated token, and succeed.

### L-16 The phone's lists hold still, and a jump names the list it was read from
- **Status:** Done (#271, #281, D944, D946, D967, 2026-12-18; review 2026-12-18). Cue and fav acts carry the lists revision they saw; the page redraws only the changed sections, keeps the armed row and never scrolls on a redraw. The split of presets and favourites from the library message is declined (D967: the section redraw made it not worth the protocol change). The page tests are string checks, not a browser.
- **Priority and effort:** P3, M.
- **Evidence:** `controller.html` `renderLists` clears the armed row, rebuilds the cue list, the scene grid and the pads, and scrolls the grid to the playing scene, on any change to the lists message, which carries presets and favourites beside the whole library; a cue advance that changes the presets disarms the row the operator had tapped and moves the grid under their thumb. On the host, `lan_show.rs` `still_named` guards a cue action by scene name only (D852 preferred names to revisions), so a playlist that repeats a scene passes a stale index after a cue was removed; a fav slot has an existence check alone.
- **Work:** none left (the split is declined in D967).
- **Acceptance:** a page test: arm a scene, send lists differing only in presets, the row stays armed and the scroll position holds; a `lan_show.rs` test with a repeated scene and a removed cue that refuses.

### L-17 A pairing request is seen wherever the operator is looking
- **Status:** Done (#271, D944, 2026-12-18; review 2026-12-18). A request banner in the banner strip of every view (Open, Deny), worded as new, already paired or same name at another address.
- **Priority and effort:** P2, S.
- **Evidence:** a waiting request changes the title bar's chip text and shows Approve and Deny on Settings > Remote only; in Perform nobody notices, the request expires after 90 s and the guest asks again. The request's label is the name the client chose, a browser word and its address, with no sign of whether that name is already paired.
- **Work:** none left.
- **Acceptance:** a shell test with one waiting request in Perform; a banner text test for a duplicate name.

### L-18 Remote housekeeping: revoke and stop off the frame, one write per frame, fair discovery, timed taps
- **Status:** Done (#251, #281, D894, D965, 2026-12-18; review 2026-12-18). A per-source discovery limit, a small WebSocket frame in one write; revoke, revoke all, desktop-off and stop run on a thread (`Revoker`, `Lan::stop` with `stop_and_wait`); a phone's tap carries `at_ms` and `TapClock` places taps on the phone's clock down to `Capture::tap_at`. The unix-only revoke test was not run on Windows.
- **Priority and effort:** P3, M in all.
- **Evidence:** `Lan::revoke`, `revoke_all` and turning desktop access off save the client store on the calling thread (a sync, with up to ten 20 ms retries on Windows), and `Lan::stop` joins the accept thread and the discovery responder inline, where `follow_address` already hands the same teardown to a thread: a click mid-show can cost the output 100 to 300 ms. `server/ws.rs` `write_frame` writes the header and the payload separately with Nagle off, two segments a message on a 60-a-second paint stream. `discovery.rs` answers from one budget of 20 replies a second for every asker, so one flooding device empties everyone's host list. A phone's tap tempo is timed by when the host's frame reads it, so Wi-Fi jitter of tens of milliseconds bends the tempo.
- **Work:** none left.
- **Acceptance:** a `lan.rs` test that revoke returns while the save lock is held (the style of `the_control_window_does_not_wait_for_the_client_list_to_reach_the_disk`); a `ws.rs` test that a small frame is one write; a discovery test that a second source is answered during a flood; a test that taps 500 ms apart on the phone's clock read 120 BPM whatever their arrival times.

### L-21 The controller bounds what a host sends it
- **Status:** Done (#265, D916, 2026-12-18; review 2026-12-18). The controller drops an invalid layout, caps banks and controls, caps path points and mesh sizes, and opens the clipboard window only after Copy, Cut or a command chord.
- **Priority and effort:** P2, S.
- **Evidence:** on the controller, a `DesktopLayout` message's rows go into the view without `ControlLayout::valid()` or the row cap, which only the host applies to itself; the bank count of `DesktopControls` is unbounded; a path piece's point count is bounded only by the whole message's size. The controller draws a widget per row each frame, so whatever answers at the address typed in (plain HTTP, the host is not authenticated to the controller) can stall the controller's own show. The host may set the controller's clipboard for 3 s after any input batch, pointer moves included, so in practice whenever the pointer is over the picture.
- **Work:** none left.
- **Acceptance:** a test that a layout of 100,000 rows with NaN rectangles draws nothing within a time bound; a worker test that a clipboard message after moves alone is ignored.

### L-23 Projector power: On waits out the whole cool-down, on PJLink and on the fallback
- **Status:** Done (#257, D904, 2026-12-18; review 2026-12-18). `set_power` waits out a transition for `wait_timeout` (not the 90 s retry budget), NTCONTROL busy and ER401 answers are retried, and the budgets start once the unit lock is held. Tests with scaled fakes: one power command after a cool-down longer than the retry budget, an NTCONTROL unit that answers ER401 for a while, and a transition that never ends.
- **Priority and effort:** P1, S.
- **Evidence:** `strobe-projector/src/unit.rs` `set_power` waits while the unit is in transition against `retry_budget` (90 s) and then fails with "still cooling after 90s; not sending power command", though the PT-DZ6700 cools for about 172 s and a 300 s `wait_timeout` exists for after the command. Off, then On half a minute later, shows "working" for 90 s and fails; the operator must press again. It is a safe refusal: no command is sent. Over NTCONTROL, `power_code` reads only on or off, so cooling reads as off, and `with_retry` does not retry the fallback's busy or warming errors, so the wait is skipped there.
- **Work:** none left in code. No real unit has been switched (L-09).
- **Acceptance:** `unit` tests with a fake that cools longer than the retry budget (scaled timings): `set_power(true)` succeeds after the cool-down with exactly one power command; a fake NTCONTROL unit that answers "transition" for N seconds is waited out.

### L-24 The projector page: a session that cannot be cracked offline, a throttle, a safe audit log
- **Status:** Done (#257, D904, 2026-12-18; review 2026-12-18). An HMAC cookie with an expiry from a random per-process secret (so a restart signs phones out), five misses lock an address for 60 s (429), denied requests go to `denied.log` with a per-source and a global cap, `MIN_PASSWORD` is 8 (a password of 6 or 7 characters stops serving the page until changed), the config is saved 0600 and synced, a projector's address must be a literal, and name lookups have a deadline.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-projector/src/server/mod.rs`: the session cookie is one unsalted SHA-256 of a fixed label and the password, valid for a year, the password may be six characters, and wrong passwords are neither counted nor delayed, so one sniffed cookie can be attacked offline at hash speed or replayed. Every denied request writes an audit line with its path, up to 8 KB; the log keeps 10 files of 1 MB, so about 1,300 unauthenticated requests rotate the real record of who switched the projectors away. `config.rs` `save` writes the passwords without a restricted mode on Unix and without a sync, and a host name in a projector's address field is resolved with no time limit before the connect timeout applies.
- **Work:** none left.
- **Acceptance:** `server` tests: ten wrong tries get 429 even for the right password after; the cookie cannot be derived from the password; 5,000 denied requests leave earlier OK lines in the log; a Unix permission test and a `problems()` test for a host name.

### L-25 The projector page service does not block or spawn PowerShell every 30 s
- **Status:** Done (#257, D904, 2026-12-18; review 2026-12-18). A cheap local-address check each 30 s with the full lookup only when it fails or every 5 minutes; `Service::stop` returns at once and `Service::shutdown(limit)` joins with a limit.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-projector/src/service.rs` re-resolves its bind address every 30 s, which in automatic mode runs `tailscale` and then PowerShell's `Get-NetIPAddress` with no timeout; `Service::stop` joins that thread, and the app calls it on the main thread when the operator toggles the page, changes the port or turns control off, so the window and the output can freeze for the length of a PowerShell start.
- **Work:** none left.
- **Acceptance:** `service` tests: a stable address gives at most one resolve in five minutes; with a resolver that sleeps 3 s, `stop()` returns within 100 ms.

### L-26 A paired phone's socket aborted once in a test
- **Status:** Done (#377, D1143, D1159, 2026-12-21). **Cause:** on Windows, bytes that arrive at the moment a socket's read timeout runs out are taken off the socket and `recv` fails with os error 997; the server took that for a dead socket and ended the session, and the phone's next send failed with 10053. **Proven:** outside our code (12 of 12 connections lost within 22 s) and against the server itself with a 1 ms tick (2 of 8 sessions, 997 in the server's log and 10053 at the client; none of 8 with the fix). UDP has the same race with no error, so OSC lost messages. **Not proven:** that it is what happened in the CI run below, whose server log was never captured; the error, the platform and the timing match. Seen once: run 50890636777, attempt 1, Windows job, `strobe-remote` `a_paired_client_over_its_rate_is_told_busy_and_stays_connected` failed 0.62 s in with a bare `os error 10053`; the rerun of the same commit passed. Which call failed is not known.
- **Priority and effort:** P3, S.
- **Evidence:** every way the server ends a paired session was read and none was found that fits (a paired client over its rate gets `busy`, never a close; a stalled sender's burst is pinned by `a_paired_client_that_catches_up_after_a_stall_is_busy_not_dropped`); about 1,200 runs of the test and 48 of the whole binary under CPU load on Windows did not reproduce it. It may be the runner's TCP stack, or a path not yet seen.
- **Work:** none left. Every timed read goes through `strobe-net`, and `strobe_conventions::timed_reads` fails the build for one that does not. The `Ws` helper in `tests/server.rs` still names who closed the socket, should it recur.
- **Acceptance:** met by `strobe-net`'s two race tests, which fail on Windows without the fix.


## Epic W — The website's shader sandbox

### W-01 Sandbox parity with the app
- **Status:** Done in code, 2026-12-10: both Work lines (D554; D840-D842). What stays app-only is below, each part by design.
  - **Pictures.** `IMAGES` pictures are files the visitor adds (Add image), uploaded by `ScenePlayer::replace_image` through the same decode and upload as a file from a scene folder. The zip keeps them all; a share link and the browser's storage keep them while they come to 48 KB in all, and Share names the ones it left out. A picture the scene names but the page lacks reads black and is named under the editor.
  - **Includes.** `#include` resolves against the scene's own files (`include::expand_files`).
  - **`textureFinalPass`.** It gets the app's asynchronous 64x36 readback (D162). On WebGL2 the read is `getBufferSubData` after the fence. The page sends it to the worker with each frame.
  - **Presets.** They are `presets/<name>.json` files, saved and applied by `strobe_scene::preset`, with `default` applied when a scene opens. They travel in the zip and the link.
  - **Evidence.** strobe-web's native tests check that the corpus gate's `media-image` and `include-file` fixtures draw byte for byte what the app's `SceneFolder::load` and `ScenePlayer` draw. Playwright (`tests/e2e/play-parity.spec.ts`) runs an include, an added picture, a textureFinalPass script and a preset in Chromium.
  - **Generate controls (D558).** The button in `/play`, with progress, Cancel, the app's review (keep or drop, rename, re-range, effect, audio ideas) and Undo. `strobe_autocontrol::Job` runs the pipeline one step per animation frame, and the scene keeps playing. Accepted controls are an edit in the editor, so they autosave, share and export. Native tests compare it with the app's `generate`; Playwright (`tests/e2e/play-generate.spec.ts`) runs it in Chromium.
  - **Cube maps and a still `MEDIA` picture (D564, 2026-11-07).** Their pictures are files the visitor adds, as `IMAGES` are (Add image takes several at once, for six faces), cut and checked by the app's own `cubemap_from_bytes` and uploaded by `ScenePlayer::replace_cubemap`, or decoded and uploaded at once with no thread by `ScenePlayer::replace_media_still`. strobe-web's `cube-faces` and `media-still` fixtures draw byte for byte what the app draws from the folder (headless GLES); Playwright adds them in Chromium.
  - **The Shadertoy audio texture (D577, 2026-12-01).** Live audio uploads the analyser's browser-matched bytes, as the app's capture does. Synthetic and silent leave the texture to the player's resample of the spectrum, and silence reads 0 and 128 as on Shadertoy. A strobe-web test requires the app's picture byte for byte for the same tone (headless GLES). The same change fixed the app: with no device or after a fallback from capture, Shadertoy imports saw a silent or frozen texture while every other input moved.
  - **Pointer, canvas limit, review (2026-12-02).** A scene that pins its size gets the pointer through its letterbox, as the app maps the window's (`sandbox::canvas_mouse`); a canvas larger than the driver's texture limit renders at the largest size of the same shape and is letterboxed (`sandbox::fit_size`); silence no longer allocates each frame; a script uniform of a size the player cannot declare is refused rather than dropped (strobe-web's native tests).
  - **Generate controls with cube maps and a still `MEDIA` picture (D840, 2026-12-10).** `strobe_autocontrol::Job::with_pictures` takes the page's `IMAGES`, cube faces and `MEDIA` still (`pictures_from`), uploaded through the player's own paths. A rig now waits for the scene's own `MEDIA` before its first probe, which also fixes the app: its measurement of a `MEDIA` scene depended on the disk's speed. strobe-web's `generate_measures_cube_faces_and_a_media_still_as_the_app_does` requires the app's candidates, scores, names, fidelity and audio ideas on the `cube-faces` and `media-zoom` fixtures (headless GLES).
  - **Meta controls (D841, 2026-12-10).**
    - The sandbox runs the app's meta stage in the app's order: reactivity and audio speed on the live analyser, Transition, Fit or Fill, then the app's post stage.
    - A Meta section under the controls draws it. Presets save and apply the meta channel, and their media channel shows an added picture behind `syn_Media` (`ScenePlayer::choose_media_still`).
    - A script reaches the bank by `meta/` or `bank: "meta"`.
    - Evidence: strobe-web's native tests compare byte for byte with a mirror of the app's session and post stage (headless GLES). Playwright (`tests/e2e/play-meta.spec.ts`) runs the panel, a preset, a script and a media preset in Chromium.
  - **A restore that presses no bang (D842, 2026-12-10).** On a lost context the engine drops only what was on the GPU (`Sandbox::lose`) and draws on the context that comes back (`rebind`). Compiling the scene again carries its control bank whole: values, smoothing, speed positions and bang counts, with nothing pressed. A native test requires the frames of an uninterrupted sandbox, and shows the old replay does not give them. `play-context.spec.ts` keeps a bang counter's count through `WEBGL_lose_context` in Chromium.
  - **App-only by design:**
    - A `MEDIA` folder (an image sequence) is named as app-only in the page (D564).
    - lygia and hg_sdf resolve only when the scene holds those files, since the browser has no library path (D554).
- **Work:** done. Seeing it in browsers other than Chromium is W-02's.
- **Acceptance:**
  - A scene with an image input and one with an include play the same in the sandbox and the app: met on llvmpipe's GLES (D554).
  - `C-04`'s textureFinalPass scene answers in the browser: met in Chromium (D554).
  - A cube-map scene and a `MEDIA` scene play in the browser: met for a still on llvmpipe's GLES and in Chromium (D564).
  - The meta stage, Generate controls with every picture, and a context restore match the app: met on llvmpipe's GLES and in Chromium (D840-D842).

### W-05 A share link is bounded like an upload
- **Status:** Done (#277, D951, 2026-12-18; review 2026-12-18). Fragments inflate with a bound; `parseScene` refuses a scene over the Worker's budget (256 KB, 16 files, 48 KB of pictures); the visitor's own storage keeps the zip's limits.
- **Priority and effort:** P2, S.
- **Evidence:** `site/src/lib/play/files.ts` `decodeShare` inflates a `#s=` fragment with the unbounded `inflate`, while the bounded `inflateWithin` serves only the zip import, and `parseScene` has no limits on files or bytes; the Worker's limits (256 KB, 16 files, 48 KB of pictures) do not apply to a fragment or to stored scenes. A small link that inflates to gigabytes takes the tab down on open.
- **Work:** none left.
- **Acceptance:** a vitest that a fragment of 100 MB of zeros is refused quickly and an oversize scene is refused by `parseScene`.

### W-06 Opening a shared link does not overwrite the visitor's own scene
- **Status:** Done (#277, D951, 2026-12-18; review 2026-12-18). A scene from an address is not stored until the visitor edits or opens something, so a friend's `/s/<id>` no longer replaces autosaved work.
- **Priority and effort:** P1, S.
- **Evidence:** `PlayApp.tsx` loads a shared scene (`/s/<id>`, `#s=` or `?scene=`) in place of the stored one, and its autosave effect stores the scene on the first render, before any edit: an hour of autosaved work is replaced by a friend's link, with no way back.
- **Work:** none left.
- **Acceptance:** a Playwright test: seed the stored scene A, open a mocked `/s/<id>`, reload `/play/`, and A is back.

### W-07 The sandbox says when the engine stopped, and does not loop on a scene that kills the GPU
- **Status:** Done (#277, D952, 2026-12-18; review 2026-12-18). A throwing frame stops the loop and shows "The engine stopped"; `error.tsx` and `global-error.tsx`; a second context loss in ten seconds, or a compile that never came back, holds the scene with Run again and Open blank.
- **Priority and effort:** P2, M.
- **Evidence:** `PlayApp.tsx`'s frame callback queues the next frame first and calls into the engine with no try: after a wasm trap (the engine is built to abort on panic) every frame throws, the canvas is frozen and only the console says so; the site has no error boundary. The scene is stored before it compiles, and the context-loss handler recompiles the current scene on every restore with no count, so a scene that makes the browser kill the context is retried on each restore and again on each reload.
- **Work:** none left.
- **Acceptance:** Playwright: a patched `frame` that throws shows the panel; three forced context losses in a row end on the blank scene with a notice, and a reload after a crash flag does not auto-run.

### W-08 A shared scene's script cannot use the network, and the site sends a content policy
- **Status:** Done (#277, D952, 2026-12-18; review 2026-12-18). The script host loses fetch, XHR, WebSocket, importScripts, indexedDB and the rest before any script runs and is a file (`/generated/script-worker.js`) with its own policy; pages carry a per-page CSP meta with script hashes (`scripts/csp.mjs`); HSTS, Permissions-Policy and `nosniff` on the Worker's answers. Since: the same policy had blocked the audio worklet, so the microphone and audio files did not work in `/play` until #388; D1169 (#400) makes every browser test fail on a violation and stops a scene's own `postMessage` from taking the page down. One very large message is still W-11.
- **Priority and effort:** P2, M.
- **Evidence:** `site/src/lib/play/script-worker.ts` evaluates a scene's `script.js` in a Blob worker that still has `fetch`, `XMLHttpRequest`, `WebSocket`, `importScripts` and `indexedDB`, and the page starts it on load for a shared link. Opening a link can therefore call any host (the visitor's address and browser) and post to the site's own share and read-image routes from the visitor's address. The visitor's stored API keys are out of a worker's reach. `site/public/_headers` sets no Content-Security-Policy, Permissions-Policy or HSTS, and the Worker's own JSON and card answers lack `nosniff`.
- **Work:** none left.
- **Acceptance:** a vitest that `typeof fetch` inside the worker is `undefined`; a Playwright test that a link whose script calls `fetch("/api/share")` makes no request; an e2e check of the headers on `/play/` and on a scene's API answer.

### W-09 Worker and audio loose ends
- **Status:** Done (#277, D953, 2026-12-18; review 2026-12-18). `read-image` uses `readBounded` and checks the JPEG signature; a failing audio tap stops the tracks and closes the context; the shared page's title is the scene's; the deploy workflow skips pre-releases; preview URLs off.
- **Priority and effort:** P3, S each.
- **Evidence:** `site/worker/read-image.ts` checks `Content-Length` and then reads the whole body, so a chunked upload is unbounded where the share route uses `readBounded`. `site/src/lib/play/audio.ts` `openMicrophone` and `openFile` do not stop the stream, the context or the object URL when the audio tap fails after permission was given, leaving the browser's recording mark on. The shared page's `<title>` stays generic (only the card tags are rewritten). `deploy-site.yml` runs on any published release, pre-releases included, and a preview upload shares the production bucket and AI binding.
- **Work:** none left.
- **Acceptance:** unit tests: a streamed 1 MB body without a length gets 413; a failing tap calls `track.stop`; the shared page's title is the scene's; `actionlint` passes and a pre-release is skipped.

### W-11 One very large message from a shared scene's script is not measured before it arrives
- **Status:** Done (D1181, 2026-12-22). There is a bound: the host keeps `postMessage` out of the script's reach, sends its own answers as text of at most 2,000,000 characters, one for each message from the page, and keeps uncaught errors in the worker. The script can still fill its own worker's memory, as any page can.
- **Priority and effort:** P3, S.
- **Evidence:** a scene's script can call `postMessage` itself, and the message is copied into the page before `readFromWorker` can measure it, so a script can still spend the page's memory once, up to what one message holds. After that it is stopped.
- **Work:** none left.
- **Acceptance:** met by the hostile specs in `play-hostile.spec.ts` and `script-worker.test.ts`.


## Epic G — Graphics backend research

### G-01 Machine-readable shader compatibility report
- **Status:** Done (D195): `cargo xtask corpus` writes `report.json` with the driver each dialect ran on, one record per scene and dialect (status, categorised cause, first error line, compile, first-frame and per-frame times, black/white flags, an FNV-1a checksum of the final frame) and a derived `report.md`. `tests/corpus.rs` runs a working, a broken, a scripted, a bad-JSON, a throwing and a blank scene through it on CI's headless context in both dialects, so a deliberately broken shader is caught and categorised in CI. Run on TORNADO over the real corpus (T6, T18) and on the T480 over the library (Task 30: 12 of 12 in both dialects). The Shadertoy fixtures go through it too (2026-11-05): `tests/corpus.rs` `shadertoy_fixtures_convert_and_pass_the_harness_in_both_dialects` converts every converter fixture as an import does and requires an `ok` record with a frame in both dialects. Nothing left in code; the owner's own shaders on NVIDIA are STATUS_AUDIT's.
- **Work:** compile/render the current scene library, Shadertoy fixtures, Synesthesia corpus and owner-supplied shaders; record backend/compiler, compile result, image checksum, frame time and categorized failure; run on llvmpipe CI, T480 and TORNADO.
- **Acceptance:** deterministic report format, a deliberately broken shader is detected in CI, and unsupported shaders are categorized rather than omitted silently.

### G-02 Renderer seam design
- **Status:** Done as a contract (D255): [RENDERER_SEAM.md](../RENDERER_SEAM.md) lists what a backend must provide at each stage and where GL leaks into the app today. No trait or code moved: the GL path and its benchmarks are unchanged, and the trait waits for a second implementation (G-04).
- **Work:** define only the scene/pass-boundary contract required for device/context creation, scene preparation, frame render, resize, diagnostics, timing and device-loss recovery; keep GL implementation and GL 3.3 floor intact.
- **Acceptance:** current GL path remains behaviourally unchanged and benchmark baselines are comparable; no per-frame allocation or synchronous readback introduced.

### G-03 wgpu/Naga versus direct GLSL-to-SPIR-V spike
- **Status:** Done, with a written go/no-go (D255, `docs/research/g03-frontends/README.md`), on 26 scenes and 51 pass sources:
  - **naga: no-go.** Its GLSL front end has no combined samplers, and its SPIR-V front end fails on loading them, so 0 of 51 pass the GLSL route and only the 11 passes that sample no texture pass the SPIR-V one.
  - **glslang -> SPIR-V -> SPIRV-Cross: viable as a front end.** 51 of 51 to GL SPIR-V, 50 of 51 to Vulkan SPIR-V, and HLSL and MSL from all 50.

  Not measured, because no second renderer exists: image fidelity and frame time on another API.
  - **Full corpus done (D292, 2026-10-15):** 120 scenes and 288 passes, the owner's 90 Synesthesia scenes included. naga's GLSL input takes 0 of 288. glslang takes all 227 corpus passes, and SPIRV-Cross writes HLSL and MSL for every one. naga 30.0.1 is still the newest. Splitting samplers in SPIR-V first lets naga take 60 of 60 library passes but only 56 of 227 corpus passes.
- **Work:** run both candidates over the exact same corpus; report GLSL construct failures, image fidelity, load/compile time, frame time, binary size, dependency and maintenance cost; include Vulkan and platform path considerations for DX12/Metal/MoltenVK.
- **Acceptance:** written go/no-go based on corpus results; no production backend enabled by default until the full compatibility and hardware matrix passes.

### G-05 ANGLE's Vulkan backend on real GPUs
- **Status:** **Done (2026-12-20, LIGHTNING, RX 580; every acceptance line met).** Built; run on a GPU (D485): on TORNADO (GTX 1080 Ti, driver 582.78) `strobe-bench --context window --gl angle-vulkan` rendered the 17 library scenes with images matching ANGLE-D3D11 and frame times within run-to-run noise of it (BENCHMARKS.md, 2026-10-26). It starts only with Electron's `vulkan-1.dll` beside ANGLE, which the release now ships. Before that: CPU Vulkan in a container (D292, [archive/angle-backends.md](../archive/angle-backends.md)). **The T480 (2026-10-27, Task 47):** `ANGLE (Intel, Vulkan 1.2.196 (Intel(R) UHD Graphics 620 ...))`, OpenGL ES 3.1, started first time with the fetched loader; the library 17/17 with the same pass list as ANGLE-D3D11 and no blank frames; frame times beside D3D11's except `12-silicon-atlas` (51.8 ms against 41.4). Vulkan defers pipeline work from link to the first draw: `12-silicon-atlas` links in 28 ms and draws its first frame in 413 ms, against 5453 ms and 5.5 ms on D3D11, so its compile-plus-first-frame is about a twelfth of D3D11's there (see G-08). **LIGHTNING (2026-12-20, build `dae97385`, ANGLE m159 with the shipped Vulkan loader, `ANGLE (AMD, Vulkan 1.3.260 (Radeon RX 580 Series ...), AMD proprietary driver-2.0.279)`, ES 3.1):** the owner's corpus on Vulkan 90/90 with the same pass list as ANGLE-D3D11 (and native), the library 26/26; `strobe-bench` at 1280x720, three runs, order rotated: sum of the 26 mean frame times 22.2 ms native, 22.3 D3D11, 22.4 Vulkan, compile 0.30 s on Vulkan against 6.79 s on D3D11 (`12-silicon-atlas` 7 ms against 1,777 ms) and first frames no slower; a 30-minute soak with 120 scene changes: 59.0 fps in all 30 windows, 1 missed refresh at launch, memory flat, no WARN (output hidden). The written verdict (BENCHMARKS.md, 2026-12-20): not before D3D11; offer it as an explicit choice and at most a third step; the evidence is thin on one GPU, a hidden output, warm driver caches and no GPU-reset run. **The finding of that run is fixed (D1065, #324):** two library scenes with feedback drew a different last frame on Vulkan, because a pass could read the pass before it too early. Strobe now flushes between passes there, and `13-chromatic-rise` went from 15.5% to 0.029% from ANGLE-D3D11, `25-ink-bloom` from 2.7% to 0.002%. Where the fault lies, and other machines, is G-17.
- **Work:** on the T480 and TORNADO, with the DLLs the release ships plus Electron's `vulkan-1.dll` (or the driver's own in `System32`), set `ANGLE_DEFAULT_PLATFORM=vulkan` and run `strobe-bench --context window --gl angle` and `strobe-corpus --context window --dialect gles`. Compare each with ANGLE-D3D11 and native GL: images, frame times, compile times, and a 30-minute soak.
- **Acceptance:** the renderer string names Vulkan, and the corpus matches ANGLE-D3D11's pass list. The frame times are recorded in BENCHMARKS.md, and a written verdict says whether Vulkan should ever be the fallback before D3D11.

### G-06 Choose ANGLE's backend from `--gl`
- **Status:** Done (D485): `--gl angle-d3d11 | angle-vulkan | angle-gl | angle-metal` in the app, bench, autocontrol and corpus, through `ANGLE_DEFAULT_PLATFORM` set before any thread, with the renderer string checked afterwards so a backend ANGLE lacks fails with a message instead of a quiet fall-back. Checked on TORNADO: D3D11, Vulkan and GL start, Metal is refused. The extension-string check of the work list is replaced by that renderer check, which also catches a backend that is advertised but does not start.
- **Work:**
  - `--gl angle-d3d11 | angle-vulkan | angle-gl | angle-metal` (with `angle` keeping today's default), shown in the diagnostics line.
  - Each choice is offered only when ANGLE's client-extension string advertises it (`EGL_ANGLE_platform_angle_vulkan`, `_metal`, `_d3d`).
  - The type is passed as `EGL_PLATFORM_ANGLE_TYPE_ANGLE`, either through a glutin patch (preferred, upstreamable: display attributes for the ANGLE platform) or through the environment variable, set by a leaf wrapper in `gl/` before any thread starts.
  - D66's fail-over order stays native, then ANGLE's default.
- **Acceptance:** each choice starts or fails with a message naming what is missing. The bench and corpus accept the same flag. Nothing changes when the flag is absent.

### G-09 Float targets are filtered only where the driver can, and a missing float pass is said
- **Status:** Done (#262, D908, 2026-12-18; review 2026-12-18). `Caps::full_float_filter` (from `OES_texture_float_linear` on ES): a filtered full-precision pass falls back to RGBA16F without it, and a `FLOAT` pass on a driver without float rendering adds a scene problem.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-gfx/src/caps.rs` enables RGBA32F on GLES when `EXT_color_buffer_float` is present and never looks for `OES_texture_float_linear`; `gl/mod.rs` gives every 2D target linear filtering. GLES 3.0 makes RGBA16F filterable but not RGBA32F, so a `FULL_PRECISION` pass on such a driver samples black with no error. On a context that cannot render floats at all (`color_buffer_half_float` alone), a `FLOAT` pass falls to 8-bit silently and a feedback simulation saturates, though `SceneReport.passes[].format` has the fact.
- **Work:** none left in code. The final GPU run under WSL did not happen (it could not start, HCS out of resources).
- **Acceptance:** a `FakeDriver` test in `caps.rs` for a GLES driver with float rendering and no float-linear extension, asserting the fallback; a test that a `FLOAT` pass on a driver without float rendering yields a warning.

### G-11 A bad media frame is reported once
- **Status:** Done (#262, D907, 2026-12-18; review 2026-12-18). `Mailbox::put` rejects a frame whose byte length does not match its size, so it is never the newest; the source reads as failed (black) and is reported once per good-to-bad change, and a GL upload error reports on that change only. A unit test with 100 bad frames gives one report and one more after a recovery and a second break.
- **Priority and effort:** P2, S.
- **Evidence:** `strobe-app/src/media.rs` `upload` returns an error when a live frame's dimensions do not match its bytes, `apply` raises a failure, and the frame loop asks the source again next frame, so a camera or share source stuck on a malformed frame writes an error line and bumps the store's count every frame for hours, and the scene keeps its last texture with no fallback.
- **Work:** none left.
- **Acceptance:** a unit test with a source that yields 100 malformed frames: one report; one more after it recovers and breaks again.

### G-12 Small per-frame and reload waste in the renderer
- **Status:** Done (#262, #276, #287, D908, D963, 2026-12-18 to 2026-12-19): `ScenePlayer::reallocate` replaces `resize` followed by `restart`, and the app's `revive()` calls it; the 1D audio textures update in place with `glTexSubImage1D`. `a_recovery_creates_each_target_once_not_twice` (render.rs, on `Gl::framebuffers_created`) shows `reallocate` makes as many framebuffers as a fresh player and fewer than `resize` plus `restart`, in both dialects; it runs in CI's Linux lane and master is green. `reallocate` is the recovery path, not the frame loop, so no frame time moves and no before-and-after figure is claimed; the ANGLE-against-native frame figures on the RX 580 are in BENCHMARKS.md's 2026-12-18 G-16 entry.
- **Priority and effort:** P3, S.
- **Evidence:** the app's `revive()` calls `resize`, which allocates and clears every target, then `restart`, which allocates them all again (twice the allocation after a recovery, at the moment the GPU is least healthy). The 1D audio textures are respecified with `glTexImage2D` each frame where the 2D path uses `glTexSubImage2D`.
- **Work:** none left.
- **Acceptance:** a test that counts framebuffer creations across a revive (the style of the state-query counter); bench figures before and after on ANGLE in BENCHMARKS.md.

### G-13 The four heaviest library scenes skip work they throw away
- **Status:** Done (#258, #276, #294, 2026-12-18 to 2026-12-19; review 2026-12-18): early-outs in `10-volume-clouds`, `12-silicon-atlas` and `22-vr-aurora-fjord` (1280x720, RX 580, native before to after: 12.77 to 6.12 ms, 2.56 to 1.30 ms and 2.41 to 1.70 ms; scenes 10 and 12 byte-identical in both dialects, 22 differs in one pixel by 1/255). **Scene 19** (#294): the nebula in a half-resolution float pass and a `mote_quality` control; at defaults the frame differs by at most 25/255 on 0.02% of pixels (a deliberate visual change to a VR scene, as the item said), RX 580 1080p native 4.42 to 2.72 ms; **T480** (d482184f): 720p 27.02 to 15.58 ms, 1080p 59.94 to 34.39 ms (29.1 fps). Scene 10 also has `light_taps` and 07 `sim_steps` (#294); `cargo xtask corpus` 22 of 22 ok in both dialects. Scenes 09, 20 and 21 are tagged heavy; no win was found in them. The scenes are still slow on the T480 (10 at 70.18 ms at 720p, below 30 fps even at its cheapest settings: that is G-16, not this item).
- **Priority and effort:** P1, M in all (S each).
- **Evidence:** `10-volume-clouds` evaluates five octaves of noise at every march step before testing the slab it multiplies by; returning when the slab is zero took it from 12.6 to 5.6 ms at 720p (28.0 to 12.6 ms at 1080p), pixel-identical. BENCHMARKS.md has it at about 210 ms a frame at 720p on the T480. `12-silicon-atlas` shades about 76 instances a pixel with only a bounding-circle test; culling on position took it from 2.52 to 0.47 ms at 720p with at most 1/255 difference, and its long `main` compiles in about 1.7 s on ANGLE. `22-vr-aurora-fjord`'s ribbon loop went from 2.37 to 1.59 ms with an early-out. `19-vr-orbital-nebula` (62 ms at 1080p on the T480) wants its nebula in a half-resolution pass and a quality control for its mote cells. No comparable win was found in 09, 20 or 21.
- **Work:** none left.
- **Acceptance:** `strobe-bench` at 720p and 1080p before and after in BENCHMARKS.md; `cargo xtask corpus` clean in both dialects; scene 10's frame hash unchanged and the others within 2/255 of the committed frames.

### G-14 Compiled programs are kept on disk between runs
- **Status:** Done (#274, D938, 2026-12-18; review 2026-12-18). `strobe_gfx::progcache`, `Gl::cached_program` and `store_program`: program binaries kept under `<data dir>/shader-cache`, keyed by vendor, renderer, version, dialect and sources, a 256 MiB cap, every failure falls back to source (`STROBE_NO_PROGRAM_CACHE` turns it off). `strobe-bench --cache`: native GL 1000 ms cold, 50 ms warm (5.0%); ANGLE D3D11 8596 ms to 382 ms (4.4%), on the RX 580. A corrupted file in the real app fell back and gave a byte-identical screenshot. The T480's warm total is not recorded.
- **Priority and effort:** P2, L.
- **Evidence:** `gl/mod.rs` compiles and links from source on every launch; there is no `glGetProgramBinary` path. BENCHMARKS.md has the T480 at 5.3 to 5.5 s for the library's 22 scenes on native GL per launch, and its ANGLE's own cache is in memory only. A playlist precompile repeats it for every cue.
- **Work:** none left (the T480 figure is listed in STATUS_AUDIT.md).
- **Acceptance:** `strobe-bench --cache` cold and warm compile totals in BENCHMARKS.md (a target of under 15% of cold); a render test that a corrupt cache file falls back to source with identical frames; the driver-query counter still at rest while a scene plays.


## Epic D — Documentation, evidence and maintainability

### D-03 Feature/compatibility matrix
- **Status:** Done: written, [COMPATIBILITY.md](../COMPATIBILITY.md), eleven sections, every row Supported, Degraded, Unsupported or Unverified with its evidence (127 rows on 2026-10-13, ten sections then; the website's `/play` sandbox is section 11). Keep it in step with STATUS_AUDIT.md, which wins on conflict.
- **Work:** publish supported/degraded/unsupported matrix for SSF, Shadertoy, scripts, media, GL/ANGLE, Windows release, MIDI/OSC and remote; include evidence and platform limitations.
- **Acceptance:** no feature is described as supported solely because a type or UI control exists; evidence links to fixtures or hardware logs.

### D-04 CI coverage and non-flaky hardware gates
- **Status:** Done. Skips are counted (D249): every GPU test that skips records it through `strobe_gfx::skip`, `cargo xtask ci` prints how many passed by skipping and why, and CI's Windows job writes the same to its summary. Coverage of the listed areas:
  - protocol: `strobe-remote` golden messages;
  - command semantics: `strobe-io` and `commands.rs`;
  - parser rewrites: `promote` and the converter;
  - importer security: path, size and host limits;
  - generated controls;
  - asset errors;
  - no runtime compiles: the show and playlist tests.

  The hardware gates stay manual, with their artifacts in `hardware/T480.md` and `TORNADO.md`. Left: nothing in code; a GPU runner would let the Windows job require a context.
- **Work:** ensure deterministic unit/integration tests cover protocol, command semantics, parser rewrites, importer security, generated controls, asset errors and no-runtime-compiles; keep hardware tests as explicit manual gates with artifacts.
- **Acceptance:** CI is reproducible; platform-only tests clearly report skip reasons; skipped Windows/GPU tests are not counted as passed.

### D-06 Benchmark coverage
- **Status:** Done (D496). The bench feeds `syn_Spectrum` (1024 texels) and `syn_LevelTrail` (256) from the synthetic track, `strobe_scene::synthetic::fill_textures`, as the app does without a device, and uploads them inside each timed frame; `results.md` says so. `--scales 1,0.75,0.5` renders every scene again at each scale and adds a table of mean frame time per scale and what the smallest saves; the GTX 1080 Ti run is in BENCHMARKS.md. Scripts still do not run, by design (D239).
- **The T480 sweep is done (2026-10-27, Task 46, BENCHMARKS.md):** every library scene pays for its pixels there, unlike on the 1080 Ti; 0.5 scale saves at least 22% and about 35% at the median, native and ANGLE-D3D11. `10-volume-clouds` is 210 ms a frame at 720p and still 57.6 ms at half scale, too heavy for Intel at any scale; `07-reaction-diffusion` does not move, because its simulation passes are `FIXED_SIZE` by design (D191).
- **The llvmpipe sweep is in CI (2026-11-05):** the `render` lane's desktop bench runs `--scales 1,0.5`, so each run's `bench-desktop` artifact carries the table. Nothing left.

### D-08 The user guide catches up with D878 and D879
- **Status:** Done (#270, D932, 2026-12-18; review 2026-12-18). The user guide's desktop-control passages describe the live preview and its switch (D878) and the self-reconnect with its reasons (D879); a Command line table lists the show flags, each checked against `cli.rs`.
- **Priority and effort:** P1, S.
- **Evidence:** `docs/USER_GUIDE.md`'s "Controlling it from another Strobe" still says the scene preview shows a placeholder on the controller and that a dropped session is reconnected by hand; since D878 the preview is live for a current host (the placeholder remains for an older one), and since D879 both ends say why a session ended and an approved controller reconnects by itself. The flags a show machine uses (`--render-scale`, `--no-midi`, `--blackout`, `--listen`, `--listen-port`, `--theme`, `--density`, `--no-texture-download`) are not in the guide.
- **Work:** none left.
- **Acceptance:** the guide matches `desktop.rs`'s messages; `cargo test -p strobe-conventions` passes.

### D-09 The register reads true from its first line
- **Status:** Done (#268, #270, and this sweep, D932, 2026-12-18; review 2026-12-18). The register's header counts and every item touched by #251 to #282 are reconciled against the code; ROADMAP and STATUS_AUDIT carry D872 to D876, D879, D880; Q16 is finished; the R-01 default-device run is in `hardware/AMD.md`.
- **Priority and effort:** P2, S.
- **Evidence:** in this file: the release-gates list and the "Suggested execution queue" predate the items since closed; I-08 sits under Epic P, after I-09; U-05 says "Settings > Keyboard" where the page is Shortcuts. ROADMAP.md and STATUS_AUDIT.md do not mention D872 to D876, D879 or D880. `docs/OPEN_QUESTIONS.md`'s Q16 ends mid-sentence. R-01's default-device run has no record in `docs/hardware/`.
- **Work:** none left.
- **Acceptance:** `cargo test -p strobe-conventions` passes; every open item appears in the queue or is marked as left out.

### D-10 `strobe-remote`'s README states its gaps
- **Status:** Done (#270, D932, 2026-12-18; review 2026-12-18). `strobe-remote`'s README has its "Status and known gaps", and `known_gaps` fails any crate README without the heading.
- **Priority and effort:** P2, S.
- **Evidence:** `crates/strobe-remote/README.md` has no "Status and known gaps" section, and `strobe_conventions::known_gaps` checks only the sections that exist, so the crate with the most open items (L-03 to L-07, L-11 to L-22) passes vacuously.
- **Work:** none left.
- **Acceptance:** the conventions test fails when the heading is removed from any crate README.

### D-11 A way into the docs
- **Status:** Done (#270, D932, 2026-12-18; review 2026-12-18). `docs/README.md` indexes every document, PLAN.md has a historical banner, and a conventions test fails for a `docs/*.md` not in the index.
- **Priority and effort:** P3, S.
- **Evidence:** `docs/` has no index; the table in `CLAUDE.md` leaves out twelve documents (the user guide, COMPATIBILITY, BUG_REPORTING and the hardware files among them); `docs/PLAN.md` does not say at its top that it is historical and that DECISIONS wins.
- **Work:** none left.
- **Acceptance:** the check fails for a new document that is not listed.

### D-12 The website's "In the next release" list is not in the release checklist
- **Status:** Done (2026-12-22). Step 7 of "Releasing" writes the next list; the old one goes with its release (D1196, #418).
- **Priority and effort:** P3, S.
- **Evidence:** the list in `site/src/app/roadmap/content.md` is written by hand. It hides itself when a newer release is published and then needs new content, and `CONTRIBUTING.md`'s "Releasing" steps do not mention it.
- **Work:** none left.
- **Acceptance:** `CONTRIBUTING.md` names the file in the release steps.

## Past reconciliations

How the register was checked against the code, up to 2026-12-22.

**Last reconciled:** 2026-12-22 (second pass), after #411 to #419 and #401, #403 and #409, which merged after the pass below (decisions D1167, D1170 and D1175 to D1181, D1195 and D1196; #420, #421 and #425 merged later and are not counted): R-07 is Built and its minimised output is checked with an NDI receiver on the RX 580 (#413, #417); R-23 is Done with its T480 runs recorded (#415); G-15 is In progress again, since the T480 froze for up to 35 s in the thumbnail pass, which #414 ended, and #416 ended the stops at the first draw of a scene new to the machine (ANGLE thumbnails and a heavy preview with #416's build are owed on the T480); P-28, P-30, M-13, W-11 and D-12 are Done and I-02 waits only for a person on X11 (#419); P-29 stays Open. #418 (the forge follows no redirect with a provider key, and the website's list of what the next release adds goes with that release) needs no item, #411 changed scene credits only and #412 is the pass below. Before that, 2026-12-22, after #363 to #410 (decisions D1128 to D1174 on master; R-07 was In progress for a silent GPU loss found on the T480 and is Built again with #403, #409 and #413, G-15 and W-10 are Built, P-03 is In progress, and R-23, P-28 to P-30, M-13, W-11 and D-12 are new; #401 has merged since, and R-23 is Done). Before that, 2026-12-21, after #354 to #362 (G-15's D1123 and its T480 run, #354 and #358, checked against the code: the pauses behind a show are under 40 ms cold or warm and the item stays In progress for the binary reads in `ScenePlayer::begin` and `prerender_one`; P-01 and P-02 as #356 and D1124 left them, with its three findings as items; R-07 and R-22 as #357, #361, D1125 and D1127 left them; scene 29, #359 and #360, D854 and D1126, needs no item; #362 is a dependency bump). Before that, 2026-12-20 (second pass), after #348 to #353 (G-15's D1117 to D1122, R-22's D1115, D1116 and D1120, the T480 runs of #352; U-17 and W-10 corrected against the code; #354 was open and is not counted). Before that, 2026-12-20, a status sweep against master d513a7b9 (merged PRs #283 to #308 and the T480 and LIGHTNING runs of 2026-12-19 and 2026-12-20; #307, #310 to #312 were open and are not counted; #309 merged): every item that was not Done was compared with its Acceptance and now says Done, Built (with a Left naming the machine, device or person) or Open (with the code still to write). Newly Done: R-14, R-16, R-19, G-10, U-32, U-33, U-34, I-03, I-04, I-06, I-08, I-09, P-08, P-09, C-05, G-01, G-12, G-13, D-03, D-04. R-07 records the RX 580 and the T480 separately. Before that, 2026-12-18, after the review's batches through #282 (#251 to #282, D881 to D974, checked against the code by grep and by the tests the entries name): 79 of the 97 review items are Done (code and tests, any hardware check an item still owes said in its entry) and 18 are In progress with what is left written in their Work line (R-14, R-16, R-19, U-13, U-17, U-32, C-13, I-10, M-11, L-19, L-20, L-22, W-10, G-10, G-12, G-13, G-15, G-16); none is untouched, and U-32 split into the Open U-33 and U-34 (D974). Most of the 19 wait on a real machine (the T480, a projector, two machines, a real window) rather than on code; 2026-12-18 earlier: the full app and UI review ([plan](../reviews/REVIEW_2026-12-18.md)) appended 97 items, each marked "review 2026-12-18" (R-11 to R-21, U-12 to U-32, C-09 to C-16, I-10 to I-16, P-10 to P-23, M-09 to M-12, L-12 to L-25, W-05 to W-10, G-09 to G-16, D-08 to D-11); the older entries, the gates and the queue were not re-read for it (D-09); 2026-12-16 against master after D859-D868 (G-08, M-08, U-10, U-11, W-03 and I-07 as their entries say); 2026-12-11 after v0.6.0 (R-03 and D-07 for its release-candidate runs, L-04 for D856, I-02 for D857); 2026-12-05 against master after D700-D715 (P-06's remote half, C-07's wording, the execution queue's media line); 2026-12-01 against master after v0.5.1 (R-10 closed by D566, M-06 for D576, R-03 and D-07 for v0.5.0's release-candidate run); 2026-11-05 for R-09, D-06, G-01 and I-06; 2026-11-04 before v0.3.0, against the merged audit follow-ups (D533-D545), the website's deploy (D525) and D540 (R-03, R-05, R-09, W-01, W-03 and D-07 updated), with commit hashes moved to master's rewritten history; 2026-10-27 against the T480's Tasks 46-50 (R-03, R-04, C-02, I-05, G-05, D-06 updated; G-08 and R-09 added), for L-09 (D502) and for D-05 (D497); 2026-10-26 against every crate README's "Status and known gaps" (D490: C-07, I-06, D-05, D-06, R-07 and R-08 added, M-05 and R-03 updated), and C-01, C-08 and I-05 against Synesthesia 1.25.4 (TORNADO T25, D492), after G-05 and G-06 (D485) and scene transitions (D489); the UI items reflect D464-D484 in ROADMAP.md and UI_REVIEW.md.
