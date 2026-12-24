// ============================================================================
// Module:       providers (integration test)
// Description:  Every provider's whole `send` and model list against a mock
//               server on loopback: the path and headers it sends, deltas in
//               order, cancel, and the typed errors.
//
// Dependencies: anyhow, serde_json, std::net; strobe-llm
// ============================================================================

//! The clients end to end, with a base URL pointed at loopback (D503). No
//! real API is called and no key is real.

#![cfg(feature = "net")]

use anyhow::{Context as _, Result, anyhow, ensure};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use strobe_llm::{
    ApiKey, Author, CancelToken, Config, Error, Part, Provider, Update, Usage, connect, list_models,
};

/// A key no provider has ever issued.
const KEY: &str = "sk-not-a-real-key-MOCKSECRET0123456789";

/// A request as the server saw it.
#[derive(Debug)]
struct Seen {
    head: String,
    body: String,
}

impl Seen {
    /// The request line, such as `POST /v1/messages HTTP/1.1`.
    fn line(&self) -> &str {
        self.head.lines().next().unwrap_or_default()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
    }

    fn json(&self) -> Result<Value> {
        Ok(serde_json::from_str(&self.body)?)
    }
}

/// What one connection is answered with: a status, the body in pieces, and
/// how long the socket is then held open.
struct Answer {
    status: &'static str,
    pieces: Vec<String>,
    hold: Duration,
}

impl Answer {
    fn ok(pieces: Vec<String>) -> Self {
        Self {
            status: "200 OK",
            pieces,
            hold: Duration::ZERO,
        }
    }

    fn status(status: &'static str, body: &str) -> Self {
        Self {
            status,
            pieces: vec![body.to_owned()],
            hold: Duration::ZERO,
        }
    }
}

fn read_request(socket: &mut TcpStream) -> Option<Seen> {
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(at) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&seen[..at]).into_owned();
            let length = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if seen.len() >= at + 4 + length {
                let body = String::from_utf8_lossy(&seen[at + 4..]).into_owned();
                return Some(Seen { head, body });
            }
        }
        match socket.read(&mut buf) {
            Ok(0) | Err(_) => return None,
            Ok(n) => seen.extend_from_slice(&buf[..n]),
        }
    }
}

/// A server that answers its connections in order. Returns its address and
/// the requests it read.
fn serve(answers: Vec<Answer>) -> Result<(String, Receiver<Seen>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for answer in answers {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let Some(seen) = read_request(&mut socket) else {
                return;
            };
            drop(tx.send(seen));
            let head = format!(
                "HTTP/1.1 {}\r\ncontent-type: text/event-stream\r\nretry-after: 0\r\n\
                 connection: close\r\n\r\n",
                answer.status
            );
            drop(socket.write_all(head.as_bytes()));
            for piece in answer.pieces {
                drop(socket.write_all(piece.as_bytes()));
                drop(socket.flush());
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(answer.hold);
            // Close the write side and wait for the client's, so no reset
            // discards the last piece (D866).
            drop(socket.shutdown(Shutdown::Write));
            let mut buf = [0u8; 4096];
            while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
        }
    });
    Ok((url, rx))
}

fn data(json: &str) -> String {
    format!("data: {json}\n\n")
}

