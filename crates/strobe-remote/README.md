# strobe-remote

Strobe's LAN show remote: a phone or tablet on the same network runs the show
(next/previous, hold, restart, extend, skip section, blackout, tap tempo)
while the laptop drives the projector. The design and threat model are in
[`REMOTE_CONTROL_PWA_RESEARCH.md`](../../docs/REMOTE_CONTROL_PWA_RESEARCH.md);
the decisions are D232, D236, D250 to D254, D468, D469 and D856.

**Pairing asks the host, with no code (D468, D469).** A phone's page asks
for a name and sends `request_pair`; another Strobe sends
`request_desktop`. Either becomes a request the host operator approves or
denies, bounded at four waiting, one per address, and 30 s after a Deny.
The six-digit code of D251 and the version-1 `pair` message are still
parsed, so an old page gets a clear refusal, but the app never opens
pairing any more.

**An older Strobe picked from the list.** v0.6.0 and earlier do not know
`hold_on`, `hold_off` or a tap's `at_ms`. When such a host answers one with
"not understood", the page sends `toggle_hold` or a bare tap again and from
then on, and keeps its tabs.

**Discovery (D468).** A host with the remote on answers a broadcast query
on UDP 47813 with its name, port and whether it takes desktop controllers;
another Strobe lists who answered ([`discovery`](src/discovery.rs)). A listed host
keeps its address while it is heard from: an answer with its id from another
address is ignored. A machine answering first, or under the same name, is
not stopped: discovery is for a trusted network (D252).

The crate holds the protocol, the bridge to the app thread, pairing and
paired clients, discovery, and the listener. The listener is **opt-in**: nothing binds
until the app calls `Server::start`. It never touches the renderer, the
playlist or the UI: a command goes onto `bridge::Remote`, the app takes it off
`bridge::AppEnd` on its own thread and runs it through the same command path a
key, a pad or an OSC message uses (D172, D232, D254).

It is a **plain-HTTP remote for trusted networks** by default. The page is
an installable web app (D517): a manifest, the brand icons and a
network-first service worker are served beside it. The worker and the
install prompt need a secure context, which a phone gets through the
operator's HTTPS proxy (D258); real phones are still to be tested
(backlog L-07).

Stopping or moving the listener lets go of every pad a phone still held
(the release is drained into the app before the listener's `running()`
check), and a connection that came through the configured proxy is not
counted by the per-address failure limiter: its pairing request is keyed by
connection, so proxied phones wait and are denied one by one. A release from
a phone that does not hold a pad is ignored while another holds it (D856).
A phone's own release is never refused for its rate or a slow link, and a phone
silent for 6 s with a pad down lets go of it (D1144).

