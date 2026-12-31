# Strobe status and gap audit

[↑ Docs index](README.md)

_Last reconciled: 2026-12-22 for #363 to #410 (the section before the regression traps, and the rows it corrects); 2026-12-21 for #354 to #362 (the G-15 row and the audio-structure line); 2026-12-20 for #348 to #353 (the G-15 rows and the W-10 row); 2026-12-18 for the review's first batches (#251 to #267, the section after P2, below); 2026-12-18 for D872-D876, D879 and D880 (the entries after the phone page, below); 2026-12-16 for D859-D868's entries (the playlist precompile, below); 2026-12-05 for D700-D715's entries; 2026-10-13 against the current roadmap and the comprehensive
[implementation backlog](IMPLEMENTATION_BACKLOG.md). The evidence entries below retain their original dates and machine context; do not interpret this reconciliation date as a fresh rerun of every test._

This is an implementation handoff, not a claim that every platform path
is verified. "Implemented" means the code is merged and tested in CI.
Hardware-dependent behaviour stays gated on the evidence listed here.
Ticked items cite where the evidence is. [ROADMAP.md](ROADMAP.md) carries
the short priority order; [IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md)
tracks every known unfinished implementation and validation task across the project.

## Current baseline

- [x] The phone page as an app (2026-12-09, D763-D766), on LIGHTNING in a
  desktop browser at phone size (375x812, and 812x375 landscape). Against a
  release-fast build on loopback with the example playlist: the page
  authenticated, the Cues tab listed the playlist's eleven cues under their
  sections with the current cue marked, Scenes loaded `03-kaleido-tunnel`
  (answered "Done", the name and next scene followed), the output preview
  updated 14 times in 3 s, and the Master fader dimmed the output, as the
  preview showed. Stats showed the host's sample. Against a mock older host
  the page fell back to the Show tab alone. `tests/server.rs` covers the
  show surface, acts, the preview and the perf feed over real sockets.
- [ ] The same on Android Chrome and iOS Safari over Wi-Fi, against a host
  that is not this computer (L-06, L-07).
- [ ] The preview's cost: the T480's `perf:` line with a phone on the Show
  tab against the same minute with none (D765).

- [x] Desktop sessions say how they ended, and an approved controller comes
  back by itself (2026-12-17, D879). Evidence: `client::tests` (every
  socket error to its kind and sentence, a cut socket on loopback),
  `session::tests` (the end text for each `End`), `strobe_diag::filter`
  (info with one crate at debug) and an app test in which a cut socket
  returns with no approval and a revoked pairing asks again. Not verified:
  the cause of the two drops on the T480 to LIGHTNING run (about 112 s and
  142 s in); the next run will name it (L-11, L-20).
- [x] The desktop paint stream gives up where it cannot go on and bounds
  what the controller holds (2026-12-17, D874). Evidence: the stream's
  tests in `strobe-app` (`desktop::paint`) and `strobe-remote`.
- [x] Auto-controls type script uniforms from their definition and the
  GLSL's use of the name (D872), and measure a scene's own noise from four
  renders, refusing one whose renders disagree (D875). Evidence: the
  engine's unit tests with invented fixtures; the owner's private corpus
  of 90 scenes on the RX 580 (8 refused before D872; one non-deterministic
  scene found for D875). The scenes stay private.
- [x] The phone controller's feedback toast lays over the top bar (2026-12-17,
  D873); the two UI sweeps (D876, D880) are checked by `--screenshot`
  pictures on LIGHTNING, not by a test.
- [x] Full desktop remote implementation (2026-10-13, D275) is wired into
  Settings > Remote and the ordinary host egui pass. Evidence:
  `desktop::tests::native_controller_pairs_decodes_edits_host_files_and_reconnects_in_memory`
  exercises native pairing, JPEG decoding, host text-widget editing, the
  existing editor's save/backup path and credential rotation on reconnect.
  `strobe-remote/tests/server.rs` verifies opt-in, separately approved desktop
  scope, refusal of old/rotated phone tokens, exclusive control, clipboard,
  revocation and listener shutdown over real loopback sockets. Desktop bridge
  tests verify finite/bounded input and overflow releases; viewer tests verify
  Tab forwarding, local keyboard exit, Unicode paste and input reset.
  Native RX 580 GL renders of the connection form (900x700, 427x533) and
  network-fed viewer (1440x900, 640x480, 427x533) are in
  `target/desktop-remote-qa/`; inspected with no layout overflow. This is a
  loopback host fixture, not a claim of two physical machines tested.
  Final `cargo xtask ci` passed fmt, workspace all-feature clippy/tests,
  cargo-deny, changelog and brand (`target/desktop-remote-ci.log`); explicit
  full-workspace MSVC-target clippy passed (`target/desktop-remote-windows.log`).
  108 GPU tests passed by skipping unavailable EGL/headless contexts; the
  native GL fixtures provide separate render evidence.
  A separate optimized `target/release/strobe-desktop-control.exe` was built
  from the same app entry point because the existing `strobe.exe` is running
  and locked. Its Windows startup/screenshot smoke test exited successfully
  and wrote `target/desktop-remote-smoke-control.png` and
  `target/desktop-remote-smoke-output.png`. This local test
  build is not a packaged release; the original running processes were left
  untouched.
  PR integration was repeated against upstream `3b3844c` on 2026-10-14:
  `cargo xtask ci` and the explicit all-workspace Windows-target clippy
  passed (`target/desktop-remote-pr-ci.log`,
  `target/desktop-remote-pr-windows.log`). New rustls advisories required a
  compatible lockfile patch from 0.23.45 to 0.23.46; no advisory was ignored.
  Fresh before/after thirteen-scene GPU timings are in BENCHMARKS.md.
  Committed visual fixtures: `docs/images/perform/desktop-remote-host-900x700.png`
  and `desktop-remote-viewer-1440x900.png` (native loopback fixture captures).
- [x] Full desktop remote review hardening (2026-10-14, D275). Evidence, all
  on loopback in the Linux container: `clients::tests::a_desktop_grant_is_never_saved_and_ends_with_the_switch`;
  `tests/server.rs` `desktop_input_reaches_the_app_only_from_the_lease_holder`,
  `desktop_input_is_bounded_and_validated_before_the_app_sees_it` and
  `switching_desktop_access_off_ends_desktop_pairings_and_spares_phones`;
  `lib::tests::desktop_messages_read_and_write_byte_for_byte`;
  `desktop::tests::a_remote_pass_cannot_widen_who_reaches_this_computer` and
  `leaving_a_desktop_never_blocks_the_frame_loop`. The asynchronous capture
  readback is not exercised by any test: the headless context has no default
  framebuffer.
- [x] Desktop viewer polish after the first two-machine test (2026-10-15,
  D286). Evidence, Linux container: `desktop::tests::a_dropped_viewer_keeps_showing_the_last_image_dimmed`,
  `a_waiting_viewer_shows_elapsed_time_a_hint_and_a_way_out`,
  `an_unapproved_connection_gives_up_and_says_so` (real socket; the host
  withdraws the request because the worker closes its socket),
  `input_that_cannot_reach_the_host_ends_the_connection`,
  `a_blank_code_after_the_host_forgot_us_asks_for_a_new_one` (real socket),
  `a_failed_connection_offers_reconnect_only_when_a_pairing_is_held`;
  `lan::tests::only_authenticated_clients_count_as_connected` and the refused
  socket assertions in `tests/server.rs`; shell tests
  `every_viewer_state_fits_every_size_without_text_over_text`,
  `the_palette_opens_the_connect_form_from_its_own_entry` and
  `the_connect_form_is_its_own_section_with_a_hint_not_a_value`; viewer
  screenshots from `STROBE_UI_SHOTS` on llvmpipe. Not re-run on the T480 and
  RX 580 pair.

- [x] Venue mode, host and protocol (2026-10-15, D288). Evidence, all on
  loopback in the Linux container: `trust::tests` (RFC 4231 vectors, an
  independent protocol vector, wrong secret/host/controller/nonce, single use
  and expiry, file parser, no overwrite and no write through a symlink, mode
  0600, loose-permission refusal, limiter backoff, global trip and bound);
  `clients::tests::a_trusted_pairing_is_in_memory_only_listed_replaced_and_revocable`;
  `lib::tests::trust_messages_read_and_write_byte_for_byte_and_are_validated`;
  `tests/server.rs` `a_controller_that_proves_the_trust_file_pairs_with_no_approval`,
  `neither_the_secret_nor_its_proof_is_on_the_wire_or_in_the_log`,
  `a_wrong_secret_a_wrong_controller_or_a_wrong_host_is_refused`,
  `a_replayed_response_is_refused_because_each_nonce_answers_once`,
  `trusted_pairing_is_refused_without_a_trust_file_or_with_desktop_control_off`,
  `the_kill_switch_ends_a_trusted_session_and_stops_new_ones`,
  `the_operator_can_revoke_a_trusted_controller_for_the_run`,
  `a_controller_that_reconnects_takes_back_its_own_lease`,
  `failed_proofs_back_off_per_address_and_then_recover`,
  `phone_pairing_is_unaffected_by_a_trust_file`,
  `version_one_traffic_is_byte_for_byte_what_it_was`; `venue::tests` and
  `cli::tests::venue_mode_flags_need_the_remote_and_are_off_by_default`.
- [x] Venue mode, controller side (2026-10-15, D294). Evidence, all on
  loopback in the Linux container: `trusted::tests`
  (`the_proof_is_the_protocols_published_vector`,
  `the_host_accepts_what_the_handshake_makes_and_only_for_the_host_dialled`,
  `a_challenge_nobody_asked_for_is_refused_and_so_is_a_second`,
  `the_retry_schedule_doubles_to_fifteen_seconds_and_stays_there`,
  `a_controller_id_is_valid_and_survives_odd_computer_names`);
  `trust::tests::a_generated_controller_id_is_always_valid_and_keeps_the_name_readable`;
  `desktop::tests` with a real host:
  `a_trusted_controller_connects_with_no_approval_and_keeps_the_secret_to_itself`,
  `the_wrong_trust_file_is_refused_once_and_says_why_without_retrying`,
  `a_trusted_controller_finds_a_restarted_host_by_itself_and_takes_its_lease_back`,
  `disconnect_stops_the_retrying`,
  `a_trusted_controller_shut_out_of_the_lease_backs_off_rather_than_hammering`,
  `the_kill_switch_is_retried_once_and_then_refused`,
  `a_challenge_nobody_asked_for_is_not_signed_and_ends_the_connection`,
  `the_viewer_says_reconnecting_with_the_attempt_and_keeps_the_last_image`,
  `the_form_remembers_a_path_and_a_launch_with_control_decides_the_first_action`;
  `cli::tests::control_names_a_host_and_takes_the_trust_file_for_the_laptop`;
  `shell_tests::the_connect_form_asks_for_approval_or_proves_a_trust_file_and_never_wants_a_code`.
- [x] Venue mode on loopback on a real Windows machine (2026-10-15, JaJa
  mini PC, MINIPC.md M6): trusted pairing with no approval, the viewer shows
  the host UI, and after a host kill the controller shows "Reconnecting..."
  and re-pairs by itself 13 s later.
- [ ] Venue mode, on two physical machines: a laptop controlling a show
  machine over Wi-Fi, a Wi-Fi drop while connected (do the retries land
  within the 15 s cap on a real network, and is the lease taken back?),
  Disconnect while reconnecting (untested), the controller's file
  permissions on Windows, and a four-hour soak. A Windows host reading a
  trust file from the user profile is covered by M6. Also unverified on
  hardware: the remote moving off a self-assigned `169.254.x.x` address once
  DHCP answers (D461), which assumes Windows reports a dropped address as
  not available.
- [x] Remote and venue-mode bug sweep before the two-machine test
  (2026-10-21, D460-D463). Evidence, all on loopback in the Linux container:
  `tests/server.rs`
  `a_command_the_phone_was_told_is_busy_is_not_run_when_the_app_catches_up`
  and `bridge::tests::a_command_the_app_took_is_answered_truly_even_past_the_timeout`
  (D460); `lan::tests::a_listener_whose_chosen_address_went_away_moves_to_the_new_one`
  and `net::tests::an_address_this_machine_does_not_have_is_told_apart`
  (D461); `lan::tests::the_control_window_does_not_wait_for_the_client_list_to_reach_the_disk`
  and `clients::tests::the_list_can_be_read_without_waiting_for_a_save`
  (D462); `cli::tests::a_relative_trust_file_is_kept_as_the_whole_path_it_named_at_launch`
  and `desktop::tests::a_trust_file_typed_as_a_relative_path_is_shown_and_remembered_whole`
  (D463). Each failed before its fix. Not a two-machine result: the item
  above stays open.
- [ ] Full desktop remote: two physical Strobe desktops over Wi-Fi, reconnect
  after loss/sleep, minimized host, a host control window covered by the
  fullscreen output (does it still redraw and capture?), the fenced capture
  readback on a real window (native GL and ANGLE), cross-DPI/zoom behavior on
  real monitors, a remote click on Settings' Approve refused with the banner,
  and T480 CPU/frame-time/memory soak remain unverified.
