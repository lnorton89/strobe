// ============================================================================
// Module:       strobe_app::ui::guard
// Description:  The questions that stand between one stray click and a show:
//               a hand load over a playlist, Quit, opening or unloading a
//               playlist with edits.
//
// Dependencies: super::{model, modal}
// ============================================================================

//! Asking before a click discards a show (R-20, U-16, U-17).
//!
//! The panels do not push `Action::Load`, `Quit`, `LoadPlaylist` or
//! `UnloadPlaylist` straight to the app when one of them would end a running
//! show or lose edits. They call [`load`], [`quit`], [`load_playlist`] or
//! [`unload_playlist`], which either pushes the action or leaves a pending
//! question in the UI state for the shell's one modal. The answer comes back
//! through [`answer`], which pushes the action that was held, or, for a
//! scene load, a preview when that is what was pressed. Escape and the
//! cancelling button do nothing at all (D1153).
//!
//! A question costs one extra click, never more, and **blackout never asks**.
//! MIDI, OSC, the LAN remote and cues do not pass through here at all: they
//! go straight to the app.

use super::modal::{Answer, Confirmation};
use super::model::{Action, Model};

/// What waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    /// Load this library scene by hand over a loaded playlist.
    Load(usize),
    /// Recall this fav slot, whose scene would replace the playlist.
    RecallFav(usize),
    /// Start a new playlist of these scenes over the running one.
    NewPlaylist(Vec<String>),
    /// Start a new playlist of the favourites or the search over the
    /// running one.
    NewPlaylistView(super::model::PlaylistSource),
    /// Quit the app.
    Quit,
    /// Open this playlist over the one loaded or edited.
    LoadPlaylist(String),
    /// Unload the playlist.
    UnloadPlaylist,
}

/// A pending question and the words it is asked in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// What a yes does.
    pub pending: Pending,
    /// What the modal shows.
    pub question: Confirmation,
}

/// Why Quit would cost something right now, in the order a person reads
/// them. Empty when it costs nothing.
#[must_use]
pub fn quit_reasons(model: &Model<'_>) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    // A windowed output is the normal editing state: only one fullscreen
    // on a display counts.
    if model.output_visible && model.fullscreen {
        reasons.push("the output is fullscreen on the projector");
    }
    if model.playlist.show.is_some() {
        reasons.push("a playlist is running");
    }
    if model.playlist.ui.dirty {
        reasons.push("the playlist has unsaved edits");
    }
    if model
        .editor
        .doc
        .as_deref()
        .is_some_and(crate::editor::Doc::is_dirty)
    {
        reasons.push("the Editor has unsaved files");
    }
    reasons
}

/// The question for a close that did not come through Strobe's own close
/// button: Alt+F4, the taskbar's Close window, or the system's title bar
/// (D1204). Only work that would be lost asks, since a running show is
/// what a venue's `taskkill` is there to end (D298); `None` when nothing is
/// unsaved. Closing a second time is the yes.
#[must_use]
pub fn unsaved_on_close(playlist_dirty: bool, editor_dirty: bool) -> Option<Ask> {
    let what = match (playlist_dirty, editor_dirty) {
        (false, false) => return None,
        (true, false) => "the playlist's unsaved edits",
        (false, true) => "the Editor's unsaved files",
        (true, true) => "the playlist's unsaved edits and the Editor's unsaved files",
    };
    Some(Ask {
        pending: Pending::Quit,
        question: Confirmation {
            title: "Quit Strobe?".to_string(),
            body: format!("Closing now loses {what}. Closing the window again quits too."),
            confirm: "Quit".to_string(),
            cancel: "Keep running".to_string(),
            other: None,
            destructive: true,
        },
    })
}

