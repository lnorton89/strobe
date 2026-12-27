// ============================================================================
// Module:       strobe_app::carryover
// Description:  Finds an older version's folder beside this one that still
//               holds the operator's own scenes and presets, and copies them
//               over when asked, on a thread of its own.
//
// Dependencies: std, log
// ============================================================================

//! What an update leaves behind (D1202).
//!
//! A release unzips into a folder named for its version, so the new Strobe
//! starts beside the old one and not over it. Settings are elsewhere and
//! follow by themselves. Two things do not: `user-scenes` (own scenes and
//! Shadertoy imports) and the presets saved on the scenes that ship, which
//! are in the old version's folder. The library then looks emptied, and
//! playlists and fav slots that name those scenes and presets fail.
//!
//! [`CarryOver::start`] looks, off the frame thread, for such a folder
//! beside this one. When there is one the app shows one notice with one
//! button; [`CarryOver::copy`] does what the button says. The rules:
//!
//! - **Copy only.** Nothing in the old folder is moved, changed or deleted.
//! - **Never over a file that is here.** A file is created only if no file
//!   of that name exists (`create_new`), so what this version ships, and
//!   anything the operator already made here, stays as it is.
//! - **Links are not followed.** A symbolic link or a junction is counted
//!   and left: it may point anywhere.
//! - **Never by itself.** Looking reads folder names; only the button
//!   copies.
//!
//! A scene that ships and was edited in the old folder is not copied: a
//! release carries no list of its scenes' hashes, so an edit cannot be told
//! from a scene the update changed, and the new version's copy stays. The
//! notice says so, and the old folder still has it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The folder of own scenes beside the program (D538).
const USER_SCENES: &str = crate::prefs::SceneFoldersPref::DEFAULT;

/// The folder of the scenes that ship.
const SCENES: &str = "scenes";

/// What a release's folder name starts with.
const FOLDER_PREFIX: &str = "strobe-v";

/// Folders deep a copy goes before it stops: a scene is two or three.
const MOST_DEPTH: usize = 24;

/// An older version's folder with something of the operator's in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// That version's program folder.
    pub from: PathBuf,
    /// Its version, as its folder name says: `0.6.0`.
    pub version: String,
    /// Whether it has a `user-scenes` folder with anything in it.
    pub own_scenes: bool,
    /// Presets saved there on scenes this version ships too, which are not
    /// here yet.
    pub presets: usize,
}

impl Found {
    /// The notice that offers the copy.
    pub fn offer(&self) -> String {
        let what = match (self.own_scenes, self.presets) {
            (true, 0) => "your own scenes",
            (true, _) => "your own scenes and presets",
            (false, _) => "your presets",
        };
        // The question first: a long path at the end is what a narrow
        // window cuts off.
        format!(
            "Strobe {}'s folder still has {what}. Copy them into this version? Nothing there is changed. It is {}.",
            self.version,
            self.from.display()
        )
    }
}

/// What a copy did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Files copied.
    pub copied: usize,
    /// Files left alone because a file of that name is already here.
    pub skipped: usize,
    /// Links and junctions not followed.
    pub links: usize,
    /// Files that could not be copied.
    pub failed: usize,
    /// The first failure, in words.
    pub first_failure: Option<String>,
}

impl Report {
    /// One or two sentences for the notice.
    pub fn summary(&self, found: &Found) -> String {
        let files = |n: usize| {
            if n == 1 {
                "1 file".to_string()
            } else {
                format!("{n} files")
            }
        };
        let mut text = format!(
            "Copied {} from Strobe {}.",
            files(self.copied),
            found.version
        );
        if self.skipped > 0 {
            text.push_str(&format!(
                " {} already here {} left as {}.",
                files(self.skipped),
                if self.skipped == 1 { "was" } else { "were" },
                if self.skipped == 1 {
                    "it is"
                } else {
                    "they are"
                },
            ));
        }
        if self.links > 0 {
            text.push_str(&format!(" {} not followed.", plural(self.links, "link")));
        }
        if let Some(why) = &self.first_failure {
            text.push_str(&format!(
                " {} could not be copied ({why}).",
                files(self.failed)
            ));
        }
        text.push_str(
            " If you edited a scene that came with Strobe, your edit is still in that folder.",
        );
        text
    }
}

