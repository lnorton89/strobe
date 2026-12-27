// ============================================================================
// Module:       strobe_app::editor
// Description:  The Editor's documents: a scene's source files as text, what
//               is unsaved, a safe save with timestamped backups, and where a
//               compiler error points. Pure apart from file reads and writes.
//
// Dependencies: std; strobe-diag (the data directory, for backups);
//               strobe-scene (the scene.json parser)
// ============================================================================

//! The Editor workspace's data (backlog U-02, UI_DESIGN section 14, D204).
//!
//! A [`Doc`] holds one scene's source files: `main.glsl`, any pass shaders
//! in `passes/`, `scene.json` and `script.js`. Each [`Tab`] keeps the text
//! as typed and the text last saved, so "unsaved" is a comparison, never a
//! flag that can drift.
//!
//! ## Editing is not playing
//!
//! Typing changes nothing on screen. **Save** writes the file; **Save and
//! reload** writes it and asks the app to load the scene again, the same
//! path the Reload button takes. A scene that fails to compile leaves the
//! previous scene playing, with the error shown here and in the failure
//! banner. Nothing compiles while typing, so an old laptop never stalls
//! mid-show because someone opened the editor.
//!
//! ## Saves are atomic and backed up
//!
//! A save writes `<file>.strobe-tmp` beside the file and renames it into
//! place, so a crash mid-save leaves the old file whole. Before the first
//! save of a file in a session, its on-disk text is copied to the data
//! directory (`backups/<scene>@<its folder>/<file>/<timestamp>`), keeping the
//! newest [`KEEP_BACKUPS`], so "Restore backup" can undo a whole editing
//! session. Backups are never written into the scene folder, which is the
//! operator's.
//!
//! ## Another editor on the same file
//!
//! A file saved by another program since the Editor read it is not written
//! over without a word (D1290): the first Save says so and writes nothing,
//! the next one replaces it and keeps the other version as a backup, and
//! Revert takes it. The text is edited with `\n` line ends and no byte-order
//! mark, and written back with what the file had.
//!
//! ## Errors point at a line and, where known, a column
//!
//! [`error_location`] reads `<file>.glsl:<line>[:<column>]` from a compiler
//! message: `strobe-gfx` writes the column when the driver gives one (only
//! Mesa does), already put back on the user's line (D263). Before Save and
//! reload, [`check_scene_json`] parses `scene.json` as the loader will; a
//! file that does not parse is refused with its own line and column, and
//! nothing is written or reloaded.
//!
//! ## Pinned ranges
//!
//! A document carries the ranges the operator pinned ([`pins`], D1328).
//! [`Doc::sync_pins`] keeps them on their text; the Editor calls it each
//! frame, which costs a comparison when nothing changed.

pub mod pins;

use pins::{Excerpt, PinId, Pins};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Backups kept per file.
pub const KEEP_BACKUPS: usize = 10;

/// The files the Editor opens, in tab order, when they exist.
const FIXED_FILES: [&str; 3] = ["main.glsl", "scene.json", "script.js"];

/// One open file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// The path inside the scene folder, with `/` separators.
    pub file: String,
    /// The text as edited.
    pub text: String,
    /// The text on disk, as last read or saved, with `\n` line ends.
    pub saved: String,
    /// The file as last read or written, mark and line ends included.
    disk: String,
    /// What another program saved over it, once Save has said so.
    outside: Option<String>,
    /// Whether this session has backed the file up yet.
    backed_up: bool,
    /// Texts that [`Doc::replace_text`] replaced and the text field has not
    /// yet taken as undo points, oldest first.
    pub undo_points: Vec<String>,
}

impl Tab {
    /// Whether the text differs from what is on disk.
    pub fn is_dirty(&self) -> bool {
        self.text != self.saved
    }

    /// A tab holding `disk`, a file's whole text.
    fn read(file: String, disk: String) -> Self {
        let text = strobe_scene::load::clean(disk.clone());
        Self {
            file,
            saved: text.clone(),
            text,
            disk,
            outside: None,
            backed_up: false,
            undo_points: Vec::new(),
        }
    }

    /// The edited text as the file spells it: with its byte-order mark, and
    /// with `\r\n` line ends if it had them.
    fn as_the_file_has_it(&self) -> String {
        let mark = strobe_scene::load::BYTE_ORDER_MARK;
        let body = if self.disk.contains("\r\n") {
            strobe_scene::load::newlines(&self.text).replace('\n', "\r\n")
        } else {
            self.text.clone()
        };
        if self.disk.starts_with(mark) && !body.starts_with(mark) {
            format!("{mark}{body}")
        } else {
            body
        }
    }

    /// Whether this is GLSL (for highlighting).
    pub fn is_glsl(&self) -> bool {
        self.file.ends_with(".glsl")
    }
}

/// One scene's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    /// The scene folder.
    pub dir: PathBuf,
    /// The scene's library name (its folder name, without `.synScene`).
    pub name: String,
    /// The files, in tab order.
    pub tabs: Vec<Tab>,
    /// The tab shown.
    pub active: usize,
    /// Why the last Save and reload was refused: `scene.json` did not
    /// parse (D263). Cleared when that file is edited or reverted.
    pub invalid: Option<Invalid>,
    /// The pinned ranges (D1328).
    pub pins: Pins,
}

