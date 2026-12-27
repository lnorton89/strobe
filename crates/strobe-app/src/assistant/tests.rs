// ============================================================================
// Module:       strobe_app::assistant::tests
// Description:  The assistant end to end against a scripted model: streaming,
//               cancelling, errors, the proposal and an idle poll.
//
// Dependencies: allocation-counter; anyhow; strobe-llm
// ============================================================================

//! The fake [`Author`] plays a script its test feeds it, step by step, so
//! the order of events does not depend on timing.

use super::*;
use anyhow::{Context as _, Result, anyhow, bail};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use strobe_llm::{CancelToken, Error, Update, Usage};

/// How long a test waits before it calls something stuck.
const LIMIT: Duration = Duration::from_secs(20);

/// One thing the fake model does.
enum Step {
    Text(&'static str),
    Thinking,
    Retry,
    Answer(&'static str),
    Fail(Error),
}

/// What the fake saw.
#[derive(Default)]
struct Seen {
    system: String,
    turns: Vec<String>,
    sent: usize,
}

struct Fake {
    script: Receiver<Step>,
    seen: Arc<Mutex<Seen>>,
    /// Told after each step's update is out.
    stepped: Sender<()>,
}

impl Author for Fake {
    fn usage(&self) -> Usage {
        Usage::default()
    }

    fn describe(&self) -> String {
        "fake".to_owned()
    }

    fn start(&mut self, system: &str) {
        system.clone_into(
            &mut self
                .seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .system,
        );
    }

    fn send(
        &mut self,
        turn: Vec<Part>,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(Update<'_>),
    ) -> Result<String, Error> {
        {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            for part in turn {
                if let Part::Text(text) = part {
                    seen.turns.push(text);
                }
            }
        }
        let mut chars = 0;
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let step = match self.script.recv_timeout(Duration::from_millis(5)) {
                Ok(step) => step,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::Network("the script ended".to_owned()));
                }
            };
            match step {
                Step::Text(text) => {
                    chars += text.chars().count();
                    on_update(Update::Text(text));
                    on_update(Update::Progress { who: "fake", chars });
                }
                Step::Thinking => on_update(Update::Progress { who: "fake", chars }),
                Step::Retry => on_update(Update::Retry {
                    who: "fake",
                    why: "busy",
                    wait: Duration::from_secs(2),
                    retry: 1,
                    of: 3,
                }),
                Step::Answer(text) => return Ok(text.to_owned()),
                Step::Fail(error) => return Err(error),
            }
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .sent += 1;
            // The drop test stops listening once the turn is over.
            let _ = self.stepped.send(());
        }
    }
}

/// An assistant connected to a fake, and the fake's strings to pull.
struct Rig {
    assistant: Assistant,
    script: Sender<Step>,
    stepped: Receiver<()>,
    seen: Arc<Mutex<Seen>>,
    doc: Doc,
}

impl Rig {
    fn new() -> Self {
        let (script, steps) = channel();
        let (stepped, acknowledged) = channel();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let mut assistant = Assistant::default();
        assistant.connect(Box::new(Fake {
            script: steps,
            seen: Arc::clone(&seen),
            stepped,
        }));
        Self {
            assistant,
            script,
            stepped: acknowledged,
            seen,
            doc: Doc::in_memory("scenes/x", "x", &[("main.glsl", "float a = 1.0;\n")]),
        }
    }

    fn send(&mut self, text: &str) -> Result<(), SendError> {
        let request = Request {
            text: text.to_owned(),
            excerpts: Vec::new(),
        };
        self.assistant.send(request, &self.doc, None)
    }

    /// Has the fake do `step` and waits until its update is on the way.
    fn play(&mut self, step: Step) -> Result<()> {
        self.script.send(step).map_err(|_| anyhow!("no fake"))?;
        self.stepped.recv_timeout(LIMIT)?;
        self.assistant.poll();
        Ok(())
    }

    /// Has the fake end the turn with `step` and polls until it is over.
    fn end(&mut self, step: Step) -> Result<()> {
        self.script.send(step).map_err(|_| anyhow!("no fake"))?;
        self.settle()
    }

    fn settle(&mut self) -> Result<()> {
        let until = Instant::now() + LIMIT;
        while self.assistant.is_busy() {
            if Instant::now() > until {
                bail!("the turn never ended");
            }
            self.assistant.poll();
            std::thread::yield_now();
        }
        Ok(())
    }

    fn reply(&self) -> Result<&Reply> {
        let last = self.assistant.conversation().exchanges().last();
        Ok(&last.context("an exchange")?.reply)
    }
}

const ANSWER: &str = "Done.\nFILE: main.glsl\n<<<<<<< SEARCH\nfloat a = 1.0;\n=======\nfloat a = 2.0;\n\
     >>>>>>> REPLACE\n";