/// `1 link`, `3 links`.
fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// What the worker sends back.
#[derive(Debug)]
pub enum Event {
    /// The look found a folder to offer.
    Found(Found),
    /// The copy is over.
    Copied(Found, Report),
}

/// The look and the copy, each on a thread, polled from the frame loop.
#[derive(Debug, Default)]
pub struct CarryOver {
    rx: Option<Receiver<Event>>,
    here: Option<PathBuf>,
    found: Option<Found>,
    copying: bool,
}

impl CarryOver {
    /// Nothing to look for: a screenshot run, or no program folder.
    pub fn off() -> Self {
        Self::default()
    }

    /// Looks beside the running program for an older version's folder.
    /// `offered` is the folder the operator was last asked about; it is not
    /// offered again.
    pub fn start(offered: &str) -> Self {
        let here = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        match here {
            Some(here) => Self::start_in(here, offered),
            None => Self::off(),
        }
    }

    /// [`Self::start`] for the program folder `here`.
    pub fn start_in(here: PathBuf, offered: &str) -> Self {
        let (tx, rx) = channel();
        let offered = PathBuf::from(offered);
        let from = here.clone();
        let spawned = std::thread::Builder::new()
            .name("strobe-carry-look".to_string())
            .spawn(move || {
                if let Some(found) = look(&from).filter(|found| found.from != offered) {
                    // A closed channel means the app has gone.
                    let _ = tx.send(Event::Found(found));
                }
            });
        if let Err(error) = spawned {
            log::warn!("could not look for an older version's folder: {error}");
            return Self::off();
        }
        Self {
            rx: Some(rx),
            here: Some(here),
            found: None,
            copying: false,
        }
    }

    /// What the worker has to say, if anything. One `try_recv`: nothing is
    /// allocated or read here.
    pub fn poll(&mut self) -> Option<Event> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(Event::Found(found)) => {
                self.found = Some(found.clone());
                Some(Event::Found(found))
            }
            Ok(done @ Event::Copied(..)) => {
                self.found = None;
                self.copying = false;
                self.rx = None;
                Some(done)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                None
            }
        }
    }

    /// The folder to offer: found, and neither being copied nor let go.
    pub fn found(&self) -> Option<&Found> {
        self.found.as_ref().filter(|_| !self.copying)
    }

    /// Lets the offer go: the operator said no.
    pub fn decline(&mut self) -> Option<Found> {
        self.rx = None;
        self.found.take()
    }

    /// Copies what was found, on a thread. Returns whether it started.
    pub fn copy(&mut self) -> bool {
        let (Some(found), Some(here)) = (self.found.clone(), self.here.clone()) else {
            return false;
        };
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("strobe-carry-copy".to_string())
            .spawn(move || {
                let report = copy(&found, &here);
                // A closed channel means the app has gone; the copy is done.
                let _ = tx.send(Event::Copied(found, report));
            });
        match spawned {
            Ok(_) => {
                self.rx = Some(rx);
                self.copying = true;
                true
            }
            Err(error) => {
                log::warn!("could not start the copy: {error}");
                false
            }
        }
    }
}

