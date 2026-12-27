// ============================================================================
// Module:       strobe_app::ui::shell_tests::assistant
// Description:  The Assistant tab driven through the whole shell against a
//               scripted model: no network, no key, no GPU. Test code only.
//
// Dependencies: egui (headless context); strobe-llm; super (the shell tests'
//               scenario and draw)
// ============================================================================

//! The chat panel as a person uses it (D1360): clicks and typing on what is
//! drawn, with the model's side played by the test.

use super::{BASE, Drawn, Scenario, Seen, button, draw_core, press, shoot, texts_of};
use crate::llm_settings::KeyStore;
use crate::prefs::LlmPref;
use crate::ui::assistant::Unconnected;
use crate::ui::settings::SettingsPage;
use crate::ui::side::SideTab;
use crate::ui::{Action, UiState};
use crate::workspace::{Dock, Pane};
use anyhow::{Context as _, Result, anyhow, ensure};
use egui::{Key, Modifiers};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use strobe_llm::{Author, CancelToken, Error, Part, Update, Usage};

/// How long a step waits before it calls something stuck.
const LIMIT: Duration = Duration::from_secs(20);
const SIZE: (f32, f32) = (1440.0, 900.0);
const BOX_NAME: &str = "Message to the assistant";

/// One thing the fake model does.
enum Model {
    Text(&'static str),
    Retry,
    Answer(&'static str),
    Fail(Error),
}

/// What the fake saw.
#[derive(Default)]
struct Sent {
    turns: Vec<String>,
    connections: usize,
}

struct Fake {
    script: Arc<Mutex<Receiver<Model>>>,
    sent: Arc<Mutex<Sent>>,
}

impl Author for Fake {
    fn usage(&self) -> Usage {
        Usage::default()
    }

    fn describe(&self) -> String {
        "fake".to_owned()
    }

    fn start(&mut self, _system: &str) {}

    fn send(
        &mut self,
        turn: Vec<Part>,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(Update<'_>),
    ) -> Result<String, Error> {
        {
            let mut sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
            for part in turn {
                if let Part::Text(text) = part {
                    sent.turns.push(text);
                }
            }
        }
        let script = self.script.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            match script.recv_timeout(Duration::from_millis(5)) {
                Ok(Model::Text(text)) => on_update(Update::Text(text)),
                Ok(Model::Retry) => on_update(Update::Retry {
                    who: "Fake",
                    why: "busy",
                    wait: Duration::from_secs(3),
                    retry: 1,
                    of: 4,
                }),
                Ok(Model::Answer(whole)) => return Ok(whole.to_owned()),
                Ok(Model::Fail(error)) => return Err(error),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::Network("the script ended".to_owned()));
                }
            }
        }
    }
}

type Check = Box<dyn FnMut(&mut UiState, Option<&mut crate::editor::Doc>, &[Action]) -> Result<()>>;