- [x] The control frame runs while Windows sends the control window no
  paints (2026-10-15, D290). Verified on the JaJa mini PC (MINIPC.md M5):
  `control window: no paint from Windows for 1217 ms (takeover 1)` at 3.5 s,
  about 119 driven redraws a minute all unpainted, playlist 14/14 in 5.4 s,
  59.9 fps, and `WM_CLOSE` to the control window closes cleanly. The laptop
  remote showing and operating the host on that machine is the two-machine
  item above. Built; the scheduling decision is unit-tested
  in the Linux container (`stats::tests::a_control_window_with_no_paints_is_run_by_the_loop_at_its_own_period`,
  `a_painted_control_window_is_never_driven_by_the_loop`,
  `a_blocked_loop_is_not_a_window_without_paints`,
  `the_loop_hands_back_only_to_a_prompt_paint`). No container reproduces
  Windows' paint order. Acceptance test, on the JaJa mini PC with the show
  launch: the log says `control window: no paint from Windows ... (D290)`,
  every later `perf:` line has a nonzero `control N redraws ... (... M unpainted)`
  with the output still at 60 fps, the playlist gets past 1 of 14, and the
  laptop's desktop remote shows and operates the host (MINIPC.md).

- [x] Chromatic Rise scene loads, compiles and renders on Windows RX 580
  native GL 3.3 and ANGLE GLES 3.0 at 1280x720 (2026-10-13).
  Evidence: `target/bench/chromatic-rise-final/results.md` and
  `target/bench/chromatic-rise-angle-final/results.md`, corresponding PNGs
  visually inspected; timings in BENCHMARKS.md. Exact reference fidelity,
  live audio tuning and older integrated-GPU performance remain unverified.
  `cargo xtask ci` passed the available gates on this Windows MSVC host:
  fmt, workspace all-feature clippy/tests, deny, changelog and brand;
  separate Windows cross-checks are redundant on this host. 108 headless
  GPU tests skipped for unavailable EGL contexts; actual shader rendering
  is evidenced by the native/ANGLE window-context benchmarks above.
  The scene corpus check also passed both dialects at 640x360 for ten
  frames (`target/corpus/chromatic-rise/report.md`); a separate frame at
  TIME=30 was visually inspected to confirm evolving shapes.
  Superseded 2026-10-14 by the D276 rebuild (feedback loop, two passes):
  verified only headless on llvmpipe in both dialects so far; the Windows
  native/ANGLE and HD 4000 re-run is open.

The Windows desktop app wires together:

- the control and output windows on one GL context;
- scene loading;
- audio capture with a synthetic fallback;
- QuickJS scene scripts;
- diagnostics and crash monitoring;
- GPU-timed adaptive render scale;
- context-loss recovery with ANGLE fail-over.

The benchmark uses a window context where EGL is unavailable. Every crate
is now wired into the app: the Shadertoy importer (stage 2) and the playlist
core (stage 2, D150-D158), and `strobe-autocontrol` through a worker
process (D202).

For the deeper contracts, read [ARCHITECTURE.md](ARCHITECTURE.md),
[DECISIONS.md](DECISIONS.md) and [BENCHMARKS.md](BENCHMARKS.md).

## P0: real Windows hardware verification

Linux and llvmpipe cannot prove any of these:

- WGL or ANGLE behaviour;
- WASAPI lifecycle;
- Windows crash-monitor IPC;
- integrated-GPU timings.

- [x] Launch on the T480 with native GL, and record the adapter, driver,
  backend and startup log ([hardware/T480.md](hardware/T480.md)).
- [x] Force ANGLE and verify the same scene corpus loads (T480, all
  scenes).
- [ ] Exercise audio absent, present, removed and reconnected, and verify
  the UI and log state transitions. Live capture is verified so far;
  removal and reconnection are not.
  A stream that stops calling back with no error (a mute WASAPI device) is
  now noticed within 3 s, shown as "No audio input" and reopened on a
  backoff (D420); the logic is tested without hardware
  (`capture::watchdog::tests`), and a real device going mute on the T480 is
  still to be seen.
- [x] Benchmark scenes at fixed resolution, recording GPU frame time,
  render scale, backend and driver, with CPU time kept separate
  ([BENCHMARKS.md](BENCHMARKS.md), 2026-10-09).
- [x] Run the crash demo from an ordinary terminal and verify a minidump
  is created (owner, 2026-10-09; bug 2 in T480.md). An agent inside the
  Claude desktop app cannot do this at the default location (MSIX
  virtualisation).
- [x] Symbolicate that dump with the matching PDB. Verified on the T480
  (R5): function names and `file:line`, via `cargo xtask symbolicate`.
- [x] Test the packaged release executable separately (Q12): built with
  the workflow's flags, run from `%TEMP%` and from another working
  directory, crashed on purpose and symbolicated with no `--symbols`
  (T480 Tasks 21 and 22). An archive from a real tagged release is R-05.
- [x] Run for at least 30 minutes with repeated scene switches, and
  inspect for crashes, log growth and resource stability. TORNADO T19
  (commit 9f1908a): 31 minutes, a 10 s crossfade playlist over all 12
  scenes, with 186 cues and 185 transitions, all finished.
  - No crash, warning or error; a clean close (exit 0).
  - Working set 145.1 to 145.6 MB over the last 20 minutes (0.2 MB per
    10 minutes), with handles flat at 421.
  - The log grew 2.9 KB a minute.
  - 60 fps, with 0 to 4 late frames a minute.

  On the T480's iGPU a four-hour run over 116 scenes (2026-12-21, master
  d07b7c69, #392, [hardware/T480.md](hardware/T480.md)) had no crash and no
  context loss, with memory and handles flat after the start; it was stopped by
  killing the process, so it has no closing summary. A driver message repeated every frame can no longer
  grow the log by five lines a second: five full lines, then one summary a
  minute (D422; `gl::debug` tests, a simulated four-hour flood); a real
  driver doing so has not been seen.
- [x] Offscreen frames render on AMD native WGL at any size (D296, fixed by
  D311; verified on the mini PC's Vega 3, MINIPC.md Task M17, 2026-10-16:
  the default library at 640x360 and 1920x1080 on native WGL, no black frame,
  `GL prime: one 16x16 draw landed`, ANGLE matching, and with
  `STROBE_GL_NO_PRIME=1` scenes 01-07 black again). The mini PC's Vega 3 dropped draws into
  targets over 16384 pixels until the context had drawn into a small one
  (MINIPC.md M11-M14); every context is now primed with one 16x16 draw
  (`gl::prime`). Headless evidence covers only the prime's clean state, not
  the fix: `the_context_prime_leaves_the_state_clean`
  (`strobe-gfx/tests/render.rs`, both dialects). Acceptance test, MINIPC.md
  Task M15: `strobe-bench --context window --gl native` at 640x360 and
  1920x1080 with no `STROBE_D296_*` variables, no all-black warnings, the
  `GL prime: ... landed` log line, `--gl angle` matching, and black again
  with `STROBE_GL_NO_PRIME=1`.
- [x] Adaptive resolution lowers the scale for missed refreshes with the
  mean GPU time under budget, keeps only the steps that cut the misses, and
  neither hunts nor climbs back (D314-D316). Verified on the mini PC's Vega 3
  at 1920x1080, 60 Hz (MINIPC.md Task M20, 2026-10-16):
  - the old 13 went from 42.5 fps to 58.5 fps at 0.70 (2.6% missed), with
    every step kept and no undo or climb, covered and minimised alike;
  - 16-acid-mirror held 59.8 fps at 0.80;
  - `--no-adaptive` ran 42.6 fps with 40.7% missed, which the new count
    explains exactly;
  - a covered, paint-starved control window drew 11-12 times a minute
    (D315), and a minimised one not at all (D314).

  Synthetic evidence: `strobe_gfx::adaptive::tests`, about 40 sequences
  including M16, M18, M19 and M20.
- [x] The third late step follows a paid step within seconds (D317). In M20
  it waited three to four minutes behind the load line. Verified on the mini
  PC (MINIPC.md Task M21 run B, 2026-10-17): 0.80 -> 0.70 at 18.7 s, then
  0.60 at 27.6 s (it paid, 8.3% -> 0.1%), and 59.9 fps in minute 2.
  Unit test: `the_third_step_follows_a_paid_step_without_waiting_for_the_load_line`.
- [x] A disturbed verdict waits (D318). M21 run A, launched about 10 s
  after another strobe exited, had locked at 1.00 for the night on windows
  with a 142 ms gap and the GPU at 14.9 ms against 13.6. Verified on the
  mini PC (MINIPC.md Task M24, 2026-10-17):
  - a bench load of 4 s (run A) and of 31 s (run B) landed in the first
    verdict;
  - each verdict was put off and then paid once the load ended;
  - neither run locked, and both ended at 0.70 at about 58.5 fps.

  The log lines that show each deferral came after (D320, Task M25).