/// A `scene.json` that the scene loader would refuse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    /// The parser's message.
    pub message: String,
    /// Where it points, when it points somewhere.
    pub at: Option<Location>,
}

/// A place in one of the scene's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// The file, relative to the scene folder.
    pub file: String,
    /// The 1-based line.
    pub line: usize,
    /// The 1-based column, in bytes, when known.
    pub column: Option<usize>,
}

impl Location {
    /// "line 12" or "line 12, column 5", for a button.
    pub fn describe(&self) -> String {
        match self.column {
            Some(column) => format!("line {}, column {column}", self.line),
            None => format!("line {}", self.line),
        }
    }
}

/// The file the Editor validates before a reload.
pub const SCENE_JSON: &str = "scene.json";

/// Whether `text`, as `scene.json` of a scene titled `title`, is one the
/// scene loader accepts: the same newline handling and the same parser
/// (`strobe_scene::scene::SceneDef::parse`), so a reload that passes this
/// check does not fail on its `scene.json`.
///
/// # Errors
///
/// The parser's message, with the line and column a JSON syntax or type
/// error has.
pub fn check_scene_json(text: &str, title: &str) -> Result<(), Invalid> {
    let normalised;
    let text = if text.contains('\r') {
        normalised = strobe_scene::load::newlines(text);
        normalised.as_str()
    } else {
        text
    };
    match strobe_scene::scene::SceneDef::parse(text, title) {
        Ok(_) => Ok(()),
        Err(error) => {
            // Only a JSON error has a place; the rest are about a value.
            let at = if let strobe_scene::SceneError::Json(json) = &error
                && json.line() > 0
            {
                Some(Location {
                    file: SCENE_JSON.to_owned(),
                    line: json.line(),
                    column: (json.column() > 0).then_some(json.column()),
                })
            } else {
                None
            };
            Err(Invalid {
                message: error.to_string(),
                at,
            })
        }
    }
}

