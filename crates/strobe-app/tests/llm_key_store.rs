// ============================================================================
// Module:       llm_key_store (integration test)
// Description:  The API key never reaches the session log, and the real
//               credential store saves, reads and removes an entry.
//
// Dependencies: anyhow; strobe-app (llm_settings, prefs), strobe-llm,
//               strobe-diag (the logger and its filter)
// ============================================================================

//! Settings > AI and its key (D1354).
//!
//! Its own binary because the logger is the process's one: it installs the
//! real one at its loudest, saves a key, connects with it to a loopback
//! server and reads the file back, as strobe-llm's `log_secrets` does.
//!
//! The real store's test is ignored: it writes to the person's own
//! credential store (a throwaway value under its own service name), and a
//! headless machine has none. Run it by hand:
//! `cargo test -p strobe-app --test llm_key_store -- --ignored`.

use anyhow::{Context as _, Result, ensure};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;
use strobe_app::llm_settings::{self, KeyStore, MemoryKeys, SystemKeys};
use strobe_app::prefs::LlmPref;
use strobe_diag::filter::Filter;
use strobe_diag::logger::{self, LoggerConfig};
use strobe_llm::{CancelToken, Provider};

/// A value no real key has.
const SECRET: &str = "sk-not-a-real-key-APPSECRET0123456789";

/// A loopback server that reads one request's head and body and answers with
/// nothing usable.
fn serve_once() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    std::thread::spawn(move || {
        let Ok((mut socket, _)) = listener.accept() else {
            return;
        };
        let mut buf = [0u8; 4096];
        let mut seen = 0;
        // One read after the head is enough: the reply does not depend on it.
        while seen < 64 {
            match socket.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => seen += n,
            }
        }
        drop(
            socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"),
        );
        while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
    });
    Ok(format!("http://{address}/v1"))
}

#[test]
fn a_saved_key_is_never_in_the_session_log() -> Result<()> {
    let dir = std::env::temp_dir()
        .join("strobe-app-tests")
        .join(format!("llm-key-{}", std::process::id()));
    // Absent the first time; create_dir_all below reports a real problem.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let spec = "trace,ureq=trace,ureq_proto=trace,keyring=trace,keyring_core=trace";
    let filter = Filter::parse(spec, strobe_diag::filter::default_level()).quiet_third_parties();
    let file = logger::init_with(LoggerConfig {
        filter,
        dir: Some(dir.clone()),
        stderr: false,
        max_file_bytes: logger::MAX_FILE_BYTES,
    })
    .map_err(|e| anyhow::anyhow!("another logger is installed: {e}"))?
    .context("the logger opened no session file")?;

    let keys = MemoryKeys::default();
    keys.save(Provider::Custom, SECRET)?;
    let pref = LlmPref {
        provider: llm_settings::provider_key(Provider::Custom).to_owned(),
        model: "a-model".to_owned(),
        base_url: serve_once()?,
        max_tokens: None,
    };
    let config = llm_settings::config(&pref, &keys)?;
    log::debug!("connecting with {config:?}");
    let got = llm_settings::test_connection(config, &CancelToken::new());
    ensure!(got.is_err(), "`ok` is no answer: {got:?}");

    ensure!(
        logger::flush(Duration::from_secs(10)),
        "the session file was flushed"
    );
    let log = std::fs::read_to_string(&file)?;
    // The control: our own line is in the file, so a leak would be.
    ensure!(
        log.contains("connecting with"),
        "the log was written:\n{log}"
    );
    ensure!(!log.contains(SECRET), "the key is in the session log");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
#[ignore = "writes to this computer's own credential store"]
fn the_real_store_saves_reads_and_removes() -> Result<()> {
    const SERVICE: &str = "Strobe test entry (safe to delete)";
    let keys = SystemKeys::new(SERVICE);
    let provider = Provider::Custom;
    keys.save(provider, "throwaway-test-value")?;
    let saved = keys.load(provider);
    // What the system says it stored, read through the default store.
    let stored = keyring_core::Entry::new(SERVICE, llm_settings::provider_key(provider))
        .and_then(|entry| entry.get_attributes());
    // Removed whatever the reads said.
    keys.remove(provider)?;
    ensure!(saved?.is_some(), "what was saved is read back");
    if cfg!(windows) {
        let stored = stored?;
        ensure!(
            stored.get("persistence").map(String::as_str) == Some("Local"),
            "kept on this machine only: {stored:?}"
        );
    }
    ensure!(keys.load(provider)?.is_none(), "and gone once removed");
    keys.remove(provider)?;
    Ok(())
}
