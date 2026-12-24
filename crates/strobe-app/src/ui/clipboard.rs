// ============================================================================
// Module:       strobe_app::ui::clipboard
// Description:  Copy and paste: on Windows a copy that waits its turn off the
//               frame loop and says when it could not be made; everywhere a
//               limit on what a field takes.
//
// Dependencies: egui, arboard
// ============================================================================

//! The clipboard, on Windows (D1294).
//!
//! egui-winit's own handling copies and pastes on the thread that draws the
//! show, and writes a copy that failed to the log only. Windows has one
//! clipboard that any program can hold open, so a copy can fail, and a cut
//! has by then taken the text out of the field. A paste of something that
//! is not text went on to decode the picture on the clipboard, which
//! nothing in Strobe takes: tens of milliseconds for a screenshot.
//!
//! So on Windows [`Clipboard`] takes both over. A copy is made on a thread
//! of its own, which keeps trying for [`PATIENCE`]; until it is made a paste
//! in Strobe reads the text from here. A paste reads text and nothing else.
//! Whatever could not be done is said in a notice ([`Clipboard::trouble`]).
//!
//! On every system a paste far too long for the field is refused
//! ([`refuse_long`]): laying it out would hold up the show each frame.
//!
//! Otherwise macOS and Linux keep egui-winit's handling: there is no holding the
//! clipboard open there, and Linux has two protocols and a second selection
//! that egui-winit already knows.

use egui::{Event, Key, Modifiers, OutputCommand};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a copy keeps trying while another program has the clipboard.
const PATIENCE: Duration = Duration::from_secs(2);

/// The wait between two tries.
const BETWEEN_TRIES: Duration = Duration::from_millis(50);

/// Why the clipboard gave no text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Refused {
    /// It holds something else, or nothing.
    NoText,
    /// Another program has it open, or the system said no.
    Busy(String),
}

/// The system's clipboard, or a test's.
trait Board: Send + Sync {
    /// The text on it.
    fn read(&self) -> Result<String, Refused>;
    /// Replaces what is on it.
    fn write(&self, text: &str) -> Result<(), String>;
}

/// The real one. Each call opens and closes it.
struct System;

impl Board for System {
    fn read(&self) -> Result<String, Refused> {
        match arboard::Clipboard::new().and_then(|mut board| board.get_text()) {
            Ok(text) => Ok(text),
            Err(arboard::Error::ContentNotAvailable | arboard::Error::ConversionFailure) => {
                Err(Refused::NoText)
            }
            Err(error) => Err(Refused::Busy(error.to_string())),
        }
    }

    fn write(&self, text: &str) -> Result<(), String> {
        arboard::Clipboard::new()
            .and_then(|mut board| board.set_text(text))
            .map_err(|error| error.to_string())
    }
}

/// What the copying threads and the frame loop share.
#[derive(Default)]
struct Shared {
    /// Counts the copies, so an older one still waiting gives way.
    newest: u64,
    /// The text of a copy not made yet.
    waiting: Option<String>,
    /// What to tell the operator.
    trouble: Option<String>,
}

/// Copy and paste, taken over from egui-winit on Windows.
pub struct Clipboard {
    board: Arc<dyn Board>,
    shared: Arc<Mutex<Shared>>,
    /// Held by a copying thread while it writes, so two copies land in order.
    writing: Arc<Mutex<()>>,
    patience: Duration,
}