impl Doc {
    /// Reads the scene's source files. A file that is absent is not opened;
    /// one that cannot be read is an error.
    ///
    /// # Errors
    ///
    /// When a file that exists cannot be read as text; it names the file.
    pub fn open(dir: &Path, name: &str) -> io::Result<Self> {
        let mut files: Vec<String> = Vec::new();
        files.push(FIXED_FILES[0].to_owned());
        let mut passes: Vec<String> = std::fs::read_dir(dir.join("passes"))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| name.ends_with(".glsl"))
                    .map(|name| format!("passes/{name}"))
                    .collect()
            })
            .unwrap_or_default();
        passes.sort();
        files.extend(passes);
        files.extend(FIXED_FILES[1..].iter().map(|f| (*f).to_owned()));
        let mut tabs = Vec::new();
        for file in files {
            let path = dir.join(&file);
            if !path.is_file() {
                continue;
            }
            let disk = std::fs::read_to_string(&path).map_err(|error| {
                if error.kind() == io::ErrorKind::InvalidData {
                    io::Error::new(
                        error.kind(),
                        format!("{file} is not UTF-8 text; save it as UTF-8 in another editor"),
                    )
                } else {
                    io::Error::new(error.kind(), format!("{file}: {error}"))
                }
            })?;
            tabs.push(Tab::read(file, disk));
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            name: name.to_owned(),
            tabs,
            active: 0,
            invalid: None,
            pins: Pins::default(),
        })
    }

    /// A document that is not read from disk, for tests and screenshots.
    pub fn in_memory(dir: &str, name: &str, files: &[(&str, &str)]) -> Self {
        Self {
            dir: PathBuf::from(dir),
            name: name.to_owned(),
            tabs: files
                .iter()
                .map(|(file, text)| Tab::read((*file).to_owned(), (*text).to_owned()))
                .collect(),
            active: 0,
            invalid: None,
            pins: Pins::default(),
        }
    }

    /// Whether any tab is unsaved.
    pub fn is_dirty(&self) -> bool {
        self.tabs.iter().any(Tab::is_dirty)
    }

    /// Puts `text` in `file`'s tab as an unsaved edit that undo takes back
    /// (D1355), with its pins moved as after typing. Returns whether the
    /// file is open.
    pub fn replace_text(&mut self, file: &str, text: String) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.file == file) else {
            return false;
        };
        if tab.text != text {
            tab.undo_points.push(std::mem::replace(&mut tab.text, text));
            self.pins.sync(&tab.file, &tab.text);
        }
        true
    }

    /// Pins the bytes `range` of `file` (see [`Pins::add`]).
    pub fn pin(&mut self, file: &str, range: Range<usize>) -> Option<PinId> {
        let tab = self.tabs.iter().find(|tab| tab.file == file)?;
        self.pins.add(file, &tab.text, range)
    }

    /// Moves the pins to where their text is now, and drops those of files
    /// that are no longer open.
    pub fn sync_pins(&mut self) {
        for tab in &self.tabs {
            self.pins.sync(&tab.file, &tab.text);
        }
        let tabs = &self.tabs;
        self.pins
            .retain_files(|file| tabs.iter().any(|tab| tab.file == file));
    }

    /// Takes over the pins of `old`, this document as it was before a
    /// re-read from disk, and places them in the text read.
    pub fn keep_pins(&mut self, old: &mut Self) {
        self.pins = std::mem::take(&mut old.pins);
        self.sync_pins();
    }

    /// The pinned text of `id` and where it is, when it is still there.
    pub fn excerpt(&self, id: PinId) -> Option<Excerpt> {
        let pin = self.pins.get(id)?;
        let tab = self.tabs.iter().find(|tab| tab.file == pin.file)?;
        // Stale pins, when the text changed since the last sync, give none.
        (tab.text.get(pin.range.clone()) == Some(pin.text.as_str())).then(|| Excerpt {
            file: pin.file.clone(),
            first_line: pin.first_line,
            last_line: pin.last_line,
            text: pin.text.clone(),
        })
    }

    /// The tab for `file`, if open.
    pub fn tab_index(&self, file: &str) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.file == file)
    }

    /// Saves every unsaved tab, backing each file up first. Returns how many
    /// files were written.
    ///
    /// # Errors
    ///
    /// The first file that could not be written, or that another program
    /// saved since it was read (the next save replaces it, with a backup);
    /// the files before it are saved.
    pub fn save(&mut self, backups: &Path) -> io::Result<usize> {
        let mut written = 0;
        for tab in &mut self.tabs {
            if !tab.is_dirty() {
                continue;
            }
            let path = self.dir.join(&tab.file);
            let there = std::fs::read(&path)
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .filter(|there| *there != tab.disk);
            if there.is_some() && there != tab.outside {
                tab.outside = there;
                return Err(io::Error::other(format!(
                    "{} was saved by another program since the Editor opened it. Save again to \
                     replace it (that version is kept as a backup), or Revert to take it",
                    tab.file
                )));
            }
            if !tab.backed_up {
                backup(backups, &self.dir, &tab.file, &tab.disk)?;
                tab.backed_up = true;
            }
            if let Some(theirs) = tab.outside.take() {
                backup(backups, &self.dir, &tab.file, &theirs)?;
            }
            let written_text = tab.as_the_file_has_it();
            write_atomically(&path, &written_text)?;
            tab.disk = written_text;
            tab.saved.clone_from(&tab.text);
            written += 1;
        }
        Ok(written)
    }

    /// Throws away the unsaved edits in every tab, for what is on the disk
    /// now; a file that cannot be read goes back to what was read last.
    pub fn revert(&mut self) {
        for tab in &mut self.tabs {
            if let Ok(disk) = std::fs::read_to_string(self.dir.join(&tab.file))
                && disk != tab.disk
            {
                let backed_up = tab.backed_up;
                *tab = Tab::read(std::mem::take(&mut tab.file), disk);
                tab.backed_up = backed_up;
            }
            tab.outside = None;
            tab.text.clone_from(&tab.saved);
        }
        self.invalid = None;
    }

    /// Puts the unsaved text of every edited tab in the backups, where
    /// Restore backup finds it: the session is ending, and nobody can be
    /// asked (D1291). Returns how many were kept.
    pub fn keep_unsaved(&self, backups: &Path) -> usize {
        self.tabs
            .iter()
            .filter(|tab| tab.is_dirty())
            .filter(|tab| {
                let kept = backup(backups, &self.dir, &tab.file, &tab.as_the_file_has_it());
                if let Err(error) = &kept {
                    log::warn!("{}'s unsaved {} is lost: {error}", self.name, tab.file);
                }
                kept.is_ok()
            })
            .count()
    }

    /// Checks the `scene.json` tab as edited (D263); a scene without one is
    /// fine, as the loader reads a missing file as `{}`.
    ///
    /// # Errors
    ///
    /// Why the loader would refuse it.
    pub fn check(&self) -> Result<(), Invalid> {
        match self.tab_index(SCENE_JSON).and_then(|i| self.tabs.get(i)) {
            Some(tab) => check_scene_json(&tab.text, &self.name),
            None => Ok(()),
        }
    }
}

/// Where backups go: `<data dir>/backups`.
pub fn backup_root() -> PathBuf {
    strobe_diag::paths::base_dir().join("backups")
}

/// The folder holding `file`'s backups for the scene in `scene`: the scene's
/// name and that of the folder it is in, so that two scenes of one name, one
/// of them an import, keep their own (D1290). Not the whole path: a new
/// version unpacked elsewhere, or a library moved, still finds them.
fn backup_dir(root: &Path, scene: &Path, file: &str) -> PathBuf {
    let name = strobe_scene::load::folder_title(scene);
    let inside = scene
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    root.join(format!("{}@{}", component(&name), component(&inside)))
        .join(component(file))
}

/// Where backups were kept before D1290, for a name that was kept as it was.
/// One with other letters in it shared its folder with every name of the
/// same length ("\u{65e5}\u{672c}" and "\u{6771}\u{4eac}" were both `__`), so what is there may be
/// another scene's and is not offered.
fn old_backup_dir(root: &Path, scene: &Path, file: &str) -> Option<PathBuf> {
    let plain = |text: &str| {
        !matches!(text, "" | "." | "..")
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
    };
    let name = strobe_scene::load::folder_title(scene);
    (plain(&name) && plain(file)).then(|| root.join(name).join(file.replace('/', "_")))
}