- [x] A late lock heals (D318). Unit-tested
  (`a_lock_on_an_undetected_disturbance_heals_within_the_minute`, the
  backoff checks); the expiry logs a line (D320). Verified on the mini PC
  (MINIPC.md Task M26, a74889f, 2026-10-17). At 9797.7 s, 0.90 -> 0.80
  cut 15-neon-ribbon-flow's missed refreshes from 11.2% to 6.7%, under
  D316's 5-point floor. It was undone and locked, and `the lock at 0.90
  ran out` followed at 9863.7 s, 66 s later.
- [x] A settled scale does not creep down on noise (D319). M23 run B held
  0.70 for two minutes at 2.7% missed, then stepped to 0.60 on two windows
  that reached the drop line by chance. Verified on the mini PC (MINIPC.md
  Task M24 run C, 2026-10-17): ten minutes at 0.70 and about 58.5 fps with
  no step on noise. Its one step, at 244.7 s, came from a 915 ms Windows
  snapshot stall (the next item). Unit tests:
  `a_settled_scale_does_not_creep_down_on_noise`, with five seeds over
  30 minutes, and `a_settled_scale_still_steps_for_a_real_change`.
- [x] A system stall does not step a settled scale, and put-off verdicts
  and lock expiry are logged (D320). Verified on the mini PC (MINIPC.md
  Task M25, 2026-10-17): the put-off line appeared at 16.2 s ("worst gap
  159 ms, GPU -16%"), 0.70 came at 26.3 s. Its one later step (0.70 ->
  0.60 at 257.8 s, 9.2% missed over 10 s, GPU 8.9 against 7.27 ms, no
  stall over 35 ms, no VSS event) was old 13's heavier passage about
  250 s into a hold, real load rather than noise; the scale was back at
  0.70 by 409 s and the run held 58-59.7 fps throughout. The same passage
  coincided with M24 run C's snapshot. M24 run C stepped 0.70 -> 0.60 on a
  915 ms VSS snapshot stall (Application/VSS event 8231), then climbed
  back. Built and unit-tested
  (`a_settled_scale_does_not_step_for_a_system_stall`, five seeds;
  `a_put_off_verdict_is_logged_with_what_disturbed_it`;
  `a_late_lock_running_out_is_logged`). Acceptance test: MINIPC.md Task
  M25.
- [x] A competing GPU load is waited out (D319, documented). Verified in
  MINIPC.md M23: with `strobe-bench` rendering 10-volume-clouds at 1080p on
  the same GPU (2.6 s stalls, about 17 fps), no step was taken under the
  load, then the normal steps to 0.70 followed once it ended (58.6 fps).
- [ ] The output's monitor survives a display change (D400). Unit-tested
  on plain data (`output_monitor::tests`). Acceptance test on the mini PC:
  with the output on projector 2, unplug projector 1 (or swap the cables)
  and confirm the log's `output monitor:` line, that F11 still goes to
  projector 2, that unplugging projector 2 itself leaves nothing chosen
  (F11 goes fullscreen where the output is, never by index), and that
  replugging it logs "back as" and chooses it again.
- [ ] Unattended start-up and restart (D450-D454). Unit-tested on Linux:
  `cli::tests::a_fullscreen_launch_raises_no_crash_or_stop_box_over_the_show`,
  `output_monitor::tests::a_monitor_asked_for_before_it_is_connected_is_taken_when_it_appears`,
  `app::tests::a_playlist_that_does_not_load_at_launch_leaves_a_scene_playing_not_black`,
  `foreground::tests` and `tests/exit_codes.rs` (the real executable
  exits 2 on a refused command line). Acceptance test on the mini PC, under
  the launcher, with `--fullscreen`: `STROBE_FAULT=crash@300`, and a stop
  forced with `lose-context@60,fail-rebuild:native,fail-rebuild:angle`,
  leave no box on the projector, and the launcher restarts Strobe (a panic
  has no injector yet); with the projector
  off at boot and `--output-monitor 1 --fullscreen`, switching it on logs
  the D451 line and the show fills it; a renamed playlist plays a scene and
  logs the D452 warning; a console window over the output logs the D453
  warning and its end; and what the D453 line says about the focus after a
  plain fullscreen launch.
- [x] Keep commands, environment, logs, screenshots and failed outcomes in
  [hardware/T480.md](hardware/T480.md).

## P0: context-loss recovery

Diagnostics are not recovery. The bounded state machine is built (D66):

- it detects make-current, swap and reset failures;
- it stops GL calls against a lost context;
- it recreates the native context, and tries ANGLE after repeated native
  failures;
- it rebuilds both windows and reloads the active scene;
- it emits a structured `CONTEXT` record with the backend, error and
  reset status;
- its retries are bounded, and terminal failure is clear.

- [x] Deterministic fault injection (`STROBE_FAULT`) covers the state
  transitions, and the retries are bounded (22 policy tests, plus Xvfb
  runs).
- [x] At least one real Windows attempt documented. On the T480 (Task 8),
  an injected loss recovered on native in 181 ms and failed over to ANGLE
  in 171 ms, and the give-up path ended cleanly
  ([hardware/T480.md](hardware/T480.md), bug 1). Bug 1 no longer
  reproduces; real driver resets have been seen since (R-07, below), and one
  kind of them is not recovered.

## P1: Linux

Linux is documented and builds (D295); what a person on a real Linux machine
would meet is not yet seen. Evidence so far is the cloud container, with no
GPU, on Mesa's llvmpipe, and Debian under WSL2 on the RX 580 (Mesa's D3D12
driver, AMD.md Task A14, below).

- [x] A clean Ubuntu 24.04 builds the app and the bench with
  `build-essential pkg-config libasound2-dev` and nothing else, and the
  bench, `--diagnose` and a control-plus-output screenshot run on X11 (Xvfb)
  and Wayland (headless Weston) once the run-time libraries in the README are
  installed (2026-10-15, D295). Since D1363, the Linux build also links
  libpulse; that earlier clean-machine build predates the dependency.
- [x] The Nix flake: `nix develop -c cargo build`, `nix build` and `nix run`
  on x86_64-linux; the package's `--help`, `--diagnose`, bench, and X11 and
  Wayland screenshots (2026-10-15, D295). aarch64-linux evaluates only.
- [ ] A real Linux GPU (Intel, AMD, NVIDIA): native GL 3.3 core, the
  scenes, timings. Acceptance: `strobe --diagnose` and `strobe-bench` output
  with the driver named, in `docs/hardware/`. Only WSL2's D3D12 driver on the
  RX 580 has run (the WSL2 item below, AMD.md A14); that is Mesa over
  Windows' GPU driver, not a Linux GPU driver.
- [ ] Audio capture on ALSA, PipeWire and PulseAudio machines, and
  removal and reconnection of the device. Acceptance: a live input moves the
  level meter; the log shows the transitions. Under WSLg (A14) the source was
  synthetic until ALSA's default was pointed at PulseAudio; the `pulse` and
  `pipewire` fallback is unit-tested but not yet seen live.
- [ ] MIDI input from a real controller through ALSA's sequencer.
- [ ] GNOME and KDE on Wayland: window decorations, the custom title bar,
  fullscreen output on a second monitor.
- [ ] NixOS: `nix run` opens a window with `hardware.graphics.enable`, and
  PipeWire's ALSA plugin finds the input.
- [x] WSL2 with WSLg on the AMD desktop's Debian (2026-10-15, AMD.md A14):
  toolchain, build (289 s), `--help`, the headless bench (llvmpipe over EGL),
  the window bench and the three screenshots (default, X11, Wayland) pass;
  apt was pre-done and MIDI is skipped. Mesa uses llvmpipe unless
  `GALLIUM_DRIVER=d3d12`, which names "D3D12 (Radeon RX 580 Series) | 4.2
  Core" and ran about 3x faster. Transcript: `target/linux-check.txt` from
  `scripts/check-linux.sh`.

## P1: performer-facing UI

- [ ] The Editor assistant's chat panel (D1360) with real models in the real
  window (U-40). Built and tested by shell tests that drive the drawn panel
  with a scripted model, and by pictures from headless Mesa renders. No Windows
  window run and no real model: no cloud provider, no local one. Acceptance: a
  request about a pinned range is accepted, seen after Save and reload, and
  undone, with each kind.
- [ ] Pause, step and the paused reload (D1342, D1343) on real hardware
  (U-38). Built and tested on headless Mesa only: session tests (TIME,
  FRAMECOUNT and the feedback buffer stand, one step is one frame, a paused
  reload restores time and controls) and shell tests on the buttons, keys and
  marks. No Windows run, no real GPU, no projector.

The egui UI was an engineering shell and is now at stage 1 of Contextual Perform (evidence below). The research conclusion was
**Contextual Perform**: a persistent preview and output status, transport
and cues, performance macros and health. The scene browser and inspector
are contextual surfaces.

- Keep authoritative runtime state out of egui widget memory.
- Route actions through typed app commands; widgets should not own
  runtime side effects.
- Keep Preview separate from Load.
- Persist the browser's query, filters, sort, width and visibility as
  workflow state.
- Represent each macro target's state explicitly: resolved, unavailable,
  broken, disabled, learning and conflict.
- Keep expensive work out of paint; use caches, workers and messages.
- Treat 1280x720 as a first-class target. Test these states:
  - empty and loading;
  - failure, missing audio and script fault;
  - a narrow window.
- Keep the output visually independent from the control UI. The output
  window starts hidden; the operator shows it.

**Stage 1 (D130-D138) evidence.** Machine: the cloud container, Xvfb,
Mesa llvmpipe, native GL 3.3 core, a debug build. Screenshots are the app's
own `--screenshot` (the control window's back buffer), read by eye; the six
committed ones are in [images/perform/](images/perform/), the rest were
checked and not committed. Interaction was driven with xdotool.

- [x] Contextual Perform topology at 1280x720, 1440x900 and 1920x1080: rail,
  preview, title-bar readouts, transport, macros, optional panes
  (`perform-1440x900.png`, `perform-1280x720.png`).
- [x] Narrow windows at the T480's 150% sizes (Task 35 found the drawer
  over BLACKOUT, overlapping toolbar and title bar, and a garbled portrait
  transport; D260 fixes them). Evidence: in every scenario at every size,
  including 683x427, 533x400, 427x320 and 320x533 points,
  `the_layout_holds_at_size_NN` (a test for each size, D1136) and
  `the_layout_holds_at_size_NN` pass, and so does the
  overflow test. Headless PNGs (`STROBE_UI_SHOTS`) were read by eye. Not
  yet re-checked on the T480 itself.
- [x] 1280x720: the browser and the inspector do not both open; the preview
  stays about 880 x 495 with the strip and macros visible
  (`browser-preview-1280x720.png`).
- [x] Empty library (`empty-library-1280x720.png`), loading (a real load,
  "Preparing X..." over the live picture), scene failure with the old scene
  still playing (`scene-failure-1440x900.png`), a scene that fails at start,
  missing audio (`No audio input`, warning), synthetic audio, script fault and
  disabled (in the title bar and the inspector), output hidden, blackout (the
  output window's capture is black), a context rebuild notice
  (`STROBE_FAULT=lose-context@20`), a 900x600 window (rail labels and
  readouts shrink) and a 720x480 window (the pane becomes a drawer).
- [x] Preview separate from Load: a previewed scene shows in the browser and
  the live scene, controls and output are unchanged; a failed preview marks the
  row and shows a banner while the old scene plays.
- [x] Pane visibility, widths, order and the browser query persist: a
  splitter drag and a typed query were written to `ui.toml` and restored by a
  second launch.
- [x] Keyboard: Right, Left, B, F11, Ctrl+F, Esc; none fires while the search
  field has focus (typing "kal", then Right, changed nothing).
- [x] Command palette (Ctrl+K, D200): runs a command by name, opens panes,
  keeps unavailable commands listed with the reason, Esc and a second Ctrl+K
  close it, and typing into it fires no shortcut. Evidence: headless egui
  tests in `ui::shell_tests` that drive the real shell with key events, and
  the Xvfb screenshot `docs/images/perform/palette-1440x900.png`. It also
  lists library scenes (Load, Preview) and the playing scene's presets
  (Apply), after exact command matches (D262). Evidence: `command_palette`
  tests and `ui::shell_tests::the_palette_loads_previews_and_applies_presets_by_name`.
  **Not yet:** used by a person on Windows.
- [x] Themes: every built-in theme passes the WCAG tests; the high-contrast
  and light themes were looked at.
- [x] Every state at six window sizes fits its window, as headless egui tests
  (`ui::shell_tests`).
- [ ] The custom title bar's drag, Aero Snap, resize and DPI behaviour, a
  maximised undecorated window against the taskbar, and GNOME Wayland: need a
  window manager (T480 / real Windows; D132).
- [ ] The UI's frame cost and a Preview's GPU cost on the T480 (the layout
  pass was about 1 ms in a debug build on llvmpipe; the paint there is
  software rasterisation and says nothing).
- [x] Named layouts (D215), saved in Settings and applied from Settings or
  the palette. Evidence: `ui::state` and `command_palette` tests.
- [x] Saving over a hand-written playlist keeps its comments and layout
  where the content still matches, a cue's comment travels with the cue,
  and a merge that would not read back exactly falls back to the canonical
  text (D231). Evidence: `merge` and `file` tests.
- [x] Several cues edited at once (D230): a length, transition, preset,
  media or disable goes to every Ctrl-clicked cue; structure stays one cue
  at a time. Evidence: `show::edit` tests. Not yet: clicked by a person.
- [x] A key per macro (D228): held, the macro goes to the top of its reach,
  let go to the bottom; a key a command holds is refused; one key drives
  one macro. Evidence: `strobe-io` engine test, the shell's key test, and
  on the T480 (Task 29) with posted key messages: 0.8 on press and 0.2 on
  release within 18 ms.
- [x] A glide per macro (D227): a mapped fader eases even a plain slider,
  and any other write ends the glide. Evidence: `strobe-io` engine and
  `strobe-scene` runtime tests.
- [x] Breakdowns and drops heard and handed to the playlist clock (D226):
  once each, none on a short dip, on silence or a reconnect, the same at
  30 and 144 fps, and through the real analyser on a kick/hiss/kick
  signal. Evidence: `strobe-audio` `events` tests. Not yet: real music.
- [x] A long image sequence shrinks as a whole to fit 192 MiB and plays
  complete; only below 256 px is it cut, with a message (D225). Evidence:
  `assets` tests with a small budget; on the T480 (Task 28) a 475 MiB loop
  shrank to 192 MiB, loaded in about 4 s, held flat at about 280 MB extra
  and played at 60 fps.
- [x] Cue disable and re-enable from the LIST pane, and a browser scene
  dragged onto a cue inserted after it (D224). Evidence: `show::edit`
  tests (the edits themselves) and the shell scenarios drawing the pane.
  Not yet: a real pointer drag, by a person or a scripted test.
- [x] A preset's media channel (D223): saved when `syn_Media` shows
  something other than the scene's own, applied on recall and at a cue
  start under the cue's own media and the operator's. Evidence:
  `strobe-scene` `preset` tests (relative inside the scene, off in old
  files), `tests/show.rs::a_cues_media_replaces_...` (cue 4 the preset's,
  cue 5 the cue's over the preset's).
- [x] A scene's picture taken from its live frame (D222): `thumbnail.jpg`
  at 320x180 and `IMAGE_PATH` set in place, the browser's cached picture
  dropped. Evidence: `snapshot` and `json_edit` tests. Not yet: clicked by
  a person.
- [x] Density, Comfortable or Compact (D220), saved and chosen in Settings
  or with `--density`; compact fits all 12 library scenes at 1280x720.
  Evidence: shell scenarios at compact density (no overflow at any size),
  `ui::state` round trip, `docs/images/perform/compact-browser-1280x720.png`.
  It also fixed the macro cards, whose sliders were clipped off at both
  densities.
- [x] The generated-controls review keeps, drops and re-ranges each
  control, rewriting the copy without measuring again (D219); dropping all
  deletes the copy. Evidence: `strobe-autocontrol/tests/engine.rs::a_review_...`
  (the reviewed copy compiles and draws the original at its defaults) and
  `generate::tests::a_review_...`.
- [x] Dropped files routed by kind (D218): scene folder, playlist,
  picture or picture folder, Shadertoy export; a scene from outside the
  library is copied in, never over one already there. Evidence:
  `intake` tests. Not yet: a real OS drag on Windows or X11 by a person.
- [x] Choosing `syn_Media` in the Inspector and per cue (D217): a cue's
  media replaces the scene's own and the next cue gets it back, with no
  compile; choosing nothing returns a scene to its own picture or to black.
  Evidence: `strobe-gfx/tests/assets.rs::choosing_none_goes_back_...`,
  `strobe-app/tests/show.rs::a_cues_media_replaces_...`, `strobe-playlist`
  parse and write round trip, `show::edit` tests; both GL dialects on
  llvmpipe; on the T480 (Task 26) the cue, operator and scene precedence
  held with no black flash. Not yet: the Media row clicked by a person.
- [x] Preset rename, Replace named before it happens, Delete in two clicks
  (D214). Evidence: `strobe-scene` `preset` tests.
- [x] Editing the selected cue in the LIST pane, with each setting's origin
  shown, and unsaved edits kept when the file changes on disk (D213).
  Evidence: `show::edit` tests and the shell scenario. Not yet: run by a
  person on the T480.
- [x] Scene thumbnails from `IMAGE_PATH` in the browser (D212), decoded on
  a worker and bounded. Evidence: `ui::thumbs` tests, the library scan
  test, and [images/perform/browser-thumbnails-1440x900.png](images/perform/browser-thumbnails-1440x900.png).
- [x] Favourite scenes (D211): a star per browser row and a Favourites
  filter, saved in `ui.toml`. Evidence: `library` and `ui::state` tests.
- [x] The macro range and colour editor, and pinning from the Inspector
  (D210). Evidence: `strobe-io` `macros` tests, the shell scenarios, and a
  strip screenshot under Xvfb. Not yet: real input on the T480.
- [x] OSC feedback out (D209). Evidence: `strobe-io` `feedback` tests,
  and the app under Xvfb sending its state to a Python listener and
  following a control set over OSC. Not yet: a real TouchOSC layout, and
  MIDI output on a device (built, D257, P-05).
- [x] Synesthesia's OSC input addresses where they mean the same (D234):
  `/controls/scene|meta/<name>`, `/controls/global/<type>/<n>`, two or three
  numbers to a whole pad or colour, `/favslots/<n>`, `/playlist/...`.
  Evidence: `strobe-io` `osc` and `engine` tests, and T480 Task 31 over
  UDP, each address with the feedback it produced.
- [x] Synesthesia's `/presets <name>` recalls a preset (P-08, R23),
  rewritten to `/strobe/preset/<name>` as it is decoded. Evidence:
  `strobe-io` `osc` `synesthesias_presets_with_a_name_reaches_strobes_preset`.
  Not yet: `/scenes`, `/presets/new`, `/playlist/select` and `/media/name`,
  which have no Strobe target.
- [x] Audio clocks carry on across a microphone drop (D701, P-09): the
  synthetic track on one run-wide clock, and every band and beat clock
  continuous across each switch of source. Evidence: `strobe-app` `audio`
  `every_clock_carries_on_across_live_to_synthetic_to_live_an_hour_in`. Not
  yet: a real device unplugged mid-show (R-01).
- [x] Audio-structure inputs to the playlist (D226, D233, D237): breakdowns
  and drops, a downbeat estimate that moves the bar lines when sure, and
  song changes from a gap or a new tempo. Evidence: `strobe-audio`
  `events`, `downbeat`, `song` and `behaviour` tests (synthetic kicks at
  several tempos and phases), and the playlist clock's tests; the bar
  estimate and the event detector are also scored on 24 generated tracks with
  known beats (D1124, `tests/ground_truth.rs`). Not yet: real music.
- [x] Scene transitions on a song change (D489): `HARD_TRANSITIONS` jump and
  `SMOOTH_TRANSITIONS` fade (exponentially since D703; hard ones may repeat), with or without a playlist, and the
  `new_song` command. Evidence: `strobe_scene::transition` and `song` tests,
  and `tests/transitions.rs` rendering both in both dialects on Mesa
  (WSL2 on TORNADO, `STROBE_REQUIRE_HEADLESS_GL=1`). Not yet: real music,
  and the one open part of Synesthesia side by side (Q33; the rest measured, D703).
- [x] Shortcuts edited in Settings (D208): capture, a named clash moved only
  on purpose, clear, reset, live and saved. Evidence: `commands.rs` and
  `ui::shell_tests` (capture fires nothing, Esc cancels, the clash row at six
  sizes). Not yet: real keys on the T480.
- [x] Performance Macros as persistent bindings with the Unresolved states
  (D175, with the range and colour editor D210, a glide D227 and a key
  D228); the Editor (D204, D482) and Mappings (D177, D467). Evidence: their
  decisions' tests and the shell's every-size checks; a macro's key and
  glide on the T480 (Task 29). Not yet: a person using them with a MIDI
  controller (P-04, P-07).
- [x] The Performance Macro editor (D713, U-04): reorder by arrows or a
  drag in MAP, saved; each row's reach and the name it resolved through;
  Conflict, Unavailable and Broken rows kept across a restart, and an
  unreadable macro costing nothing else in `show-control.json`. Evidence:
  `strobe-io` `macros` and `config` tests, and `strobe-app` `remote` (order
  and states after a restart). Not yet: the drag and the keyboard path by a
  person on Windows.
- [x] The cue card as an inheritance inspector over the selection (D714,
  U-07): Overridden, Inherited or Mixed per field with an Inherit reset, a
  Shadertoy link pasted over the cue list imported after the selected cue,
  and unsaved marks. Evidence: `strobe_playlist::inspect` tests,
  `show::paste` tests, and `ui::shell_tests`
  (`a_shadertoy_link_pasted_on_the_cue_list_is_imported_after_the_cue` and
  the two-cue card scenario at every size). Not yet: the 80-cue,
  two-minute authoring run by a person.
- [x] Keyboard focus and reduced motion (D715, U-10): every Tab stop named
  in egui's AccessKit tree and ringed, reduced motion following Windows'
  animation setting or `STROBE_REDUCED_MOTION`, and every M3 text role at
  4.5:1 on its container in every theme. Evidence: `ui::shell_tests`
  `tab_walks_every_view_and_each_stop_is_named_and_ringed` and
  `focus_moves_in_reading_order_and_shift_tab_retraces_it`, and `ui::m3`
  `every_text_role_reads_on_its_container_in_every_theme`. Not yet: a
  person's keyboard pass and a Narrator or NVDA pass on Windows. The
  AccessKit platform adapter is on (D999) and UI Automation reads the
  control window's tree on LIGHTNING.
- [x] The control window drawn with Material 3 widgets from the
  egui-material3 fork in Strobe's theme colours (D710). Evidence: the
  shell tests at every size, `the_layout_holds_at_size_NN`
  among them. Not yet: a person's look on the T480.
- [x] The UI rebuilt from a screenshot review (2026-10-23 to 2026-10-26,
  docs/UI_REVIEW.md, D464-D484): one form grammar for every pane, Settings
  as pages with search, the rail in words with Controls as a view and no
  PLAY, control groups as cards, the library header in one row, recent
  playlists, the Editor's status chip, Diagnostics as cards. Evidence: the
  shell tests at ten sizes in every state, screenshot-mode captures on
  TORNADO for each step, and the native file pickers opened by the owner
  on Windows (2026-10-26). Not yet: the T480 at 150% (U-09).
- [x] ANGLE's backend chosen with `--gl angle-*` (D485, G-06). Evidence:
  `strobe_gfx::gl::angle` tests; on TORNADO D3D11, Vulkan and GL ran the 17
  library scenes with matching images and Metal was refused
  (BENCHMARKS.md, 2026-10-26).
- [x] Scene tags (D205): `TAGS` read leniently and normalised, written in
  place from the Inspector, searched by the browser, and used by Generate
  with a reason per pooled scene. Evidence: `strobe_scene::tags` tests (a
  write keeps every other byte), the library scan test, the generator's
  `Why` tests, a corpus round trip (91 files, other keys unchanged, local
  only), and [images/perform/tags-1440x900.png](images/perform/tags-1440x900.png).
- [x] Tagging any scene, and exclusions in Generate (D264): the Import pane
  tags the scene it imported and the browser its selected scene, playing
  or not, with the Inspector's row and one action naming the scene; the
  Generate form's Exclude field leaves out scenes by tag or name, and the
  preview lists them with the reason. Evidence: `ui::tags` tests (a
  headless click on Save), `show::generate`
  `excluded_tags_and_names_are_never_picked_and_say_why`, and four
  `ui::shell_tests` scenarios at every size.
- [x] The Editor (D204): tabs per source file, unsaved state, Save vs Save
  and reload, atomic saves with backups in the data directory, and "Open in
  Editor" / "Go to line" from a compile error. Evidence: `editor.rs` unit
  tests, the `ui::shell_tests` scenario "editor open with an unsaved edit",
  and [images/perform/editor-1440x900.png](images/perform/editor-1440x900.png)
  (Xvfb). Not yet: typing through a real window manager, the T480.
- [x] Error columns and the `scene.json` check (D263): on Mesa a compile
  error names `main.glsl:<line>:<column>` on the user's text, through the
  assembler's rewrites and Mesa's whitespace folding, and the Editor's "Go
  to" puts the cursor there; Save and reload refuses a `scene.json` the
  loader would refuse, writing and reloading nothing. Evidence: the render
  test `a_compile_error_names_the_users_column_when_the_driver_gives_one`
  (llvmpipe), `assemble` and `editor.rs` tests, the shell scenario "editor
  refused a reload, scene.json does not parse". Not yet: the T480, whose
  drivers give no column.

Read [UI_DESIGN.md](UI_DESIGN.md),
[UI_IMPLEMENTATION_PLAN.md](UI_IMPLEMENTATION_PLAN.md),
[UI_MOCKUP_WORKFLOW.md](archive/UI_MOCKUP_WORKFLOW.md) and
[the four-direction mockup](mockups/strobe-perform-directions.html). Choose
the topology before any broad redesign.

## P1: SSF and script compatibility

- [x] Script writes to `meta/` controls reach a meta `ControlBank` (D160).
  Evidence, llvmpipe: `strobe-script` conformance tests `meta_*` (routing,
  clamping, toggles, default, randomize, groups, unknown names) and
  `strobe-app/tests/script_meta.rs` (a session, both dialects).
  (The effect on screen is the next item.)
- [x] An output post stage applies the meta controls (D180-D184). Evidence,
  llvmpipe, both dialects, `crates/strobe-gfx/tests/post.rs`: a neutral pass
  through the program is the input bit for bit; `apply()` draws nothing at
  neutral; invert, hue (red to green to blue at 1/3 and 2/3 of a turn),
  saturation 0 (luma grey), brightness, contrast, gamma, master 0 (black,
  even with invert) and master 0.5 on known colours; horizontal and vertical
  mirrors exact on odd and even sizes and a true reflection of a gradient;
  no shader compiles after the stage is built. `MetaValues` (neutral
  detection, slots) in `strobe-scene/src/meta.rs` tests; the audio gain
  product in `strobe-app` `audio::tests`. **In the app, Xvfb + llvmpipe,
  native GL 3.3:** a script writing `meta/hue`, `saturation`,
  `horizontal_mirror` and `brightness` turned the orange aurora green,
  mirrored it left onto right and brightened it; another writing
  `meta/master` 0.5 and `meta/invert` gave the inverted picture at half
  level; the preview and `--screenshot` output both show it, and the
  inspector shows the "Output (meta)" controls
  (`docs/images/post/`). On the T480 (Task 15, 2560x1440 fullscreen, UHD
  620): a scene with hue, brightness and a mirror ran at 60 fps and about
  2.9 ms of GPU, against 1.8 ms for the same scene untouched, so the stage
  costs about **1.1 ms** native. On ANGLE it was 3.1 ms, and the picture
  was visibly hue-shifted and mirrored. **Not verified:** an HD 4000, where
  1.1 ms at 1440p may double (D180's fallback is to fold the stage into the
  present blit when the output is shown), and the guessed order and mirror
  conventions against Synesthesia: now read from its engine (R16,
  TORNADO T25), and Strobe's differ; C-01 is reopened to follow them.
- [x] Limit Colors, and meta settings carrying across scenes (D207).
  Evidence, llvmpipe, both dialects: `post.rs`
  `limit_colors_ramps_black_low_high_white_over_root_luminance`; `meta.rs`
  `a_new_bank_carries_what_it_has_not_set_itself`; `tests/show.rs`
  `the_operators_output_settings_carry_across_cues_under_a_cues_own_meta`
  (master 0 and a hue survive two cues, and a cue's own hue wins). Not
  built: Alpha Channel (no output carries alpha yet).
- [x] `textureFinalPass` through an asynchronous PBO readback (D162, Q14).
  Evidence, llvmpipe, both dialects: `render.rs`
  `the_final_pass_readback_arrives_two_frames_late_and_is_black_before`,
  `the_downsample_keeps_the_pictures_orientation_and_average`,
  `a_busy_gpu_costs_freshness_never_a_stall_and_the_ring_recovers`,
  `resizing_restarts_the_readback_from_black`,
  `a_lost_context_makes_the_readback_inert_and_its_drops_harmless`; and
  `script_uniforms.rs` `texture_final_pass_reads_the_picture_a_few_frames_late`.
  `script_uniforms.rs` skips on the T480 because Windows has no headless
  EGL device (Task 14), so `strobe-bench --readback` (D245) runs the same
  checks on a window context: on the T480 (Task 33,
  [hardware/T480.md](hardware/T480.md)) native and ANGLE/D3D11 both have
  exactly 2 frames of latency and cost about +0.23 ms a frame, and with the
  GPU busy ANGLE's data averages 2.3 frames old with no stall (backlog
  C-04).
- [x] A script-created uniform that appears after initial preparation is
  refused, and no shader compiles after load (D161). Evidence:
  `script_uniforms.rs`
  `a_uniform_that_appears_later_is_refused_and_nothing_compiles_after_load`
  counts compiles through `Gl::shader_compiles()` in both dialects.
- [x] The benchmark does not execute scripts, and says so: `results.md`
  states it above the table and marks each scene with a `script.js` `*`
  (D239). Script cost is the corpus harness's `frame_ms`.
- [x] GLES translation of desktop-only SSF idioms (R8, D199): implicit
  int-to-float, `#if` on a non-macro, initialised uniforms. Evidence:
  `render.rs` `implicit_int_to_float_and_non_macro_if_compile_in_both_dialects`
  checks values on both dialects; the owner's 90-scene corpus compiles 87
  on GLES (17 before) and every deterministic desktop frame is
  bit-identical with the rewrite on (llvmpipe). Re-run on ANGLE/D3D11:
  TORNADO T18, 63 of the owner's 65 scenes in both dialects (the two left
  are the scenes' own bugs); the T480 (Tasks 47-48), the library 17/17 and
  Synesthesia's 88 installed scenes 88/88 in the GLES dialect (backlog
  C-02).