/// The lock, whatever a thread that died left behind.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Clipboard {
    /// Whether this system's clipboard is handled here.
    pub const TAKEN_OVER: bool = cfg!(windows);

    /// The system's clipboard.
    pub fn system() -> Self {
        Self::over(Arc::new(System), PATIENCE)
    }

    fn over(board: Arc<dyn Board>, patience: Duration) -> Self {
        Self {
            board,
            shared: Arc::default(),
            writing: Arc::default(),
            patience,
        }
    }

    /// Turns the shortcuts among `events`, which egui-winit passed on as
    /// keys, into the clipboard events egui's fields listen for.
    pub fn shortcuts(&self, events: &mut [Event]) {
        for event in events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if is_cut(*modifiers, *key) {
                *event = Event::Cut;
            } else if is_copy(*modifiers, *key) {
                *event = Event::Copy;
            } else if is_paste(*modifiers, *key) {
                *event = Event::Paste(self.paste());
            }
        }
    }

    /// The text to paste, with egui's line ends. Empty when there is none,
    /// which a field ignores and the cue list explains.
    fn paste(&self) -> String {
        if let Some(text) = &locked(&self.shared).waiting {
            return text.clone();
        }
        match self.board.read() {
            Ok(text) => text.replace("\r\n", "\n"),
            Err(Refused::NoText) => String::new(),
            Err(Refused::Busy(why)) => {
                log::warn!("clipboard: paste: {why}");
                locked(&self.shared).trouble = Some(
                    "Nothing was pasted: another program has the clipboard open. Try again."
                        .to_string(),
                );
                String::new()
            }
        }
    }

    /// Takes the copies out of `commands` and starts making the last one.
    pub fn copies(&self, commands: &mut Vec<OutputCommand>) {
        let mut last = None;
        commands.retain_mut(|command| {
            if let OutputCommand::CopyText(text) = command {
                last = Some(std::mem::take(text));
                false
            } else {
                true
            }
        });
        if let Some(text) = last {
            self.copy(text);
        }
    }

    fn copy(&self, text: String) {
        // The format's own line end, which older Windows programs need: they
        // show text with bare line feeds as one line.
        let written = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let number = {
            let mut shared = locked(&self.shared);
            shared.newest = shared.newest.wrapping_add(1);
            shared.waiting = Some(text);
            shared.newest
        };
        let (board, shared, writing) = (
            Arc::clone(&self.board),
            Arc::clone(&self.shared),
            Arc::clone(&self.writing),
        );
        let patience = self.patience;
        let started = std::thread::Builder::new()
            .name("clipboard".to_string())
            .spawn(move || {
                let outcome =
                    write_patiently(&*board, &shared, &writing, number, &written, patience);
                finish(&shared, number, outcome);
            });
        if let Err(error) = started {
            finish(&self.shared, number, Err(error.to_string()));
        }
    }

    /// What went wrong since the last call, for a notice.
    pub fn trouble(&self) -> Option<String> {
        locked(&self.shared).trouble.take()
    }
}

/// Tries to put `text` on the clipboard until `patience` runs out or a newer
/// copy takes its place.
fn write_patiently(
    board: &dyn Board,
    shared: &Mutex<Shared>,
    writing: &Mutex<()>,
    number: u64,
    text: &str,
    patience: Duration,
) -> Result<(), String> {
    let began = Instant::now();
    loop {
        let refused = {
            let _turn = locked(writing);
            if locked(shared).newest != number {
                return Ok(());
            }
            match board.write(text) {
                Ok(()) => return Ok(()),
                Err(why) => why,
            }
        };
        if began.elapsed() >= patience {
            return Err(refused);
        }
        std::thread::sleep(BETWEEN_TRIES);
    }
}

/// Records how copy `number` ended, unless a newer one has begun.
fn finish(shared: &Mutex<Shared>, number: u64, outcome: Result<(), String>) {
    let mut shared = locked(shared);
    if shared.newest != number {
        return;
    }
    shared.waiting = None;
    if let Err(why) = outcome {
        log::error!("clipboard: copy: {why}");
        shared.trouble = Some(
            "Nothing was copied: another program has the clipboard open. Try again; Ctrl+Z brings \
             back text that was cut."
                .to_string(),
        );
    }
}

/// The most text a one-line field takes in one paste, in bytes: the longest
/// path Windows has. A field lays its whole text out each frame, on the
/// thread that draws the show: a megabyte of log pasted by mistake cost
/// 100 ms a frame until it was deleted (D1294).
const FIELD_ROOM: usize = 32 * 1024;

/// The most the Editor takes in one paste.
const EDITOR_ROOM: usize = 256 * 1024;

/// Where the Editor says which field is its code.
fn code_field() -> egui::Id {
    egui::Id::unique("the editor's code field")
}

/// Marks `field` as code, which takes a longer paste than other fields.
pub fn mark_code(ctx: &egui::Context, field: egui::Id) {
    ctx.data_mut(|data| data.insert_temp(code_field(), field));
}

/// Empties every paste among `events` that is too long for the field with
/// the keyboard, and says so.
pub fn refuse_long(ctx: &egui::Context, events: &mut [Event]) -> Option<String> {
    let mut refused = None;
    for event in events {
        let Event::Paste(text) = event else {
            continue;
        };
        if text.len() <= FIELD_ROOM {
            continue;
        }
        let code = ctx.data(|data| data.get_temp::<egui::Id>(code_field()));
        let room = if code.is_some() && ctx.memory(|memory| memory.focused()) == code {
            EDITOR_ROOM
        } else {
            FIELD_ROOM
        };
        if text.len() > room {
            refused = Some(format!(
                "Nothing was pasted: the clipboard holds {} KB of text, and this takes {} KB.",
                text.len().div_ceil(1024),
                room / 1024
            ));
            *text = String::new();
        }
    }
    refused
}