#[test]
fn a_turn_streams_in_order_and_ends_parsed() -> Result<()> {
    let mut rig = Rig::new();
    rig.send("Brighter")?;
    assert!(
        matches!(rig.send("again"), Err(SendError::Start(StartError::Busy))),
        "one at a time"
    );
    rig.play(Step::Retry)?;
    assert!(
        matches!(rig.reply()?, Reply::Streaming { heard: false, retry: Some(retry), .. } if retry.retry == 1),
        "the retry notice"
    );
    rig.play(Step::Thinking)?;
    assert!(
        matches!(rig.reply()?, Reply::Streaming { heard: true, retry: None, text } if text.is_empty()),
        "thinking"
    );
    rig.play(Step::Text("Do"))?;
    rig.play(Step::Text("ne."))?;
    assert!(
        matches!(rig.reply()?, Reply::Streaming { text, .. } if text == "Done."),
        "in order"
    );
    rig.end(Step::Answer(ANSWER))?;
    assert!(
        matches!(rig.reply()?, Reply::Done { text, parsed } if text == ANSWER && parsed.blocks.len() == 1),
        "whole and parsed"
    );
    let seen = rig.seen.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(seen.system, prompt::SYSTEM, "the conversation was started");
    assert!(
        seen.turns
            .first()
            .is_some_and(|turn| turn.starts_with("Brighter\n")),
        "the turn"
    );
    Ok(())
}

#[test]
fn cancelling_mid_stream_keeps_what_arrived_and_the_model() -> Result<()> {
    let mut rig = Rig::new();
    rig.send("one")?;
    rig.play(Step::Text("half"))?;
    rig.assistant.cancel();
    assert!(rig.assistant.is_cancelling(), "asked");
    rig.settle()?;
    assert_eq!(
        rig.reply()?,
        &Reply::Cancelled {
            text: "half".to_owned()
        },
        "cancelled"
    );
    assert!(rig.assistant.is_connected(), "the author came back");
    rig.send("two")?;
    rig.end(Step::Answer("ok"))?;
    assert!(matches!(rig.reply()?, Reply::Done { .. }), "and answers");
    Ok(())
}

#[test]
fn an_error_mid_stream_comes_through_unchanged() -> Result<()> {
    let mut rig = Rig::new();
    rig.send("one")?;
    rig.play(Step::Text("half"))?;
    let error = Error::RateLimited("slow down".to_owned());
    rig.end(Step::Fail(error.clone()))?;
    assert_eq!(
        rig.reply()?,
        &Reply::Failed {
            text: "half".to_owned(),
            error
        },
        "the provider's error, as it is"
    );
    assert!(
        rig.assistant.proposal(&rig.doc).is_none(),
        "nothing to accept"
    );
    assert!(rig.assistant.is_connected(), "another try is possible");
    Ok(())
}

#[test]
fn a_reply_is_accepted_into_the_tabs() -> Result<()> {
    let mut rig = Rig::new();
    rig.send("Brighter")?;
    rig.end(Step::Answer(ANSWER))?;
    let proposal = rig.assistant.proposal(&rig.doc).context("a proposal")?;
    assert!(!rig.doc.is_dirty(), "not before accepting");
    proposal.accept(&mut rig.doc);
    assert_eq!(
        rig.doc.tabs.first().map(|tab| tab.text.as_str()),
        Some("float a = 2.0;\n"),
        "accepted"
    );
    Ok(())
}

#[test]
fn nothing_is_sent_without_a_model_or_words() {
    let mut assistant = Assistant::default();
    let doc = Doc::in_memory("d", "d", &[]);
    let request = |text: &str| Request {
        text: text.to_owned(),
        excerpts: Vec::new(),
    };
    assert!(
        matches!(
            assistant.send(request("hi"), &doc, None),
            Err(SendError::NotConnected)
        ),
        "no model"
    );
    assert!(
        matches!(
            assistant.send(request("  \n"), &doc, None),
            Err(SendError::Empty)
        ),
        "no words"
    );
    assert!(
        assistant.conversation().exchanges().is_empty(),
        "nothing said"
    );
}

#[test]
fn an_idle_poll_allocates_nothing() -> Result<()> {
    let mut rig = Rig::new();
    let idle = allocation_counter::measure(|| {
        for _ in 0..100 {
            assert!(!rig.assistant.poll(), "nothing to take in");
        }
    });
    assert_eq!(idle.count_total, 0, "with no turn: {idle:?}");
    rig.send("one")?;
    rig.play(Step::Text("x"))?;
    let waiting = allocation_counter::measure(|| {
        for _ in 0..100 {
            assert!(!rig.assistant.poll(), "nothing new");
        }
    });
    assert_eq!(waiting.count_total, 0, "between events: {waiting:?}");
    rig.end(Step::Answer("x"))?;
    Ok(())
}

#[test]
fn dropping_a_turn_in_flight_cancels_it_and_does_not_wait() -> Result<()> {
    let mut rig = Rig::new();
    rig.send("one")?;
    rig.play(Step::Text("x"))?;
    drop(rig.assistant);
    // The fake's thread ends, dropping its side of the channel.
    loop {
        match rig.stepped.recv_timeout(LIMIT) {
            Ok(()) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => bail!("the turn was not cancelled"),
        }
    }
}