/// The version in a release folder's name: `strobe-v0.6.0-x86_64-…` is
/// `(0, 6, 0)`.
fn version_of(name: &str) -> Option<(u32, u32, u32)> {
    let rest = name.strip_prefix(FOLDER_PREFIX)?;
    let number = rest.split('-').next()?;
    let mut parts = number.split('.').map(str::parse::<u32>);
    let version = (
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    parts.next().is_none().then_some(version)
}

/// Whether `path` is a real folder, not a link to one.
fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

/// The real folders in `dir`.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// The older version to offer for the program folder `here`: the newest
/// other release folder beside it that holds something of the operator's.
/// `None` when this folder already has a `user-scenes`, is not an unpacked
/// release, or stands alone.
pub fn look(here: &Path) -> Option<Found> {
    if !is_folder(&here.join(SCENES)) || here.join(USER_SCENES).exists() {
        return None;
    }
    let name = here.file_name()?;
    let parent = here.parent()?;
    // "Extract all" makes a folder of the zip's name around the zip's own.
    let nested = parent.file_name() == Some(name);
    let beside = if nested { parent.parent()? } else { parent };
    let mut best: Option<((u32, u32, u32), Found)> = None;
    for folder in folders(beside) {
        let Some(folder_name) = folder.file_name() else {
            continue;
        };
        let Some(version) = version_of(&folder_name.to_string_lossy()) else {
            continue;
        };
        let inner = folder.join(folder_name);
        let root = if is_folder(&folder.join(SCENES)) {
            folder.clone()
        } else if is_folder(&inner.join(SCENES)) {
            inner
        } else {
            continue;
        };
        if root == here {
            continue;
        }
        let own_scenes = is_folder(&root.join(USER_SCENES))
            && std::fs::read_dir(root.join(USER_SCENES))
                .is_ok_and(|mut entries| entries.next().is_some());
        let presets = presets_to_copy(&root, here).len();
        if !own_scenes && presets == 0 {
            continue;
        }
        if best.as_ref().is_none_or(|(newest, _)| version > *newest) {
            let (major, minor, patch) = version;
            best = Some((
                version,
                Found {
                    from: root,
                    version: format!("{major}.{minor}.{patch}"),
                    own_scenes,
                    presets,
                },
            ));
        }
    }
    best.map(|(_, found)| found)
}

/// The preset files in `old` on scenes `here` ships too, with where each
/// would go, leaving out the ones already here and the look each version
/// ships for itself (D1351), which is not the operator's.
fn presets_to_copy(old: &Path, here: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    for scene in folders(&old.join(SCENES)) {
        let Some(name) = scene.file_name() else {
            continue;
        };
        let target = here.join(SCENES).join(name);
        let presets = scene.join(strobe_scene::preset::DIR);
        if !is_folder(&target) || !is_folder(&presets) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&presets) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.path().file_stem() != Some(strobe_scene::preset::BUILT_IN.as_ref());
            let to = target
                .join(strobe_scene::preset::DIR)
                .join(entry.file_name());
            if is_file && !to.exists() {
                out.push((entry.path(), to));
            }
        }
    }
    out
}

/// Copies `found`'s own scenes and presets into the program folder `here`.
pub fn copy(found: &Found, here: &Path) -> Report {
    let mut report = Report::default();
    let own = found.from.join(USER_SCENES);
    if is_folder(&own) {
        copy_tree(&own, &here.join(USER_SCENES), 0, &mut report);
    }
    for (from, to) in presets_to_copy(&found.from, here) {
        copy_file(&from, &to, &mut report);
    }
    log::info!(
        "carried over from {}: {} copied, {} already here, {} links not followed, {} failed{}",
        found.from.display(),
        report.copied,
        report.skipped,
        report.links,
        report.failed,
        report
            .first_failure
            .as_ref()
            .map_or_else(String::new, |why| format!(" (first: {why})")),
    );
    report
}

/// Copies the files under `from` to the same places under `to`.
fn copy_tree(from: &Path, to: &Path, depth: usize, report: &mut Report) {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) => {
            fail(report, format!("reading {}: {error}", from.display()));
            return;
        }
    };
    for entry in entries.filter_map(Result::ok) {
        let Ok(kind) = entry.file_type() else {
            fail(
                report,
                format!("{} could not be looked at", entry.path().display()),
            );
            continue;
        };
        let target = to.join(entry.file_name());
        // A link first: a link to a folder is not a folder to walk into.
        if kind.is_symlink() {
            report.links += 1;
        } else if kind.is_dir() {
            if depth < MOST_DEPTH {
                copy_tree(&entry.path(), &target, depth + 1, report);
            } else {
                fail(report, format!("{} is too deep", entry.path().display()));
            }
        } else if kind.is_file() {
            copy_file(&entry.path(), &target, report);
        }
    }
}

