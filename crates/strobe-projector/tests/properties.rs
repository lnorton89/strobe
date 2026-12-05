// ============================================================================
// Module:       properties (integration test)
// Description:  Property tests for what a projector, or anything answering
//               on its port, can send: line reads, greetings, MAC and subnet
//               text, all without a panic and within their bounds.
//
// Dependencies: anyhow, proptest; strobe-projector
// ============================================================================

//! The projector service talks to whatever answers on the LAN, and reads
//! its config from a file a person edits (D502, D518).
//!
//! Each property feeds the parsers generated input, arbitrary and shaped
//! like the real thing (PJLink greetings, CR-terminated lines, MAC and CIDR
//! text), and checks they never panic and stay bounded: a line no longer
//! than a projector line can be, a scan no larger than a scannable network.
//! A failing case is shrunk and kept in
//! `tests/properties.proptest-regressions`, replayed first on every run.

use anyhow::{Result, anyhow};
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence, TestRunner};
use std::io::Cursor;
use strobe_projector::config::{Subnet, parse_mac};
use strobe_projector::wire;

/// Where shrunk failures are kept, relative to this crate.
const REGRESSIONS: &str = "tests/properties.proptest-regressions";

/// The longest line `wire::read_line` returns (its `MAX_LINE`).
const MAX_LINE: usize = 512;

/// The most hosts a scannable subnet lists: a /16 less its network and
/// broadcast addresses.
const MAX_HOSTS: usize = 65_534;

/// Runs `test` over `strategy` for `cases` generated inputs.
fn check<S: Strategy>(
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) -> Result<()> {
    let mut runner = TestRunner::new(Config {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(REGRESSIONS))),
        ..Config::default()
    });
    runner.run(&strategy, test).map_err(|e| anyhow!("{e}"))
}

/// Bytes shaped like a projector's replies: PJLink greetings and answers,
/// CR and LF in any order, long runs, and arbitrary bytes.
fn reply_bytes() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop_oneof![
        Just(b"PJLINK 0\r".to_vec()),
        Just(b"PJLINK 1 498e4a67\r".to_vec()),
        Just(b"%1POWR=1\r".to_vec()),
        Just(b"%1POWR=ERR3\r".to_vec()),
        Just(b"NTCONTROL 1 0123abcd\r".to_vec()),
        Just(b"\r".to_vec()),
        Just(b"\n".to_vec()),
        Just(b"\r\n".to_vec()),
        Just(vec![b'x'; 600]),
        Just(vec![0xff, 0xfe, 0x00]),
        prop::collection::vec(any::<u8>(), 0..40),
    ];
    prop::collection::vec(piece, 0..12).prop_map(|parts| parts.concat())
}

#[test]
fn any_reply_reads_as_a_bounded_line_or_an_error() -> Result<()> {
    check(4096, reply_bytes(), |bytes| {
        let mut stream = Cursor::new(bytes);
        // Read until the stream gives up: every line within bounds.
        for _ in 0..64 {
            match wire::read_line(&mut stream) {
                Ok(line) => prop_assert!(
                    line.len() <= MAX_LINE,
                    "a line of {} bytes was returned",
                    line.len()
                ),
                Err(_) => break,
            }
        }
        Ok(())
    })
}

#[test]
fn any_greeting_text_is_read_or_refused() -> Result<()> {
    let text = prop_oneof![
        Just("PJLINK 0".to_string()),
        Just("PJLINK 1 498e4a67".to_string()),
        Just("NTCONTROL 1 0123abcd".to_string()),
        "[A-Z]{0,10} [0-9]{0,2} [0-9a-f]{0,12}",
        any::<String>(),
    ];
    check(4096, text, |line| {
        for word in ["PJLINK", "NTCONTROL"] {
            let _ = wire::greeting(&line, word);
        }
        Ok(())
    })
}

#[test]
fn any_mac_text_parses_to_six_bytes_or_is_refused() -> Result<()> {
    let text = prop_oneof![
        "[0-9a-fA-F]{2}([:-][0-9a-fA-F]{2}){5}",
        "[0-9a-fA-F]{12}",
        "[0-9a-fA-F:.-]{0,24}",
        any::<String>(),
    ];
    check(4096, text, |text| {
        if let Some(mac) = parse_mac(&text) {
            prop_assert_eq!(mac.len(), 6, "a MAC is six bytes");
        }
        Ok(())
    })
}

#[test]
fn any_subnet_text_parses_to_a_bounded_scan_or_is_refused() -> Result<()> {
    let text = prop_oneof![
        "[0-9]{1,3}\\.[0-9]{1,3}\\.[0-9]{1,3}\\.[0-9]{1,3}/[0-9]{1,2}",
        "[0-9./]{0,24}",
        any::<String>(),
    ];
    check(2048, text, |text| {
        if let Some(subnet) = Subnet::parse(&text) {
            let hosts = subnet.hosts();
            prop_assert!(
                hosts.len() <= MAX_HOSTS,
                "{text:?} lists {} hosts",
                hosts.len()
            );
            prop_assert!(
                hosts.iter().all(|ip| subnet.contains(*ip)),
                "every host listed for {text:?} is inside it"
            );
            prop_assert!(
                subnet.scannable() || hosts.is_empty(),
                "{text:?} is too large to scan yet listed hosts"
            );
        }
        Ok(())
    })
}