*Acceptance:* a fixture per behaviour, tests on both shader dialects where
they apply, and explicit supported, degraded or unsupported claims.

## P1: scene assets, Shadertoy and auto-generated controls

- [x] `syn_Media` and `syn_MediaType`: a documented media path for stills
  and image sequences (D186). Evidence, llvmpipe, both dialects,
  `crates/strobe-gfx/tests/assets.rs`: a still read upright through
  `syn_Media` with `syn_MediaType` 1; no media is black and type 0; a
  3-picture sequence at 1 fps shows frame 1, 2, 3 and loops; a user-chosen
  file replaces the scene's and a bad one reports and leaves the old picture;
  an empty folder reports. `assets::tests` cover ordering, flipping, shrinking
  and the decoder thread. Under Xvfb, `--media <folder>` played a two-picture
  sequence and `--media <missing>` printed the IO failure block and ran on.
  **Video is not built (later, ROADMAP); a webcam is, below.** The `MEDIA` key and
  `syn_MediaType` values are checked against SSF's documentation (TORNADO
  T21, Q22); D238 samples chosen media as the slot says. On the T480 a
  475 MiB loop shrinks to fit 192 MiB, loads in about 4 s and holds about
  280 MB, flat, at 60 fps (Task 28, D225).
- [ ] A webcam behind `syn_Media` (backlog M-04, D528-D530). **Built on
  Windows, not verified with a camera.** Evidence so far: `strobe_capture`'s
  tests against a fake camera (every pixel format converted upright, the
  format choice, the failure wording, the supervisor's reconnect, watchdog
  and thread cap); `crates/strobe-gfx/tests/live.rs` on headless GL in both
  dialects (upright with `syn_MediaType` 3, ten pictures into one texture
  with no driver query, a failure black and said once with its action, then
  back; llvmpipe in CI, skipped on Windows); `strobe_app::live`'s tests
  against the real Media Foundation listing on the AMD desktop, which has no
  camera. **Acceptance, still open:** the camera checklist in
  [research/m04-webcam.md](research/m04-webcam.md): `--list-cameras` with a
  camera, the formats picked, glass-to-glass latency, the T480's capture
  and upload cost, unplug and replug, in use and blocked, sleep and resume,
  a 4-hour soak flat in private memory (the #251 fix), OBS's virtual camera.
- [ ] Spout and NDI input behind `syn_Media` (backlog M-07, D575). **Spout
  and NDI verified on LIGHTNING (Windows 10, RX 580), 2026-11-26.**
  Evidence: Strobe sending a known gradient with `--spout StrobeCheck
  --share-size 640x360`, a second instance receiving it with `--media
  spout:StrobeCheck` in screenshot mode: `--list-spout` lists it; the
  received picture is upright and exact (marker 255,255,191; blue 191 is
  `syn_MediaType` 3); killing the sender gives one warning and one asset
  record and black with type 0; starting the receiver first says "not
  running" once and the picture arrives by itself when the sender starts.
  NDI, the same way: `--list-ndi` lists `LIGHTNING (StrobeNdiCheck)`; the received picture is upright and exact within two levels after NDI's 4:2:2 round trip (marker 255,255,191; corners (2,2,191), (254,1,191), (254,252,191)), with no false "not found" while discovery answered; killing the sender says "closed" once and reads black, and the retries that follow, while NDI still lists the stale name, say nothing more.
  Tests: `strobe_scene::live`, `strobe_capture::convert`,
  `strobe-gfx/tests/live.rs` (both kinds, both dialects),
  `strobe_app::live` and `strobe_app::share_input`.
  Third party: OBS Studio 33 with DistroAV 6.2.2 as a third-party NDI sender: Strobe sent the gradient as Spout `StrobeMain`, OBS's saved scene showed it in its top-left quarter, and DistroAV's main output re-sent the program as `LIGHTNING (OBS PGM)`; a second Strobe received that through `--media "ndi:LIGHTNING (OBS PGM)"` upright, with the quarter exact within two levels (marker 255,255,191; quarter corners (2,2,191), (254,2,191), (254,251,191)) and the rest of OBS's canvas black. **Acceptance, still
  open:** a third-party Spout sender
  (OBS's Spout filter, Resolume, TouchDesigner) as the source; the Media row's Spout and
  NDI buttons clicked on screen; the capture-thread copy's cost on the
  T480.
- [x] Load cubemaps, and report missing or invalid assets without
  crashing the show (D185). Evidence, llvmpipe, both dialects: a fixture
  samples +X, -X, +Y, -Y, +Z and -Z and gets each face's colour from six
  files and from a 4:3 cross picture; a missing cube map and a mismatched
  one each return an `AssetProblem` naming the sampler and file, read black,
  and raise no GL error (`assets.rs`); `failures::asset_problem` has a test
  for the failure block. **Not verified:** cube orientation against a real
  scene (Q22). A missing or broken `IMAGES` file no longer fails the scene
  load: it reads black, is reported, and the scene plays (D201; `assets.rs`
  `a_missing_image_reports_a_problem_and_reads_black`).
- [x] Shadertoy conversion (stage 1, D90-D95). It covers:
  - multipass dependencies in Shadertoy order, and buffer feedback;
  - texture and buffer channels;
  - cube-map channels with Shadertoy's face names, order and `vflip`, and
    the 256x3 keyboard with every key up (D553);
  - a live audio texture, `iDate` and the "Strobe" control group;
  - token-level dialect rewriting;
  - attribution and licence metadata in `SOURCE`.
  
  Eleven original fixtures render on both dialects (the cube-map and
  keyboard ones on llvmpipe, the T480's Intel GPU, and LIGHTNING's Radeon
  RX 580 native and on ANGLE-D3D11, 2026-12-19, looked at: the six labelled
  faces upright and unmirrored, +Y overhead, nothing black; hardware/AMD.md).
  **Auto-controls on real scenes (I-03), same machine and day:** all 133 scenes
  of `scenes/`, `user-scenes/` and Synesthesia's install ran with no refusal
  and no hang (495 controls kept in 113 scenes; hardware/AMD.md). A second sweep with
  the script run while scoring and 30 frames for feedback scenes kept 519 in 119 (D995).
- [x] Shadertoy acquisition (stage 2, D110-D117), against fakes. *Evidence:*
  `cargo test -p strobe-shadertoy` (REST, downloader, cache, pipeline and
  listener, with a loopback mock Shadertoy and no live site); under Xvfb
  (llvmpipe, native GL, 2026-10-10) a shader POSTed to the real listener by
  `tools/userscript/test/run.mjs` was imported, selected and rendered, a
  fixture path typed into the Import panel imported and loaded a four-buffer
  scene, a second import showed Replace / Cancel and Replace swapped it, and
  an id with no key showed the "no Shadertoy API key" failure.
- [x] The import listener on Windows (T480, Task 11). It binds loopback
  only; the responses are 200, then 409 for a re-import, and 401 for a bad
  token; the imported scene loads.
- [ ] Shadertoy against the live site. The REST API answered the T480's
  plain HTTP client with a Cloudflare 403 (Q19), so the browser userscript
  is the route to prove. *Accept:* one real import from the button in the
  owner's browser, and one by id if the API can be reached at all, each
  recorded in [hardware/T480.md](hardware/T480.md).
- [x] Auto-generated controls on Windows (T480, Task 13, D140).
  `--context window` scores on Intel UHD 620 in 0.55 s (8 candidates, 7
  kept), and two runs give byte-identical reports. `auto` falls back to the
  window, and says so. Native and ANGLE keep the same 7 controls in the
  same order, with a largest score difference of 0.00008.
- [x] Shadertoy's clocks and audio as its player gives them (D701, D711,
  I-08, I-09): `iTime` summed on the host in f64 (`strobe_ImportClock`),
  `iSampleRate` the analyser's rate (`strobe_SampleRate`, 44100 without
  one or in a `const`), and the audio slice through a Blackman window with
  linear 0.8 smoothing. Evidence: `strobe_shadertoy::convert`
  `the_host_import_clock_keeps_a_slow_speed_hours_in`, `tests/render.rs`
  `i_sample_rate_is_the_analysers_rate_and_44100_without_one` (both
  dialects), `tests/convert.rs`
  `i_sample_rate_reads_the_hosts_rate_except_in_a_const`, and `strobe-audio`
  `the_blackman_slice_from_the_hann_spectrum_is_a_blackman_transform`. Not
  yet: side by side with Shadertoy on a track. Imports converted earlier
  keep their baked clock and 44100 until re-imported.
