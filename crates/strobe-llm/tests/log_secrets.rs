// ============================================================================
// Module:       log_secrets (integration test)
// Description:  With `STROBE_LOG` at its loudest, a request's key (a header,
//               or a `?key=` in the address) never reaches the session log.
//
// Dependencies: anyhow, ureq; strobe-llm, strobe-diag (the logger and its
//               filter)
// ============================================================================

//! The HTTP client's trace lines and the log (D1197).
//!
//! ureq logs through `log`, as everything here does. At `debug` it hides the
//! path of an address and every header that could be a credential. At `trace`
//! it prints the address whole, and `ureq-proto` prints every byte it sends
//! as rows of hex and text, the key header among them. `STROBE_LOG=trace`
//! used to let both into the session file, which a person attaches to a bug
//! report.
//!
//! This is its own test binary because the logger is the process's one: it
//! installs the real one, with the loudest filter a person can ask for, sends
//! a request to a loopback server and reads the file back.

#![cfg(feature = "net")]

use anyhow::{Context as _, Result, ensure};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::time::Duration;
use strobe_diag::filter::Filter;
use strobe_diag::logger::{self, LoggerConfig};
use strobe_llm::{ApiKey, CancelToken, Config, Part, Provider};

/// A header value no real key has.
const HEADER_KEY: &str = "sk-not-a-real-key-HEADERSECRET0123456789";
/// A query value no real key has.
const URL_KEY: &str = "URLSECRET9876543210notarealkey";

/// The length of a request whose bytes so far are `seen`: the head plus its
/// `content-length` body, once the head has fully arrived.
fn request_len(seen: &[u8]) -> Option<usize> {
    let head_end = seen.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = String::from_utf8_lossy(&seen[..head_end]);
    let body = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    Some(head_end + body)
}

/// A loopback server that reads one request and answers 200 with `ok`.
fn serve_once() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    std::thread::spawn(move || {
        let Ok((mut socket, _)) = listener.accept() else {
            return;
        };
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        while request_len(&seen).is_none_or(|len| seen.len() < len) {
            match socket.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
        drop(
            socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"),
        );
        drop(socket.shutdown(Shutdown::Write));
        while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
    });
    Ok(format!("http://{address}/v1/thing?key={URL_KEY}"))
}

/// What `ureq-proto`'s rows of hex and text spell when put end to end: the
/// bytes on the wire, sixteen to a row, as the last sixteen characters of
/// each line.
fn wire_text(log: &str) -> String {
    log.lines()
        .filter(|line| line.contains("ureq_proto"))
        .map(|line| {
            let from = line
                .char_indices()
                .rev()
                .nth(15)
                .map_or(0, |(index, _)| index);
            &line[from..]
        })
        .collect()
}

#[test]
fn the_loudest_log_filter_writes_no_key_from_a_header_or_an_address() -> Result<()> {
    let dir = std::env::temp_dir()
        .join("strobe-llm-tests")
        .join(format!("log-secrets-{}", std::process::id()));
    // Absent the first time; create_dir_all below reports a real problem.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // Everything a person could put in STROBE_LOG to hear the HTTP client.
    let spec = "trace,ureq=trace,ureq::util=trace,ureq_proto=trace,ureq_proto::util=trace";
    let filter = Filter::parse(spec, strobe_diag::filter::default_level()).quiet_third_parties();
    ensure!(
        filter.problems().is_empty(),
        "the filter is one STROBE_LOG accepts: {:?}",
        filter.problems()
    );
    let file = logger::init_with(LoggerConfig {
        filter,
        dir: Some(dir.clone()),
        stderr: false,
        max_file_bytes: logger::MAX_FILE_BYTES,
    })
    .map_err(|e| anyhow::anyhow!("another logger is installed: {e}"))?
    .context("the logger opened no session file")?;

    let url = serve_once()?;
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    let mut response = agent
        .get(&url)
        .header("x-api-key", HEADER_KEY)
        .header("x-goog-api-key", HEADER_KEY)
        .header("authorization", format!("Bearer {HEADER_KEY}"))
        .call()?;
    let body = response.body_mut().read_to_string()?;
    ensure!(body == "ok", "the request was answered: {body:?}");
    drop(response);
    drop(agent);

    // Each client's whole turn, against a server that answers with nothing
    // usable: whatever it logs on the way is in the same file.
    for provider in Provider::ALL {
        let address = serve_once()?;
        let base = address.split('?').next().unwrap_or_default();
        let mut author = strobe_llm::connect(Config {
            provider,
            key: ApiKey::new(HEADER_KEY),
            model: "a-model".to_owned(),
            base_url: Some(base.to_owned()),
            max_tokens: None,
        })?;
        author.start("system");
        let turn = vec![Part::Text("hello".to_owned())];
        let got = author.send(turn, &CancelToken::new(), &mut |_| {});
        ensure!(got.is_err(), "{provider:?}: `ok` is no answer: {got:?}");
    }

    ensure!(
        logger::flush(Duration::from_secs(10)),
        "the session file was flushed"
    );
    let log = std::fs::read_to_string(&file)?;
    // The control: the client's lines are in the file, so a leak would be.
    ensure!(
        log.contains("ureq::") && log.contains("HEADERS ARE REDACTED"),
        "the HTTP client's debug lines are logged, with its own redaction:\n{log}"
    );
    let wire = wire_text(&log);
    for (what, secret) in [("header", HEADER_KEY), ("address", URL_KEY)] {
        ensure!(
            !log.contains(secret),
            "the {what} key is in the session log as it was sent"
        );
        ensure!(
            !wire.contains(secret),
            "the {what} key is in the session log, in the rows of bytes sent: {} rows",
            log.lines().filter(|l| l.contains("ureq_proto")).count()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