/// `text` as one path component, different for different texts: anything but
/// a safe character is written as its number, and a long name is cut and
/// ends in a hash of the whole.
fn component(text: &str) -> String {
    use std::fmt::Write as _;
    /// Characters kept of a long name.
    const LONGEST: usize = 80;
    let mut out = String::with_capacity(text.len());
    // `.` and `..` name the folder itself or its parent, which would put a
    // backup outside the backup root.
    let dots = text.chars().all(|c| c == '.');
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || (c == '.' && !dots) {
            out.push(c);
        } else {
            // Writing to a String cannot fail.
            let _ = write!(out, "~{:x}~", u32::from(c));
        }
    }
    if out.len() > LONGEST {
        // FNV-1a, over the whole name.
        let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        out.truncate(LONGEST);
        let _ = write!(out, "~{hash:016x}");
    }
    out
}

/// Writes `text` as a new backup of `file` and keeps the newest
/// [`KEEP_BACKUPS`]. Also how generated controls saved into a scene keep
/// what they replaced (D488), so Restore backup undoes them too.
///
/// # Errors
///
/// When the backup folder or file cannot be written.
pub fn backup(root: &Path, scene: &Path, file: &str, text: &str) -> io::Result<()> {
    let dir = backup_dir(root, scene, file);
    std::fs::create_dir_all(&dir)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    // Always after the newest: two in one millisecond, or a clock that was
    // set back, would otherwise make this one look older than it is.
    let newest = backups_in(&dir)
        .last()
        .and_then(|path| path.file_name()?.to_str()?.parse::<u128>().ok());
    let stamp = newest.map_or(now, |newest| now.max(newest.saturating_add(1)));
    std::fs::write(dir.join(format!("{stamp:015}")), text)?;
    let mut all = backups_in(&dir);
    while all.len() > KEEP_BACKUPS {
        let oldest = all.remove(0);
        // Pruning old backups is best effort; a backup left behind is
        // harmless.
        let _ = std::fs::remove_file(oldest);
    }
    Ok(())
}

/// The backups in `dir`, oldest first.
fn backups_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_file())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// The newest backup of `file` of the scene in `scene`, as text.
pub fn latest_backup(root: &Path, scene: &Path, file: &str) -> Option<String> {
    let newest = backups_in(&backup_dir(root, scene, file))
        .pop()
        .or_else(|| backups_in(&old_backup_dir(root, scene, file)?).pop())?;
    std::fs::read_to_string(newest).ok()
}

/// Writes `text` to `path` through a temporary file beside it, synced
/// before the rename so a power cut leaves the old file or the new one, not
/// an empty one (D438).
pub fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write as _;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".strobe-tmp");
    let temporary = PathBuf::from(temporary);
    let written = std::fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    if let Err(error) = written {
        // Best-effort cleanup; the write's own error is the one returned.
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    strobe_scene::replace::replace(&temporary, path, strobe_scene::replace::BRIEF).inspect_err(
        |_| {
            // A rename that fails (the file held open, a folder in its place)
            // must not leave `.strobe-tmp` in the scene's folder; the rename's
            // own error is the one returned.
            let _ = std::fs::remove_file(&temporary);
        },
    )
}

/// The first `<file>.glsl:<line>` or `<file>.glsl:<line>:<column>` a
/// compiler message names: a file inside the scene, a 1-based line and,
/// when the message has one, a 1-based column on the user's line.
pub fn error_location(message: &str) -> Option<Location> {
    let bytes = message.as_bytes();
    let number_end = |from: usize| {
        bytes
            .get(from..)
            .and_then(|rest| rest.iter().position(|b| !b.is_ascii_digit()))
            .map_or(bytes.len(), |n| from + n)
    };
    let mut search = 0;
    while let Some(found) = message.get(search..)?.find(".glsl:") {
        let dot = search + found;
        let digits_start = dot + ".glsl:".len();
        let digits_end = number_end(digits_start);
        let start = message
            .get(..dot)?
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.')))
            .map_or(0, |i| i + 1);
        if let (Some(file), Ok(line)) = (
            message.get(start..dot + ".glsl".len()),
            message
                .get(digits_start..digits_end)
                .unwrap_or("")
                .parse::<usize>(),
        ) && !file.is_empty()
            && line > 0
        {
            // `:<column>:` straight after the line, as `strobe-gfx` writes
            // it; a driver's own `1:14(3)` after a space is not one.
            let column = (bytes.get(digits_end) == Some(&b':'))
                .then(|| {
                    let end = number_end(digits_end + 1);
                    let number = message.get(digits_end + 1..end)?.parse::<usize>().ok()?;
                    (bytes.get(end) == Some(&b':') && number > 0).then_some(number)
                })
                .flatten();
            return Some(Location {
                file: file.to_owned(),
                line,
                column,
            });
        }
        search = digits_start;
    }
    None
}

/// The byte offset of the start of 1-based `line` in `text`.
pub fn line_offset(text: &str, line: usize) -> usize {
    if line <= 1 {
        return 0;
    }
    text.match_indices('\n')
        .nth(line - 2)
        .map_or(text.len(), |(at, _)| at + 1)
}