- [ ] A real file drop (X11 and Windows). The typed path runs the same job.
- [x] Generate controls from the app (D202): the Inspector button or the
  palette starts `strobe --generate-controls` as a worker. The show keeps
  playing, and the result is reviewed and then opened or discarded. The
  source scene is byte for byte unchanged, and the licence travels with
  the copy. Evidence: `crates/strobe-app/tests/generate.rs` runs the real
  executable as the app does, and the Xvfb run in
  `docs/images/perform/generate-controls-1440x900.png` (Ctrl+K,
  "generate", Enter: 4 controls, fidelity 0.0, about 0.2 s on llvmpipe).
  On the T480 the worker ran on a hidden window context and wrote the copy
  (Task 23), and the review keeps, drops and re-ranges each control (D219).
  **Not yet:** the button pressed by a person on the T480.
- [ ] Thumbnails, conversion diagnostics beyond the warnings list, and the
  Needs-work bin. **Built:** thumbnails from `IMAGE_PATH` and from a live
  frame (D212, D222); "Needs work", the LIB filter and the DIAG section
  that lists each scene that failed to load this run with its reason;
  batch import by dropping a folder of scene folders (D235, unit-tested,
  not yet dropped by a person); other scene folders listed in place,
  `user-scenes` by default, added and removed in Settings and saved
  (D538, which replaced the watched folder of D240 and D265; `intake`,
  `app`, `ui::state` and `ui::settings` tests); batch import of Shadertoy
  exports, a watched drop folder for exports and scenes, and the Import
  pane's per-shader results with thumbnails and structured diagnostics
  (D712; `import`, `intake`, `watch`, `ui::settings`, `ui::state` and
  shell tests, unit-level, not yet used by a person). **Not yet:** a real
  OS drop of several files by a person.
- [x] Auto-generated controls engine, stage 1 (D123-D126;
  [ROADMAP.md](ROADMAP.md), "Auto-generated controls"). Evidence:
  `crates/strobe-autocontrol/tests/engine.rs` on headless llvmpipe, both
  GL 3.3 core and GLES 3.0. Every library scene with `CONTROLS` stripped
  (11 of 11) and 8 of 14 Shadertoy fixtures get controls; the other 6 are
  structural and documented in `NO_CONTROLS`. Each kept control changes the
  image (scored, then re-checked on the finished scene), the rewrite
  reproduces the original at its defaults (fidelity 0 in all 25), a second
  run is identical. On the T480 the engine scored on Intel through a hidden
  window, native and ANGLE agreeing (Tasks 13 and 23), and the app's worker
  wrote the copy there (Task 23). The app calls the engine from the
  Inspector and the palette (D202), and the review card keeps, drops and
  re-ranges each control (D219).
- Preserve source and licence metadata, and make it inspectable. Never
  infer commercial rights.

*Acceptance:* representative single-pass and multipass imports work on
native GL and on ANGLE, missing assets fail visibly, and attribution
survives export.

## NVIDIA (TORNADO)