/// The stream of an answer saying `one two`, in `provider`'s shape.
fn reply(provider: Provider) -> Vec<String> {
    match provider {
        Provider::Anthropic => vec![
            data(r#"{"type":"message_start","message":{"usage":{"input_tokens":5}}}"#),
            data(
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            ),
            data(
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"one "}}"#,
            ),
            data(
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"two"}}"#,
            ),
            data(
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
            ),
            data(r#"{"type":"message_stop"}"#),
        ],
        Provider::Google => vec![
            data(r#"{"candidates":[{"content":{"parts":[{"text":"one "}]}}]}"#),
            data(
                r#"{"candidates":[{"content":{"parts":[{"text":"two"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":2}}"#,
            ),
        ],
        Provider::OpenAi | Provider::OpenRouter | Provider::Ollama | Provider::Custom => vec![
            data(r#"{"choices":[{"delta":{"content":"one "}}]}"#),
            data(r#"{"choices":[{"delta":{"content":"two"}}]}"#),
            data(
                r#"{"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2}}"#,
            ),
            data("[DONE]"),
        ],
    }
}

fn author(provider: Provider, base: &str) -> Result<Box<dyn Author>> {
    let mut author = connect(Config {
        provider,
        key: if provider == Provider::Ollama {
            None
        } else {
            ApiKey::new(KEY)
        },
        model: "a-model".to_owned(),
        base_url: Some(base.to_owned()),
        max_tokens: None,
    })?;
    author.start("the system prompt");
    Ok(author)
}

/// A turn: its result, the text updates in order, and the retries announced.
fn send(
    author: &mut dyn Author,
    cancel: &CancelToken,
) -> (Result<String, Error>, Vec<String>, u32) {
    let mut pieces = Vec::new();
    let mut retries = 0;
    let got = author.send(
        vec![Part::Text("hello".to_owned())],
        cancel,
        &mut |update| match update {
            Update::Text(text) => pieces.push(text.to_owned()),
            Update::Retry { .. } => retries += 1,
            Update::Progress { .. } => {}
        },
    );
    (got, pieces, retries)
}

#[test]
fn every_provider_streams_its_answer_in_order_and_sends_its_key_as_a_header() -> Result<()> {
    for provider in Provider::ALL {
        let (base, seen) = serve(vec![Answer::ok(reply(provider))])?;
        let mut author = author(provider, &base)?;
        let (got, pieces, _) = send(author.as_mut(), &CancelToken::new());
        ensure!(got? == "one two", "{provider:?}");
        ensure!(pieces == ["one ", "two"], "{provider:?}: {pieces:?}");
        ensure!(
            author.usage()
                == Usage {
                    input: 5,
                    output: 2
                },
            "{provider:?}: {:?}",
            author.usage()
        );

        let request = seen.recv_timeout(Duration::from_secs(5))?;
        let (path, header, value) = match provider {
            Provider::Anthropic => ("POST /v1/messages ", "x-api-key", KEY.to_owned()),
            Provider::Google => (
                "POST /models/a-model:streamGenerateContent?alt=sse ",
                "x-goog-api-key",
                KEY.to_owned(),
            ),
            Provider::OpenAi | Provider::OpenRouter | Provider::Custom => (
                "POST /chat/completions ",
                "authorization",
                format!("Bearer {KEY}"),
            ),
            Provider::Ollama => ("POST /chat/completions ", "authorization", String::new()),
        };
        ensure!(
            request.line().starts_with(path),
            "{provider:?}: {}",
            request.line()
        );
        ensure!(
            request.header(header).unwrap_or_default() == value,
            "{provider:?}: the key header is wrong"
        );
        ensure!(
            !request.body.contains(KEY) && !request.line().contains(KEY),
            "{provider:?}: the key is outside its header"
        );
        ensure!(
            request.body.contains("the system prompt") && request.json()?.is_object(),
            "{provider:?}: {}",
            request.body
        );
    }
    Ok(())
}

#[test]
fn cancel_stops_a_stream_part_way() -> Result<()> {
    for provider in Provider::ALL {
        // The first delta, then silence.
        let mut first = reply(provider);
        first.truncate(match provider {
            Provider::Anthropic => 3,
            Provider::Google
            | Provider::OpenAi
            | Provider::OpenRouter
            | Provider::Ollama
            | Provider::Custom => 1,
        });
        let held = Answer {
            hold: Duration::from_secs(20),
            ..Answer::ok(first)
        };
        let (base, _seen) = serve(vec![held])?;
        let mut author = author(provider, &base)?;
        let cancel = CancelToken::new();
        let stop = cancel.clone();
        let mut pieces = Vec::new();
        let started = Instant::now();
        let got = author.send(
            vec![Part::Text("hello".to_owned())],
            &cancel,
            &mut |update| {
                if let Update::Text(text) = update {
                    pieces.push(text.to_owned());
                    stop.cancel();
                }
            },
        );
        ensure!(got == Err(Error::Cancelled), "{provider:?}: {got:?}");
        ensure!(pieces == ["one "], "{provider:?}: {pieces:?}");
        ensure!(
            started.elapsed() < Duration::from_secs(5),
            "{provider:?}: cancel waited for the server"
        );
    }
    Ok(())
}

#[test]
fn cancel_does_not_wait_for_a_server_that_never_answers() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let mut author = author(Provider::Custom, &base)?;
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        stop.cancel();
    });
    let started = Instant::now();
    let (got, _, _) = send(author.as_mut(), &cancel);
    ensure!(got == Err(Error::Cancelled), "{got:?}");
    ensure!(started.elapsed() < Duration::from_secs(5), "it waited");
    drop(listener);
    Ok(())
}

