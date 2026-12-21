// ============================================================================
// Module:       strobe_remote::timed
// Description:  Reading a TCP socket that has a read timeout without losing
//               what arrives as the timeout runs out, which Windows does.
//
// Dependencies: std::io, std::net
// ============================================================================

//! A timed read that keeps its data (L-26, D1143).
//!
//! Every connection here reads with a short timeout, so its thread can look
//! at its timers between messages. On Windows that is not safe by itself:
//! when bytes arrive at the very moment `SO_RCVTIMEO` runs out, `recv` fills
//! the buffer and then fails with `ERROR_IO_PENDING` (os error 997), which
//! does not say how many bytes it took. They are gone from the socket, so the
//! stream has a hole in it, and the session could only end: a paired phone
//! was disconnected for sending a message at the wrong microsecond.
//!
//! [`Timed`] waits with a one-byte peek and reads only once something is
//! there. A peek that loses the same race takes nothing from the socket, so
//! it counts as an empty wait and the next one finds the bytes. The read
//! after a peek that succeeded returns at once and so never times out.

use std::io::{self, Read};
use std::net::TcpStream;

/// Windows' `ERROR_IO_PENDING`: a timed `recv` lost the race described above.
const IO_PENDING: i32 = 997;

/// A socket with a read timeout, read safely (see the module docs).
pub(crate) struct Timed<'a>(pub(crate) &'a TcpStream);

impl Read for Timed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // The peek lands in the caller's own buffer: a byte the system
        // writes late is written where the read after it writes anyway.
        if let Some(first) = buffer.get_mut(..1) {
            match self.0.peek(first) {
                Ok(_) => {}
                Err(error) if cfg!(windows) && error.raw_os_error() == Some(IO_PENDING) => {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Err(error) => return Err(error),
            }
        }
        self.0.read(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result, ensure};
    use std::io::Write as _;
    use std::time::{Duration, Instant};

    /// One sender whose messages land all around the reader's 1 ms timeout,
    /// for `run`: how many arrived, or what went wrong.
    fn race(seed: u64, run: Duration) -> Result<u32> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let mut sender = TcpStream::connect(listener.local_addr()?)?;
        sender.set_nodelay(true)?;
        let (receiver, _) = listener.accept()?;
        receiver.set_read_timeout(Some(Duration::from_millis(1)))?;
        let sending = std::thread::spawn(move || -> io::Result<u32> {
            let end = Instant::now() + run;
            let mut random = seed;
            let mut sent = 0_u32;
            while Instant::now() < end {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let due = Instant::now() + Duration::from_micros(400 + (random >> 40) % 2_400);
                while Instant::now() < due {
                    std::thread::yield_now();
                }
                sender.write_all(&sent.to_le_bytes())?;
                sent += 1;
            }
            Ok(sent)
        });
        let mut got = Vec::new();
        let mut next = 0_u32;
        let mut buffer = [0_u8; 256];
        loop {
            match Timed(&receiver).read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => got.extend_from_slice(buffer.get(..read).unwrap_or_default()),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("reading after message {next}"));
                }
            }
            while let Some(whole) = got.first_chunk::<4>() {
                let value = u32::from_le_bytes(*whole);
                ensure!(value == next, "message {next} was lost: {value} came");
                next += 1;
                got.drain(..4);
            }
        }
        let sent = sending
            .join()
            .map_err(|_| anyhow::anyhow!("the sender panicked"))??;
        ensure!(sent == next, "{sent} sent, {next} arrived");
        Ok(next)
    }

    #[test]
    fn a_message_that_arrives_as_the_wait_runs_out_is_neither_lost_nor_an_error() -> Result<()> {
        // With a plain timed read this fails on Windows within a few
        // thousand messages (os error 997); elsewhere it always passes.
        let run = Duration::from_secs(if cfg!(windows) { 6 } else { 1 });
        let races: Vec<_> = (1..=8_u64)
            .map(|seed| std::thread::spawn(move || race(seed * 7_919, run)))
            .collect();
        for one in races {
            let arrived = one
                .join()
                .map_err(|_| anyhow::anyhow!("a race panicked"))??;
            ensure!(arrived > 0, "messages went through");
        }
        Ok(())
    }

    #[test]
    fn an_empty_wait_and_a_closed_peer_read_as_they_always_did() -> Result<()> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let sender = TcpStream::connect(listener.local_addr()?)?;
        let (receiver, _) = listener.accept()?;
        receiver.set_read_timeout(Some(Duration::from_millis(20)))?;
        let mut buffer = [0_u8; 8];
        let quiet = Timed(&receiver).read(&mut buffer);
        ensure!(
            quiet.as_ref().is_err_and(|error| matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )),
            "nothing yet is a timeout: {quiet:?}"
        );
        drop(sender);
        receiver.set_read_timeout(Some(Duration::from_secs(5)))?;
        ensure!(
            Timed(&receiver).read(&mut buffer)? == 0,
            "a peer that left is the end of the stream"
        );
        Ok(())
    }
}
