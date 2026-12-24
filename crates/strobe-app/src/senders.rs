// ============================================================================
// Module:       strobe_app::senders
// Description:  The list of senders the operator keeps for sharing the
//               picture: each one's protocol, name, source and options, the
//               rules of the list (its limit, unique names, stable order),
//               and how a settings file from before the list becomes one.
//               Pure, no GL, no runtime.
//
// Dependencies: serde, log
// ============================================================================

//! The list of senders (D1075, backlog M-06).
//!
//! Until this list the show had room for three fixed senders: Spout, a
//! second Spout carrying the clean picture (D574) and NDI. The operator now
//! keeps a short list instead. Each entry is one sender with its own
//! protocol ([`SenderKind`]), name, source ([`SenderSource`]: the full
//! output or the clean picture, as the engine defines them) and, for NDI,
//! its groups and frame-rate cap. The list is saved in the preferences;
//! `output` turns it into running senders.
//!
//! The rules live here so they are tested without a window:
//!
//! - **At most [`MAX_SENDERS`]** entries, on or off. Why eight: every NDI
//!   sender is a network stream with its own encoder thread in the NDI
//!   runtime, and every Spout sender a shared texture the renderer copies
//!   into; the readback and the scaled draw are shared per source, so eight
//!   is a limit on the receivers' side (a gigabit link carries a handful of
//!   1080p60 NDI streams) and on the screen, not on Strobe's frame.
//! - **A name is unique among senders of the same protocol**, ignoring case
//!   and the spaces round it: two Spout senders of one name fight over one
//!   registry entry, and two NDI sources of one name are indistinguishable
//!   in a receiver. A Spout and an NDI sender may share a name; they are
//!   listed in different places.
//! - **Order is the operator's**: a new sender goes last, removing one
//!   keeps the others in order, and nothing sorts the list.
//! - **Each sender has a small stable number** ([`SenderPref::id`], below
//!   [`ID_LIMIT`]) that names it across the saved list and this run's, in
//!   Settings' edits and in the readback ring's tags.
//!
//! A preferences file from before the list has `spout`, `spout_name`,
//! `spout_clean`, `ndi` and the rest directly under `[sharing]`; loading it
//! makes the same senders ([`SharingPref::from`] its raw form), so a show
//! that sent Spout and NDI keeps sending them under the same names.

use serde::{Deserialize, Serialize};

/// The most senders the list holds, on or off.
pub const MAX_SENDERS: usize = 8;

/// Sender numbers are below this: they index a bit of a `u32` mask.
pub const ID_LIMIT: u32 = 32;

/// The name a new sender of the full output takes, and the clean picture's.
const DEFAULT_NAME: &str = "Strobe";
const DEFAULT_CLEAN_NAME: &str = "Strobe Clean";

/// The protocol a sender speaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SenderKind {
    /// Spout: the picture's GPU texture, on this computer (Windows).
    #[default]
    Spout,
    /// NDI: frames over the network.
    Ndi,
}

impl SenderKind {
    /// Both, in the order Settings offers them.
    pub const ALL: [Self; 2] = [Self::Spout, Self::Ndi];

    /// How a person reads it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Spout => "Spout",
            Self::Ndi => "NDI",
        }
    }
}

/// Which picture a sender carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SenderSource {
    /// The show's final picture: after the output post stage, and black
    /// while the show is blacked out (D570).
    #[default]
    Show,
    /// The scene's picture before the post stage, never blacked out by the
    /// blackout (D574).
    Clean,
}

impl SenderSource {
    /// Both, in the order Settings offers them.
    pub const ALL: [Self; 2] = [Self::Show, Self::Clean];

    /// How a person reads it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Show => "Full output",
            Self::Clean => "Clean picture",
        }
    }

    /// Its place in a two-element table.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Show => 0,
            Self::Clean => 1,
        }
    }
}

/// One sender in the list.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SenderPref {
    /// Its number in the list: below [`ID_LIMIT`], unique, kept while it
    /// exists.
    pub id: u32,
    /// Whether it is sending.
    pub enabled: bool,
    /// The protocol.
    pub kind: SenderKind,
    /// The name a receiver lists.
    pub name: String,
    /// The picture it carries.
    pub source: SenderSource,
    /// NDI only: groups, comma-separated; empty for the default group.
    pub ndi_groups: String,
    /// NDI only: the most frames a second it sends; 0 sends every frame the
    /// show draws, paced at the 60 fps NDI is told.
    pub ndi_fps: u32,
    /// NDI only: whether the stream carries the sound Strobe hears (the
    /// audio input being analysed). Off by default, and off for a file from
    /// before this key: that sound can be a microphone, and an NDI stream goes
    /// to everyone on the network that can see it (D1100).
    pub sound: bool,
}