/// Copies one file, unless a file of that name is already there.
fn copy_file(from: &Path, to: &Path, report: &mut Report) {
    if let Some(parent) = to.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        fail(report, format!("making {}: {error}", parent.display()));
        return;
    }
    // `create_new` fails when anything of that name exists, so nothing is
    // ever written over, also when two copies run at once.
    let mut target = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
    {
        Ok(target) => target,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            report.skipped += 1;
            return;
        }
        Err(error) => {
            fail(report, format!("making {}: {error}", to.display()));
            return;
        }
    };
    let copied = std::fs::File::open(from).and_then(|mut source| {
        std::io::copy(&mut source, &mut target)?;
        target.sync_all()
    });
    match copied {
        Ok(()) => report.copied += 1,
        Err(error) => {
            drop(target);
            // The half-written file is this copy's own, made a moment ago.
            let _ = std::fs::remove_file(to);
            fail(report, format!("copying {}: {error}", from.display()));
        }
    }
}

/// Counts a failure and keeps the first one's words.
fn fail(report: &mut Report, why: String) {
    log::warn!("carry over: {why}");
    report.failed += 1;
    report.first_failure.get_or_insert(why);
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use std::time::{Duration, Instant};

    const OLD: &str = "strobe-v0.6.0-x86_64-pc-windows-msvc";
    const NEW: &str = "strobe-v0.7.0-x86_64-pc-windows-msvc";

    fn scratch(tag: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("strobe-carry-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn write(path: &Path, text: &str) -> Result<()> {
        let parent = path.parent().ok_or_else(|| anyhow!("no parent"))?;
        std::fs::create_dir_all(parent)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    /// An old version with an own scene, an import, a preset on a shipped
    /// scene and an edit to that scene; a new version fresh from its zip.
    fn two_versions(root: &Path) -> Result<(PathBuf, PathBuf)> {
        let old = root.join(OLD);
        let new = root.join(NEW);
        write(&old.join("scenes/01-aurora/main.glsl"), "edited by hand")?;
        write(
            &old.join("scenes/01-aurora/presets/slow.json"),
            "{\"old\":1}",
        )?;
        write(
            &old.join("scenes/01-aurora/presets/fast.json"),
            "{\"old\":2}",
        )?;
        write(&old.join("scenes/99-gone/presets/x.json"), "{}")?;
        write(&old.join("user-scenes/mine.synScene/main.glsl"), "mine")?;
        write(&old.join("user-scenes/mine.synScene/presets/a.json"), "{}")?;
        write(
            &old.join("user-scenes/shadertoy-imports/XsXXDn/scene.json"),
            "{}",
        )?;
        write(&new.join("scenes/01-aurora/main.glsl"), "as shipped")?;
        write(
            &new.join("scenes/01-aurora/presets/fast.json"),
            "{\"new\":2}",
        )?;
        Ok((old, new))
    }

    /// Every file under `dir` with its text, sorted.
    fn tree(dir: &Path) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(folder) = pending.pop() {
            for entry in std::fs::read_dir(&folder)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let name = path.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
                    out.push((name, std::fs::read_to_string(&path)?));
                }
            }
        }
        out.sort();
        Ok(out)
    }

    #[test]
    fn a_release_folders_name_gives_its_version() {
        assert_eq!(version_of(OLD), Some((0, 6, 0)), "a release folder");
        assert_eq!(version_of("strobe-v1.12.3"), Some((1, 12, 3)), "bare");
        assert_eq!(version_of("strobe-vnext-x86"), None, "no number");
        assert_eq!(version_of("strobe-v1.2-x86"), None, "two parts");
        assert_eq!(version_of("Strobe old"), None, "another folder");
    }

    #[test]
    fn the_older_folder_beside_this_one_is_found_and_only_then() -> Result<()> {
        let root = scratch("look")?;
        let (old, new) = two_versions(&root)?;
        let found = look(&new).ok_or_else(|| anyhow!("nothing found"))?;
        assert_eq!(found.from, old, "the old version's folder");
        assert_eq!(found.version, "0.6.0", "named by its version");
        assert!(found.own_scenes, "it has own scenes");
        assert_eq!(found.presets, 1, "one preset is not here yet; one is");
        assert!(
            found.offer().contains("0.6.0") && found.offer().contains(OLD),
            "the notice names the version and the folder: {}",
            found.offer()
        );
        assert!(look(&old).is_none(), "the old one has its own user-scenes");
        // Once this version has a user-scenes of its own, nothing is offered.
        std::fs::create_dir_all(new.join(USER_SCENES))?;
        assert!(look(&new).is_none(), "not twice");
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_folder_unpacked_with_extract_all_is_found_too() -> Result<()> {
        let root = scratch("nested")?;
        // Extract all: <zip name>\<zip's own folder>\strobe.exe, both times.
        let (old, new) = two_versions(&root.join("inner"))?;
        let old_at = root.join(OLD).join(OLD);
        let new_at = root.join(NEW).join(NEW);
        std::fs::create_dir_all(root.join(OLD))?;
        std::fs::create_dir_all(root.join(NEW))?;
        std::fs::rename(&old, &old_at)?;
        std::fs::rename(&new, &new_at)?;
        let found = look(&new_at).ok_or_else(|| anyhow!("nothing found"))?;
        assert_eq!(found.from, old_at, "the folder inside the folder");
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_folder_alone_or_with_nothing_of_the_operators_offers_nothing() -> Result<()> {
        let root = scratch("alone")?;
        let new = root.join(NEW);
        write(&new.join("scenes/01-aurora/main.glsl"), "as shipped")?;
        assert!(look(&new).is_none(), "nothing beside it");
        // An old version nobody saved anything in.
        write(&root.join(OLD).join("scenes/01-aurora/main.glsl"), "x")?;
        std::fs::create_dir_all(root.join(OLD).join(USER_SCENES))?;
        assert!(look(&new).is_none(), "an empty user-scenes is nothing");
        // A folder that is not a release's.
        write(&root.join("Strobe old/user-scenes/a/main.glsl"), "x")?;
        assert!(look(&new).is_none(), "only release folders are looked at");
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_look_that_ships_is_not_the_operators_and_their_default_still_arrives() -> Result<()> {
        let root = scratch("built-in")?;
        let (old, new) = (root.join(OLD), root.join(NEW));
        let presets = "scenes/01-aurora/presets";
        write(&old.join(presets).join("built-in.json"), "shipped then")?;
        write(&old.join("scenes/02-plasma/presets/built-in.json"), "then")?;
        write(&new.join(presets).join("built-in.json"), "shipped now")?;
        write(&new.join("scenes/02-plasma/main.glsl"), "ships no look now")?;
        assert!(look(&new).is_none(), "nothing there is the operator's");

        write(&old.join(presets).join("default.json"), "mine")?;
        let found = look(&new).ok_or_else(|| anyhow!("nothing found"))?;
        assert_eq!(found.presets, 1, "their own startup look is");
        let report = copy(&found, &new);
        assert_eq!((report.copied, report.failed), (1, 0), "{report:?}");
        assert_eq!(
            std::fs::read_to_string(new.join(presets).join("default.json"))?,
            "mine",
            "it arrives beside what this version ships"
        );
        assert_eq!(
            std::fs::read_to_string(new.join(presets).join("built-in.json"))?,
            "shipped now",
            "which stays as it is"
        );
        assert!(
            !new.join("scenes/02-plasma/presets").exists(),
            "and an old version's look is not brought back"
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn the_copy_adds_and_never_replaces_and_the_old_folder_is_untouched() -> Result<()> {
        let root = scratch("copy")?;
        let (old, new) = two_versions(&root)?;
        let found = look(&new).ok_or_else(|| anyhow!("nothing found"))?;
        // Something the operator made here under the same name meanwhile.
        write(&new.join("user-scenes/mine.synScene/main.glsl"), "newer")?;
        let before = tree(&old)?;
        let report = copy(&found, &new);
        assert_eq!(tree(&old)?, before, "nothing in the old folder changed");
        let now = tree(&new)?;
        let text = |name: &str| {
            now.iter()
                .find(|(path, _)| path == name)
                .map(|(_, text)| text.as_str())
        };
        assert_eq!(
            text("user-scenes/mine.synScene/main.glsl"),
            Some("newer"),
            "a file already here is not replaced"
        );
        assert_eq!(
            text("user-scenes/mine.synScene/presets/a.json"),
            Some("{}"),
            "the rest of that scene arrives"
        );
        assert_eq!(
            text("user-scenes/shadertoy-imports/XsXXDn/scene.json"),
            Some("{}"),
            "the imports arrive"
        );
        assert_eq!(
            text("scenes/01-aurora/presets/slow.json"),
            Some("{\"old\":1}"),
            "a preset on a shipped scene arrives"
        );
        assert_eq!(
            text("scenes/01-aurora/presets/fast.json"),
            Some("{\"new\":2}"),
            "a preset already here is not replaced"
        );
        assert_eq!(
            text("scenes/01-aurora/main.glsl"),
            Some("as shipped"),
            "an edited shipped scene is not copied over this version's"
        );
        assert!(
            text("scenes/99-gone/presets/x.json").is_none(),
            "a scene this version does not ship is not made up"
        );
        assert_eq!(
            (report.copied, report.skipped, report.failed),
            (3, 1, 0),
            "three copied, one already here: {report:?}"
        );
        let said = report.summary(&found);
        assert!(
            said.contains("Copied 3 files") && said.contains("1 file already here was left"),
            "the notice says what was copied and what was skipped: {said}"
        );
        assert!(
            said.ends_with(
                "If you edited a scene that came with Strobe, your edit is still in that folder."
            ),
            "it does not claim an edit it has not looked for: {said}"
        );
        // A second press copies nothing more.
        let again = copy(&found, &new);
        assert_eq!(again.copied, 0, "nothing is copied twice");
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_link_or_a_junction_is_not_followed() -> Result<()> {
        let root = scratch("link")?;
        let (old, new) = two_versions(&root)?;
        let elsewhere = root.join("elsewhere");
        write(&elsewhere.join("secret.txt"), "not a scene")?;
        let link = old.join("user-scenes").join("linked");
        // Made by the system's own tools, so the test needs no platform code.
        let made = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(&elsewhere)
                .output()
        } else {
            std::process::Command::new("ln")
                .arg("-s")
                .arg(&elsewhere)
                .arg(&link)
                .output()
        };
        if !made.is_ok_and(|out| out.status.success()) || !link.join("secret.txt").exists() {
            eprintln!("skipped: this machine made no link");
            std::fs::remove_dir_all(&root)?;
            return Ok(());
        }
        let found = look(&new).ok_or_else(|| anyhow!("nothing found"))?;
        let report = copy(&found, &new);
        assert_eq!(report.links, 1, "the link is counted");
        assert!(
            !new.join("user-scenes").join("linked").exists(),
            "and nothing behind it is copied"
        );
        assert!(
            report.summary(&found).contains("1 link not followed"),
            "and said: {}",
            report.summary(&found)
        );
        // Take the link away first: removing the tree must not reach through it.
        if cfg!(windows) {
            std::fs::remove_dir(&link)?;
        } else {
            std::fs::remove_file(&link)?;
        }
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn the_look_and_the_copy_run_on_their_own_threads() -> Result<()> {
        let root = scratch("threads")?;
        let (old, new) = two_versions(&root)?;
        let wait = |carry: &mut CarryOver| {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(event) = carry.poll() {
                    return Some(event);
                }
                if Instant::now() > deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // The folder the operator already said no to is not offered again.
        let mut declined = CarryOver::start_in(new.clone(), &old.display().to_string());
        std::thread::sleep(Duration::from_millis(200));
        assert!(declined.poll().is_none(), "not offered a second time");

        let mut carry = CarryOver::start_in(new.clone(), "");
        assert!(!carry.copy(), "nothing to copy before something is found");
        let found = match wait(&mut carry) {
            Some(Event::Found(found)) => found,
            other => return Err(anyhow!("expected a folder, got {other:?}")),
        };
        assert_eq!(found.from, old, "the look reports the folder");
        assert!(
            !new.join(USER_SCENES).exists(),
            "and nothing is copied until asked"
        );
        assert!(carry.copy(), "the copy starts");
        match wait(&mut carry) {
            Some(Event::Copied(_, report)) => {
                assert_eq!(report.copied, 4, "everything arrives: {report:?}");
            }
            other => return Err(anyhow!("expected a report, got {other:?}")),
        }
        assert!(carry.found().is_none(), "and the offer is over");
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}