#[test]
fn a_refused_key_is_an_auth_error_that_does_not_repeat_it() -> Result<()> {
    // A server that quotes the key back, as a careless one might.
    let body =
        format!(r#"{{"error":{{"type":"authentication_error","message":"bad key {KEY}"}}}}"#);
    for provider in Provider::ALL {
        let (base, _seen) = serve(vec![Answer::status("401 Unauthorized", &body)])?;
        let mut author = author(provider, &base)?;
        let (got, _, _) = send(author.as_mut(), &CancelToken::new());
        let Err(error) = got else {
            return Err(anyhow!("{provider:?}: a 401 was an answer"));
        };
        ensure!(matches!(error, Error::Auth(_)), "{provider:?}: {error:?}");
        if provider != Provider::Ollama {
            let shown = format!("{error} {error:?}");
            ensure!(!shown.contains(KEY), "{provider:?}: {shown}");
        }
    }
    Ok(())
}

#[test]
fn a_rate_limit_is_announced_retried_and_then_typed() -> Result<()> {
    let limited = || Answer::status("429 Too Many Requests", r#"{"error":"slow down"}"#);
    let (base, _seen) = serve(vec![limited(), Answer::ok(reply(Provider::Custom))])?;
    let mut first = author(Provider::Custom, &base)?;
    let (got, _, retries) = send(first.as_mut(), &CancelToken::new());
    ensure!(got? == "one two" && retries == 1, "retries: {retries}");

    let (base, _seen) = serve(vec![limited(), limited(), limited(), limited()])?;
    let mut second = author(Provider::Custom, &base)?;
    let (got, _, retries) = send(second.as_mut(), &CancelToken::new());
    ensure!(matches!(got, Err(Error::RateLimited(_))), "{got:?}");
    ensure!(retries == 3, "retries: {retries}");
    Ok(())
}

#[test]
fn a_cut_answer_a_refusal_and_a_dead_port_are_typed() -> Result<()> {
    let cut = vec![data(r#"{"choices":[{"delta":{"content":"par"}}]}"#)];
    let refused = vec![data(
        r#"{"choices":[{"delta":{},"finish_reason":"content_filter"}]}"#,
    )];
    for (pieces, truncated) in [(cut, true), (refused, false)] {
        let (base, _seen) = serve(vec![Answer::ok(pieces)])?;
        let mut author = author(Provider::OpenRouter, &base)?;
        let (got, _, _) = send(author.as_mut(), &CancelToken::new());
        let right = match &got {
            Err(Error::Truncated(_)) => truncated,
            Err(Error::Refused(_)) => !truncated,
            Ok(_)
            | Err(
                Error::Auth(_)
                | Error::Insecure(_)
                | Error::RateLimited(_)
                | Error::Network(_)
                | Error::Cancelled
                | Error::Other(_),
            ) => false,
        };
        ensure!(right, "{got:?}");
    }
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let mut author = author(Provider::Ollama, &format!("http://127.0.0.1:{port}/v1"))?;
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    // Nothing listens: the client would retry for 14 s, so the first notice
    // cancels, which also shows a cancel ends a retry wait.
    let got = author.send(
        vec![Part::Text("hello".to_owned())],
        &cancel,
        &mut |update| {
            if matches!(update, Update::Retry { .. }) {
                stop.cancel();
            }
        },
    );
    ensure!(got == Err(Error::Cancelled), "{got:?}");
    Ok(())
}

#[test]
fn a_missing_key_or_base_url_is_refused_before_anything_is_sent() -> Result<()> {
    let config = |provider, base_url: Option<&str>| Config {
        provider,
        key: None,
        model: "m".to_owned(),
        base_url: base_url.map(str::to_owned),
        max_tokens: None,
    };
    for provider in Provider::ALL.into_iter().filter(|p| p.needs_key()) {
        let got = connect(config(provider, None)).err();
        ensure!(matches!(got, Some(Error::Auth(_))), "{provider:?}: {got:?}");
    }
    let got = connect(config(Provider::Custom, None)).err();
    ensure!(got.is_some(), "a custom server has no default address");
    Ok(())
}

#[test]
fn the_budget_given_is_the_one_each_provider_is_sent() -> Result<()> {
    for provider in Provider::ALL {
        let (base, seen) = serve(vec![Answer::ok(reply(provider))])?;
        let config = |max_tokens| Config {
            provider,
            key: ApiKey::new(KEY),
            model: "a-model".to_owned(),
            base_url: Some(base.clone()),
            max_tokens,
        };
        ensure!(connect(config(Some(0))).is_err(), "{provider:?}: zero");
        let mut author = connect(config(Some(4_096)))?;
        author.start("s");
        let (got, _, _) = send(author.as_mut(), &CancelToken::new());
        got?;
        let body = seen.recv_timeout(Duration::from_secs(5))?.json()?;
        let at = match provider {
            Provider::Google => "/generationConfig/maxOutputTokens",
            Provider::OpenAi | Provider::OpenRouter => "/max_completion_tokens",
            Provider::Anthropic | Provider::Ollama | Provider::Custom => "/max_tokens",
        };
        ensure!(
            body.pointer(at).and_then(Value::as_u64) == Some(4_096),
            "{provider:?}: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_key_is_never_sent_over_plain_http_to_another_machine() -> Result<()> {
    let remote = "http://llm.example.com/v1";
    for provider in Provider::ALL {
        let got = connect(Config {
            provider,
            key: ApiKey::new(KEY),
            model: "a-model".to_owned(),
            base_url: Some(remote.to_owned()),
            max_tokens: None,
        })
        .err();
        ensure!(
            matches!(got, Some(Error::Insecure(_))),
            "{provider:?}: {got:?}"
        );
        let key = ApiKey::new(KEY).context("a key")?;
        let listed = list_models(provider, Some(&key), Some(remote), &CancelToken::new());
        ensure!(
            matches!(listed, Err(Error::Insecure(_))),
            "{provider:?}: {listed:?}"
        );
    }
    Ok(())
}

#[test]
fn every_provider_lists_its_models() -> Result<()> {
    for provider in Provider::ALL {
        let pages = match provider {
            Provider::Anthropic => vec![
                r#"{"data":[{"id":"gpt-5"}],"has_more":true,"last_id":"gpt-5"}"#,
                r#"{"data":[{"id":"o3"}],"has_more":false,"last_id":"o3"}"#,
            ],
            Provider::Google => vec![
                r#"{"models":[{"name":"models/gpt-5","supportedGenerationMethods":["generateContent"]}],"nextPageToken":"p2"}"#,
                r#"{"models":[{"name":"models/o3","supportedGenerationMethods":["generateContent"]}]}"#,
            ],
            Provider::OpenAi | Provider::OpenRouter | Provider::Ollama | Provider::Custom => {
                vec![r#"{"data":[{"id":"gpt-5"},{"id":"o3"}]}"#]
            }
        };
        let answers = pages
            .iter()
            .map(|page| Answer::status("200 OK", page))
            .collect();
        let (base, seen) = serve(answers)?;
        let key = ApiKey::new(KEY).context("a key")?;
        let key = (provider != Provider::Ollama).then_some(&key);
        let ids = list_models(provider, key, Some(&base), &CancelToken::new())?;
        ensure!(ids == ["gpt-5", "o3"], "{provider:?}: {ids:?}");
        let requests: Vec<Seen> = (0..pages.len())
            .map(|_| seen.recv_timeout(Duration::from_secs(5)))
            .collect::<Result<_, _>>()?;
        for request in &requests {
            ensure!(
                request.line().starts_with("GET ") && !request.line().contains(KEY),
                "{provider:?}: {}",
                request.line()
            );
        }
        if provider == Provider::Anthropic {
            ensure!(
                requests[1].line().contains("after_id=gpt-5"),
                "{}",
                requests[1].line()
            );
        }
    }
    Ok(())
}