impl Default for SenderPref {
    fn default() -> Self {
        Self {
            id: 0,
            enabled: true,
            kind: SenderKind::Spout,
            name: DEFAULT_NAME.to_owned(),
            source: SenderSource::Show,
            ndi_groups: String::new(),
            ndi_fps: 0,
            sound: false,
        }
    }
}

impl SenderPref {
    /// "Spout `Strobe`", for a line that names the sender.
    #[must_use]
    pub fn title(&self) -> String {
        format!("{} `{}`", self.kind.label(), self.name.trim())
    }
}

/// Why an edit of the list was refused, in words for the person who made it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SenderError {
    /// The list is full.
    #[error(
        "There are already {MAX_SENDERS} senders, the most Strobe keeps. Remove one to add \
         another."
    )]
    Full,
    /// A name with nothing in it.
    #[error("A sender needs a name: it is what a receiver lists.")]
    EmptyName,
    /// Another sender of the same protocol has the name.
    #[error(
        "Another {kind} sender is already called `{name}`; a receiver could not tell them apart."
    )]
    NameTaken {
        /// The protocol both speak.
        kind: &'static str,
        /// The name asked for.
        name: String,
    },
    /// No sender has this number (it was removed a moment ago).
    #[error("That sender is no longer in the list.")]
    Unknown,
}

/// Sharing the picture with other programs (D570, D573, D1075): the list of
/// senders, and the one size they share. Saved, as every VJ tool saves it;
/// `--spout` and friends override it for one run without being written back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "RawSharing")]
pub struct SharingPref {
    /// The senders, in the operator's order.
    pub senders: Vec<SenderPref>,
    /// The shared picture's size; `None` follows the picture's own.
    pub size: Option<[u32; 2]>,
}