**Desktop-to-desktop control (D275):** the same listener also supports a
native Strobe controller that mirrors the complete host control window,
including scene editing and file operations. `pair_desktop` requires the
host's explicit full-desktop switch and a separately labelled approval;
ordinary phone tokens and old stored records never gain this permission.
A desktop grant is never saved and is revoked when the host switches full
desktop access off or stops listening.
One connection leases input at a time. Stop, revoke, overflow and app loss
release the lease and reset held input. Since D870 the app sends its window as
drawing data (shapes, text layouts and textures, only what changed) at up to
30 Hz, and D871 sends only the difference between frames; JPEG captures at
most 5 Hz remain for an older peer. The network bridge keeps only the latest
frame. Text copied
by a host widget is returned explicitly, without reading its OS clipboard.
The controls also travel as data (D513): once leased, a controller sends
`desktop_controls_open`, the host publishes its scene and output banks
(definitions once per bank id, then values), and the controller draws them
itself and sends back `desktop_control` edits. The lease holder may send 120
messages a second for this, where any other client keeps 10. Just before
each frame, such a controller also gets `desktop_layout`: the host window's size and where that frame
has each control row, so it draws its own copies over them at that size,
scaled with the picture (D515, D519).
From D870 the host sends its UI as binary `SPF1` drawing frames after
`desktop_paint_open`, and from D878 a controller that sends
`desktop_preview {on}` (on by default) also gets the live scene preview as a
binary `SPV1` message: the revision and a JPEG of at most 384 px, about ten a
second, only when it changed. The controller draws it at the preview's slot in
the paint stream, in the host's drawing order. It lives in one newest-wins slot, so it never queues behind
paint frames. A host from before D878 answers `invalid_request`.
See [the user guide](../../docs/USER_GUIDE.md#control-another-strobe-desktop).

**Venue mode (D288):** a headless show machine is controlled with no click at
it. `strobe --make-remote-trust FILE` writes 32 random bytes as hex (it
refuses to overwrite); the host starts with `--remote-trust FILE` and full
desktop access on, and a controller that proves it holds the same file is
paired for full desktop control with no approval. The proof is a challenge
and response, never the secret: the host sends a random nonce and the
controller answers `HMAC-SHA256(secret, framed(context, nonce, host, controller
id))`, compared in constant time and good for one answer ([`trust`](src/trust.rs)).
Failed proofs back off per address and globally. A trusted pairing lasts as
long as its connection, shows in the paired list as *trusted*, and the host
operator can revoke it for the run. The controller's half (D294) is in
`strobe-app`: the laptop proves the file only in answer to its own
`trust_start` on that connection (it refuses an unsolicited challenge, so it
is never a signing oracle), binds the proof to
[`client::host_header`](src/client.rs), the exact `Host` it sent, uses a stable
id made by [`trust::new_controller_id`](src/trust.rs), and reconnects with a
1 s, 2 s, 4 s ... 15 s backoff until told to stop. See
[the user guide](../../docs/USER_GUIDE.md#venue-mode-an-unattended-show-machine).

## Role in the workspace

- **Depends on:** `serde`, `serde_json`, `getrandom` (tokens, nonces and the legacy code),
  `sha2` (stored token digests, the page's CSP hashes), `sha1` (the WebSocket
  handshake only, D250), `hmac` (the venue trust file's proof, D288), `log`, and `strobe-net` for its sockets (D1143).
- **Depended on by:** `strobe-app` (`lan.rs`, Settings' Remote section, the
  title bar's "Remote on" and Stop).
- **Never depends on:** any other Strobe crate, a window or egui.

## Main types / entry points

| Item | What |
|---|---|
| `ClientMessage` | `hello`, `request_pair` (a phone, by name, D469), `pair` (the frozen version-1 code message), `authenticate`, `command`, `ping` (and the desktop extension's, `request_desktop` among them, and venue mode's `trust_start` and `trust_proof`, and the performance feed's `perf_open` and `perf_close`; the phone page's `show_open`, `act`, `preview_open`, `preview_close`, `hosts_open` and `thumbs`, D763-D765, D767). Internally tagged by `type`, `deny_unknown_fields`: an unknown type or field fails to parse rather than being ignored. |
| `RemoteCommand` | The allowlist: no files, scripts, shaders or settings. A phone picks a cue, scene, preset, palette (D1346), favourite or macro, or sets one of four meta levels, with `show::Act`, by index into the lists it was sent or by name, never by path (D763). |
| `ServerMessage` | `hello`, `paired`, `authenticated`, a revisioned `state` snapshot, `command_result`, `error`, `pong`, and `perf` (D567, D766), `show`, `live`, `preview`, `hosts` and `thumb` (D763-D765, D767) to a connection that asked for them. A `paired` after `authenticated` is a token rotation (D251). |
| `negotiate`, `decode_client`, `ServerMessage::error` | Version 1 to `PROTOCOL_VERSION`, a bounded and validated decode (`MAX_MESSAGE_BYTES` 4096, `MAX_SECRET_LEN` 128), errors cut to `MAX_ERROR_LEN` (D236). |
| `bridge::bridge(capacity)` | `(Remote, AppEnd)`: a bounded command queue with a reply per request, a revisioned `Snapshot` (D232), one slot for the newest performance sample (`publish_perf`, `perf`, D567), and for the phone page the show lists, the live state and the newest preview picture, each published only while a connection watches (`show_wanted`, `preview_wanted`, D763, D765). |
| `show::ShowLists`, `LiveState`, `Act`, `HostEntry` | The phone page's lists, its live state, its actions and the Strobes it can switch to, each bounded (D763, D764). |
| `perf::PerfSample` | One second of the host's frame timing for the live feed (D567): frame rate, late and missed frames, worst gap, GPU and CPU time, scale, the control window's cost by part, and the slowed and not-foreground states. Tolerates fields it does not know, so a later host can add one. `line` and `csv_row` print it. |
| `server::Server` | `start(ServerConfig, Remote, Clients)`, `stop`, `url`, `warning`, `advertising`, `pairing_requests`, `decide`, `connections`, `revoke`, `revoke_desktop`, `revoke_all`; `open_pairing` and `pairing_code` remain for the legacy code, which the app no longer opens. `Limits` holds every bound (D250, D252). |
| `server::net` | `scope` (loopback, private, link-local, every interface, public), `lan_address`, `is_local_address` (D461), `host_matches`. |
| `pairing::Pairing` | Requests waiting for Approve or Deny and their bounds (D468, D469); the legacy six-digit code, its attempt limit and expiry (D251). |
| `discovery::Responder`, `Scanner` | The host's answer to a LAN query and the controller's list of hosts, with `PORT` 47813, a reply rate limit and a forgetting time (D468). |
| `clients::Clients` | Paired clients in `remote-clients.json`: token digests, rotation, revocation (D251); each one's name, platform, address, kind and last-seen time for the desktop's list (D500). |
| `trust::TrustSecret`, `Challenge`, `Limiter` | The venue trust file (make, load, parse), the single-use HMAC challenge, and the failed-proof limiter (D288). |
| `secret::Token` | A 256-bit token that prints as `***` and is not `Serialize`. |
| `client::Connection` | Native worker transport: private IP address, bounded handshake/frame reader, random client masks and socket timeouts. |
| `desktop::Desktop` | Host opt-in, exclusive connection lease, bounded ordered UI inputs and latest shared image/explicit clipboard output. |

The optional desktop extension adds `pair_desktop`, `desktop_open`,
`desktop_input`, `desktop_frame` and `desktop_clipboard`; venue mode adds
`trust_start`, `trust_challenge` and `trust_proof`. The live performance feed (D567) adds
`perf_open`, `perf_close` and `perf`: a desktop controller asks, needs no
lease, and then gets one sample a second; a paired phone may ask too (D766),
and nothing is
sent to a connection that did not ask, since an older controller closes on a
message type it does not know. Original protocol
v1 messages retain their exact wire representation. A host without the
extension refuses the new message instead of executing a partial command.
Native tokens are held only in the controller process and use the same
authentication and rotation flow as phone tokens.

## The listener

```text
GET /    the controller page (src/server/controller.html, embedded)
GET /ws  WebSocket, protocol v1
```

Host must be the bound IP literal and port, Origin exactly the page's own;
frames are bounded before they are read; clients are rate-limited, timed out
when idle or unpaired, and dropped when they stop reading. There is no
outbound queue. `tests/server.rs` drives all of it over real sockets,
adversarial cases included, and `tests/properties.rs` feeds generated
messages and HTTP request heads to the decoders and the head reader.

## Notes

- `Ping` and `Pong` are empty struct variants, not unit variants:
  `deny_unknown_fields` does not reach a unit variant of an internally tagged
  enum, so a unit `Ping` accepted `{"type":"ping", <anything>}`.
- Tokens, names and the legacy codes travel only in message bodies, never URLs or logs.
- The HTTP head reader is separate from the Shadertoy listener's on purpose
  (D250): this one reads with a deadline and hands the rest to the WebSocket.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- The listener, pairing by approval and the phone page are built and tested
  over real sockets. Real phones are still untested: Android Chrome and iOS
  Safari over Wi-Fi, and the install prompt, an offline launch and an update
  through the operator's HTTPS proxy (backlog L-03, L-06, L-07).
- The soak is not done: several phones, stop and start, Wi-Fi loss, command
  floods, idle cost and the Windows firewall prompt on a real machine
  (backlog L-08).
- The phone page refuses taps into a stalled link and says "no answer"
  (L-12), a paired client over its rate is told Busy and keeps its
  connection (L-13), and one address cannot hold every slot (L-14); none of
  that has been walked on a real phone out of Wi-Fi range (backlog L-12).
- The phone's lists redraw by section and keep the armed row (D946), a cue
  or favourite act names the lists revision it saw, and a pairing request is
  a banner in every view (D944). Presets and favourites still travel in the
  lists message, by design (D967).
- The desktop remote is built (D870) and measured on two machines, but the
  cause of two dropped sessions is not named, a second drag after a drag on
  a drawn control row can be swallowed, and the preview's cost on the T480
  and its bandwidth between two machines are unmeasured (backlog L-11,
  L-19, L-20). A slow reader keeps its session and loses only preview
  frames (D966), tested on loopback only.
- The drawn session sleeps until woken (ten wake-ups a second idle, D967).
  A CJK input method is untried on a second machine, and the screenshot pair
  at two scales is not taken (backlog L-22).
- Plain HTTP is for trusted networks only, by design (D252): the page is an
  installable app only through the operator's own HTTPS proxy (D258).
