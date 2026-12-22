// ============================================================================
// Module:       strobe_net (library crate root)
// Description:  TCP and UDP sockets that are read with a timeout, without
//               losing what arrives as the timeout runs out, which Windows
//               does.
//
// Dependencies: std::io, std::net
// ============================================================================

//! Timed reads that keep their data (D1143, D1159).
//!
//! Almost every socket in Strobe is read with a short timeout, so its thread
//! can look at a stop flag or its timers between messages. On Windows that is
//! not safe by itself. When data arrives at the very moment `SO_RCVTIMEO` runs
//! out:
//!
//! - a TCP `recv` fills the buffer and then fails with `ERROR_IO_PENDING`
//!   (os error 997), which does not say how many bytes it took. They are gone
//!   from the socket, so the stream has a hole in it;
//! - a UDP `recv_from` takes the datagram off the socket and reports a
//!   timeout. Nothing says that there was one.
//!
//! [`TimedStream`] and [`TimedUdp`] wait with a peek and read only once
//! something is there. A peek that loses the race takes nothing, so it is
//! tried again and finds the data. The read after it returns at once and so
//! never times out. The cost is one more system call for each read that finds
//! something.
//!
//! They own their socket and give it back to nobody, so a plain timed read
//! cannot be written by accident: `strobe_conventions::timed_reads` fails the
//! build for `set_read_timeout` anywhere else outside tests.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

/// Windows' `ERROR_IO_PENDING`: a timed receive lost the race above.
const IO_PENDING: i32 = 997;

/// Windows' `WSAEMSGSIZE`: a datagram is longer than the buffer. For a
/// one-byte peek that is to say one is there.
const MESSAGE_SIZE: i32 = 10040;

/// Waits with `peek` until something is there to read. A peek that lost the
/// race left the data where it was, so the next returns at once.
fn wait(mut peek: impl FnMut() -> io::Result<usize>) -> io::Result<()> {
    /// Races lost in a row before it is called an empty wait. One is rare
    /// and two have not been seen; this only bounds the loop.
    const TRIES: u32 = 8;
    for _ in 0..TRIES {
        match peek() {
            Err(error) if cfg!(windows) && error.raw_os_error() == Some(IO_PENDING) => {}
            outcome => return outcome.map(|_| ()),
        }
    }
    Err(io::ErrorKind::WouldBlock.into())
}

/// A TCP connection read with a timeout (see the module docs).
#[derive(Debug)]
pub struct TimedStream(TcpStream);

impl From<TcpStream> for TimedStream {
    fn from(stream: TcpStream) -> Self {
        Self(stream)
    }
}

impl TimedStream {
    /// How long a read waits for something to arrive before it fails with
    /// `WouldBlock` or `TimedOut`; `None` waits for ever. Every clone shares
    /// it.
    pub fn set_wait(&self, wait: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(wait)
    }

    /// How long a write waits for room. On Windows a write that times out
    /// has still been taken whole and will be delivered (D1159): never send
    /// the same bytes again after one.
    pub fn set_write_timeout(&self, wait: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(wait)
    }

    /// Sends small writes at once.
    pub fn set_nodelay(&self, on: bool) -> io::Result<()> {
        self.0.set_nodelay(on)
    }

    /// Another handle on the same connection.
    pub fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    /// Closes one or both directions, waking a read in progress.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.0.shutdown(how)
    }

    /// The address at this end.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }

    /// The address at the other end.
    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.0.peer_addr()
    }
}

impl Read for TimedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // The peek lands in the caller's own buffer: a byte the system
        // writes late is written where the read after it writes anyway.
        if let Some(first) = buffer.get_mut(..1) {
            wait(|| self.0.peek(first))?;
        }
        self.0.read(buffer)
    }
}

impl Write for TimedStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// A UDP socket read with a timeout (see the module docs).
#[derive(Debug)]
pub struct TimedUdp(UdpSocket);

impl From<UdpSocket> for TimedUdp {
    fn from(socket: UdpSocket) -> Self {
        Self(socket)
    }
}

impl TimedUdp {
    /// How long a read waits for a datagram before it fails with `WouldBlock`
    /// or `TimedOut`; `None` waits for ever.
    pub fn set_wait(&self, wait: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(wait)
    }

    /// Allows sending to a broadcast address.
    pub fn set_broadcast(&self, on: bool) -> io::Result<()> {
        self.0.set_broadcast(on)
    }

    /// The next datagram, its length and where it came from.
    pub fn recv_from(&self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        if let Some(first) = buffer.get_mut(..1) {
            wait(|| match self.0.peek_from(first) {
                Err(error) if cfg!(windows) && error.raw_os_error() == Some(MESSAGE_SIZE) => Ok(1),
                outcome => outcome.map(|(length, _)| length),
            })?;
        }
        self.0.recv_from(buffer)
    }

    /// Sends one datagram.
    pub fn send_to(&self, datagram: &[u8], to: SocketAddr) -> io::Result<usize> {
        self.0.send_to(datagram, to)
    }

    /// The address bound.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result, anyhow, ensure};
    use std::net::TcpListener;
    use std::time::Instant;

    /// Calls `send` with 0, 1, 2 and so on for `run`, at gaps that land all
    /// around a 1 ms timeout; how many it sent.
    fn send_around_the_timeout(
        seed: u64,
        run: Duration,
        mut send: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<u32> {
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
            send(&sent.to_le_bytes())?;
            sent += 1;
        }
        Ok(sent)
    }