impl SharingPref {
    /// The sender numbered `id`.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&SenderPref> {
        self.senders.iter().find(|sender| sender.id == id)
    }

    /// The sender numbered `id`, to change.
    pub fn get_mut(&mut self, id: u32) -> Option<&mut SenderPref> {
        self.senders.iter_mut().find(|sender| sender.id == id)
    }

    /// Whether any sender is turned on.
    #[must_use]
    pub fn any_enabled(&self) -> bool {
        self.senders.iter().any(|sender| sender.enabled)
    }

    /// Whether `name` is another sender's of protocol `kind` (not `except`'s):
    /// compared without case and without the spaces round it.
    #[must_use]
    pub fn name_taken(&self, kind: SenderKind, name: &str, except: Option<u32>) -> bool {
        let wanted = name.trim().to_lowercase();
        self.senders.iter().any(|other| {
            other.kind == kind
                && Some(other.id) != except
                && other.name.trim().to_lowercase() == wanted
        })
    }

    /// The smallest number no sender in `self` or in `others` holds. The
    /// saved list and this run's are numbered together, so an edit names the
    /// same sender in both.
    #[must_use]
    pub fn free_id(&self, others: &Self) -> Option<u32> {
        (0..ID_LIMIT).find(|id| self.get(*id).is_none() && others.get(*id).is_none())
    }

    /// A name for a new sender of `kind` and `source` that no sender of the
    /// protocol has: the program's name, then it with 2, 3 and on.
    #[must_use]
    pub fn fresh_name(&self, kind: SenderKind, source: SenderSource) -> String {
        let base = match source {
            SenderSource::Show => DEFAULT_NAME,
            SenderSource::Clean => DEFAULT_CLEAN_NAME,
        };
        if !self.name_taken(kind, base, None) {
            return base.to_owned();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|name| !self.name_taken(kind, name, None))
            .unwrap_or_else(|| base.to_owned())
    }

    /// Appends a sender, on, numbered `id`, under a name no sender of its
    /// protocol has.
    ///
    /// # Errors
    ///
    /// [`SenderError::Full`] at [`MAX_SENDERS`].
    pub fn add(
        &mut self,
        id: u32,
        kind: SenderKind,
        source: SenderSource,
    ) -> Result<(), SenderError> {
        if self.senders.len() >= MAX_SENDERS {
            return Err(SenderError::Full);
        }
        let name = self.fresh_name(kind, source);
        self.senders.push(SenderPref {
            id,
            enabled: true,
            kind,
            name,
            source,
            ..SenderPref::default()
        });
        Ok(())
    }

    /// Takes sender `id` out, keeping the others in order. Whether it was
    /// there.
    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.senders.len();
        self.senders.retain(|sender| sender.id != id);
        self.senders.len() != before
    }

    /// Renames sender `id` to `name`, trimmed.
    ///
    /// # Errors
    ///
    /// A blank name, a name another sender of the protocol has, or a sender
    /// that is gone. The list is left as it was.
    pub fn rename(&mut self, id: u32, name: &str) -> Result<(), SenderError> {
        let name = name.trim();
        let kind = self.get(id).ok_or(SenderError::Unknown)?.kind;
        if name.is_empty() {
            return Err(SenderError::EmptyName);
        }
        if self.name_taken(kind, name, Some(id)) {
            return Err(SenderError::NameTaken {
                kind: kind.label(),
                name: name.to_owned(),
            });
        }
        if let Some(sender) = self.get_mut(id) {
            name.clone_into(&mut sender.name);
        }
        Ok(())
    }

    /// Puts the list in order after it was read from a file a person may
    /// have edited: numbers that repeat or are out of range are renumbered,
    /// and entries past [`MAX_SENDERS`] are dropped (said in the log).
    pub fn normalize(&mut self) {
        if self.senders.len() > MAX_SENDERS {
            log::warn!(
                "sharing: the settings list {} senders and Strobe keeps {MAX_SENDERS}; the rest \
                 are left out",
                self.senders.len()
            );
            self.senders.truncate(MAX_SENDERS);
        }
        let mut taken = [false; ID_LIMIT as usize];
        let mut needs_one = Vec::new();
        for (index, sender) in self.senders.iter().enumerate() {
            match taken.get_mut(sender.id as usize) {
                Some(slot) if !*slot => *slot = true,
                Some(_) | None => needs_one.push(index),
            }
        }
        for index in needs_one {
            if let Some(free) = taken.iter().position(|used| !used)
                && let Some(slot) = taken.get_mut(free)
                && let Some(sender) = self.senders.get_mut(index)
            {
                *slot = true;
                sender.id = u32::try_from(free).unwrap_or(0);
            }
        }
        // Settings refuses a blank name; a file's is given one (D1266).
        while let Some(at) = self
            .senders
            .iter()
            .position(|sender| sender.name.trim().is_empty())
        {
            let Some((kind, source)) = self.senders.get(at).map(|s| (s.kind, s.source)) else {
                break;
            };
            let name = self.fresh_name(kind, source);
            if let Some(sender) = self.senders.get_mut(at) {
                sender.name = name;
            }
        }
    }
}

/// What Settings says of one sender that is on, besides its controls: a
/// note when something is wrong, else its status. Made by the running
/// senders, not saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SenderLine {
    /// The sender's number.
    pub id: u32,
    /// What went wrong, in words; empty while all is well.
    pub note: String,
    /// What it is doing: its size, its receivers and rate.
    pub status: String,
}

/// What the `[sharing]` table holds on disk: the list, and the keys a file
/// from before the list has (D573), read so they can become senders.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawSharing {
    /// `None` when the file has no list: it is from before.
    senders: Option<Vec<SenderPref>>,
    size: Option<[u32; 2]>,
    spout: bool,
    spout_name: Option<String>,
    spout_clean: bool,
    spout_clean_name: Option<String>,
    ndi: bool,
    ndi_name: Option<String>,
    ndi_groups: String,
    ndi_fps: u32,
}