/// The byte offset of 1-based `line` and, when given, 1-based byte
/// `column` in `text`: never past the end of that line, and always on a
/// character boundary.
pub fn location_offset(text: &str, line: usize, column: Option<usize>) -> usize {
    let start = line_offset(text, line);
    let rest = text.get(start..).unwrap_or_default();
    let line_len = rest.find('\n').unwrap_or(rest.len());
    let mut at = start + column.map_or(0, |c| c.saturating_sub(1)).min(line_len);
    while at > start && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What a stretch of GLSL is, for colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// Plain code.
    Plain,
    /// A `//` or `/* */` comment.
    Comment,
    /// A keyword or type.
    Keyword,
    /// A number.
    Number,
    /// A preprocessor line.
    Directive,
    /// An SSF or Strobe built-in name (`syn_*`, `_uv`, `TIME`...).
    Builtin,
}

/// GLSL keywords and types.
const KEYWORDS: [&str; 52] = [
    "if",
    "else",
    "for",
    "while",
    "do",
    "return",
    "break",
    "continue",
    "discard",
    "switch",
    "case",
    "default",
    "const",
    "uniform",
    "in",
    "out",
    "inout",
    "struct",
    "void",
    "bool",
    "int",
    "uint",
    "float",
    "vec2",
    "vec3",
    "vec4",
    "ivec2",
    "ivec3",
    "ivec4",
    "uvec2",
    "uvec3",
    "uvec4",
    "bvec2",
    "bvec3",
    "bvec4",
    "mat2",
    "mat3",
    "mat4",
    "sampler2D",
    "samplerCube",
    "sampler1D",
    "sampler3D",
    "true",
    "false",
    "highp",
    "mediump",
    "lowp",
    "precision",
    "flat",
    "smooth",
    "layout",
    "invariant",
];

/// Names SSF and Strobe provide.
fn is_builtin(word: &str) -> bool {
    word.starts_with("syn_")
        || word.starts_with("_")
        || matches!(
            word,
            "TIME" | "RENDERSIZE" | "FRAMECOUNT" | "PASSINDEX" | "renderMain" | "PI"
        )
}