// The shortcuts, as egui-winit reads them on Windows.

fn is_cut(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Cut
        || (modifiers.command_only() && key == Key::X)
        || (modifiers.shift && key == Key::Delete)
}

fn is_copy(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Copy
        || (modifiers.command_only() && key == Key::C)
        || (modifiers.ctrl && key == Key::Insert)
}

fn is_paste(modifiers: Modifiers, key: Key) -> bool {
    key == Key::Paste
        || (modifiers.command_only() && key == Key::V)
        || (modifiers.shift && key == Key::Insert)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    /// A clipboard whose first `busy` calls are refused.
    struct Fake {
        busy: Mutex<u32>,
        text: Mutex<Result<String, Refused>>,
    }

    impl Fake {
        fn new(busy: u32, text: Result<&str, Refused>) -> Arc<Self> {
            Arc::new(Self {
                busy: Mutex::new(busy),
                text: Mutex::new(text.map(str::to_string)),
            })
        }

        fn refuses(&self) -> bool {
            let mut busy = locked(&self.busy);
            let refuses = *busy > 0;
            *busy = busy.saturating_sub(1);
            refuses
        }
    }

    impl Board for Fake {
        fn read(&self) -> Result<String, Refused> {
            if self.refuses() {
                return Err(Refused::Busy("occupied".to_string()));
            }
            locked(&self.text).clone()
        }

        fn write(&self, text: &str) -> Result<(), String> {
            if self.refuses() {
                return Err("occupied".to_string());
            }
            *locked(&self.text) = Ok(text.to_string());
            Ok(())
        }
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// Ctrl as Windows sends it.
    const CTRL: Modifiers = Modifiers {
        alt: false,
        ctrl: true,
        shift: false,
        mac_cmd: false,
        command: true,
    };

    fn pasted(clipboard: &Clipboard) -> Result<String> {
        let mut events = [press(Key::V, CTRL)];
        clipboard.shortcuts(&mut events);
        match events {
            [Event::Paste(text)] => Ok(text),
            other => Err(anyhow!("Ctrl+V is a paste: {other:?}")),
        }
    }

    /// Waits for the copying thread to end.
    fn settle(clipboard: &Clipboard) -> Result<()> {
        let began = Instant::now();
        while locked(&clipboard.shared).waiting.is_some() {
            if began.elapsed() > Duration::from_secs(20) {
                return Err(anyhow!("the copy never ended"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn copy(clipboard: &Clipboard, text: &str) {
        let mut commands = vec![
            OutputCommand::CopyText(text.to_string()),
            OutputCommand::OpenUrl(egui::OpenUrl::same_tab("https://example.com")),
        ];
        clipboard.copies(&mut commands);
        assert_eq!(commands.len(), 1, "only the copy is taken: {commands:?}");
    }

    #[test]
    fn a_copy_waits_for_the_clipboard_and_a_paste_has_it_meanwhile() -> Result<()> {
        let board = Fake::new(3, Ok("before"));
        let clipboard = Clipboard::over(board.clone(), Duration::from_secs(10));
        copy(&clipboard, "one\ntwo\r\nthree");
        settle(&clipboard)?;
        assert_eq!(
            *locked(&board.text),
            Ok("one\r\ntwo\r\nthree".to_string()),
            "made at the fourth try, with the line ends Windows' text has"
        );
        assert_eq!(clipboard.trouble(), None, "nothing to say");
        assert_eq!(pasted(&clipboard)?, "one\ntwo\nthree", "and back as egui's");

        let held = Clipboard::over(Fake::new(u32::MAX, Ok("before")), Duration::from_secs(5));
        copy(&held, "cut text");
        assert_eq!(
            pasted(&held)?,
            "cut text",
            "a paste before the copy is made reads the copy"
        );
        Ok(())
    }

    #[test]
    fn a_copy_that_cannot_be_made_is_said_once() -> Result<()> {
        let clipboard = Clipboard::over(Fake::new(u32::MAX, Ok("x")), Duration::ZERO);
        copy(&clipboard, "cut text");
        settle(&clipboard)?;
        let said = clipboard.trouble().unwrap_or_default();
        assert!(said.starts_with("Nothing was copied"), "{said}");
        assert_eq!(clipboard.trouble(), None, "once");
        assert_eq!(pasted(&clipboard)?, "", "nothing to paste");
        let said = clipboard.trouble().unwrap_or_default();
        assert!(said.starts_with("Nothing was pasted"), "{said}");
        Ok(())
    }

    #[test]
    fn the_newest_copy_wins_over_one_still_waiting() -> Result<()> {
        let board = Fake::new(4, Ok(""));
        let clipboard = Clipboard::over(board.clone(), Duration::from_secs(10));
        copy(&clipboard, "older");
        copy(&clipboard, "newer");
        settle(&clipboard)?;
        // Long enough for the older one's next try, had it one.
        std::thread::sleep(BETWEEN_TRIES * 3);
        assert_eq!(*locked(&board.text), Ok("newer".to_string()));
        Ok(())
    }

    #[test]
    fn something_that_is_not_text_pastes_nothing_and_is_no_failure() -> Result<()> {
        let clipboard = Clipboard::over(Fake::new(0, Err(Refused::NoText)), Duration::ZERO);
        assert_eq!(pasted(&clipboard)?, "");
        assert_eq!(clipboard.trouble(), None);
        Ok(())
    }

    #[test]
    fn every_clipboard_shortcut_is_known_and_no_other_key_is_taken() {
        let clipboard = Clipboard::over(Fake::new(0, Ok("t")), Duration::ZERO);
        let shift = Modifiers::SHIFT;
        let none = Modifiers::NONE;
        let mut events = [
            press(Key::X, CTRL),
            press(Key::Delete, shift),
            press(Key::Cut, none),
            press(Key::C, CTRL),
            press(Key::Insert, CTRL),
            press(Key::Copy, none),
            press(Key::V, CTRL),
            press(Key::Insert, shift),
            press(Key::Paste, none),
            press(Key::V, none),
            press(Key::V, CTRL | shift),
            press(Key::Delete, none),
            press(Key::Insert, none),
        ];
        clipboard.shortcuts(&mut events);
        let named: Vec<&str> = events
            .iter()
            .map(|event| {
                if matches!(event, Event::Cut) {
                    "cut"
                } else if matches!(event, Event::Copy) {
                    "copy"
                } else if matches!(event, Event::Paste(_)) {
                    "paste"
                } else {
                    "key"
                }
            })
            .collect();
        assert_eq!(
            named,
            [
                "cut", "cut", "cut", "copy", "copy", "copy", "paste", "paste", "paste", "key",
                "key", "key", "key"
            ]
        );
    }

    #[test]
    fn a_paste_too_long_for_the_field_is_refused_and_said() {
        let ctx = egui::Context::default();
        let editor = egui::Id::unique("editor");
        let paste = |bytes: usize| [Event::Paste("x".repeat(bytes))];
        let left = |events: &[Event]| {
            if let [Event::Paste(text)] = events {
                text.len()
            } else {
                usize::MAX
            }
        };
        mark_code(&ctx, editor);
        for (focus, bytes, kept) in [
            (egui::Id::unique("search"), FIELD_ROOM, true),
            (egui::Id::unique("search"), FIELD_ROOM + 1, false),
            (editor, FIELD_ROOM + 1, true),
            (editor, EDITOR_ROOM + 1, false),
        ] {
            ctx.memory_mut(|memory| memory.request_focus(focus));
            let mut events = paste(bytes);
            let said = refuse_long(&ctx, &mut events);
            assert_eq!(said.is_none(), kept, "{bytes} bytes: {said:?}");
            assert_eq!(left(&events), if kept { bytes } else { 0 }, "{bytes} bytes");
        }
    }

    /// The real clipboard, which belongs to whoever is at the machine: run
    /// by hand with `STROBE_TEST_CLIPBOARD=1`, their text put back after.
    #[test]
    fn the_real_clipboard_round_trips() -> Result<()> {
        if !Clipboard::TAKEN_OVER || std::env::var_os("STROBE_TEST_CLIPBOARD").is_none() {
            eprintln!("skipped: set STROBE_TEST_CLIPBOARD=1");
            return Ok(());
        }
        let clipboard = Clipboard::system();
        let before = System.read();
        let mut failed = None;
        for text in [
            "caf\u{e9} \u{1f3b6}\nline two",
            &"long line \n".repeat(200_000),
        ] {
            copy(&clipboard, text);
            settle(&clipboard)?;
            let back = pasted(&clipboard)?;
            if back != *text || clipboard.trouble().is_some() {
                failed = Some(text.len());
            }
        }
        if let Ok(before) = before {
            System.write(&before).map_err(|why| anyhow!(why))?;
        }
        assert_eq!(failed, None, "the text that came back different, by length");
        Ok(())
    }
}