impl From<RawSharing> for SharingPref {
    fn from(raw: RawSharing) -> Self {
        let present = raw.senders.is_some();
        let mut pref = Self {
            senders: raw.senders.unwrap_or_default(),
            size: raw.size,
        };
        if present {
            pref.normalize();
            return pref;
        }
        // From before the list: one entry for each of the three fixed
        // senders that was on, or that its owner had renamed or set up, so
        // turning it on again gives what they had.
        let legacy = [
            (
                raw.spout,
                SenderKind::Spout,
                SenderSource::Show,
                raw.spout_name,
                DEFAULT_NAME,
            ),
            (
                raw.spout_clean,
                SenderKind::Spout,
                SenderSource::Clean,
                raw.spout_clean_name,
                DEFAULT_CLEAN_NAME,
            ),
            (
                raw.ndi,
                SenderKind::Ndi,
                SenderSource::Show,
                raw.ndi_name,
                DEFAULT_NAME,
            ),
        ];
        for (enabled, kind, source, name, default) in legacy {
            let renamed = name.as_deref().is_some_and(|name| name != default);
            let tuned = kind == SenderKind::Ndi && (raw.ndi_fps != 0 || !raw.ndi_groups.is_empty());
            if !(enabled || renamed || tuned) {
                continue;
            }
            let (ndi_groups, ndi_fps) = if kind == SenderKind::Ndi {
                (raw.ndi_groups.clone(), raw.ndi_fps)
            } else {
                (String::new(), 0)
            };
            pref.senders.push(SenderPref {
                id: u32::try_from(pref.senders.len()).unwrap_or(0),
                enabled,
                kind,
                name: name.unwrap_or_else(|| default.to_owned()),
                source,
                ndi_groups,
                ndi_fps,
                sound: false,
            });
        }
        pref.normalize();
        pref
    }
}