- [x] Every library scene and the nine Shadertoy fixtures compile and
  render on NVIDIA's own GLSL compiler and on ANGLE/D3D11 on NVIDIA, with
  matching contact sheets (GTX 1080 Ti, driver 582.78, Task T1,
  [hardware/TORNADO.md](hardware/TORNADO.md)). No NVIDIA-only compile
  differences showed up on this set.
- [x] The driver's KHR_debug output has no recompile or state warnings,
  only buffer-usage notices (131185) and the expected screenshot readback
  sync (131154).
- [x] A simulation's look no longer depends on the output size (D191);
  verified on llvmpipe at 720p and 1440p. **Not yet:** re-checked on
  TORNADO at 2160p.
- [ ] Owner-supplied real Shadertoy shaders through NVIDIA's compiler.
- [~] **Real Synesthesia scenes** (65 of the owner's, T2): 47 compile on
  native and 35 on ANGLE at commit 8889cf3, with failures grouped by cause in
  [hardware/TORNADO.md](hardware/TORNADO.md). D193 and D194 fix the shape and
  size causes (CRLF, missing `TYPE`, 0-sized passes, `MEDIA` slots,
  multi-name globals, absolute data passes). Open: Synesthesia's user-media
  library (8 scenes), and implicit int to float and non-macro `#if` on ANGLE
  (12, Q8). Re-run at 4869520 (T4): 55 native, 38 ANGLE. **At 10bf981
  (T6, after D199): 56 native and 56 ANGLE, with no regressions; with
  scripts running (`strobe-corpus` on Windows), 62 of 65.** The missing
  picture now plays as black (D201), so T8 and T18 give 63 of 65 in both
  dialects. The two left are the scenes' own bugs.
  `magnetismic` drew differently on ANGLE because a pass sampled its own
  target (T7). D203 double-buffers such passes, confirmed in T8 (native and
  ANGLE now agree, 0.00 at 100 frames). Two scenes still differ, from
  undefined behaviour in their own code (`pow(0,0)`, `fract(sin)` hashes;
  T9). Strobe does not fix those.
  **D301 (2026-10-15) narrows that for `pow`:** the ES dialect writes it
  as the native drivers run it (`exp2(log2(x) * (y))`), because ANGLE's
  `|x|^y` for a negative base stopped sprinkles growing and its fold of
  `pow(x, 1.0)` turned PLUS black. Unit, assembly and both-dialect render
  tests pass and llvmpipe's corpus black lists are unchanged. AMD Task A15
  then found Direct3D folds that rewrite back (R24), so **D700
  (2026-12-02)** writes `strobe_pow` with an explicit NaN instead: on the
  RX 580 `sprinkles` on ANGLE matches native exactly and `PLUS` draws its
  grid instead of black ([decisions/D700.md](decisions/D700.md)). Not yet:
  Intel, and ANGLE-Vulkan.
- [x] **Synesthesia 1.25.4's own install on TORNADO** (T25, 2026-10-26):
  `cargo xtask corpus` over its 87 `release` scenes and the welcome scene,
  read in place with scripts on: 88 of 88 on native NVIDIA and 88 of 88 on
  ANGLE/D3D11, after D492. Evidence: `target\tornado\corpus-after-d490.*`
  on that machine, and the table in
  [hardware/TORNADO.md](hardware/TORNADO.md).
- [x] **Synesthesia's install is detected and listed on LIGHTNING** (I-05,
  2026-12-19): the standard install (`Program Files (x86)\Synesthesia`, data
  in `%LOCALAPPDATA%`) is found; `Synesthesia::detect` and `Library::scan_with`
  list 88 scenes (87 in `release` plus the welcome scene in `default`), all
  read-only inside the install, no notes or errors. Synesthesia was not
  launched and nothing was copied. The GUI half (tag refused, Copy to my
  library, Settings hiding them) still needs a person. See
  [hardware/AMD.md](hardware/AMD.md).
- [x] **The SSF library computes what Synesthesia's engine computes**
  (D492): `_rotate` in radians, clockwise (44 of the 87 call it), and about
  twenty other helpers, read from the engine's own library. Evidence:
  `render.rs` `ssf_helpers_compute_what_synesthesias_engine_computes`, ten
  cases, both dialects, on Mesa llvmpipe; the corpus above (39 scenes'
  frames changed, the same in both dialects, none failing). **Not
  verified:** that the changed frames now look like Synesthesia's (S7 in
  OPEN_QUESTIONS, with Synesthesia running).
- [x] **Meta controls as Synesthesia applies them** (C-01, R16, D578).
  Evidence: `post.rs` on Mesa in both dialects, with the order tested; the
  preset conversion tests; Synesthesia's raw ranges read from its UI on the
  T480 (R20); and `test_card` with both mirrors, Limit Colors, brightness 1.5
  and hue 1.5 matching Synesthesia's frame within one 8-bit level (R21,
  2026-12-02). Not covered: reactivity's and audio speed's ranges, and the
  cost on an old Intel GPU.

## P2: playlists, show control and release

- [x] Playlist inheritance (defaults, then section, then cue), the
  generator, the timeline, the playback clock with beat-locked ends, and
  resume. This is the pure core (D73-D77), with 4-hour soaks.
- [x] Playlist app integration (D150-D158), on llvmpipe under Xvfb and on
  headless GL in both dialects. Evidence:
  - precompile before cue activation, one scene per control frame, with
    progress and per-cue skipped state: the log of
    `--playlist playlists/transition-demo.toml` (`compiled ... (3/5)`,
    `cue 3 (ghost-scene) skipped`) and
    [`docs/images/perform/playlist-1280x720.png`](images/perform/playlist-1280x720.png);
  - zero shader compiles after the load: `closed with 0 runtime shader
    compile(s)` in every run, and `crates/strobe-app/tests/show.rs` compares
    `Gl::shader_compiles()` before and after a whole show;
  - warm-up and transitions: the same log (`warming up cue 2 ... at
    480x270`, `transition 0 started ... FadeThroughBlack`), the mixed frames
    in screenshots at `--frames 330`, `660` (a custom wipe,
    [`playlist-wipe-output.png`](images/perform/playlist-wipe-output.png)) and
    `1260` (a crossfade), and `tests/compositor.rs` (crossfade at 0, 0.5 and 1
    gives A, the mix and B; feedback survives `resize_keeping`);
  - Hold, Next, Extend, Restart, Previous: `tests/show.rs`; the strip in the
    screenshots (`-00:03 FADE 58%`);
  - resume: stop mid-show and restart, `playlist: resumed the saved
    position`; `--no-resume`: `starting at the first cue`;
  - the wall-clock anchor: an anchor a minute in the past starts on the
    scheduled cue (`anchored: ...`);
  - the file watcher: saving a longer file logs `playlist file changed:
    reloading` and compiles only the new scene; saving a broken one keeps
    the playing playlist and shows `line 3, column 13: "3mn" is not a
    duration ...`.
  - the precompile off the output's thread (D859, G-08, 2026-12-11), on
    LIGHTNING (RX 580) with a 22-scene playlist and the 110-scene launch
    prerender: on ANGLE-D3D11 the first minute's worst frame gap fell from
    2,875 and 1,671 ms (cold and warm shader cache) to 48 and 43 ms, and
    the precompile took 37-61% as long. ANGLE-Vulkan and native AMD were
    unchanged beyond noise (they compile in under a second warm). The
    numbers and the command are in [BENCHMARKS.md](BENCHMARKS.md). On the
    T480's UHD 620 (2026-12-17, against D859's parent): on ANGLE-D3D11 the
    worst gap fell from 2,569-2,670 ms to 93-101 ms warm (468 ms on the new
    build's cold first run), and the precompile took 6.3-7.1 s against
    8.9-9.8 s. Native Intel offers no parallel compile and still compiles a
    scene a frame (5.3-5.5 s, worst gap 0.5-0.64 s before and after;
    [hardware/T480.md](hardware/T480.md)). **Not run:** ANGLE-Vulkan on
    the T480 (G-08).
  - the show-run bug sweep (D430-D437, 2026-10-17), by unit tests and
    headless GL in `crates/strobe-app/tests/show.rs` only, no hardware run:
    an anchored show restarted after midnight or anchored after it is placed
    in the right run (`a_looping_show_restarted_after_midnight_carries_on`,
    `a_show_anchored_after_midnight_waits_for_it_from_the_evening_before`)
    and its wait follows a corrected system clock
    (`an_anchored_show_starts_when_the_corrected_wall_clock_says_so`); a
    held cue ignores audio events, keeps its hold through an edit, and Hold
    is refused before a cue plays (`a_held_cue_is_not_moved_on_by_an_audio_event`,
    `a_held_cue_stays_held_through_an_edit_to_the_playlist`,
    `hold_before_the_show_starts_is_refused_and_leaves_nothing_latched`); an
    edit above the live cue keeps the show on it
    (`deleting_a_cue_above_the_live_one_keeps_the_show_on_the_live_cue`); an
    unchanged save leaves a crossfade alone
    (`saving_the_file_unchanged_mid_crossfade_leaves_the_crossfade_alone`);
    a warm-up the show no longer needs is parked
    (`a_warm_up_the_show_no_longer_needs_is_parked_at_once`).
  - the GL renderer bug sweep (D440, 2026-10-21), headless GL in both
    dialects in `crates/strobe-app/tests/show.rs` only, no hardware run: a
    render-scale change keeps what a warming scene has drawn
    (`a_scale_change_during_a_warm_up_keeps_what_the_warm_up_drew`) and the
    outgoing scene's picture mid-crossfade
    (`a_scale_change_during_a_crossfade_keeps_the_outgoing_picture`).
  - on the T480 (Task 14, release, native GL): the same demo closed with 0
    runtime compiles, loaded in about 0.27 s, and ran its transitions at
    60 fps, with GPU rising from 0.4-0.8 ms to about 1.2-1.3 ms during each
    ([hardware/T480.md](hardware/T480.md)).
  **Not verified:** an HD 4000 (the cost of two scenes at once, VRAM), ANGLE
  on the T480, a 4-hour show with real scenes, and audio-event advance on
  real music (built, D226 and D237, and tested only on synthetic audio).
- [~] Wire presets, MIDI, OSC and hotkeys into the shared `ControlBank`.
  Don't duplicate its toggle, bang or smoothing semantics. (D170-D179,
  2026-10-11.) **Verified, with evidence:**
  - one control model: the mapper writes only `ControlBank::set_normalized`,
    `set` and `press`; `strobe-io` tests pin that a mapped smoothed slider's
    target moves at once and its output eases, that a pad flips a toggle or
    follows it, that a bang counts one press per press, that a dropdown wraps;
  - **OSC end to end**, real UDP into the running app under Xvfb
    (`--osc --osc-port 9477`, datagrams hand-built in `python3`): the log has
    `OSC: listening on 127.0.0.1:9477`, then `/strobe/control/hue_shift 0.800:
    applied`, `/strobe/meta/hue 0.500: applied`, `/strobe/cmd/toggle_blackout
    1.000: applied` with `blackout on` and later `blackout off`,
    `/strobe/cmd/next_scene 1.000: applied` with `Loaded 02-plasma-pulse`,
    `/strobe/control/nope 0.500: unavailable: "nope" is not a control of the
    scene that is playing`, `show control: there is no command
    "not_a_command"`, and `/1/fader1 0.500: unmapped`. The macro strip in the
    screenshot moves to `0.80` and `0.50` from the same messages;
  - **Learn in the real UI**: an `xdotool` click on a macro's Learn button
    (the card says "move a control to bind it", the banner says Learning), then
    `/9/fader 0.300` logged `learned /9/fader -> macro #1`, the mapping was
    written to `show-control.json`, and `/9/fader 0.900` then moved the control
    ([`map-learning-1440x900.png`](images/perform/map-learning-1440x900.png) is
    the armed state, with Learning, Conflict and Resolved rows; Unavailable, Disabled and Conflict rows were read in a taller capture, and Broken is drawn in the headless layout tests but was not read in a screenshot);
  - **MIDI parsing** from recorded byte sequences (a fader sweep, a pad, a
    wheel, a patch change, clock ticks, sysex, malformed and truncated), and
    the worker starting cleanly where there is no MIDI service (this container
    has no `/dev/snd/seq`: `snd-virmidi` cannot be loaded here, so a virtual
    port was not possible);
  - **presets**: capture and apply through the bank, bad names refused, a
    cue's `preset` applied on cue start with an override beating it and a
    missing preset falling back to `default.json`, with zero shader compiles
    (`crates/strobe-app/tests/show.rs`, headless GL, both dialects);
  - hotkeys: parsing, clash and unknown-command rejection, and the D134 focus
    rule over rebound keys (unit tests);
  - `cargo deny` clean; the Windows cross-check builds `strobe-io` with
    `midir` (no C compiler needed, D170).
  **Not verified:** any MIDI hardware (port names, hot-plug timing, a device
  held by another program on WinMM, message rates), Windows or the T480 for any
  of it, OSC from another machine (`--osc-all-interfaces` was only bound, never
  reached from a LAN), and a person's use of Learn with a controller.
  The area-9 sweep (2026-10-17) added logic tested without hardware that a
  controller must confirm: with two identical controllers, unplugging the
  first leaves the second working (now under the plain key; the MAP pane shows
  it reconnecting); a momentary pad held while its cable is pulled lets its
  control go (D372); a program change mapped to a command fires every time
  (D371); and a replug faster than the one-second poll (on ALSA it comes back
  on a new `client:port` and is reopened; on WinMM the port id may be the same
  and the old handle dead, which nothing here detects yet). A fader flood
  while the frame loop is stalled keeps the latest value per source and no
  longer drops notes (D421; `hub::tests`, 100,000 CCs and 200 notes with
  nothing drained); a real controller's message rate is still to be seen.