/// Splits `text` into coloured stretches: `(start, end, token)` byte ranges
/// covering the whole text, in order.
pub fn highlight(text: &str) -> Vec<(usize, usize, Token)> {
    let bytes = text.as_bytes();
    let mut out: Vec<(usize, usize, Token)> = Vec::new();
    let mut push = |start: usize, end: usize, token: Token| {
        if end <= start {
            return;
        }
        match out.last_mut() {
            Some(last) if last.2 == token && last.1 == start => last.1 = end,
            Some(_) | None => out.push((start, end, token)),
        }
    };
    let mut at = 0;
    let mut line_start = true;
    while at < bytes.len() {
        let byte = bytes.get(at).copied().unwrap_or(b' ');
        let next = bytes.get(at + 1).copied();
        let rest_of_line = |from: usize| {
            bytes
                .get(from..)
                .and_then(|r| r.iter().position(|b| *b == b'\n'))
                .map_or(bytes.len(), |n| from + n)
        };
        if byte == b'/' && next == Some(b'/') {
            let end = rest_of_line(at);
            push(at, end, Token::Comment);
            at = end;
            continue;
        }
        if byte == b'/' && next == Some(b'*') {
            let end = text
                .get(at + 2..)
                .and_then(|r| r.find("*/"))
                .map_or(bytes.len(), |n| at + 2 + n + 2);
            push(at, end, Token::Comment);
            at = end;
            continue;
        }
        if byte == b'#' && line_start {
            let end = rest_of_line(at);
            push(at, end, Token::Directive);
            at = end;
            continue;
        }
        if byte == b'\n' {
            line_start = true;
            push(at, at + 1, Token::Plain);
            at += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            push(at, at + 1, Token::Plain);
            at += 1;
            continue;
        }
        line_start = false;
        if byte.is_ascii_digit() || (byte == b'.' && next.is_some_and(|b| b.is_ascii_digit())) {
            let mut end = at;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'.')
            {
                end += 1;
            }
            push(at, end, Token::Number);
            at = end;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let mut end = at;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                end += 1;
            }
            let word = text.get(at..end).unwrap_or_default();
            let token = if KEYWORDS.contains(&word) {
                Token::Keyword
            } else if is_builtin(word) {
                Token::Builtin
            } else {
                Token::Plain
            };
            push(at, end, token);
            at = end;
            continue;
        }
        let end = at
            + text
                .get(at..)
                .and_then(|r| r.chars().next())
                .map_or(1, char::len_utf8);
        push(at, end, Token::Plain);
        at = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("strobe-editor-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_scene_opens_with_its_files_in_order() -> Result<()> {
        let scratch = Scratch::new("open")?;
        let scene = scratch.0.join("demo.synScene");
        std::fs::create_dir_all(scene.join("passes"))?;
        std::fs::write(
            scene.join("main.glsl"),
            "vec4 renderMain() { return vec4(1); }",
        )?;
        std::fs::write(scene.join("scene.json"), "{}")?;
        std::fs::write(scene.join("passes/b.glsl"), "// b")?;
        std::fs::write(scene.join("passes/a.glsl"), "// a")?;
        let doc = Doc::open(&scene, "demo")?;
        let files: Vec<&str> = doc.tabs.iter().map(|t| t.file.as_str()).collect();
        assert_eq!(
            files,
            ["main.glsl", "passes/a.glsl", "passes/b.glsl", "scene.json"],
            "main first, passes sorted, no script.js because there is none"
        );
        assert!(!doc.is_dirty(), "nothing edited");
        Ok(())
    }

    #[test]
    fn save_writes_only_edited_files_and_backs_up_the_original_once() -> Result<()> {
        let scratch = Scratch::new("save")?;
        let scene = scratch.0.join("demo.synScene");
        let backups = scratch.0.join("backups");
        std::fs::create_dir_all(&scene)?;
        std::fs::write(scene.join("main.glsl"), "original")?;
        std::fs::write(scene.join("scene.json"), "{}")?;
        let mut doc = Doc::open(&scene, "demo")?;
        doc.tabs[0].text = "edited once".to_owned();
        assert!(doc.is_dirty(), "edited");
        assert_eq!(doc.save(&backups)?, 1, "one file written");
        assert!(!doc.is_dirty(), "saved");
        assert_eq!(
            std::fs::read_to_string(scene.join("main.glsl"))?,
            "edited once",
            "on disk"
        );
        doc.tabs[0].text = "edited twice".to_owned();
        doc.save(&backups)?;
        assert_eq!(
            latest_backup(&backups, &scene, "main.glsl").as_deref(),
            Some("original"),
            "the backup is the text from before the session, taken once"
        );
        assert!(
            !scene.join("main.glsl.strobe-tmp").exists(),
            "no temporary file left behind"
        );
        Ok(())
    }

    #[test]
    fn a_failed_save_leaves_no_temporary_file_behind() -> Result<()> {
        let scratch = Scratch::new("failed-save")?;
        let target = scratch.0.join("main.glsl");
        // A folder where the file should go makes the final rename fail.
        std::fs::create_dir_all(&target)?;
        assert!(
            write_atomically(&target, "text").is_err(),
            "the rename fails"
        );
        assert!(
            !scratch.0.join("main.glsl.strobe-tmp").exists(),
            "the temporary file was removed"
        );
        Ok(())
    }

    #[test]
    fn a_backup_never_lands_outside_the_backup_root() -> Result<()> {
        let scratch = Scratch::new("backup-root")?;
        let root = scratch.0.join("backups");
        backup(&root, Path::new(".."), "..", "text")?;
        let outside = std::fs::read_dir(&scratch.0)?
            .filter_map(Result::ok)
            .filter(|entry| entry.path() != root)
            .count();
        assert_eq!(outside, 0, "nothing was written beside the backup root");
        assert_eq!(
            latest_backup(&root, Path::new(".."), "..").as_deref(),
            Some("text"),
            "and it can be found again"
        );
        Ok(())
    }

    #[test]
    fn revert_throws_away_unsaved_edits() -> Result<()> {
        let scratch = Scratch::new("revert")?;
        std::fs::write(scratch.0.join("main.glsl"), "on disk")?;
        let mut doc = Doc::open(&scratch.0, "demo")?;
        doc.tabs[0].text = "typed".to_owned();
        doc.revert();
        assert_eq!(doc.tabs[0].text, "on disk", "back to the saved text");
        Ok(())
    }

    #[test]
    fn scenes_whose_names_differ_never_share_a_backup() -> Result<()> {
        let scratch = Scratch::new("backup-names")?;
        let scenes = [
            "scenes/\u{65e5}\u{672c}.synScene",
            "scenes/\u{6771}\u{4eac}.synScene",
            "scenes/a b",
            "scenes/a_b",
            "scenes/con",
            "user-scenes/con",
        ];
        for scene in scenes {
            backup(&scratch.0, Path::new(scene), "main.glsl", scene)?;
        }
        let long = "\u{e9}".repeat(120);
        backup(&scratch.0, Path::new(&long), "passes/\u{e9}.glsl", "long")?;
        for scene in scenes {
            assert_eq!(
                latest_backup(&scratch.0, Path::new(scene), "main.glsl").as_deref(),
                Some(scene),
                "each scene gets its own text back"
            );
        }
        assert_eq!(
            latest_backup(&scratch.0, Path::new(&long), "passes/\u{e9}.glsl").as_deref(),
            Some("long"),
            "a name longer than a folder's may be is cut, not refused"
        );
        // Backups made before D1290 are still found, where they were sound.
        std::fs::create_dir_all(scratch.0.join("old/passes_a.glsl"))?;
        std::fs::write(scratch.0.join("old/passes_a.glsl/000000000000001"), "then")?;
        assert_eq!(
            latest_backup(&scratch.0, Path::new("scenes/old"), "passes/a.glsl").as_deref(),
            Some("then"),
            "from before the change"
        );
        Ok(())
    }

    #[test]
    fn a_file_another_editor_saved_is_not_overwritten_without_a_word() -> Result<()> {
        let scratch = Scratch::new("outside")?;
        let scene = scratch.0.join("demo.synScene");
        let backups = scratch.0.join("backups");
        std::fs::create_dir_all(&scene)?;
        let file = scene.join("main.glsl");
        std::fs::write(&file, "original")?;
        let mut doc = Doc::open(&scene, "demo")?;
        doc.tabs[0].text = "mine".to_owned();
        // Notepad, or an editor that saves by replacing the file.
        std::fs::write(&file, "theirs")?;
        let refused = doc.save(&backups).err().map(|e| e.to_string());
        assert!(
            refused.is_some_and(|why| why.contains("main.glsl") && why.contains("Save again")),
            "the first save says so"
        );
        assert_eq!(
            std::fs::read_to_string(&file)?,
            "theirs",
            "and writes nothing"
        );
        assert!(doc.is_dirty(), "the edits stay in the Editor");
        assert_eq!(doc.save(&backups)?, 1, "the second is the yes");
        assert_eq!(std::fs::read_to_string(&file)?, "mine", "replaced");
        assert_eq!(
            latest_backup(&backups, &scene, "main.glsl").as_deref(),
            Some("theirs"),
            "what it replaced is the newest backup"
        );
        doc.tabs[0].text = "more".to_owned();
        std::fs::write(&file, "theirs again")?;
        doc.revert();
        assert_eq!(doc.tabs[0].text, "theirs again", "Revert takes the disk's");
        doc.tabs[0].text = "on top".to_owned();
        assert_eq!(
            doc.save(&backups)?,
            1,
            "and a save on top of it is no surprise"
        );
        Ok(())
    }

    #[test]
    fn a_file_keeps_its_line_ends_and_its_mark() -> Result<()> {
        let scratch = Scratch::new("line-ends")?;
        let file = scratch.0.join("main.glsl");
        std::fs::write(&file, "\u{feff}a\r\nb\r\n")?;
        let mut doc = Doc::open(&scratch.0, "demo")?;
        assert_eq!(doc.tabs[0].text, "a\nb\n", "edited as plain lines");
        assert!(!doc.is_dirty(), "reading it changes nothing");
        doc.tabs[0].text = "a\nnew\nb\n".to_owned();
        doc.save(&scratch.0.join("backups"))?;
        assert_eq!(
            std::fs::read_to_string(&file)?,
            "\u{feff}a\r\nnew\r\nb\r\n",
            "as Notepad wrote it, the new line too"
        );
        assert!(!doc.is_dirty(), "saved");
        std::fs::write(&file, b"// caf\xe9\n")?;
        let why = Doc::open(&scratch.0, "demo").err().map(|e| e.to_string());
        assert!(
            why.is_some_and(|why| why.contains("main.glsl") && why.contains("UTF-8")),
            "a file in another encoding is named"
        );
        Ok(())
    }

    #[test]
    fn unsaved_text_is_kept_where_restore_backup_finds_it() -> Result<()> {
        let scratch = Scratch::new("keep")?;
        let scene = scratch.0.join("demo");
        let backups = scratch.0.join("backups");
        std::fs::create_dir_all(&scene)?;
        std::fs::write(scene.join("main.glsl"), "on disk")?;
        let mut doc = Doc::open(&scene, "demo")?;
        assert_eq!(doc.keep_unsaved(&backups), 0, "nothing to keep");
        doc.tabs[0].text = "typed".to_owned();
        assert_eq!(doc.keep_unsaved(&backups), 1, "one file");
        assert_eq!(
            latest_backup(&backups, &scene, "main.glsl").as_deref(),
            Some("typed"),
            "Restore backup brings it back"
        );
        assert_eq!(
            std::fs::read_to_string(scene.join("main.glsl"))?,
            "on disk",
            "the scene is as it was"
        );
        Ok(())
    }

    #[test]
    fn a_backup_made_after_the_clock_was_set_back_is_still_the_newest() -> Result<()> {
        let scratch = Scratch::new("clock")?;
        let scene = Path::new("library/demo");
        let dir = backup_dir(&scratch.0, scene, "main.glsl");
        std::fs::create_dir_all(&dir)?;
        // Made in the year 2096, as the clock said.
        std::fs::write(dir.join(format!("{:015}", 4_000_000_000_000_u64)), "before")?;
        backup(&scratch.0, scene, "main.glsl", "after")?;
        assert_eq!(
            latest_backup(&scratch.0, scene, "main.glsl").as_deref(),
            Some("after"),
            "the one made last"
        );
        Ok(())
    }

    #[test]
    fn backups_are_capped() -> Result<()> {
        let scratch = Scratch::new("cap")?;
        let scene = Path::new("library/demo");
        for n in 0..(KEEP_BACKUPS + 4) {
            backup(&scratch.0, scene, "main.glsl", &format!("v{n}"))?;
        }
        let kept = backups_in(&backup_dir(&scratch.0, scene, "main.glsl"));
        assert_eq!(kept.len(), KEEP_BACKUPS, "the oldest are removed");
        assert_eq!(
            latest_backup(&scratch.0, scene, "main.glsl").as_deref(),
            Some(format!("v{}", KEEP_BACKUPS + 3).as_str()),
            "the newest is kept"
        );
        Ok(())
    }

    fn at(file: &str, line: usize, column: Option<usize>) -> Option<Location> {
        Some(Location {
            file: file.to_owned(),
            line,
            column,
        })
    }

    #[test]
    fn compiler_messages_point_at_a_file_and_line() {
        assert_eq!(
            error_location("main.glsl:42: unknown identifier `foo`"),
            at("main.glsl", 42, None),
            "the assembler's form"
        );
        assert_eq!(
            error_location("pass 1: passes/blur.glsl:7: 0:7(3): error: syntax error"),
            at("passes/blur.glsl", 7, None),
            "a pass file; the driver's own (3) is not on the user's line"
        );
        assert_eq!(
            error_location("(generated): 3:202(2): error"),
            None,
            "generated code is not a file the editor has"
        );
    }

    #[test]
    fn a_column_is_read_when_the_message_has_one() {
        assert_eq!(
            error_location("pass 0: main.glsl:2:35: 1:2(34): error: `x' undeclared"),
            at("main.glsl", 2, Some(35)),
            "line and column, as strobe-gfx writes them"
        );
        assert_eq!(
            error_location("passes/a.glsl:9:1: 1:9(1): error"),
            at("passes/a.glsl", 9, Some(1)),
            "a pass file at the line's start"
        );
        assert_eq!(
            error_location("main.glsl:4:x: nope"),
            at("main.glsl", 4, None),
            "not a number"
        );
        assert_eq!(
            error_location("main.glsl:4:0: nope"),
            at("main.glsl", 4, None),
            "columns count from 1"
        );
    }

    #[test]
    fn a_line_number_finds_its_offset() {
        let text = "one\ntwo\nthree";
        assert_eq!(line_offset(text, 1), 0, "first line");
        assert_eq!(line_offset(text, 3), 8, "third line");
        assert_eq!(line_offset(text, 9), text.len(), "past the end");
    }

    #[test]
    fn a_line_and_column_find_their_offset_within_the_line() {
        let text = "one\ntw\u{e9}o\nthree";
        assert_eq!(location_offset(text, 2, Some(2)), 5, "the w");
        assert_eq!(location_offset(text, 2, None), 4, "no column: the start");
        assert_eq!(
            location_offset(text, 2, Some(40)),
            9,
            "past the line's end: its end, not the next line"
        );
        assert_eq!(
            location_offset(text, 2, Some(4)),
            6,
            "inside a character: its start"
        );
    }

    #[test]
    fn scene_json_is_checked_as_the_loader_reads_it() -> Result<()> {
        assert_eq!(
            check_scene_json("{ \"TITLE\": \"x\" }", "t"),
            Ok(()),
            "valid"
        );
        assert_eq!(
            check_scene_json("{\r\n  \"TITLE\": \"x\"\r\n}\r\n", "t"),
            Ok(()),
            "Windows line endings"
        );
        let broken = check_scene_json("{\n  \"TITLE\": \"x\"\n  \"WIDTH\": 1\n}", "t");
        let Err(invalid) = broken else {
            anyhow::bail!("a missing comma must be refused");
        };
        assert_eq!(
            invalid.at.as_ref().map(|at| (at.file.as_str(), at.line)),
            Some((SCENE_JSON, 3)),
            "it points at the line after the missing comma: {invalid:?}"
        );
        assert!(
            invalid.at.as_ref().and_then(|at| at.column).is_some(),
            "with a column: {invalid:?}"
        );
        let bad_type = check_scene_json(
            "{ \"CONTROLS\": [ { \"NAME\": \"a\", \"TYPE\": \"wobble\" } ] }",
            "t",
        );
        assert!(
            matches!(&bad_type, Err(Invalid { at: None, message }) if message.contains("wobble")),
            "valid JSON the scene loader refuses: {bad_type:?}"
        );
        Ok(())
    }

    #[test]
    fn a_doc_is_checked_by_its_scene_json_tab() {
        let mut doc = Doc::in_memory(
            "scenes/demo",
            "demo",
            &[("main.glsl", "void x() {}"), ("scene.json", "{}")],
        );
        assert_eq!(doc.check(), Ok(()), "valid");
        if let Some(tab) = doc.tabs.get_mut(1) {
            tab.text = "{ oops".to_owned();
        }
        assert!(doc.check().is_err(), "the edited text is what is checked");
        let shader_only = Doc::in_memory("scenes/demo", "demo", &[("main.glsl", "")]);
        assert_eq!(shader_only.check(), Ok(()), "no scene.json reads as {{}}");
    }

    #[test]
    fn highlighting_covers_the_text_and_names_what_it_finds() {
        let text = "#define N 3\n// note\nfloat x = TIME * 2.0; /* c */ syn_BassLevel;\n";
        let spans = highlight(text);
        let mut covered = 0;
        for (start, end, _) in &spans {
            assert_eq!(*start, covered, "spans are contiguous");
            covered = *end;
        }
        assert_eq!(covered, text.len(), "and cover everything");
        let kind = |needle: &str| {
            let at = text.find(needle).unwrap_or(usize::MAX);
            spans
                .iter()
                .find(|(s, e, _)| *s <= at && at < *e)
                .map(|(_, _, t)| *t)
        };
        assert_eq!(kind("#define"), Some(Token::Directive), "directive");
        assert_eq!(kind("// note"), Some(Token::Comment), "line comment");
        assert_eq!(kind("float"), Some(Token::Keyword), "type");
        assert_eq!(kind("TIME"), Some(Token::Builtin), "built-in uniform");
        assert_eq!(kind("2.0"), Some(Token::Number), "number");
        assert_eq!(kind("/* c */"), Some(Token::Comment), "block comment");
        assert_eq!(kind("syn_BassLevel"), Some(Token::Builtin), "audio uniform");
    }
}