    fn empty(error: &io::Error) -> bool {
        matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        )
    }

    /// Runs `one` with `count` seeds at once.
    fn at_once(count: u64, one: fn(u64) -> Result<()>) -> Result<()> {
        let races: Vec<_> = (1..=count)
            .map(|seed| std::thread::spawn(move || one(seed * 7_919)))
            .collect();
        for race in races {
            race.join().map_err(|_| anyhow!("a race panicked"))??;
        }
        Ok(())
    }

    fn tcp_race(seed: u64) -> Result<()> {
        let run = Duration::from_secs(if cfg!(windows) { 6 } else { 1 });
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut sender = TcpStream::connect(listener.local_addr()?)?;
        sender.set_nodelay(true)?;
        let mut receiver = TimedStream::from(listener.accept()?.0);
        receiver.set_wait(Some(Duration::from_millis(1)))?;
        let sending = std::thread::spawn(move || {
            send_around_the_timeout(seed, run, |bytes| sender.write_all(bytes))
        });
        let mut got = Vec::new();
        let mut next = 0_u32;
        let mut buffer = [0_u8; 256];
        loop {
            match receiver.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => got.extend_from_slice(buffer.get(..read).unwrap_or_default()),
                Err(error) if empty(&error) => {}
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
            .map_err(|_| anyhow!("the sender panicked"))??;
        ensure!(sent > 0 && sent == next, "{sent} sent, {next} arrived");
        Ok(())
    }

    fn udp_race(seed: u64) -> Result<()> {
        let run = Duration::from_secs(if cfg!(windows) { 4 } else { 1 });
        let socket = TimedUdp::from(UdpSocket::bind("127.0.0.1:0")?);
        socket.set_wait(Some(Duration::from_millis(1)))?;
        let to = socket.local_addr()?;
        let sending = std::thread::spawn(move || {
            let from = UdpSocket::bind("127.0.0.1:0")?;
            send_around_the_timeout(seed, run, |bytes| from.send_to(bytes, to).map(|_| ()))
        });
        // Reads on for a moment after the sender, for what is still queued.
        let end = Instant::now() + run + Duration::from_millis(500);
        let mut buffer = [0_u8; 64];
        let mut got = 0_u32;
        while Instant::now() < end {
            match socket.recv_from(&mut buffer) {
                Ok((length, _)) => {
                    ensure!(length == 4, "a whole datagram, not {length} bytes");
                    got += 1;
                }
                Err(error) if empty(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let sent = sending
            .join()
            .map_err(|_| anyhow!("the sender panicked"))??;
        ensure!(sent > 0 && sent == got, "{sent} sent, {got} arrived");
        Ok(())
    }

    #[test]
    fn a_message_that_arrives_as_the_wait_runs_out_is_neither_lost_nor_an_error() -> Result<()> {
        // With a plain timed read this fails on Windows within a few
        // thousand messages (os error 997); elsewhere it always passes.
        at_once(8, tcp_race)
    }

    #[test]
    fn a_datagram_that_arrives_as_the_wait_runs_out_is_not_lost() -> Result<()> {
        // With a plain timed `recv_from` Windows loses nearly one in a
        // hundred of these; elsewhere it always passes.
        at_once(4, udp_race)
    }

    #[test]
    fn an_empty_wait_and_a_closed_peer_read_as_they_always_did() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let sender = TcpStream::connect(listener.local_addr()?)?;
        let mut receiver = TimedStream::from(listener.accept()?.0);
        receiver.set_wait(Some(Duration::from_millis(20)))?;
        let mut buffer = [0_u8; 8];
        let quiet = receiver.read(&mut buffer);
        ensure!(
            quiet.as_ref().is_err_and(empty),
            "nothing yet is a timeout: {quiet:?}"
        );
        drop(sender);
        receiver.set_wait(Some(Duration::from_secs(5)))?;
        ensure!(
            receiver.read(&mut buffer)? == 0,
            "a peer that left is the end of the stream"
        );
        Ok(())
    }

    #[test]
    fn a_datagram_is_read_whole_after_its_first_byte_was_peeked() -> Result<()> {
        let socket = TimedUdp::from(UdpSocket::bind("127.0.0.1:0")?);
        socket.set_wait(Some(Duration::from_secs(5)))?;
        let from = UdpSocket::bind("127.0.0.1:0")?;
        from.send_to(&[7; 900], socket.local_addr()?)?;
        from.send_to(&[], socket.local_addr()?)?;
        let mut buffer = [0_u8; 2048];
        let (length, sender) = socket.recv_from(&mut buffer)?;
        ensure!(length == 900, "all of it: {length}");
        ensure!(sender == from.local_addr()?, "from its sender: {sender}");
        ensure!(
            socket.recv_from(&mut buffer)?.0 == 0,
            "and an empty datagram is one too"
        );
        Ok(())
    }

    #[test]
    fn races_lost_for_ever_end_as_an_empty_wait() {
        let mut tries = 0;
        let outcome = wait(|| {
            tries += 1;
            Err(io::Error::from_raw_os_error(IO_PENDING))
        });
        assert!(outcome.is_err(), "it ends");
        if cfg!(windows) {
            assert!(
                outcome.is_err_and(|error| empty(&error)) && tries > 1,
                "after trying again, as nothing yet"
            );
        }
    }
}