- [~] LAN remote v1 (D250-D254, 2026-10-13). **Verified, with evidence:**
  - the listener over real loopback sockets in CI
    (`crates/strobe-remote/tests/server.rs`, 17 tests): the page and its
    CSP; a foreign `Host` (421) and `Origin` (403); pairing only with the
    code and an Approve, denial, a replayed code, five wrong guesses burning
    the code; token rotation, revocation dropping open connections, paired
    clients surviving a restart; oversized, malformed, unmasked, binary and
    non-UTF-8 frames; a flood (1008); a full command queue answered busy
    with nothing queued beyond its capacity; a client that stops reading
    dropped; the connection limit (503); idle, unpaired and half-sent
    requests timed out; stop dropping every client at once and freeing the
    port; a public address refused and a taken port explained; and a log
    capture finding no code or token in any log line;
  - interoperability with a real WebSocket implementation: Node 22's
    built-in client (undici) fetched the page, paired, ran `blackout_on` and
    saw the state change, re-authenticated with a rotated token, and was
    refused without an `Origin` (a scratch server on loopback, 2026-10-13);
  - **the running app** under Xvfb with llvmpipe (`--remote --remote-bind
    127.0.0.1`, a paired client seeded in `remote-clients.json`), driven by
    Node's WebSocket client: the log has `remote: listening on
    127.0.0.1:47820`, `client c0000abcd connected`, `blackout on` with
    `remote: ran blackout_on`, `remote: refused toggle_hold: needs a
    playlist; load one on the desktop`, `remote: ran next_scene` with
    `Loaded 01-aurora-gradient`, and `blackout off`; the phone side received
    `authenticated`, a rotated token, and a state message after each change
    (revisions 1 to 4). The title bar's "Remote on" and Stop remote are in
    [`remote-on-1440x900.png`](images/perform/remote-on-1440x900.png);
  - the app side: `strobe_app::lan` tests (nothing listens until started,
    refusals for playlist commands, start, publish and stop), the
    `--remote` flags, and the shell drawn with the remote on and a phone
    waiting at every size without overflow (`shell_tests`);
  - `cargo deny` clean with `sha1` 0.10 added.
  **Not verified:** any phone or tablet (Android Chrome, iOS Safari) over
  Wi-Fi, the page rendered in a real browser, the Windows firewall prompt,
  Windows at all, multiple phones, Wi-Fi loss and sleep, and the T480 soak
  for frame time, idle CPU and memory (L-08).
- [x] Run a tag-triggered release, then inspect:
  - the zip and the ANGLE DLL provenance;
  - the matching PDB archive;
  - the SBOM, checksums and attestations.
  Evidence: **v0.1.0, 2026-10-14** (run 38495718734; D270, Q12 resolved).
  The workflow's three jobs (draft, Windows build, publish) all succeeded,
  after the same three ran green on a throwaway mirror first (run
  38494313118, since deleted). All six assets were downloaded **from the
  release page**, every `.sha256` verified, and `gh attestation verify`
  returned 0 for build provenance and 0 for the CycloneDX predicate. The zip
  holds exactly `strobe.exe`, `libEGL.dll`, `libGLESv2.dll`,
  `d3dcompiler_47.dll`, `LICENSES.chromium.html`, `README.md`, `LICENSE` and
  twelve `*.synScene` folders; the symbols archive holds `strobe.pdb`; the
  SBOM is CycloneDX 1.3 with 279 components. The ANGLE DLLs are covered by
  `LICENSES.chromium.html` and were hash-checked by
  `scripts/fetch-angle.ps1` during the build, which fails the release on a
  mismatch. **v0.2.0's downloaded archive on the T480** (Task 50,
  2026-10-27, [hardware/T480.md](hardware/T480.md)): both checksums and
  both attestations verified, the program ran outside the checkout on
  native and ANGLE-D3D11, and its crash drill symbolicated with the
  release's own `strobe.pdb` (steps 4 and 5 of
  [RELEASE_PLAN.md](archive/RELEASE_PLAN.md), R-03, R-04). **Not yet:** a clean
  machine with no toolchain, and the manual checks R-03 lists.
- [x] A release publishes only after all of `ci.yml` passes on its one
  tagged commit (D521). Evidence: a dry run on the mirror (v0.2.1, run
  41792295320, 2026-11-04, D544): the tag resolved to one commit, all of
  `ci.yml` passed on it, the fat-LTO package passed `package-check`, the
  release was published, and `gh attestation verify` shows its provenance
  naming `refs/tags/v0.2.1` at the tagged commit. **Not recorded:** the
  other two runs D521's test asks for, a dispatch from master refused and a
  second run against the published release stopping in `draft`.
- [x] A release candidate passes `cargo xtask rc` on the T480 (D537,
  D544): on 2026-11-04 a fat-LTO candidate built there passed all 11
  package checks, drew 600 frames on native GL and ANGLE-D3D11, and its
  injected crash symbolicated against the archived PDB, with
  `evidence.json` verdict `pass` ([hardware/T480.md](hardware/T480.md)).
  **Not yet:** the checks the harness leaves to a person.
- [x] A tagged release's own archives pass `cargo xtask rc` behind the
  approval gate (D548). v0.3.0 (e401d98) staged as a draft, and its
  downloaded zip and symbols zip passed on LIGHTNING on 2026-11-05: 11 of 11
  package checks, 600 frames on native GL and ANGLE-D3D11 on the RX 580, and
  the crash symbolicated to `strobe_app::fault::recurse()`
  ([hardware/AMD.md](hardware/AMD.md)). Its provenance attestation names
  `refs/tags/v0.3.0` at e401d98. **Note:** the publish was approved before
  the harness finished. It passed on the same files. v0.6.0 (5abc3ca)
  passed before its publish on LIGHTNING and, from the public download,
  on the mini PC (2026-12-11): 14 of 14 package checks, both backends,
  the crash symbolicated, and `lose-context@60` recovered on both
  ([hardware/AMD.md](hardware/AMD.md),
  [hardware/MINIPC.md](hardware/MINIPC.md)). The same published archives
  passed on the T480's UHD 620 on 2026-12-17: 14 of 14, both backends, the
  crash symbolicated, and `lose-context@60` recovered on native (417 ms)
  and ANGLE-D3D11 (163 ms) ([hardware/T480.md](hardware/T480.md)).
- [ ] Document a clean-machine install, a smoke test, and the
  symbolication steps. Portable-crate CI is not a working macOS app; that
  still needs a suitable GL context provider.

## P1: the 2026-12-18 review's first batches

The review ([reviews/REVIEW_2026-12-18.md](reviews/REVIEW_2026-12-18.md))
found 97 items and #251 to #282 closed 79 and advanced the other 18
([IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md) says which, with what
is left). Each came with unit, shell or headless tests in CI. The boxes below
are for evidence beyond that: what ran on a real machine, and what a real
machine or person still owes. A change that CI covers fully is not repeated
here.

- [x] The playlist clock and resume (P-10, P-12, P-14, D887-D890): the GL show
  tests skip on Windows, so `--test show` ran under WSL Debian with Mesa and
  `STROBE_REQUIRE_HEADLESS_GL=1` on LIGHTNING: 23 passed (#254).
- [x] The stall watchdog and the unexplained-exit report (R-12, R-13, D898):
  `crash_pipeline.rs` runs real processes on Windows, and a slow dump on a
  loaded Windows CI runner showed the watchdog timing the dump as a sleep;
  #263 fixed it (run 50396016594).
- [x] Three early-outs in library scenes (G-13, #258): 1280x720 on LIGHTNING's
  RX 580, native and ANGLE, interleaved runs, in [BENCHMARKS.md](BENCHMARKS.md).
  Not on the T480.
- [ ] Output (M-09, M-10): kill and restore the NDI runtime's reach on
  LIGHTNING and watch the sender come back; the hidden pointer on a second
  display.
- [ ] Output pacing (R-21): a run with the driver's vsync forced off, whose
  `perf:` lines show the display's rate.
- [ ] The phone page (L-12, D894): a real phone walked out of Wi-Fi range.
- [ ] The desktop remote (L-19 to L-21, D916-D918): L-11's third two-machine
  run with #249's logging, to confirm the swallowed second drag is the number
  entry that held it, and the preview off then on.
- [ ] Projector power (L-23, D904): a real unit through a cool-down (L-09).
- [ ] The renderer (G-09 to G-12, C-16, D907, D908): the final run of
  `strobe-gfx`'s tests on a real Mesa through WSL on LIGHTNING (WSL could not
  start after the last test fix; CI's Linux lane runs them on llvmpipe and
  master is green). The picture frame gap is measured (below) and `reallocate`
  is a recovery path with no frame figure.
- [x] Diagnostics on the T480 (R-14, R-16, 2026-12-19, build dbfaa4b1,
  `hardware/T480.md`): `--diagnose` names the native desktop GL 3.3 core
  context on Intel UHD 620 and ANGLE m159-a7c66904 with all four files
  matching; the 22-scene playlist run and the 30-minute soak logs carry the
  `system:`, `hitch:` and memory fields (working set 216 MiB, private 120 MiB
  flat, handles 682 to 672).
- [x] Cue keys after a click (U-13, D1090, 2026-12-20, LIGHTNING): a real window
  driven by window messages to its own handle (the physical mouse was not
  moved): a click on a button, a tap or drag on a value bar and a click on a
  card left Right, Left and Space with the cue commands, with and without
  `surrender_pointer_focus`; Tab then Right kept the key and showed the hint;
  Esc gave the keys back without closing the view, and likewise out of a number entry or the search; the deck fader (the one `egui::Slider`) was staged and also left the keys with the show.
- [x] Diagnose probes (R-14, D955, #285): master's Windows `package` step
  reported `strobe --diagnose` still running after 60 s on the runs for #277
  and #280 (50443089488, 50444101500): a probe's leftover process held its
  output pipe and the reader join waited for it. #285 fixed it; master's
  `windows` job is green since (run 50579786573 on ff24c30e).
- [ ] The test card (M-11, D964): Ctrl+T on a real projector, and in an OBS
  capture of the NDI or Spout feed with the clean feed untouched.
- [x] Hand-load and blackout fades (U-18, D948, 2026-12-19, LIGHTNING, RX 580):
  a hand load with Manual change set to Crossfade 2 s, driven over OSC
  (`/strobe/cmd/next_scene`), the output captured every 200 ms with
  `tools/syn-probes/capture.ps1`: `01-aurora-gradient` to `02-plasma-pulse`
  blends over about 14 captures (distance to the old scene rises 1.9 to 119.6
  while the distance to the new falls 119.7 to 0). A 2 s blackout fade
  (`blackout_fade_on`): mean 99.6 to 0 over about 1.2 s of captures; the fade
  off ramps back 9.8 to 99.4.
- [x] The second live slot (U-32 to U-34, D974 to D977): the compositor and
  show tests run in CI's Linux lane (green on master) and passed locally on
  #298. The cost of the mix: RX 580 1080p +0.75 ms native and +1.32 ms ANGLE;
  T480 720p mix 0.5, `09`+`05` 18.59 to 21.07 ms native (+2.48) and 18.74 to
  21.81 ANGLE (+3.07), `02`+`03` +0.82 and +0.87 (BENCHMARKS.md). Not measured:
  an HD 4000 (no such machine here).
- [ ] Program cache and thumbnails (G-14, G-15, D938, D939, D994): the T480's
  warm total with `strobe-bench --cache`, and a `perf:` log through a thumbnail
  pass with no gap over two budgets. The T480's launch prerender failed this
  on 2026-12-19 (111 scenes in 135.6 s, a hitch about every 5 s of 102 to
  778 ms, worst gap 988.6 ms); #300 (D994) stops the prerender stepping while
  a scene plays on a driver that links on the frame thread, measured on the
  RX 580 with parallel compile switched off, and the T480 re-run is owed
  (G-15, #310). Re-run 2026-12-20 behind 27-leviathan with the library cold:
  worst gap 229.9 ms (one-texel targets, D1119), 81.0 ms (D1121), 63.3 ms
  (D1122, the scene's files read on a worker), 37.4 ms (D1123, #354: the
  text built once, programs looked up a few a frame, the helper's binary
  handed back; T480 at 3c90bef1); warm 59.5, 44.8 and 33.1 ms, none over
  100 ms (`hardware/T480.md`, BENCHMARKS.md). The gaps behind a show are now
  under 40 ms (before D1131 moved a prepared scene's cache reads off the frame
  thread), but the acceptance is no gap over two budgets through a thumbnail
  pass. Run there on 2026-12-22 (91fcbb1d) it failed: 116 to 199 gaps over
  33.3 ms, worst 35.4 s, two driver resets in four runs. D1177 fixes the cause
  (RX 580: 1 gap of 34 to 40 ms where there were 31 to 49 and one of 4.6 to
  7.7 s). The T480 repeated them at f6a611a3: 1 or 2 gaps, worst 52 to 55 ms,
  native, no reset; ANGLE-D3D11 19, worst 838 ms, a driver finishing programs at
  their first draw. As merged (0e28f838) 1 gap a pass, worst 36.5 to 46.0 ms, on
  both. Better, but over two budgets, so this stays unticked. With programs new to
  the driver (`STROBE_NEW_SHADERS=1`, 4add429b, before D1178's ANGLE path was changed): the library on
  native 0 gaps, worst 28.2 ms; on ANGLE-D3D11 the library and the thumbnails over 100 gaps of
  100 to 830 ms each and one driver crash. With ANGLE's path
  changed (9510a0ed) the library has no gap over 50 ms on either; the thumbnails on ANGLE still had 12 and 13 over
  100 ms, worst 746 ms. With the wait counted from when the programs are taken (73c778f1) they
  have none over 50 ms, worst 41.2 ms, and 4 to 8 over 33.3 ms.
- [x] Imported feedback buffers (I-10, D935): the cost of 32-bit floats on the
  T480 against the "Half-float buffers" switch, 2026-12-20: +0.39 ms (+33%) at
  720p and +0.77 ms (+37%) at 1080p for one feedback buffer, +0.65 and +1.02 ms
  for the four-buffer chain (the memory figures are calculated).
- [x] Picture upload (G-10, D961, #299): `strobe-bench --picture-load`, 1080p,
  4096-square picture behind a playing scene: RX 580 native 13.1 to 13.7 ms
  banded (40 ms in 8 MiB bands, about 250 ms whole), ANGLE 7.3 to 9.0 ms; T480
  banded longest 8.3 to 9.5 ms. The T480's native bench stall (about 500 ms in
  `glFinish`, first-use driver work) does not appear in the real app: 63 cue
  changes over 12 picture scenes, 1275 s, 0 runtime compiles, one hitch (398 ms,
  the launch), worst gap 33.7 to 37.1 ms (2026-12-20, ff24c30e). `reallocate`
  is a recovery path with no frame figure (G-12 is Done).
- [ ] MIDI (P-19, P-20, P-04): an encoder, a 14-bit pair, velocity and a MIDI
  clock from a real controller.
- [ ] The desktop remote's preview and IME (L-20, L-22, D966, D967): a stalled
  link between two machines, a CJK input method on the second one, and a
  screenshot pair at 1.0 and 1.5 scale.
- [ ] The sandbox governor (W-10, D953): a weak GPU. The slowed-clock browser
  test and the Worker's miniflare round trip exist (`play-stopped.spec.ts`,
  #311, D1030).
- [x] Audio device loss and return (R-01, D1001): `strobe-audio`
  `capture::loss` plugs and unplugs an injected device into the real worker:
  removal with an error, a silent stall, a device that fails on every open,
  a switch while none is open, and a blocking open. Not yet: a real USB input
  pulled mid-show (the injected card cannot say what a driver reports).
- [x] The ANGLE pin and release tags (R-19, D934, D973): the tag ruleset is
  applied (repository ruleset 29959192) and the weekly check compares
  Chromium milestones since #283 and #284.
- [x] The update notice (R-19, D1001): `strobe --check-for-updates`, one
  request a person starts; `strobe-app` `update` tests the parse, the
  comparison and the line printed.
- [x] The T480's floor and the five scenes the October sweep lacked (G-16,
  D933, 2026-12-21, master d07b7c69, #392): 0.5 to 1.1 ms a frame; scenes 18 to
  22 and 29 timed at 720p and 1080p (BENCHMARKS.md, `hardware/T480.md`).
- [ ] `cargo xtask perfrun` at the T480's desk (G-16).
- [x] A real GPU reset (R-07, D983, D984, #301): `hardware/AMD.md` has the
  RX 580's real event-4101 runs on both backends, before and after, with a
  playlist handed on past the scene that froze. On the T480's UHD 620
  (2026-12-20, ff24c30e) event 4101 is never logged (LiveKernelEvent 141, an
  engine reset): native recovered in place after 10.1 s, ANGLE rebuilt in 551
  and 520 ms (`hardware/T480.md`).
- [x] The T480's GPU reset in a playlist (R-07, D1125, de75b5af, 2026-12-20): a
  scene whose 1x1 prime hangs the GPU recovered and carried on. One loss, the
  stuck scene quarantined at it, no second loss, cue 1 skipped on both loops,
  a 1.95 s freeze, recovery 1057 ms (922 ms of it opening the context, 500 ms
  of that showing the control window: logged by name since D1127).
- [x] The same with the output window hidden (R-07, D1170, #403 with #407,
  2026-12-22): on the T480 every real hang recovered (a freeze of 3.6 to 5.4 s, a
  recovery of 0.3 to 1.2 s), and six runs of 10 minutes with nothing wrong had no
  loss and no false alarm (`hardware/T480.md`).
- [x] A minimised output keeps the show running (D1176, #413, 2026-12-22): on the
  T480, windowed and fullscreen, native and ANGLE-D3D11, with cues on time and
  the picture back at its size, and through a real hang (`hardware/T480.md`).
  A Spout receiver on the RX 580 got changing pictures at the output's size
  meanwhile (`hardware/AMD.md`).
- [ ] The same when Win+D, Alt+Tab or an elevation prompt minimises a fullscreen
  output (D1176): not tried.
- [x] What an NDI receiver gets while the output is minimised (D1176, 133b1ed5,
  2026-12-22): on the RX 580, a receiver on the same PC got the output's size at 58
  to 59 frames a second for 92 s, every sampled picture different
  (`hardware/AMD.md`). A receiver on another computer was not tried.
- [x] A real hang in the browser's preview, twice (D1182, 67b4886b and c27b291a,
  2026-12-22): on the T480 it recovered in 0.3 to 0.4 s, the previewed scene was set
  aside the second time and the live one played on. A simulated freeze that ends in a restart failed at
  67b4886b and passes at c27b291a (#432): the live scene back, no preview
  (`hardware/T480.md`).
- [x] On the T480, ANGLE-D3D11 with `STROBE_NEW_SHADERS=1`, no gap over 100 ms while
  scenes are gone past quickly (D1183). At c27b291a by preview there was none over
  50 ms (worst 41.0), but one of 300 ms by load, and two, 177 and 109 ms, with a playlist.
  With #434 (D1210, D1211, f2d61dc1, 2026-12-23) none is over 100 ms: ten loads worst 63.1 ms,
  a playlist of ten opened behind a scene 44.6 ms, also with a slow disk, on a busy computer
  (`hardware/T480.md`).
- [x] A freeze with several scenes at the graphics card (R-25, D1210, 00b8ac95,
  2026-12-23): on the T480 none is skipped, no cue is lost and the live scene comes back.
- [x] Ninety minutes over our 29 scenes, native, fullscreen at 2560x1440 (67b4886b,
  2026-12-22): on the T480 57.5 to 57.8 fps, 270 cue starts within 0.03 s, no error
  and no steady climb in memory (`hardware/T480.md`).
- [x] v0.7.1's archives (927d51f3) before their publish, 2026-12-23. RX 580 desktop and T480
  (UHD 620): checksums and attestations, `cargo xtask rc` (package, both backends, the crash
  symbolicated), and the copy offer pressed through UI Automation (4 files copied with equal hashes,
  the old folder unchanged, no offer at the next start). T480: ten minutes fullscreen on native, 30
  cues 19.97 to 20.02 s apart, 57.7 to 59.9 fps but for one heavy minute at 50.1, with a browser
  busy; a minute on ANGLE at 60.0 fps with none missed; `--diagnose` in 4 s; a killed run's scene
  named at the next start. RX 580: a preset saved, a close with unsaved edits asked about, and
  `lose-context` recovered in 119 ms with the playlist going on. **Not yet:** NVIDIA, an audio
  device replugged on the archive, a projector, a MIDI controller.
- [x] v0.6.0's own files opened on a real machine (D1185, 67b4886b, 2026-12-22): on the
  T480 everything was kept, the last scene reopened and both Spout senders were live.
- [x] A real hang in a crossfade (R-07, D1175, 3a1faef1, 2026-12-22): on the T480,
  native, output hidden and shown, the first loss names both scenes and sets
  nobody aside, the second sets aside the one that hangs, and its healthy
  partners never are (`hardware/T480.md`). Its Diagnostics card has been seen on
  the RX 580 only.

## P1: merged after the review, #363 to #410

Each change has tests in CI. These boxes are for what ran on a real machine, and
what one still owes; the backlog's entries say what each change was.

- [x] A real GPU hang while a scene plays with the output hidden (R-07): it
  stopped the show on the T480's native GL (UHD 620, 2026-12-21, master de45d3c2,
  #399, `hardware/T480.md`), with no loss, no recovery and no log line after one
  stall. #403 (D1170) is merged, and every hang case recovers there.
- [x] A hang while a scene fades out (R-07): #409 (D1175) is merged; the T480's
  real hangs set aside the scene that hangs and not its partners.
- [x] A display already off (R-23): it held the output to about 18 to 23 fps on the
  T480 (#392). #401 (D1167) is merged, and there a display that was really off came
  on 2.5 s after it was found off, windowed and fullscreen, then 60.0 fps
  (`hardware/T480.md`).
- [x] The slowest library scenes on the T480 (D1151, D1152, #391, #399): at
  1080p native, scenes 19 to 22 are 34 to 49% faster and 29 is 22% faster, three
  runs each, the GPU at 92 to 96 C (BENCHMARKS.md).
- [ ] First-load compile of those scenes: on the T480, 19's about doubled and
  22's is about 1.6 times longer (BENCHMARKS.md).
- [x] An anchored show after a suspended process (D1165): on Windows, a release
  build suspended for 40 s went to its scheduled cue and an unanchored one
  stayed (the decision and #407 do not name the machine).
- [ ] A real sleep (D1165); Linux and macOS do not count it (P-29).
- [x] The stack a recovery needs (D1166): measured on the RX 580; the shipping
  build had about 100 KB of 1 MB to spare and now has 8 MB.
- [x] The save dialog (D1172, #405): driven on the RX 580 desktop, Windows 10, through cancel, a
  folder with no write access, an existing file and names with and without an
  ending.
- [ ] A person has seen the save dialog open in front of Strobe.
- [x] A compile that never completes (D1164): with `STROBE_FAULT=never-compiles`
  on the RX 580 the scene was set aside at 122.9 s and the other 115 were ready.
- [ ] The same with a real stuck driver, a hand load and the thumbnail pass.
- [ ] MIDI: the releases on unplug (D1161), the clock's lost ticks (D1163) and
  its bar (D1155) on a real controller (P-04).
- [ ] A real game controller: learned, used, unplugged and back mid-show (D1320
  to D1324, P-31). Only a scripted one has been played.
- [ ] Projector power: that a warming PT-DZ6700 reads as on over NTCONTROL
  (D1147, L-09).
- [ ] Bars on real music (P-01, P-02, P-27): D1155's figures are generated
  tracks only.
- [ ] The desktop remote across two machines with #377 and #393 on both (L-11).
- [ ] The sandbox's microphone and audio files with a real microphone on the
  deployed site, after #388.

## Regression traps

- `FrameInputs` and `strobe_scene::audio::SCALARS` are authoritative
  contracts; avoid parallel representations.
- Audio, scripts, playlists and input crates must not depend on
  `strobe-gfx`.
- Never put any of these in the frame or paint path: blocking device
  enumeration, shader compilation, heavy I/O, or synchronous GPU readback.
- "Works under llvmpipe" does not prove Windows driver behaviour.
- Keep benchmark frames and timing metadata together. llvmpipe CPU
  timings are not integrated-GPU bandwidth measurements.
- Crash symbols must match the exact executable build.
- On the T480, an agent's crash drill must set `STROBE_DIAG_DIR` inside the
  repo, because the Claude desktop app's MSIX package context breaks the
  AF_UNIX socket at the default location.

## Handoff sequence

1. Read [ROADMAP.md](ROADMAP.md) and
   [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md).
2. Reproduce the baseline before editing.
3. Make one bounded change, with a regression test.
4. Run `cargo xtask ci` and the relevant backend or hardware test.
5. Update the roadmap and the decision records in the same change.
6. Record evidence and uncertainty. Do not turn "compiled" into
   "verified".