/// Quits, or asks first when something would be lost or dropped.
pub fn quit(model: &mut Model<'_>, actions: &mut Vec<Action>) {
    let reasons = quit_reasons(model);
    if reasons.is_empty() {
        actions.push(Action::Quit);
        return;
    }
    model.ui.asking = Some(Ask {
        pending: Pending::Quit,
        question: Confirmation {
            title: "Quit Strobe?".to_string(),
            body: format!(
                "Quitting now ends the show: {}. Ctrl+Q quits without asking.",
                reasons.join(", ")
            ),
            confirm: "Quit".to_string(),
            cancel: "Keep running".to_string(),
            other: None,
            destructive: true,
        },
    });
}

/// Loads scene `index` by hand, or asks first while a playlist is loaded:
/// the load would unload it (D150).
pub fn load(model: &mut Model<'_>, actions: &mut Vec<Action>, index: usize) {
    if model.playlist.show.is_none() || !model.ui.hand_load_asks {
        actions.push(Action::Load(index));
        return;
    }
    let name = model
        .library
        .entries
        .get(index)
        .map_or("this scene", |entry| entry.name.as_str());
    model.ui.asking = Some(Ask {
        pending: Pending::Load(index),
        question: Confirmation {
            title: format!("Load \"{name}\" and unload the playlist?"),
            body: "A playlist is running. Loading a scene by hand ends it, and \
                   getting back means opening it again and waiting for its \
                   scenes to compile. Preview shows the scene without \
                   touching the show."
                .to_string(),
            confirm: "Load, end the playlist".to_string(),
            cancel: "Keep the playlist".to_string(),
            other: Some("Preview".to_string()),
            destructive: true,
        },
    });
}

/// Recalls fav slot `slot` by hand, or asks first while a playlist is
/// loaded and the slot's scene is not the one playing: the load would
/// unload the show (U-16). A slot of the playing scene only recalls its
/// preset, which asks nothing.
pub fn recall_fav(model: &mut Model<'_>, actions: &mut Vec<Action>, slot: usize) {
    let scene = model
        .remote
        .remote
        .favs
        .get(slot)
        .map(|fav| fav.scene.clone());
    let elsewhere = scene
        .as_deref()
        .is_some_and(|name| Some(name) != model.remote.scene_name);
    if model.playlist.show.is_none() || !model.ui.hand_load_asks || !elsewhere {
        actions.push(Action::RecallFav(slot));
        return;
    }
    let name = scene.unwrap_or_default();
    model.ui.asking = Some(Ask {
        pending: Pending::RecallFav(slot),
        question: Confirmation {
            title: format!("Load \"{name}\" and unload the playlist?"),
            body: "A playlist is running. A fav slot's scene loads by hand and ends it. \
                   Preview shows the scene without touching the show."
                .to_string(),
            confirm: "Load, end the playlist".to_string(),
            cancel: "Keep the playlist".to_string(),
            other: Some("Preview".to_string()),
            destructive: true,
        },
    });
}

/// Opens the playlist at `path`, or asks first when the one loaded has
/// unsaved edits or is running.
pub fn load_playlist(model: &mut Model<'_>, actions: &mut Vec<Action>, path: String) {
    match open_question(
        model.playlist.ui.dirty,
        model.playlist.show.is_some(),
        &path,
    ) {
        Some(ask) => model.ui.asking = Some(ask),
        None => actions.push(Action::LoadPlaylist(path)),
    }
}

/// The question to ask before opening `path` over a playlist that is
/// `running` or has unsaved edits (`dirty`), or `None` when nothing would
/// be lost. The Browse dialog's answer reaches the app without a model, so
/// the app asks through this too (U-17).
#[must_use]
pub fn open_question(dirty: bool, running: bool, path: &str) -> Option<Ask> {
    (dirty || running).then(|| Ask {
        pending: Pending::LoadPlaylist(path.to_string()),
        question: discard_question("Open another playlist?", "Open it", dirty),
    })
}

/// Starts a playlist of `names`, or asks first while a show runs: it
/// would be dropped.
pub fn new_playlist(model: &mut Model<'_>, actions: &mut Vec<Action>, names: Vec<String>) {
    if model.playlist.show.is_none() {
        actions.push(Action::NewPlaylistFrom(names));
        return;
    }
    model.ui.asking = Some(Ask {
        pending: Pending::NewPlaylist(names),
        question: discard_question("Start a new playlist?", "Start it", false),
    });
}

