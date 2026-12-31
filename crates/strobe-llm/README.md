# strobe-llm

Streaming clients for LLM providers: Anthropic's Messages API, Google's
`generateContent`, and OpenAI's Chat Completions with the servers that speak
it (D1284).

## Role in the workspace

- **Depends on:** thiserror; with the default `net` feature, serde_json and
  ureq with rustls (on aws-lc-rs, D867). No Strobe crate and no graphics
  crate. `--no-default-features` builds the types and the trait without C,
  which is how the Windows cross-check from Linux builds it.
- **Depended on by:** `strobe-forge` (its `llm` feature forwards to `net`) and
  `strobe-app`, for the Editor's assistant (D1355).
- **Does not:** read an environment variable, print, keep a key anywhere but
  in memory, or draw.

## Main types / entry points

| Item | What |
|---|---|
| `connect(Config)` | (`net`) An `Author` for a `Provider`, a key, a model and an optional base URL. |
| `Author` | One append-only conversation: `start(system)`, `send(turn, cancel, on_update)`, `usage`. |
| `Update` | What a running turn reports: the answer's text as it streams, progress, and a retry wait. |
| `CancelToken` | Stops a turn while it waits, streams or backs off; the result is `Error::Cancelled`. |
| `Error` | `Auth`, `Insecure`, `RateLimited`, `Refused`, `Truncated`, `Network`, `Cancelled`, `Other`; each a sentence for a person. |
| `ApiKey` | A key whose `Debug` shows nothing. |
| `list_models` | (`net`) The ids a key or a server offers, for a picker. |

## Providers

| `Provider` | Default base URL | Key | Sent for the answer's budget | Usage asked for |
|---|---|---|---|---|
| `Anthropic` | `https://api.anthropic.com` | yes | `max_tokens` | always sent |
| `Google` | `https://generativelanguage.googleapis.com/v1beta` | yes | `maxOutputTokens` | always sent |
| `OpenAi` | `https://api.openai.com/v1` | yes | `max_completion_tokens` | `stream_options` |
| `OpenRouter` | `https://openrouter.ai/api/v1` | yes | `max_completion_tokens` | always sent |
| `Ollama` | `http://localhost:11434/v1` | no | `max_tokens` | `stream_options` |
| `Custom` | none, give one | optional | `max_tokens` | not asked: may read zero |

A base URL is `http(s)://host[:port][/path]`; one with a user name, a query or
a fragment is refused. With a key, plain `http` is refused unless the host is
this machine (`localhost`, `*.localhost`, `127.0.0.0/8`, `[::1]`), and such a
request uses no proxy (D1286). `Config::max_tokens` sets an answer's budget;
`None` is 32,000. No redirect is followed (D1195), and a request that may
have been billed is never sent again (D1168).

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- **Verified:** on Linux, each provider's whole `send` and `list_models`
  against a loopback mock server, and the parsers on canned streams. No test
  calls a real API or needs a key. Not verified on Windows.
- **No real API has answered these clients.** The three first providers are
  backlog I-07; the OpenRouter, Ollama and custom presets and the model lists
  are backlog I-17.
- A cancel returns at once, but the connection closes only at the server's next
  byte, or at ureq's own timeout (five minutes for an answer that has not
  started, twenty for one that has), so a server that has gone quiet may go on
  generating until then, by design (D1285).