/// One thing the person or the model does.
enum Step {
    /// Clicks the widget a screen reader, or the screen, calls this.
    Click(&'static str),
    /// Types into whatever has the keyboard.
    Type(&'static str),
    /// Presses a key.
    Press(Key, Modifiers),
    /// Draws until some painted text holds this.
    Until(&'static str),
    /// Looks that the toggle of this name is on, or off.
    Toggled(&'static str, bool),
    /// The model does something.
    Model(Model),
    /// Looks, or changes something, between frames. The actions are every
    /// one asked for so far.
    Check(Check),
}

fn check(
    look: impl FnMut(&mut UiState, Option<&mut crate::editor::Doc>, &[Action]) -> Result<()> + 'static,
) -> Step {
    Step::Check(Box::new(look))
}

/// The Editor with the Assistant tab, two pins and a playing scene.
const CHAT: Scenario = Scenario {
    name: "assistant",
    panes: &[Pane::Inspector, Pane::Editor],
    side_tab: SideTab::Assistant,
    pinned: true,
    ..BASE
};

/// Runs `steps` against `scenario`. With `model`, a fake stands in for the
/// provider; without, the settings' own connector is used, with no key.
fn drive(scenario: Scenario, model: bool, steps: Vec<Step>) -> Result<Arc<Mutex<Sent>>> {
    drive_at(scenario, SIZE, model, steps).map(|(sent, _)| sent)
}

/// [`drive`] at `size`, keeping what was drawn last.
fn drive_at(
    scenario: Scenario,
    size: (f32, f32),
    model: bool,
    steps: Vec<Step>,
) -> Result<(Arc<Mutex<Sent>>, Drawn)> {
    let (send, script): (Sender<Model>, Receiver<Model>) = channel();
    let script = Arc::new(Mutex::new(script));
    let sent = Arc::new(Mutex::new(Sent::default()));
    let mut steps: VecDeque<Step> = steps.into();
    let mut events: VecDeque<Vec<egui::Event>> = VecDeque::new();
    // The first frames build the layout.
    events.extend(vec![Vec::new(); 4]);
    let mut actions = Vec::new();
    let mut started = false;
    let mut waiting = Instant::now();
    let fake_sent = Arc::clone(&sent);
    let mut run = |ui: &mut UiState,
                   mut doc: Option<&mut crate::editor::Doc>,
                   seen: &Seen<'_>|
     -> Result<Option<Vec<egui::Event>>> {
        if !started {
            started = true;
            if model {
                let script = Arc::clone(&script);
                let sent = Arc::clone(&fake_sent);
                ui.chat.use_connector(Arc::new(
                    move |_: &LlmPref, _: &dyn KeyStore| -> Result<Box<dyn Author>, Unconnected> {
                        sent.lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .connections += 1;
                        Ok(Box::new(Fake {
                            script: Arc::clone(&script),
                            sent: Arc::clone(&sent),
                        }))
                    },
                ));
            }
        }
        actions.extend(seen.actions.iter().cloned());
        loop {
            if let Some(next) = events.pop_front() {
                return Ok(Some(next));
            }
            let Some(step) = steps.pop_front() else {
                return Ok(None);
            };
            match step {
                Step::Click(name) => {
                    let at = find(seen, name)?;
                    events.push_back(vec![egui::Event::PointerMoved(at)]);
                    events.push_back(vec![button(at, true)]);
                    events.push_back(vec![button(at, false)]);
                    events.extend(vec![Vec::new(); 3]);
                }
                Step::Type(text) => {
                    events.push_back(vec![egui::Event::Text(text.to_owned())]);
                    events.push_back(Vec::new());
                }
                Step::Press(key, modifiers) => {
                    events.push_back(vec![press(key, modifiers)]);
                    events.extend(vec![Vec::new(); 3]);
                }
                Step::Until(part) => {
                    if texts_of(seen.shapes)
                        .iter()
                        .any(|(_, text, _)| text.contains(part))
                    {
                        waiting = Instant::now();
                        // The scroll area follows its foot a frame or two
                        // later.
                        events.extend(vec![Vec::new(); 4]);
                        continue;
                    }
                    ensure!(
                        waiting.elapsed() < LIMIT,
                        "nothing ever read {part:?}: {:?}",
                        texts_of(seen.shapes)
                    );
                    std::thread::sleep(Duration::from_millis(2));
                    steps.push_front(Step::Until(part));
                    events.push_back(Vec::new());
                }
                Step::Toggled(name, on) => {
                    let tree = seen.tree.context("the tree is built")?;
                    let node = tree
                        .nodes
                        .iter()
                        .map(|(_, node)| node)
                        .find(|node| node.label() == Some(name))
                        .with_context(|| format!("nothing is called {name:?}"))?;
                    let want = if on {
                        egui::accesskit::Toggled::True
                    } else {
                        egui::accesskit::Toggled::False
                    };
                    ensure!(
                        node.toggled() == Some(want),
                        "{name:?}: {:?}",
                        node.toggled()
                    );
                }
                Step::Model(does) => send
                    .send(does)
                    .map_err(|_| anyhow!("the fake model is gone"))?,
                Step::Check(mut look) => look(ui, doc.as_deref_mut(), &actions)?,
            }
            // A step that waits has the deadline from when it began.
            if !matches!(steps.front(), Some(Step::Until(_))) {
                waiting = Instant::now();
            }
        }
    };
    let drawn = draw_core(scenario, size, Vec::new(), true, None, Some(&mut run))?;
    Ok((sent, drawn))
}

/// Where the widget called `name` is: by its accessible name, else the last
/// painted text that reads so.
fn find(seen: &Seen<'_>, name: &str) -> Result<egui::Pos2> {
    let named = seen.tree.and_then(|tree| {
        tree.nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.label() == Some(name))
            .and_then(egui::accesskit::Node::bounds)
    });
    if let Some(at) = named {
        return Ok(egui::pos2(
            f64::midpoint(at.x0, at.x1) as f32,
            f64::midpoint(at.y0, at.y1) as f32,
        ));
    }
    texts_of(seen.shapes)
        .into_iter()
        .rfind(|(_, text, _)| text == name)
        .map(|(_, _, rect)| rect.center())
        .with_context(|| format!("nothing is called {name:?}: {:?}", texts_of(seen.shapes)))
}

fn turns(sent: &Arc<Mutex<Sent>>) -> Vec<String> {
    sent.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .turns
        .clone()
}

/// Types `text` into the composer and presses Enter.
fn ask(text: &'static str) -> Vec<Step> {
    vec![
        Step::Click(BOX_NAME),
        Step::Type(text),
        Step::Press(Key::Enter, Modifiers::NONE),
    ]
}

/// The text of the tab `file`.
fn tab(doc: Option<&mut crate::editor::Doc>, file: &str) -> Result<(String, bool)> {
    let doc = doc.context("a scene is open")?;
    doc.tabs
        .iter()
        .find(|tab| tab.file == file)
        .map(|tab| (tab.text.clone(), tab.is_dirty()))
        .with_context(|| format!("{file} is a tab"))
}

/// A reply with one block that applies and one that cannot.
const REPLY: &str = "Warmer title.\nFILE: scene.json\n<<<<<<< SEARCH\n{ \"TITLE\": \"Aurora\" }\n=======\n{ \"TITLE\": \"Sunrise\" }\n>>>>>>> REPLACE\nFILE: main.glsl\n<<<<<<< SEARCH\nnot in the file\n=======\nnothing\n>>>>>>> REPLACE\n";

#[test]
fn a_message_carries_its_pins_and_the_reply_streams_in() -> Result<()> {
    let mut steps = ask("Make it warmer");
    steps.extend([
        Step::Until("Waiting for the model"),
        Step::Model(Model::Retry),
        Step::Until("Trying again in 3 s (1 of 4)"),
        Step::Model(Model::Text("Sure, ")),
        Step::Until("Sure, "),
        Step::Model(Model::Answer("Sure, done.")),
        Step::Until("Sure, done."),
        check(|ui, _, _| {
            ensure!(ui.chat.draft().is_empty(), "the box is cleared");
            ensure!(!ui.chat.is_busy(), "and the turn is over");
            Ok(())
        }),
    ]);
    let sent = drive(CHAT, true, steps)?;
    let turns = turns(&sent);
    let turn = turns.first().context("a turn was sent")?;
    for part in ["Make it warmer", "float t = TIME * 0.5;", "\"Aurora\""] {
        ensure!(turn.contains(part), "{part:?} is in the request:\n{turn}");
    }
    Ok(())
}

#[test]
fn a_pin_left_out_stays_pinned_and_is_not_sent() -> Result<()> {
    let mut steps = vec![
        Step::Toggled("scene.json 1, sent with this message", true),
        Step::Click("scene.json 1, sent with this message"),
        Step::Toggled("scene.json 1, left out of this message", false),
    ];
    steps.extend(ask("Just the shader"));
    steps.extend([
        Step::Model(Model::Answer("Ok.")),
        Step::Until("Ok."),
        // Back for the next message.
        Step::Toggled("scene.json 1, sent with this message", true),
        check(|_, doc, _| {
            let pins = doc.context("open")?.pins.list().len();
            ensure!(pins == 2, "both are still pinned: {pins}");
            Ok(())
        }),
    ]);
    let sent = drive(CHAT, true, steps)?;
    let turns = turns(&sent);
    let turn = turns.first().context("a turn was sent")?;
    let pinned = turn
        .split_once("## Pinned excerpts")
        .and_then(|(_, rest)| rest.split("\n## ").next())
        .with_context(|| format!("the pins have their section: {turn}"))?;
    ensure!(
        pinned.contains("main.glsl") && !pinned.contains("scene.json"),
        "only the pin kept in: {pinned}"
    );
    Ok(())
}

#[test]
fn stop_ends_the_answer_as_stopped() -> Result<()> {
    let mut steps = ask("Go on");
    steps.extend([
        Step::Model(Model::Text("Half an")),
        Step::Until("Half an"),
        Step::Click("Stop"),
        Step::Until("Stopped."),
        check(|ui, _, _| {
            ensure!(!ui.chat.is_busy(), "nothing is running");
            Ok(())
        }),
    ]);
    drive(CHAT, true, steps)?;
    Ok(())
}

#[test]
fn an_error_is_worded_for_a_person() -> Result<()> {
    let mut steps = ask("Hello");
    steps.extend([
        Step::Model(Model::Fail(Error::Auth("bad key".to_owned()))),
        Step::Until("The API key was not accepted. bad key"),
    ]);
    drive(CHAT, true, steps)?;
    Ok(())
}

#[test]
fn with_nothing_set_up_the_reason_is_shown_with_a_way_to_settings() -> Result<()> {
    let mut steps = ask("Hello");
    steps.extend([
        Step::Until("Save your Anthropic API key in Settings, under AI."),
        check(|ui, _, _| {
            ensure!(ui.chat.draft() == "Hello", "what was typed is kept");
            Ok(())
        }),
        Step::Click("Open AI settings"),
        check(|ui, _, _| {
            ensure!(
                ui.panes.shown_in(Dock::Main) == Some(Pane::Settings),
                "Settings is shown"
            );
            ensure!(ui.settings.page == SettingsPage::Ai, "on the AI page");
            Ok(())
        }),
    ]);
    drive(CHAT, false, steps)?;
    Ok(())
}

#[test]
fn a_proposal_shows_its_diff_and_accept_leaves_unsaved_edits() -> Result<()> {
    let mut steps = ask("Rename it");
    steps.extend([
        Step::Model(Model::Answer(REPLY)),
        Step::Until("Changes to scene.json"),
        Step::Until("-    1  { \"TITLE\": \"Aurora\" }"),
        Step::Until("+    1  { \"TITLE\": \"Sunrise\" }"),
        Step::Until("Block 2 (main.glsl): the lines to find are not in the file."),
        check(|_, doc, _| {
            let (_, dirty) = tab(doc, "scene.json")?;
            ensure!(!dirty, "nothing changes before Accept");
            Ok(())
        }),
        Step::Click("Accept changes"),
        Step::Until("Accepted into scene.json."),
        check(|_, doc, actions| {
            let (text, dirty) = tab(doc, "scene.json")?;
            ensure!(dirty && text.contains("Sunrise"), "unsaved: {text}");
            ensure!(
                !actions
                    .iter()
                    .any(|action| matches!(action, Action::EditorSave | Action::EditorSaveReload)),
                "the panel saves nothing: {actions:?}"
            );
            Ok(())
        }),
    ]);
    drive(CHAT, true, steps)?;
    Ok(())
}

/// A reply whose diff is taller than the window.
fn long_reply() -> &'static str {
    let lines: String = (0..60).map(|n| format!("// line {n}\n")).collect();
    let reply = format!(
        "Longer.\nFILE: scene.json\n<<<<<<< SEARCH\n{{ \"TITLE\": \"Aurora\" }}\n=======\n{lines}>>>>>>> REPLACE\n"
    );
    Box::leak(reply.into_boxed_str())
}

#[test]
fn accept_stays_over_the_composer_however_long_the_diff() -> Result<()> {
    for size in [SIZE, (1366.0, 768.0)] {
        let mut steps = vec![check(|ui, _, _| {
            ui.panes.set_width(Pane::Inspector, 280.0);
            Ok(())
        })];
        steps.push(Step::Until("New conversation"));
        steps.extend(ask("Rename it"));
        steps.extend([
            Step::Model(Model::Answer(long_reply())),
            Step::Until("Accept changes"),
        ]);
        let (_, drawn) = drive_at(CHAT, size, true, steps)?;
        let read = texts_of(&drawn.shapes);
        for name in ["Accept changes", "Discard", "1 file", "Send"] {
            ensure!(
                read.iter()
                    .any(|(_, text, rect)| text == name && rect.bottom() <= size.1),
                "{name:?} is in view at {size:?}: {read:?}"
            );
        }
    }
    let mut steps = ask("Rename it");
    steps.extend([
        Step::Model(Model::Answer(long_reply())),
        Step::Until("Accept changes"),
        Step::Click("Accept changes"),
        Step::Until("Accepted into scene.json."),
    ]);
    drive(CHAT, true, steps)?;
    Ok(())
}

/// A reply with code longer than the narrow panel is wide.
const CODE_REPLY: &str = "Warm the palette like this:\n```glsl\nvec3 warm = mix(vec3(1.0, 0.55, 0.2), vec3(0.9, 0.2, 0.35), 0.5 + 0.5 * sin(TIME * 0.25));\nfloat aVeryLongNameThatHasNoSpaceToBreakAtAnywhereInItAtAll = 1.0;\n```\nThen halve the drift.";

#[test]
fn code_in_a_reply_wraps_inside_a_narrow_panel() -> Result<()> {
    let mut steps = vec![check(|ui, _, _| {
        ui.panes.set_width(Pane::Inspector, 280.0);
        Ok(())
    })];
    steps.push(Step::Until("New conversation"));
    steps.extend(ask("Warmer"));
    steps.extend([
        Step::Model(Model::Text(CODE_REPLY)),
        Step::Until("halve the drift"),
    ]);
    let (_, drawn) = drive_at(CHAT, (1366.0, 768.0), true, steps)?;
    let mut code = 0;
    for clipped in &drawn.shapes {
        let egui::Shape::Text(text) = &clipped.shape else {
            continue;
        };
        if !text.galley.job.text.contains("vec3 warm") {
            continue;
        }
        code += 1;
        let drawn = text.galley.rect.translate(text.pos.to_vec2());
        ensure!(
            text.galley.rows.len() > 2 && drawn.right() <= clipped.clip_rect.right(),
            "wrapped inside the panel: {drawn:?} in {:?}",
            clipped.clip_rect
        );
        ensure!(
            text.galley
                .job
                .sections
                .iter()
                .all(|section| section.format.font_id.family == egui::FontFamily::Monospace),
            "in monospace"
        );
    }
    ensure!(code == 1, "the code is drawn once: {code}");
    Ok(())
}

#[test]
fn discard_changes_nothing() -> Result<()> {
    let mut steps = ask("Rename it");
    steps.extend([
        Step::Model(Model::Answer(REPLY)),
        Step::Until("Changes to scene.json"),
        Step::Click("Discard"),
        Step::Until("Changes discarded."),
        check(|_, doc, _| {
            let (text, dirty) = tab(doc, "scene.json")?;
            ensure!(!dirty && text.contains("Aurora"), "as it was: {text}");
            Ok(())
        }),
    ]);
    drive(CHAT, true, steps)?;
    Ok(())
}

#[test]
fn typing_fires_no_shortcut_and_shift_enter_makes_a_line() -> Result<()> {
    let steps = vec![
        Step::Click(BOX_NAME),
        Step::Type("p"),
        Step::Press(Key::P, Modifiers::NONE),
        Step::Press(Key::Enter, Modifiers::SHIFT),
        Step::Type("two"),
        check(|ui, _, actions| {
            ensure!(ui.chat.draft() == "p\ntwo", "{:?}", ui.chat.draft());
            ensure!(
                !actions.contains(&Action::TogglePause),
                "a typed p pauses nothing: {actions:?}"
            );
            ensure!(!ui.chat.is_busy(), "and Shift+Enter sends nothing");
            Ok(())
        }),
        Step::Press(Key::Space, Modifiers::COMMAND.plus(Modifiers::SHIFT)),
        check(|_, _, actions| {
            ensure!(
                actions.contains(&Action::TogglePause),
                "the typing chord still pauses: {actions:?}"
            );
            Ok(())
        }),
    ];
    drive(CHAT, true, steps)?;
    Ok(())
}

#[test]
fn the_header_pauses_the_scene() -> Result<()> {
    drive(
        CHAT,
        true,
        vec![
            Step::Click("Pause"),
            check(|_, _, actions| {
                ensure!(actions == [Action::TogglePause], "{actions:?}");
                Ok(())
            }),
        ],
    )?;
    Ok(())
}

#[test]
fn a_hidden_panel_with_no_turn_does_no_work() -> Result<()> {
    let hidden = Scenario {
        side_tab: SideTab::Controls,
        ..CHAT
    };
    let sent = drive(
        hidden,
        true,
        vec![check(|ui, doc, _| {
            let mut doc = doc;
            let counted = allocation_counter::measure(|| {
                for _ in 0..100 {
                    ui.chat.tick(doc.as_deref_mut(), None);
                }
            });
            ensure!(
                counted.count_total == 0,
                "an idle tick allocates {}",
                counted.count_total
            );
            Ok(())
        })],
    )?;
    let connections = sent
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .connections;
    ensure!(connections == 0, "nothing connects by itself");
    Ok(())
}

#[test]
fn a_turn_finishes_while_another_tab_is_shown() -> Result<()> {
    let mut steps = ask("Rename it");
    steps.extend([
        Step::Until("Waiting for the model"),
        check(|ui, _, _| {
            ui.side_tab = SideTab::Controls;
            Ok(())
        }),
        Step::Model(Model::Answer(REPLY)),
        check(|ui, _, _| {
            ui.side_tab = SideTab::Assistant;
            Ok(())
        }),
        Step::Until("Accept changes"),
    ]);
    drive(CHAT, true, steps)?;
    Ok(())
}

#[test]
fn a_new_conversation_forgets_and_connects_again() -> Result<()> {
    let mut steps = ask("First");
    steps.extend([
        Step::Model(Model::Answer("One.")),
        Step::Until("One."),
        Step::Click("New conversation"),
        check(|ui, _, _| {
            ensure!(
                ui.chat.assistant().conversation().exchanges().is_empty(),
                "forgotten"
            );
            Ok(())
        }),
    ]);
    steps.extend(ask("Second"));
    steps.extend([Step::Model(Model::Answer("Two.")), Step::Until("Two.")]);
    let sent = drive(CHAT, true, steps)?;
    let connections = sent
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .connections;
    ensure!(connections == 2, "connected afresh: {connections}");
    Ok(())
}

#[test]
fn the_tab_is_offered_only_while_the_editor_is_shown() -> Result<()> {
    let away = Scenario {
        panes: &[Pane::Inspector],
        ..CHAT
    };
    drive(
        away,
        true,
        vec![check(|ui, _, _| {
            ensure!(ui.side_tab == SideTab::Assistant, "the choice is kept");
            Ok(())
        })],
    )?;
    let drawn = super::draw(away, SIZE, 3)?;
    let read: Vec<String> = texts_of(&drawn.shapes)
        .into_iter()
        .map(|(_, text, _)| text)
        .collect();
    ensure!(
        !read
            .iter()
            .any(|text| text == "ASSISTANT" || text == BOX_NAME),
        "no assistant while performing: {read:?}"
    );
    Ok(())
}

/// The panel's pictures for the pull request (D1360): empty, streaming and a
/// proposal, at a laptop's size and with the side panel narrow, in the folder
/// `STROBE_UI_SHOTS` names; nothing without the variable.
#[test]
fn the_assistant_pictures_when_asked() -> Result<()> {
    let Some(dir) = std::env::var_os("STROBE_UI_SHOTS") else {
        return Ok(());
    };
    let dir = std::path::PathBuf::from(dir);
    let size = (1366.0, 768.0);
    let narrow = || {
        check(|ui, _, _| {
            ui.panes.set_width(Pane::Inspector, 280.0);
            Ok(())
        })
    };
    let streaming = || {
        let mut steps = ask("Make the colours warmer and slower");
        steps.extend([
            Step::Model(Model::Text(CODE_REPLY)),
            Step::Until("halve the drift"),
        ]);
        steps
    };
    let proposed = || {
        let mut steps = ask("Rename it to Sunrise");
        steps.extend([
            Step::Model(Model::Answer(REPLY)),
            Step::Until("Accept changes"),
        ]);
        steps
    };
    for name in [
        "assistant-empty",
        "assistant-streaming",
        "assistant-proposal",
    ] {
        for (suffix, mut all) in [
            ("", Vec::new()),
            ("-narrow", vec![narrow(), Step::Until("New conversation")]),
        ] {
            all.extend(match name {
                "assistant-streaming" => streaming(),
                "assistant-proposal" => proposed(),
                _ => Vec::new(),
            });
            let (_, mut drawn) = drive_at(CHAT, size, true, all)?;
            shoot(&mut drawn, size, &dir.join(format!("{name}{suffix}.png")))?;
        }
    }
    Ok(())
}