/// [`new_playlist`] for the favourites or the search.
pub fn new_playlist_view(
    model: &mut Model<'_>,
    actions: &mut Vec<Action>,
    source: super::model::PlaylistSource,
) {
    if model.playlist.show.is_none() {
        actions.push(Action::NewPlaylistFromView(source));
        return;
    }
    model.ui.asking = Some(Ask {
        pending: Pending::NewPlaylistView(source),
        question: discard_question("Start a new playlist?", "Start it", false),
    });
}

/// Unloads the playlist, or asks first when it has unsaved edits or runs.
pub fn unload_playlist(model: &mut Model<'_>, actions: &mut Vec<Action>) {
    if !discards(model) {
        actions.push(Action::UnloadPlaylist);
        return;
    }
    model.ui.asking = Some(Ask {
        pending: Pending::UnloadPlaylist,
        question: discard_question("Unload the playlist?", "Unload", model.playlist.ui.dirty),
    });
}

/// Whether replacing or unloading the playlist loses edits or a running show.
fn discards(model: &Model<'_>) -> bool {
    model.playlist.ui.dirty || model.playlist.show.is_some()
}

fn discard_question(title: &str, confirm: &str, dirty: bool) -> Confirmation {
    let body = if dirty {
        "The playlist has unsaved edits, and they are lost. Save it first with \
         Save, or discard them."
    } else {
        "The playlist is running, and it stops."
    };
    Confirmation {
        title: title.to_string(),
        body: body.to_string(),
        confirm: confirm.to_string(),
        cancel: "Cancel".to_string(),
        other: None,
        destructive: true,
    }
}

/// Takes the answer to the pending question and pushes what follows from it.
pub fn answer(model: &mut Model<'_>, actions: &mut Vec<Action>, answer: Answer) {
    let Some(ask) = model.ui.asking.take() else {
        return;
    };
    match (ask.pending, answer) {
        (Pending::Load(index), Answer::Confirm) => actions.push(Action::Load(index)),
        (Pending::Load(index), Answer::Other) => actions.push(Action::Preview(index)),
        (Pending::RecallFav(slot), Answer::Confirm) => actions.push(Action::RecallFav(slot)),
        (Pending::RecallFav(slot), Answer::Other) => {
            let scene = model
                .remote
                .remote
                .favs
                .get(slot)
                .map(|fav| fav.scene.clone());
            let index = scene.and_then(|name| {
                model
                    .library
                    .entries
                    .iter()
                    .position(|entry| entry.name == name)
            });
            if let Some(index) = index {
                actions.push(Action::Preview(index));
            }
        }
        (Pending::NewPlaylist(names), Answer::Confirm) => {
            actions.push(Action::NewPlaylistFrom(names))
        }
        (Pending::NewPlaylistView(source), Answer::Confirm) => {
            actions.push(Action::NewPlaylistFromView(source));
        }
        (Pending::Quit, Answer::Confirm) => actions.push(Action::Quit),
        (Pending::LoadPlaylist(path), Answer::Confirm) => actions.push(Action::LoadPlaylist(path)),
        (Pending::UnloadPlaylist, Answer::Confirm) => actions.push(Action::UnloadPlaylist),
        // Kept as it is. Only the two loads have another way to answer.
        (_, Answer::Cancel | Answer::Other) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_playlist_asks_only_when_something_would_be_lost() {
        assert!(
            open_question(false, false, "a.toml").is_none(),
            "nothing loaded, nothing to lose"
        );
        let running = open_question(false, true, "a.toml");
        assert!(
            running.is_some_and(|ask| {
                ask.pending == Pending::LoadPlaylist("a.toml".to_string())
                    && ask.question.body.contains("running")
            }),
            "a running show asks, and a yes opens the file"
        );
        let edited = open_question(true, false, "a.toml");
        assert!(
            edited.is_some_and(|ask| ask.question.body.contains("unsaved edits")),
            "edits ask, and say they are lost"
        );
    }
}
