// ============================================================================
// Module:       strobe_app::colour_palettes
// Description:  The palettes the operator can put the output into: the
//               built-in ones and their own, kept in palettes.toml, and
//               taking a new one out of a picture on a worker thread.
//
// Dependencies: crate::{editor, prefs, worker}; image; strobe-scene
//               (palette); serde, toml
// ============================================================================

//! The operator's palettes (D1270, D1272, D1273).
//!
//! What a palette is, and the built-in ones, are
//! [`strobe_scene::palette`]'s; which one a scene's session is in is the
//! session's [`Choice`]. This holds the list both are looked up in, the
//! picker's state, and `palettes.toml` in the settings folder:
//!
//! ```toml
//! [[palette]]
//! name = "Back room"
//! colours = ["#101820", "#C04A2B", "#F2D9A0"]
//! ```
//!
//! The file is read once at start. An entry that does not read is left out
//! with a warning, and the file is copied aside before it is next written,
//! as the other settings files are (D352).
//!
//! **Off the frame loop.** Reading a picture, finding its colours and
//! writing the file all happen on one worker thread; [`Palettes::poll`]
//! takes the results, once a frame.
//!
//! (`crate::palette` is the interface's own theme, nothing to do with this.)

use crate::worker::Worker;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use strobe_scene::palette::{self, Choice, Library, Palette, Ramp, Rgb8};

/// The file in the settings folder.
pub const FILE: &str = "palettes.toml";

/// The largest edge of a picture that is read for its colours.
const MAX_EDGE: u32 = 20_000;

/// The most memory decoding one may take.
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

/// A picture is averaged down to this edge before its colours are counted:
/// grain and compression noise go, and the count takes a millisecond.
const LOOK_AT: u32 = 256;

/// The file extensions the picker offers and a drop is taken for.
pub const PICTURES: [&str; 3] = ["png", "jpg", "jpeg"];

/// Colours taken from a picture, or a palette being changed, waiting to be
/// saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// The name to save them under, as typed; starts as the picture's.
    pub name: String,
    /// The colours, darkest first.
    pub colours: Vec<Rgb8>,
    /// Being changed by hand: the output is drawn in these colours while
    /// they are on screen (D1347).
    pub tried: bool,
}

/// What the picker asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Put the output into the palette called this; `None` is no palette.
    Choose(Option<String>),
    /// The palette after the one in force, and none after the last.
    Next,
    /// Change the colours of the palette called this, as a draft.
    Edit(String),
    /// Save the draft under its name and use it.
    SaveDraft,
    /// Delete the operator's palette called this.
    Delete(String),
}

/// What the worker finished.
#[derive(Debug)]
enum Done {
    Read {
        name: String,
        colours: Result<Vec<Rgb8>, String>,
    },
    Written(Result<(), String>),
}

/// The palettes there are, the picker's state, and the work under way.
#[derive(Default)]
pub struct Palettes {
    library: Library,
    /// Where the operator's own are kept; `None` keeps them in memory only.
    path: Option<PathBuf>,
    /// The file held something that did not read, so it is copied aside
    /// before it is first written over.
    keep_old: bool,
    worker: Option<Worker<Done>>,
    reading: bool,
    /// Whether the picker's list is open.
    pub open: bool,
    /// Whether the open list was drawn in the last frame: a picture dropped
    /// on the window then is for it.
    pub on_screen: bool,
    /// The colours just taken from a picture, until saved or discarded.
    pub draft: Option<Draft>,
    /// The palette whose Delete was clicked once.
    pub deleting: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    palette: Vec<toml::Value>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    colours: Vec<String>,
}

/// The palettes in `text`, and a line for each entry that does not read.
fn parse(text: &str) -> (Vec<Palette>, Vec<String>) {
    let file: File = match toml::from_str(text) {
        Ok(file) => file,
        Err(error) => return (Vec::new(), vec![error.to_string()]),
    };
    let mut good = Vec::new();
    let mut problems = Vec::new();
    for (index, value) in file.palette.into_iter().enumerate() {
        match read_entry(value) {
            Ok(palette) => good.push(palette),
            Err(why) => problems.push(format!("palette {}: {why}", index + 1)),
        }
    }
    (good, problems)
}