/// The keys under `[sharing]` that a file from before the list has; the
/// preferences drop them from what they write back once they have become
/// senders.
pub const LEGACY_KEYS: [&str; 8] = [
    "spout",
    "spout_name",
    "spout_clean",
    "spout_clean_name",
    "ndi",
    "ndi_name",
    "ndi_groups",
    "ndi_fps",
];

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    fn parse(text: &str) -> Result<SharingPref> {
        #[derive(Deserialize)]
        struct File {
            #[serde(default)]
            sharing: SharingPref,
        }
        Ok(toml::from_str::<File>(text)?.sharing)
    }

    #[test]
    fn a_blank_name_in_the_file_becomes_one_a_receiver_can_list() {
        let blank = |id| SenderPref {
            id,
            name: "  ".to_string(),
            ..SenderPref::default()
        };
        let mut pref = SharingPref {
            senders: vec![blank(0), blank(1)],
            size: None,
        };
        pref.normalize();
        let names: Vec<&str> = pref.senders.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [DEFAULT_NAME, "Strobe 2"],
            "named as a new sender is"
        );
    }

    #[test]
    fn a_new_list_is_empty_and_a_sender_goes_last() -> Result<()> {
        let mut list = SharingPref::default();
        assert!(list.senders.is_empty(), "nothing is shared by default");
        assert!(!list.any_enabled(), "so nothing is on");
        list.add(0, SenderKind::Spout, SenderSource::Show)?;
        list.add(1, SenderKind::Ndi, SenderSource::Clean)?;
        list.add(2, SenderKind::Spout, SenderSource::Clean)?;
        let names: Vec<_> = list.senders.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Strobe", "Strobe Clean", "Strobe Clean"],
            "each takes its source's default, the protocols counted apart"
        );
        let ids: Vec<_> = list.senders.iter().map(|s| s.id).collect();
        assert_eq!(ids, [0, 1, 2], "in the order added");
        Ok(())
    }

    #[test]
    fn a_second_sender_of_a_protocol_gets_a_free_name() -> Result<()> {
        let mut list = SharingPref::default();
        for id in 0..3 {
            list.add(id, SenderKind::Ndi, SenderSource::Show)?;
        }
        let names: Vec<_> = list.senders.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Strobe", "Strobe 2", "Strobe 3"], "numbered");
        list.remove(1);
        list.add(1, SenderKind::Ndi, SenderSource::Show)?;
        let names: Vec<_> = list.senders.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Strobe", "Strobe 3", "Strobe 2"],
            "the freed name is taken again, and the new one is last"
        );
        Ok(())
    }

    #[test]
    fn the_list_stops_at_its_limit_and_says_so() -> Result<()> {
        let mut list = SharingPref::default();
        for id in 0..MAX_SENDERS {
            list.add(u32::try_from(id)?, SenderKind::Spout, SenderSource::Show)?;
        }
        let refused = list.add(9, SenderKind::Ndi, SenderSource::Show);
        assert_eq!(refused, Err(SenderError::Full), "no ninth sender");
        assert_eq!(list.senders.len(), MAX_SENDERS, "and the list is as it was");
        assert!(
            SenderError::Full.to_string().contains("Remove one"),
            "the refusal says what to do"
        );
        assert!(list.remove(3), "removing one");
        assert!(
            list.add(3, SenderKind::Ndi, SenderSource::Show).is_ok(),
            "makes room"
        );
        Ok(())
    }

    #[test]
    fn names_are_unique_within_a_protocol_only() -> Result<()> {
        let mut list = SharingPref::default();
        list.add(0, SenderKind::Spout, SenderSource::Show)?;
        list.add(1, SenderKind::Ndi, SenderSource::Show)?;
        list.add(2, SenderKind::Spout, SenderSource::Clean)?;
        assert_eq!(
            list.rename(1, "Strobe"),
            Ok(()),
            "an NDI sender may share a name with a Spout one"
        );
        assert_eq!(
            list.rename(2, "  strobe "),
            Err(SenderError::NameTaken {
                kind: "Spout",
                name: "strobe".to_owned(),
            }),
            "a Spout name is taken ignoring case and spaces"
        );
        assert_eq!(
            list.get(2).map(|s| s.name.as_str()),
            Some("Strobe Clean"),
            "a refused rename changes nothing"
        );
        assert_eq!(list.rename(2, "   "), Err(SenderError::EmptyName), "blank");
        assert_eq!(list.rename(9, "x"), Err(SenderError::Unknown), "gone");
        assert_eq!(
            list.rename(0, "Strobe"),
            Ok(()),
            "a sender keeps its own name"
        );
        assert_eq!(list.rename(0, "  Main  "), Ok(()), "and is trimmed");
        assert_eq!(list.get(0).map(|s| s.name.as_str()), Some("Main"), "kept");
        Ok(())
    }

    #[test]
    fn removing_keeps_the_others_in_order_and_numbers_are_shared_with_another_list() -> Result<()> {
        let mut list = SharingPref::default();
        for id in 0..4 {
            list.add(id, SenderKind::Spout, SenderSource::Show)?;
        }
        list.remove(1);
        let ids: Vec<_> = list.senders.iter().map(|s| s.id).collect();
        assert_eq!(ids, [0, 2, 3], "order kept, numbers kept");
        let mut other = SharingPref::default();
        other.add(1, SenderKind::Ndi, SenderSource::Show)?;
        assert_eq!(
            list.free_id(&other),
            Some(4),
            "the next number is free in both lists (1 is held by the other)"
        );
        Ok(())
    }

    #[test]
    fn a_file_from_before_the_list_becomes_the_senders_it_had() -> Result<()> {
        let old = "[sharing]\nspout = true\nspout_name = \"Main\"\nspout_clean = true\n\
                   spout_clean_name = \"Raw\"\nndi = true\nndi_name = \"Stage\"\n\
                   ndi_groups = \"stage\"\nndi_fps = 30\nsize = [1920, 1080]\n";
        let list = parse(old)?;
        assert_eq!(list.size, Some([1920, 1080]), "the size is kept");
        let got: Vec<_> = list
            .senders
            .iter()
            .map(|s| (s.kind, s.source, s.name.as_str(), s.enabled, s.ndi_fps))
            .collect();
        assert_eq!(
            got,
            [
                (SenderKind::Spout, SenderSource::Show, "Main", true, 0),
                (SenderKind::Spout, SenderSource::Clean, "Raw", true, 0),
                (SenderKind::Ndi, SenderSource::Show, "Stage", true, 30),
            ],
            "the three senders, under the names and rate they had"
        );
        let ndi = list.senders.get(2).ok_or_else(|| anyhow!("no NDI"))?;
        assert_eq!(ndi.ndi_groups, "stage", "NDI's groups came with it");
        Ok(())
    }

    #[test]
    fn a_file_from_before_with_everything_off_and_untouched_has_no_senders() -> Result<()> {
        let old = "[sharing]\nspout = false\nspout_name = \"Strobe\"\nspout_clean = false\n\
                   spout_clean_name = \"Strobe Clean\"\nndi = false\nndi_name = \"Strobe\"\n\
                   ndi_groups = \"\"\nndi_fps = 0\n";
        assert!(
            parse(old)?.senders.is_empty(),
            "what the old defaults wrote is an empty list"
        );
        assert!(parse("")?.senders.is_empty(), "and no table is too");
        let renamed = parse("[sharing]\nndi_name = \"Booth\"\nndi_fps = 25\n")?;
        let first = renamed.senders.first().ok_or_else(|| anyhow!("none"))?;
        assert!(
            !first.enabled && first.name == "Booth" && first.ndi_fps == 25,
            "an off NDI sender that was set up stays, off: {first:?}"
        );
        Ok(())
    }

    #[test]
    fn a_list_in_the_file_wins_over_old_keys_beside_it() -> Result<()> {
        let text = "[sharing]\nspout = true\nsenders = []\n";
        assert!(
            parse(text)?.senders.is_empty(),
            "an empty list is the operator's choice, not a missing one"
        );
        let text = "[sharing]\nspout = true\n[[sharing.senders]]\nid = 5\nkind = \"ndi\"\n\
                    name = \"Only\"\nsource = \"clean\"\nndi_fps = 25\nenabled = false\n";
        let list = parse(text)?;
        assert_eq!(list.senders.len(), 1, "only the listed sender");
        let only = list.senders.first().ok_or_else(|| anyhow!("none"))?;
        assert_eq!(
            (
                only.id,
                only.kind,
                only.source,
                only.ndi_fps,
                only.enabled,
                only.name.as_str()
            ),
            (5, SenderKind::Ndi, SenderSource::Clean, 25, false, "Only"),
            "its fields as written"
        );
        Ok(())
    }

    #[test]
    fn the_list_round_trips_and_writes_no_old_keys() -> Result<()> {
        let mut list = SharingPref::default();
        list.add(0, SenderKind::Spout, SenderSource::Show)?;
        list.add(1, SenderKind::Ndi, SenderSource::Clean)?;
        list.size = Some([1280, 720]);
        let text = toml::to_string(&toml::Table::try_from(&list)?)?;
        for key in LEGACY_KEYS {
            assert!(
                !text
                    .lines()
                    .take_while(|line| !line.starts_with("[["))
                    .any(|line| line.starts_with(&format!("{key} "))),
                "`{key}` is not written: {text}"
            );
        }
        let again: SharingPref = toml::from_str(&text)?;
        assert_eq!(again, list, "the same list comes back: {text}");
        Ok(())
    }

    #[test]
    fn a_hand_edited_list_is_put_in_order() -> Result<()> {
        let mut text = String::from("[sharing]\n");
        for _ in 0..10 {
            text.push_str("[[sharing.senders]]\nid = 3\nname = \"x\"\n");
        }
        let list = parse(&text)?;
        assert_eq!(list.senders.len(), MAX_SENDERS, "cut to the limit");
        let mut ids: Vec<_> = list.senders.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), MAX_SENDERS, "every number made unique: {ids:?}");
        assert!(list.senders.iter().all(|s| s.id < ID_LIMIT), "and in range");
        Ok(())
    }

    #[test]
    fn settings_saved_before_the_sound_switch_load_with_it_off() -> Result<()> {
        // A list as an earlier build wrote it: no `sound` key.
        let list = parse(
            "[sharing]\n[[sharing.senders]]\nid = 0\nenabled = true\nkind = \"ndi\"\nname = \"Old\"\nsource = \"show\"\nndi_groups = \"\"\nndi_fps = 30\n",
        )?;
        assert_eq!(list.senders.len(), 1, "the sender is kept");
        assert!(
            list.senders.iter().all(|sender| !sender.sound),
            "the sound is off: a stream that never sent it does not start"
        );
        // And a file from before the list at all.
        let legacy = parse("[sharing]\nndi = true\nndi_name = \"Net\"\n")?;
        assert!(
            legacy.senders.iter().all(|sender| !sender.sound),
            "the same for the three fixed senders' old keys"
        );
        Ok(())
    }

    #[test]
    fn the_sound_switch_is_saved_with_its_sender_and_a_new_sender_has_it_off() -> Result<()> {
        let mut list = SharingPref::default();
        list.add(0, SenderKind::Ndi, SenderSource::Show)?;
        list.add(1, SenderKind::Ndi, SenderSource::Clean)?;
        assert!(
            list.senders.iter().all(|sender| !sender.sound),
            "off when added: the input can be a microphone"
        );
        if let Some(sender) = list.get_mut(1) {
            sender.sound = true;
        }
        let text = toml::to_string(&toml::Table::try_from(&list)?)?;
        let again: SharingPref = toml::from_str(&text)?;
        assert_eq!(again, list, "the list comes back the same: {text}");
        assert_eq!(
            again.senders.iter().map(|s| s.sound).collect::<Vec<_>>(),
            [false, true],
            "the switch stays with the sender it was set on"
        );
        Ok(())
    }
}
