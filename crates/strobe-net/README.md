# strobe-net

TCP and UDP sockets that are read with a timeout and lose nothing when it runs
out. Windows' own do: a message that arrives in that moment is taken off the
socket and not handed over (D1143).

## Role in the workspace

- **Depends on:** nothing but std, not even another Strobe crate.
- **Depended on by:** `strobe-remote`, `strobe-io`, `strobe-projector`,
  `strobe-shadertoy` and `strobe-app`: everything that waits on a socket.
- **Does not:** speak a protocol, open or accept a connection, or start a
  thread.

## Main types / entry points

| Item | What |
|---|---|
| `TimedStream` | A TCP connection. `Read` and `Write`, `set_wait` for the read timeout. |
| `TimedUdp` | A UDP socket. `recv_from`, `send_to`, `set_wait`. |

Both are made with `From` the std socket and own it. `set_read_timeout`
anywhere else in non-test code fails `strobe_conventions::timed_reads`.

## Status and known gaps

- `ureq` (Shadertoy imports) reads its own sockets with timeouts and is not
  covered; a lost read there is a failed download that says so, by design
  (D1159).
