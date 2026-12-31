# strobe-output

Sharing the finished picture with another program, by NDI or Spout (backlog
M-06, D570). It carries one frame out of the engine: the picture as RGBA8,
the two layouts a sender wants, one destination with the show's failure
policy, and a probe for whether the optional runtime is installed. It never
touches GL.

## Role in the workspace

- **Depends on:** `log`, `libloading` on Windows (Spout's DLL is found and
  one export resolved at run time, D571, D572) and, behind the `ndi` feature
  (off by default, on in the app), `grafton-ndi`, which loads the NDI runtime
  at run time too. No Strobe crate, no GL, no window.
- **Depended on by:** `strobe-app` (`strobe_app::output`), which takes the
  picture from `strobe_gfx::share` and hands it to the senders (D573), and
  `strobe_app::share_input`, which drives the receivers through
  `strobe-capture`'s supervisor for `syn_Media` (D575).
- **Does not:** draw anything, own the render loop, decide what is on
  screen, or block the frame. A frame that cannot be sent is dropped and
  counted, never queued.

## Main types / entry points

| Item | What |
|---|---|
| `Frame` | One picture: RGBA8, top row first, `width * height * 4` bytes. `Frame::black` gives a sender something to advertise before the first frame. |
| `Pixels`, `Layout` | A picture lent for one call: RGBA or UYVY 4:2:2, rows top first. What `Sink::send` takes, so the host's buffer is never copied to cross. |
| `SpoutSender` | Spout (Windows): shares a GL texture through the 2.007 library's vtable (D572, D573), creating the sender on the first frame, `UpdateSender` on a resize, and `Release` on drop. |
| `NdiSender`, `NdiOptions` | NDI (the `ndi` feature): name, groups and frame rate; UYVY or RGBA submitted asynchronously; `receivers()` is NDI's connection count. `ndi::TRADEMARK` and `ndi::TOOLS_URL` are the lines NDI's licence asks for. |
| `SpoutReceiver`, `spout_senders` | Spout input (Windows, D575): the senders running now, and one sender read with `ReceiveImage` into a reused buffer, RGBA top row first, on the thread that opened it (Spout's own hidden GL context). Not `Send`. |
| `NdiFinder`, `NdiReceiver` | NDI input (the `ndi` feature, D575): one finder per process that keeps discovering, and a receiver that asks NDI for RGBX/RGBA and copies each frame into a reused buffer. |
| `Received`, `Order` | What a receiver hands back: size and byte order (RGBA or BGRA) of the picture in the caller's buffer. |
| `pixel::to_bgra` | RGBA to BGRA into a reused buffer, alpha kept. |
| `pixel::to_uyvy` | RGBA to UYVY 4:2:2 (BT.709, limited range) at a chosen stride, chroma averaged over each pixel pair, padded tails zeroed. Half the bytes of BGRA, which is why it goes first. |
| `pixel::bgra_len`, `pixel::uyvy_len` | The buffer a frame needs. |
| `SharedTexture` | The GL texture lent for one call to a sender that shares GPU memory: name, target and size. |
| `Sink` | One destination: `send(Pixels)`, `send_texture`, `receivers`, and `close` for a backend whose release has a thread. |
| `Output` | The show's policy around a sink: `show`, `show_texture`, `reopen`, `shut`, `status`, `reason`, `receivers`, `sent`, `dropped`. A failing sink is closed, dropped and said once. `show_audio` sends sound (D1100), counted by `sound_sent` and `sound_refused`; refused sound does not stop the picture. |
| `probe::ndi_runtime`, `probe::spout_library` | Whether the runtime is on this machine, without loading it, so the app can say what to install. |

## Usage

```rust
use strobe_output::{Frame, Output, Pixels, Problem, Sink};

struct Nowhere;

impl Sink for Nowhere {
    fn send(&mut self, frame: Pixels<'_>) -> Result<(), Problem> {
        println!("{}x{}", frame.width, frame.height);
        Ok(())
    }
}

let mut output = Output::open("Strobe", Box::new(Nowhere));
let mut buffer = Vec::new();
let frame = Frame::black(1920, 1080, &mut buffer);
output.show(frame.pixels());
```

## Testing

```bash
cargo test -p strobe-output                  # NDI is off by default
cargo test -p strobe-output --features ndi   # as the app builds it
```

The pixel packing is checked against the BT.709 equations for the three
primaries and for black and white, at an odd width and at a padded stride;
the failure policy against a fake sink (one close per outage, frames counted,
reopening only when down); the probes against a scratch folder.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- The Spout sender shares the renderer's texture with nothing read back,
  calling `SpoutLibrary.dll`'s vtable (D572, D573). The release ships the
  library beside `strobe.exe`, pinned like ANGLE (D576), and a build finds
  it there or on `PATH`. It needs a **64-bit** Spout library (a 32-bit one,
  such as the copy inside Synesthesia, is refused by name) and it needs
  Windows (backlog M-06). Verified on the development machine: a live
  sender at a fixed 1280x720 listed by an independent receiver-side probe,
  a receiver built on Spout's own SDK reading the picture, OBS showing it,
  and gone from the list after a clean exit.
- The NDI sender is built with the app; it needs the NDI 6 runtime at run
  time and says where to get it when there is none. It is verified end to
  end on the development machine with NDI 6 Tools installed (an independent
  receiver took 56 fps of the right picture, and OBS with DistroAV showed
  it); Resolume, TouchDesigner and MadMapper as receivers, a second machine
  over the network and a 30-minute stream are not (backlog M-06).
- The cost of sharing (the scaled draw, the UYVY pack and its asynchronous
  readback) is measured on the RX 580 (`strobe-bench --share`) and not on
  the T480, which is the number backlog M-06's acceptance test wants
  (backlog M-06).
- The app keeps a list of senders, up to eight, each Spout or NDI with its
  own name and picture, full or clean (D1075); an NDI stream can be clean.
  One `Output` is still one sender, so each fails alone (D1078). An NDI
  sender can carry the sound the app hears (`Sink::send_audio`, `AudioChunk`,
  D1100) with picture and sound stamped from one clock (D1101); alpha is later
  work (backlog M-06).
- Spout input is verified end to end on the development machine (Strobe to
  Strobe, upright and exact, lost and back), and so is NDI input with NDI 6
  Tools installed, and from OBS (DistroAV) as a third-party NDI sender; no
  third-party Spout sender has been the source yet (backlog M-07).
- Spout input reads the picture back on the capture thread and the app
  uploads it, as a camera's; the zero-copy `ReceiveTexture` path is not
  taken until the T480 measures that cost (backlog M-07).
- `pixel::to_bgra` and `pixel::to_uyvy` are the CPU reference for the GPU
  packing in `strobe_gfx::share`; the app sends what the GPU packed, by
  design (D573).
- Alpha is carried in the frame and in BGRA, but nothing produces a
  non-opaque picture yet, by design until an output reads it (D248).