fn read_entry(value: toml::Value) -> Result<Palette, String> {
    let entry: Entry = value.try_into().map_err(|e| e.to_string())?;
    let colours = entry
        .colours
        .iter()
        .map(|text| {
            palette::from_hex(text).ok_or_else(|| format!("\"{text}\" is not a #RRGGBB colour"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Palette::new(&entry.name, &colours).map_err(|e| e.to_string())
}

/// `palettes` as the file's text.
fn write(palettes: &[Palette]) -> Result<String, String> {
    let entries = palettes
        .iter()
        .map(|palette| {
            toml::Value::try_from(Entry {
                name: palette.name().to_string(),
                colours: palette
                    .colours()
                    .iter()
                    .copied()
                    .map(palette::to_hex)
                    .collect(),
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    toml::to_string(&File { palette: entries }).map_err(|e| e.to_string())
}

/// Whether `path` names a kind of picture whose colours can be taken.
pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PICTURES.iter().any(|p| p.eq_ignore_ascii_case(e)))
}

/// The colours of the picture at `path`.
fn colours_of(path: &Path) -> Result<Vec<Rgb8>, String> {
    let mut reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut picture = reader.decode().map_err(|e| e.to_string())?;
    if picture.width().max(picture.height()) > LOOK_AT {
        picture = picture.thumbnail(LOOK_AT, LOOK_AT);
    }
    let colours = palette::extract(picture.to_rgba8().as_raw());
    if colours.is_empty() {
        return Err("it is fully transparent".to_string());
    }
    Ok(colours)
}

impl Palettes {
    /// The built-in palettes and those saved in `path`.
    pub fn load(path: PathBuf) -> Self {
        let (own, mut problems) = match crate::prefs::read_text(&path) {
            Ok(text) => parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Vec::new(), Vec::new()),
            Err(error) => (Vec::new(), vec![error.to_string()]),
        };
        let (library, taken) = Library::with(own);
        problems.extend(taken.iter().map(ToString::to_string));
        for problem in &problems {
            log::warn!("{}: {problem}", path.display());
        }
        Self {
            library,
            path: Some(path),
            keep_old: !problems.is_empty(),
            ..Self::default()
        }
    }

    /// Every palette there is.
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// Whether a picture is being read.
    pub fn reading(&self) -> bool {
        self.reading
    }

    fn worker(&mut self) -> &Worker<Done> {
        self.worker.get_or_insert_with(|| Worker::new("palettes"))
    }

    /// Takes the colours out of the picture at `path`, off this thread; they
    /// arrive as [`Self::draft`].
    pub fn read_picture(&mut self, path: &Path) {
        if self.reading {
            return;
        }
        self.reading = true;
        self.open = true;
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = self.free_name(&stem);
        let path = path.to_path_buf();
        self.worker().submit(move || Done::Read {
            name,
            colours: colours_of(&path),
        });
    }

    /// `wanted` as a palette name no palette has: cut to length, and
    /// numbered when it is taken.
    fn free_name(&self, wanted: &str) -> String {
        /// Room kept for the number.
        const ROOM: usize = 4;
        let base: String = wanted
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(palette::MAX_NAME - ROOM)
            .collect();
        let base = if palette::valid_name(&base) {
            base.trim().to_string()
        } else {
            "From a picture".to_string()
        };
        if self.library.find(&base).is_none() {
            return base;
        }
        (2..=999)
            .map(|n| format!("{base} {n}"))
            .find(|name| self.library.find(name).is_none())
            .unwrap_or(base)
    }

    /// Takes what the worker finished. Returns what went wrong, to be told.
    /// With no worker started this does nothing.
    pub fn poll(&mut self) -> Option<String> {
        match self.worker.as_ref()?.poll()? {
            Done::Read { name, colours } => {
                self.reading = false;
                match colours {
                    Ok(colours) => {
                        self.draft = Some(Draft {
                            name,
                            colours,
                            tried: false,
                        });
                        None
                    }
                    Err(why) => Some(format!("No palette from that picture: {why}.")),
                }
            }
            Done::Written(Ok(())) => None,
            Done::Written(Err(why)) => Some(format!("The palettes were not saved: {why}.")),
        }
    }

    /// The colours being changed by hand, to draw the output in while the
    /// editor is on screen.
    pub fn tried(&self) -> Option<Ramp> {
        let draft = self.draft.as_ref()?;
        (draft.tried && self.on_screen)
            .then(|| Ramp::new(&draft.colours))
            .flatten()
    }

    /// Does what the picker asked, for the session whose palette is
    /// `chosen`. Returns what went wrong, to be told.
    pub fn act(&mut self, act: Act, chosen: Option<&mut Choice>) -> Option<String> {
        self.deleting = None;
        match act {
            Act::Choose(name) => {
                if let Some(chosen) = chosen {
                    chosen.set(name.as_deref());
                }
                None
            }
            Act::Next => {
                let chosen = chosen?;
                let next = self.library.after(chosen.name()).map(Palette::name);
                log::info!("palette: {}", next.unwrap_or(palette::NONE));
                chosen.set(next);
                None
            }
            Act::Edit(name) => {
                let palette = self.library.find(&name)?;
                let colours = palette.colours().to_vec();
                // A built-in one stays as it is: its colours start a new one.
                let name = if self.library.is_built_in(&name) {
                    self.free_name(&name)
                } else {
                    palette.name().to_string()
                };
                self.draft = Some(Draft {
                    name,
                    colours,
                    tried: true,
                });
                None
            }
            Act::SaveDraft => {
                let draft = self.draft.as_ref()?;
                let saved = Palette::new(&draft.name, &draft.colours)
                    .and_then(|palette| self.library.save(palette));
                if let Err(why) = saved {
                    return Some(format!("The palette was not saved: {why}."));
                }
                if let Some(chosen) = chosen {
                    chosen.set(Some(&draft.name));
                }
                self.draft = None;
                self.write();
                None
            }
            Act::Delete(name) => {
                if let Err(why) = self.library.remove(&name) {
                    return Some(format!("The palette was not deleted: {why}."));
                }
                if let Some(chosen) = chosen
                    && chosen
                        .name()
                        .is_some_and(|now| palette::same_name(now, &name))
                {
                    chosen.set(None);
                }
                self.write();
                None
            }
        }
    }

    /// Writes the operator's palettes, on the worker.
    fn write(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let own = self.library.own().to_vec();
        let keep_old = std::mem::take(&mut self.keep_old);
        self.worker().submit(move || {
            Done::Written(write(&own).and_then(|text| {
                if keep_old && !crate::prefs::keep_a_copy(&path) {
                    return Err(format!("{} could not be copied aside", path.display()));
                }
                crate::editor::write_atomically(&path, &text)
                    .map_err(|error| format!("{}: {error}", path.display()))
            }))
        });
    }

    /// Waits for what the worker has in hand, so a palette saved a moment
    /// before quitting is on the disk.
    pub fn settle(&self) {
        if let Some(worker) = &self.worker {
            worker.settle();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    /// Waits for the worker and takes the result.
    fn finish(palettes: &mut Palettes) -> Option<String> {
        palettes.settle();
        palettes.poll()
    }

    /// An empty folder of this test's own, removed when it is done with.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("strobe-palettes-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A picture half dark blue, half orange, with a little white.
    fn picture(dir: &Path, name: &str) -> Result<PathBuf> {
        let image = image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb(if x < 40 && y < 80 {
                [250, 250, 250]
            } else if x < 300 {
                [10, 20, 80]
            } else {
                [230, 120, 20]
            })
        });
        let path = dir.join(name);
        image.save(&path)?;
        Ok(path)
    }

    #[test]
    fn a_picture_becomes_a_palette_that_is_there_after_a_restart() -> Result<()> {
        let dir = Scratch::new("restart")?;
        let file = dir.0.join(FILE);
        let mut palettes = Palettes::load(file.clone());
        assert!(palettes.library().own().is_empty(), "none saved yet");
        palettes.read_picture(&picture(&dir.0, "Back room.png")?);
        assert!(palettes.reading(), "read on the worker");
        assert_eq!(finish(&mut palettes), None, "it reads");
        let draft = palettes.draft.clone().ok_or_else(|| anyhow!("no draft"))?;
        assert_eq!(draft.name, "Back room", "named after the picture");
        assert_eq!(draft.colours.first(), Some(&[10, 20, 80]), "darkest first");
        assert!(
            draft.colours.contains(&[230, 120, 20]) && draft.colours.contains(&[250, 250, 250]),
            "the other two: {:?}",
            draft.colours
        );
        let mut chosen = Choice::default();
        assert_eq!(
            palettes.act(Act::SaveDraft, Some(&mut chosen)),
            None,
            "saved"
        );
        assert_eq!(chosen.name(), Some("Back room"), "and used");
        assert_eq!(finish(&mut palettes), None, "written");
        let mut again = Palettes::load(file.clone());
        assert_eq!(again.library().own(), palettes.library().own(), "kept");

        let deleted = again.act(Act::Delete("back room".into()), Some(&mut chosen));
        assert_eq!(deleted, None, "deleted");
        assert_eq!(chosen.name(), None, "and no longer used");
        assert_eq!(finish(&mut again), None, "written");
        assert!(
            Palettes::load(file).library().own().is_empty(),
            "gone from the file"
        );
        Ok(())
    }

    #[test]
    fn a_bad_entry_is_left_out_and_the_file_is_kept_aside_before_a_save() -> Result<()> {
        let dir = Scratch::new("aside")?;
        let file = dir.0.join(FILE);
        let text = "[[palette]]\nname = \"Good\"\ncolours = [\"#102030\"]\n\
                    [[palette]]\nname = \"Odd\"\ncolours = [\"teal\"]\n\
                    [[palette]]\nname = \"Ember\"\ncolours = [\"#102030\"]\n";
        std::fs::write(&file, text)?;
        let mut palettes = Palettes::load(file.clone());
        let own: Vec<&str> = palettes.library().own().iter().map(Palette::name).collect();
        assert_eq!(own, ["Good"], "not the odd one, nor a built-in's name");
        palettes.draft = Some(Draft {
            name: "New".into(),
            colours: vec![[1, 2, 3]],
            tried: false,
        });
        assert_eq!(palettes.act(Act::SaveDraft, None), None, "saved");
        assert_eq!(finish(&mut palettes), None, "written");
        let aside = std::fs::read_to_string(dir.0.join(format!("{FILE}.bak")))?;
        assert_eq!(aside, text, "the file as it was");
        let (now, problems) = parse(&std::fs::read_to_string(&file)?);
        assert_eq!(now.len(), 2, "Good and New");
        assert!(problems.is_empty(), "and it reads: {problems:?}");
        Ok(())
    }

    #[test]
    fn an_edit_changes_ones_own_and_copies_a_built_in() -> Result<()> {
        let mut palettes = Palettes::default();
        let mut chosen = Choice::default();
        chosen.set(Some("Ember"));
        let act = |palettes: &mut Palettes, act: Act, chosen: &mut Choice| {
            assert_eq!(palettes.act(act, Some(chosen)), None, "nothing went wrong");
        };
        act(&mut palettes, Act::Edit("Ember".into()), &mut chosen);
        assert_eq!(palettes.tried(), None, "not while the editor is hidden");
        palettes.on_screen = true;
        let draft = palettes.draft.as_mut().ok_or_else(|| anyhow!("a draft"))?;
        assert_eq!(draft.name, "Ember 2", "a built-in is not written over");
        draft.colours = vec![[10, 20, 30]];
        assert_eq!(
            palettes.tried(),
            Ramp::new(&[[10, 20, 30]]),
            "the output shows the change before it is saved"
        );
        act(&mut palettes, Act::SaveDraft, &mut chosen);
        assert_eq!(chosen.name(), Some("Ember 2"), "saved and used");
        assert_eq!(palettes.tried(), None, "and the draft is gone");

        act(&mut palettes, Act::Edit("Ember 2".into()), &mut chosen);
        let draft = palettes.draft.as_mut().ok_or_else(|| anyhow!("a draft"))?;
        assert_eq!(draft.name, "Ember 2", "one's own keeps its name");
        draft.colours.push([200, 100, 0]);
        act(&mut palettes, Act::SaveDraft, &mut chosen);
        assert_eq!(palettes.library().own().len(), 1, "changed, not added");
        chosen.resolve(palettes.library());
        assert_eq!(
            chosen.ramp(),
            Ramp::new(&[[10, 20, 30], [200, 100, 0]]),
            "the output follows the saved change"
        );
        Ok(())
    }

    #[test]
    fn what_is_not_a_picture_is_said_and_makes_no_draft() -> Result<()> {
        let dir = Scratch::new("not-a-picture")?;
        let path = dir.0.join("notes.png");
        std::fs::write(&path, "not a picture")?;
        let mut palettes = Palettes::default();
        palettes.read_picture(&path);
        assert!(finish(&mut palettes).is_some(), "it says why");
        assert_eq!(palettes.draft, None, "nothing to save");
        assert!(!palettes.reading(), "and another can be tried");
        Ok(())
    }

    #[test]
    fn a_name_that_is_taken_is_numbered_and_an_unusable_one_replaced() {
        let palettes = Palettes::default();
        assert_eq!(palettes.free_name("ember"), "ember 2", "a built-in's");
        assert_eq!(palettes.free_name("none"), "From a picture", "reserved");
        assert_eq!(palettes.free_name("  "), "From a picture", "blank");
        let long = palettes.free_name(&"x".repeat(200));
        assert!(palette::valid_name(&long), "cut to length: {long}");
    }

    #[test]
    fn next_steps_through_every_palette_and_then_none() {
        let mut palettes = Palettes::default();
        let mut chosen = Choice::default();
        let mut seen = 0;
        loop {
            palettes.act(Act::Next, Some(&mut chosen));
            if chosen.name().is_none() || seen > 100 {
                break;
            }
            seen += 1;
        }
        assert_eq!(seen, palettes.library().all().len(), "each once, then off");
    }

    #[test]
    fn a_built_in_palette_is_neither_replaced_nor_deleted() {
        let mut palettes = Palettes {
            draft: Some(Draft {
                name: "Ember".into(),
                colours: vec![[0, 0, 0]],
                tried: false,
            }),
            ..Palettes::default()
        };
        assert!(palettes.act(Act::SaveDraft, None).is_some(), "said");
        assert!(palettes.draft.is_some(), "the colours are not lost");
        assert!(
            palettes.act(Act::Delete("Ember".into()), None).is_some(),
            "said too"
        );
    }
}
