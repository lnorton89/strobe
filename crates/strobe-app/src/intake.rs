// ============================================================================
// Module:       strobe_app::intake
// Description:  What a file or folder dropped on a window is for: a Shadertoy
//               export, a playlist, media for syn_Media, or a scene folder,
//               and copying a scene folder into the library, under its own
//               name or, for Copy to my library, a free one.
//
// Dependencies: strobe-gfx (assets::list_sources); strobe-scene
//               (load::folder_title); std (fs)
// ============================================================================

//! Dropped files (backlog I-02, D218).
//!
//! Anything can be dropped on either window, and [`classify`] decides what
//! it is for from the path alone, so a drop and a typed path take the same
//! route:
//!
//! - **a `.json` file** is a Shadertoy export, for the import worker
//!   (unless it is a scene's own `scene.json`, which stands for its folder);
//! - **a `.toml` file** is a playlist, loaded as the LIST pane's Load would;
//! - **a picture, or a folder of pictures**, goes behind `syn_Media`, as the
//!   Inspector's Choose would (D217);
//! - **a scene folder** (one with a `main.glsl`) is played: from where it is
//!   if it is already in the library, else after [`copy_scene`] has copied
//!   it in;
//! - **a folder of scene folders** (a pack) adds every scene in it to the
//!   library and plays none of them: one is copied a frame, so the show
//!   keeps running, and a banner then says how many were added, already
//!   there or refused (D235). At most [`MAX_PACK`] scenes are taken.
//! - **a folder of Shadertoy exports**, or **several exports dropped
//!   together**, is a batch import: each is imported, none is played, and
//!   one summary says what converted and what was refused (D712).
//!   [`group`] gathers the drops of one frame so several files are seen
//!   as one drop.
//!
//! The library's other **scene folders** (Settings > Library, D533) are
//! listed where they are, not copied; [`check_scene_folder`] is the check
//! a folder passes to be added.
//!
//! Anything else is refused with a sentence saying what can be dropped.
//!
//! **Copy to my library** ([`copy_as_own`], D271) is the one copy that
//! never refuses a taken name: a scene of Synesthesia's, which Strobe only
//! reads, becomes the person's own under a free name, so it can be tagged,
//! edited and given presets.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// The most scenes taken from one dropped folder of scenes.
pub const MAX_PACK: usize = 500;

/// The most files a dropped scene folder may hold to be copied.
pub const MAX_SCENE_FILES: usize = 2000;

/// The most bytes a dropped scene folder may hold to be copied. Scenes are
/// small; a folder past this is more likely a drop by mistake, and the copy
/// runs on the UI thread.
pub const MAX_SCENE_BYTES: u64 = 256 * 1024 * 1024;

/// What a dropped path is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dropped {
    /// An exported Shadertoy shader.
    Shadertoy,
    /// A playlist file.
    Playlist,
    /// A picture or a folder of pictures, for `syn_Media`.
    Media,
    /// A scene folder (the dropped folder, or a dropped `scene.json` or
    /// `main.glsl`'s folder).
    Scene(PathBuf),
    /// A folder of scene folders, in name order.
    Pack(Vec<PathBuf>),
    /// A folder of Shadertoy exports, in name order (D712).
    Exports(Vec<PathBuf>),
    /// Nothing Strobe opens; the sentence says what can be dropped.
    Unknown(String),
}

/// What `path` is for (see the module docs). Reads the disk only to tell a
/// folder's kind and whether a `scene.json` has a shader beside it.
pub fn classify(path: &Path) -> Dropped {
    if path.is_dir() {
        if is_scene(path) {
            return Dropped::Scene(path.to_path_buf());
        }
        let scenes = pack(path);
        if !scenes.is_empty() {
            return Dropped::Pack(scenes);
        }
        // Pictures first: a picture folder with a sidecar `.json` (an atlas,
        // a manifest) is media, not a batch of Shadertoy exports.
        if strobe_gfx::assets::list_sources(path).is_ok() {
            return Dropped::Media;
        }
        let exports = exports(path);
        if !exports.is_empty() {
            return Dropped::Exports(exports);
        }
        return Dropped::Unknown(format!(
            "{} holds no scene (main.glsl) and no .png or .jpg pictures.",
            name_of(path)
        ));
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let parent = path.parent().filter(|dir| is_scene(dir));
    match extension.as_str() {
        "json" | "glsl" if file_name == "scene.json" || file_name == "main.glsl" => match parent {
            Some(dir) => Dropped::Scene(dir.to_path_buf()),
            None if extension == "json" => Dropped::Unknown(format!(
                "{} has no main.glsl beside it, so it is not a scene.",
                name_of(path)
            )),
            None => unknown(path),
        },
        "json" => Dropped::Shadertoy,
        "toml" => Dropped::Playlist,
        "png" | "jpg" | "jpeg" => Dropped::Media,
        _ => unknown(path),
    }
}

/// What dropping a path of this kind will do, for the banner shown while
/// it hovers over a window.
pub fn hint(kind: &Dropped) -> String {
    match kind {
        Dropped::Shadertoy => "Drop to import this Shadertoy export.".to_string(),
        Dropped::Playlist => "Drop to load this playlist.".to_string(),
        Dropped::Media => "Drop to show this behind syn_Media.".to_string(),
        Dropped::Scene(_) => {
            "Drop to play this scene (one from outside the library is copied in first).".to_string()
        }
        Dropped::Pack(scenes) => match scenes.len() {
            1 => "Drop to add the scene in this folder to the library.".to_string(),
            n => format!("Drop to add the {n} scenes in this folder to the library."),
        },
        Dropped::Exports(files) => match files.len() {
            1 => "Drop to import the Shadertoy export in this folder.".to_string(),
            n => format!("Drop to import the {n} Shadertoy exports in this folder."),
        },
        Dropped::Unknown(why) => why.clone(),
    }
}

/// The scene folders directly inside `dir` (not following links), in name
/// order, at most [`MAX_PACK`].
fn pack(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut scenes: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter(|path| is_scene(path))
        .collect();
    scenes.sort();
    scenes.truncate(MAX_PACK);
    scenes
}

/// The Shadertoy exports directly inside `dir`: its `.json` files other
/// than a `scene.json`, in name order, at most [`MAX_PACK`].
fn exports(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| is_export(path))
        .collect();
    files.sort();
    files.truncate(MAX_PACK);
    files
}

/// Whether `path` is named as a Shadertoy export: a `.json` that is not a
/// scene's own `scene.json`.
pub fn is_export(path: &Path) -> bool {
    let named = |want: &str| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(want))
    };
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        && !named("scene.json")
}

/// How much of a file [`sniff_export`] reads.
const SNIFF_BYTES: u64 = 64 * 1024;

/// Whether `path`, already named as an export ([`is_export`]), starts like a
/// Shadertoy export: its first [`SNIFF_BYTES`] hold the `"Shader"` or
/// `"renderpass"` key. The watched drop folder asks this, so unrelated JSON
/// landing in a folder like Downloads is skipped without a notice (D857);
/// a file that cannot be read is not one.
pub fn sniff_export(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::new();
    if file.take(SNIFF_BYTES).read_to_end(&mut head).is_err() {
        return false;
    }
    has_export_keys(&head)
}

/// Whether `head` holds a Shadertoy export's top-level key.
fn has_export_keys(head: &[u8]) -> bool {
    [&b"\"Shader\""[..], &b"\"renderpass\""[..]]
        .iter()
        .any(|key| head.windows(key.len()).any(|window| window == *key))
}

/// What the drops of one frame come to (D712): winit sends one event per
/// file, so several files dropped together arrive one by one, and the app
/// gathers a frame's worth before acting.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Grouped {
    /// Shadertoy exports to import as one batch: two or more dropped
    /// together, and every export in a dropped folder of them.
    pub batch: Vec<PathBuf>,
    /// Everything else, each as [`classify`] said, in the order dropped
    /// (a single export alone stays here, imported and played as before).
    pub single: Vec<(PathBuf, Dropped)>,
}

/// Sorts a frame's drops, already classified, into one batch of exports
/// and the rest (see [`Grouped`]).
pub fn group(drops: Vec<(PathBuf, Dropped)>) -> Grouped {
    let loose = drops
        .iter()
        .filter(|(_, kind)| matches!(kind, Dropped::Shadertoy))
        .count();
    let folders = drops
        .iter()
        .any(|(_, kind)| matches!(kind, Dropped::Exports(_)));
    let mut grouped = Grouped::default();
    for (path, kind) in drops {
        match kind {
            Dropped::Exports(files) => grouped.batch.extend(files),
            Dropped::Shadertoy if loose > 1 || folders => grouped.batch.push(path),
            Dropped::Shadertoy
            | Dropped::Playlist
            | Dropped::Media
            | Dropped::Scene(_)
            | Dropped::Pack(_)
            | Dropped::Unknown(_) => grouped.single.push((path, kind)),
        }
    }
    grouped
}

/// Whether `dir` is a scene folder.
pub fn is_scene(dir: &Path) -> bool {
    dir.join("main.glsl").is_file()
}

fn unknown(path: &Path) -> Dropped {
    Dropped::Unknown(format!(
        "{} is not something Strobe opens. Drop a scene folder, a playlist (.toml), \
         a picture or a folder of pictures (for syn_Media), or a Shadertoy export (.json).",
        name_of(path)
    ))
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Copies the scene folder `from` into `library`, under its own name, and
/// returns where it landed. Refuses a name already in the library, a folder
/// past [`MAX_SCENE_FILES`] or [`MAX_SCENE_BYTES`], and a symbolic link
/// inside it; a copy that fails part-way is removed.
pub fn copy_scene(from: &Path, library: &Path) -> Result<PathBuf, String> {
    let name = from
        .file_name()
        .ok_or_else(|| format!("{} has no folder name", from.display()))?;
    let to = library.join(name);
    if to.exists() {
        return Err(format!(
            "the library already has a scene called {}",
            name.to_string_lossy()
        ));
    }
    let files = bounded_files(from)?;
    match copy_files(from, &files, &to) {
        Ok(()) => Ok(to),
        Err(error) => {
            remove_partial(&to);
            Err(error)
        }
    }
}

/// The most numbered names [`copy_as_own`] tries before giving up.
const MAX_COPY_NAMES: u32 = 99;

/// Copies the scene folder `from` (one of Synesthesia's, D271) into
/// `library` as a scene the person owns, and returns where it landed. It
/// keeps its folder name when the library has no scene of that name, and
/// otherwise becomes `<name>-2`, `-3`... (with the `.synScene` suffix kept
/// when it had one), so it never lands on another scene. Bounded and
/// link-free as [`copy_scene`] is. The files go into a hidden staging
/// folder that is renamed into place, as an import's are, so a copy that
/// fails or is cut off part-way leaves nothing under a scene's name.
pub fn copy_as_own(from: &Path, library: &Path) -> Result<PathBuf, String> {
    let title = strobe_scene::load::folder_title(from);
    if title.is_empty() {
        return Err(format!("{} has no folder name", from.display()));
    }
    let suffix = if from
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(".synScene"))
    {
        ".synScene"
    } else {
        ""
    };
    // A scene is known by its title, so `x` and `x.synScene` are one name.
    let taken = |stem: &str| {
        library.join(stem).exists() || library.join(format!("{stem}.synScene")).exists()
    };
    let stem = std::iter::once(title.clone())
        .chain((2..=MAX_COPY_NAMES).map(|n| format!("{title}-{n}")))
        .find(|stem| !taken(stem))
        .ok_or_else(|| {
            format!("the library already has {title} and {MAX_COPY_NAMES} numbered copies of it")
        })?;
    let folder = format!("{stem}{suffix}");
    let files = bounded_files(from)?;
    std::fs::create_dir_all(library).map_err(|e| format!("{}: {e}", library.display()))?;
    let staging = library.join(format!(".{folder}.copying"));
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    }
    let to = library.join(&folder);
    let copied = copy_files(from, &files, &staging).and_then(|()| {
        std::fs::rename(&staging, &to).map_err(|e| format!("{}: {e}", to.display()))
    });
    match copied {
        Ok(()) => Ok(to),
        Err(error) => {
            remove_partial(&staging);
            Err(error)
        }
    }
}

/// Every file under the scene folder `from`, refused past
/// [`MAX_SCENE_FILES`] or [`MAX_SCENE_BYTES`] or at a link.
fn bounded_files(from: &Path) -> Result<Vec<(PathBuf, u64)>, String> {
    let mut files = Vec::new();
    measure(from, from, &mut files)?;
    let bytes: u64 = files.iter().map(|(_, len)| *len).sum();
    if files.len() > MAX_SCENE_FILES || bytes > MAX_SCENE_BYTES {
        return Err(format!(
            "{} holds {} files, {} MB: more than a scene should ({MAX_SCENE_FILES} files, {} MB)",
            from.display(),
            files.len(),
            bytes / (1024 * 1024),
            MAX_SCENE_BYTES / (1024 * 1024)
        ));
    }
    Ok(files)
}

/// Copies `files` (relative to `from`) to the same places under `to`.
fn copy_files(from: &Path, files: &[(PathBuf, u64)], to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    files.iter().try_for_each(|(relative, _)| {
        let target = to.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        strobe_scene::replace::copy_bytes(&from.join(relative), &target)
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", target.display()))
    })
}

/// Removes what a failed copy left at `dir`, saying so if it cannot.
fn remove_partial(dir: &Path) {
    if let Err(cleanup) = std::fs::remove_dir_all(dir) {
        log::warn!(
            "could not remove the partial copy {}: {cleanup}",
            dir.display()
        );
    }
}

/// Whether `folder` can be listed as one of the library's scene folders
/// beside the library folder itself (D533): it must be a folder that
/// exists, and not the library, which is listed already. Adding a folder in
/// Settings asks this; a saved folder that has gone is listed as missing
/// instead.
///
/// # Errors
///
/// One sentence saying why not.
pub fn check_scene_folder(folder: &Path, library: &Path) -> Result<PathBuf, String> {
    if folder.as_os_str().is_empty() {
        return Err("Type the folder to add.".to_string());
    }
    if !folder.is_dir() {
        return Err(format!("{} is not a folder.", folder.display()));
    }
    if same_dir(folder, library) {
        return Err(format!(
            "{} is the library folder itself, which is listed already.",
            folder.display()
        ));
    }
    Ok(folder.to_path_buf())
}

/// Whether `folder` can be the watched drop folder (D712): a folder that
/// exists, and neither the library folder nor the folder Shadertoy imports
/// are written into, whose own new scenes would come back as arrivals.
/// Settings' switch and Apply ask this, and so does launch.
///
/// # Errors
///
/// One sentence saying why not.
pub fn check_drop_folder(folder: &Path, library: &Path, imports: &Path) -> Result<PathBuf, String> {
    if folder.as_os_str().is_empty() {
        return Err("Type the folder to watch.".to_string());
    }
    if !folder.is_dir() {
        return Err(format!("{} is not a folder.", folder.display()));
    }
    if same_dir(folder, library) {
        return Err(format!(
            "{} is the library folder itself; watch a folder new things arrive in.",
            folder.display()
        ));
    }
    if same_dir(folder, imports) {
        return Err(format!(
            "{} is where imports are written; watch a folder new things arrive in.",
            folder.display()
        ));
    }
    // Its scenes are listed beside the library's, searched through their
    // subfolders: a folder holding the library, or inside it, would list
    // the library's scenes twice.
    for (what, other) in [("the library", library), ("the imports' folder", imports)] {
        if nests(folder, other) {
            return Err(format!(
                "{} holds {what} or is inside it; watch a folder of its own.",
                folder.display()
            ));
        }
    }
    Ok(folder.to_path_buf())
}

/// Whether one of `a` and `b` is inside the other, compared as canonical
/// paths; `false` when either cannot be resolved.
fn nests(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.starts_with(&b) || b.starts_with(&a),
        (Ok(_) | Err(_), _) => false,
    }
}

/// Whether two paths are the same folder (also through links or `..`).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

/// A dropped folder of scenes being added to the library, one scene a
/// [`Pack::step`] (D235).
#[derive(Debug, Default)]
pub struct Pack {
    queue: VecDeque<PathBuf>,
    added: usize,
    already: usize,
    refused: Vec<(PathBuf, String)>,
}

impl Pack {
    /// A pack of these scene folders.
    pub fn new(scenes: Vec<PathBuf>) -> Self {
        Self {
            queue: scenes.into(),
            ..Self::default()
        }
    }

    /// Adds more scenes to the queue (a second folder dropped meanwhile).
    pub fn extend(&mut self, scenes: Vec<PathBuf>) {
        self.queue.extend(scenes);
    }

    /// Takes the next scene: skips it if `known` says the library has it or
    /// the library has a scene of that name, else copies it in. Returns
    /// whether any are left.
    pub fn step(&mut self, library: &Path, known: impl Fn(&Path) -> bool) -> bool {
        let Some(dir) = self.queue.pop_front() else {
            return false;
        };
        let taken = dir
            .file_name()
            .is_some_and(|name| library.join(name).exists());
        if known(&dir) || taken {
            self.already += 1;
        } else {
            match copy_scene(&dir, library) {
                Ok(_) => self.added += 1,
                Err(why) => self.refused.push((dir, why)),
            }
        }
        !self.queue.is_empty()
    }

    /// How many were copied in.
    pub fn added(&self) -> usize {
        self.added
    }

    /// The scenes that could not be copied, and why.
    pub fn refused(&self) -> &[(PathBuf, String)] {
        &self.refused
    }

    /// One sentence for the banner, once the queue is empty.
    pub fn summary(&self) -> String {
        let scenes = |n: usize| {
            if n == 1 {
                "1 scene".to_string()
            } else {
                format!("{n} scenes")
            }
        };
        let mut parts = vec![format!("Added {} to the library", scenes(self.added))];
        if self.already > 0 {
            parts.push(format!("{} already there", self.already));
        }
        if !self.refused.is_empty() {
            parts.push(format!(
                "{} could not be added (see the log)",
                self.refused.len()
            ));
        }
        format!("{}.", parts.join("; "))
    }
}

/// Lists every file under `dir` relative to `root`, with its length, and
/// stops as soon as the bounds are passed (so a huge folder is not walked
/// to the end).
fn measure(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, u64)>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        let kind = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if kind.is_symlink() {
            return Err(format!(
                "{} is a link; copy the scene by hand",
                path.display()
            ));
        }
        if kind.is_dir() {
            measure(root, &path, files)?;
        } else {
            let len = entry
                .metadata()
                .map_err(|e| format!("{}: {e}", path.display()))?
                .len();
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            files.push((relative.to_path_buf(), len));
        }
        if files.len() > MAX_SCENE_FILES {
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// A scratch folder removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("strobe-intake-{}-{tag}", std::process::id()));
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scene(dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir.join("images"))?;
        std::fs::write(
            dir.join("main.glsl"),
            "vec4 renderMain() { return vec4(1.0); }",
        )?;
        std::fs::write(dir.join("scene.json"), "{}")?;
        std::fs::write(dir.join("images/a.png"), b"not really")?;
        Ok(())
    }

    #[test]
    fn a_scene_copied_from_a_read_only_source_can_be_edited() -> Result<()> {
        let scratch = Scratch::new("read-only")?;
        let from = scratch.0.join("Caf\u{e9}, 100% [x] & y.synScene");
        scene(&from)?;
        let original = from.join("scene.json");
        let writable = std::fs::metadata(&original)?.permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&original, locked)?;
        let landed = copy_scene(&from, &scratch.0.join("library"));
        // So that the scratch folder can go.
        std::fs::set_permissions(&original, writable)?;
        let copy = landed.map_err(anyhow::Error::msg)?.join("scene.json");
        crate::editor::write_atomically(&copy, "{ \"TAGS\": [] }")?;
        assert_eq!(
            std::fs::read_to_string(&copy)?,
            "{ \"TAGS\": [] }",
            "the copy is the person's own to write"
        );
        Ok(())
    }

    #[test]
    fn a_scene_folder_must_exist_and_not_be_the_library() -> Result<()> {
        let scratch = Scratch::new("folder-check")?;
        let library = scratch.0.join("scenes");
        let mine = scratch.0.join("mine");
        std::fs::create_dir_all(&library)?;
        std::fs::create_dir_all(&mine)?;
        std::fs::write(scratch.0.join("file.txt"), "x")?;
        assert_eq!(
            check_scene_folder(&mine, &library),
            Ok(mine.clone()),
            "a folder beside the library"
        );
        let refused = |folder: &Path| check_scene_folder(folder, &library).err();
        assert!(
            refused(Path::new("")).is_some_and(|why| why.contains("Type")),
            "nothing typed"
        );
        assert!(
            refused(&scratch.0.join("missing")).is_some_and(|why| why.contains("not a folder")),
            "a folder that does not exist"
        );
        assert!(
            refused(&scratch.0.join("file.txt")).is_some_and(|why| why.contains("not a folder")),
            "a file"
        );
        assert!(
            refused(&scratch.0.join("mine/../scenes"))
                .is_some_and(|why| why.contains("library folder itself")),
            "the library, however it is spelled"
        );
        Ok(())
    }

    #[test]
    fn each_kind_of_drop_is_told_apart() -> Result<()> {
        let scratch = Scratch::new("classify")?;
        let root = &scratch.0;
        let ink = root.join("ink.synScene");
        scene(&ink)?;
        let pictures = root.join("loop");
        std::fs::create_dir_all(&pictures)?;
        std::fs::write(pictures.join("f1.png"), b"x")?;
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty)?;
        std::fs::write(root.join("loose-scene.json"), "{}")?;

        assert_eq!(
            classify(&ink),
            Dropped::Scene(ink.clone()),
            "a scene folder"
        );
        assert_eq!(
            classify(&ink.join("scene.json")),
            Dropped::Scene(ink.clone()),
            "a scene's scene.json stands for its folder"
        );
        assert_eq!(
            classify(&ink.join("main.glsl")),
            Dropped::Scene(ink.clone()),
            "so does its main.glsl"
        );
        assert_eq!(classify(&pictures), Dropped::Media, "a folder of pictures");
        assert_eq!(classify(&root.join("x.JPG")), Dropped::Media, "a picture");
        assert_eq!(
            classify(&root.join("show.toml")),
            Dropped::Playlist,
            "a playlist"
        );
        assert_eq!(
            classify(&root.join("loose-scene.json")),
            Dropped::Shadertoy,
            "any other .json is a Shadertoy export"
        );
        assert!(
            matches!(classify(&empty), Dropped::Unknown(why) if why.contains("no scene")),
            "an empty folder says why"
        );
        assert!(
            matches!(classify(&root.join("notes.txt")), Dropped::Unknown(why) if why.contains("Drop a scene folder")),
            "anything else says what can be dropped"
        );
        Ok(())
    }

    #[test]
    fn a_scene_is_copied_whole_and_never_over_another() -> Result<()> {
        let scratch = Scratch::new("copy")?;
        let from = scratch.0.join("outside/ink.synScene");
        scene(&from)?;
        let library = scratch.0.join("library");
        std::fs::create_dir_all(&library)?;

        let landed = copy_scene(&from, &library).map_err(anyhow::Error::msg)?;
        assert_eq!(landed, library.join("ink.synScene"), "under its own name");
        assert!(landed.join("main.glsl").is_file(), "the shader came");
        assert!(landed.join("images/a.png").is_file(), "and its subfolders");
        assert!(
            from.join("main.glsl").is_file(),
            "the original is left where it was"
        );

        let again = copy_scene(&from, &library);
        assert!(
            again.as_ref().is_err_and(|why| why.contains("already has")),
            "a second copy is refused, not merged: {again:?}"
        );
        Ok(())
    }

    #[test]
    fn copy_to_my_library_takes_a_free_name_and_leaves_no_staging() -> Result<()> {
        let scratch = Scratch::new("copy-own")?;
        let from = scratch.0.join("synesthesia/release/ink.synScene");
        scene(&from)?;
        let library = scratch.0.join("library");
        std::fs::create_dir_all(library.join("ink"))?;

        let first = copy_as_own(&from, &library).map_err(anyhow::Error::msg)?;
        assert_eq!(
            first,
            library.join("ink-2.synScene"),
            "the library has an `ink` already (without the suffix), so a numbered name"
        );
        assert!(
            first.join("images/a.png").is_file(),
            "copied whole, subfolders too"
        );
        let second = copy_as_own(&from, &library).map_err(anyhow::Error::msg)?;
        assert_eq!(second, library.join("ink-3.synScene"), "and the next one");
        let left: Vec<String> = std::fs::read_dir(&library)?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(left.is_empty(), "no staging folder is left: {left:?}");
        assert!(
            from.join("main.glsl").is_file(),
            "the original is left where it was"
        );
        Ok(())
    }

    #[test]
    fn a_folder_of_scenes_is_a_pack_and_lands_one_scene_a_step() -> Result<()> {
        let scratch = Scratch::new("pack")?;
        let drop = scratch.0.join("pack");
        for name in ["b.synScene", "a.synScene", "c.synScene"] {
            scene(&drop.join(name))?;
        }
        std::fs::create_dir_all(drop.join("not-a-scene"))?;
        std::fs::write(drop.join("readme.txt"), "x")?;
        let library = scratch.0.join("library");
        scene(&library.join("c.synScene"))?;

        let Dropped::Pack(scenes) = classify(&drop) else {
            anyhow::bail!("not a pack: {:?}", classify(&drop));
        };
        let names: Vec<_> = scenes.iter().filter_map(|p| p.file_name()).collect();
        assert_eq!(
            names,
            ["a.synScene", "b.synScene", "c.synScene"],
            "scenes only, in name order"
        );
        assert!(
            hint(&Dropped::Pack(scenes.clone())).contains("3 scenes"),
            "the banner counts them"
        );

        let mut pack = Pack::new(scenes);
        let mut steps = 1;
        while pack.step(&library, |_| false) {
            steps += 1;
        }
        assert_eq!(steps, 3, "one scene a step");
        assert!(library.join("a.synScene/main.glsl").is_file(), "a landed");
        assert!(library.join("b.synScene/main.glsl").is_file(), "b landed");
        assert_eq!(pack.added(), 2, "two added");
        assert_eq!(
            pack.summary(),
            "Added 2 scenes to the library; 1 already there.",
            "c was there by name"
        );
        assert!(
            !pack.step(&library, |_| false),
            "an empty pack does nothing"
        );
        Ok(())
    }
    #[test]
    fn a_folder_of_exports_and_several_exports_are_one_batch() -> Result<()> {
        let scratch = Scratch::new("exports")?;
        let folder = scratch.0.join("downloads");
        std::fs::create_dir_all(&folder)?;
        for name in ["b.json", "a.JSON", "scene.json", "notes.txt"] {
            std::fs::write(folder.join(name), "{}")?;
        }
        let Dropped::Exports(files) = classify(&folder) else {
            anyhow::bail!("not exports: {:?}", classify(&folder));
        };
        let names: Vec<_> = files.iter().filter_map(|p| p.file_name()).collect();
        assert_eq!(
            names,
            ["a.JSON", "b.json"],
            "the exports only (no scene.json), in name order"
        );
        assert!(
            hint(&Dropped::Exports(files.clone())).contains("2 Shadertoy exports"),
            "the banner counts them"
        );

        let one = PathBuf::from("one.json");
        let two = PathBuf::from("two.json");
        let show = PathBuf::from("show.toml");
        assert_eq!(
            group(vec![
                (one.clone(), Dropped::Shadertoy),
                (show.clone(), Dropped::Playlist)
            ]),
            Grouped {
                batch: Vec::new(),
                single: vec![
                    (one.clone(), Dropped::Shadertoy),
                    (show.clone(), Dropped::Playlist)
                ],
            },
            "one export alone is imported and played as before"
        );
        assert_eq!(
            group(vec![
                (one.clone(), Dropped::Shadertoy),
                (show.clone(), Dropped::Playlist),
                (two.clone(), Dropped::Shadertoy),
            ]),
            Grouped {
                batch: vec![one.clone(), two.clone()],
                single: vec![(show.clone(), Dropped::Playlist)],
            },
            "two exports dropped together are a batch; the playlist still loads"
        );
        let grouped = group(vec![
            (folder.clone(), Dropped::Exports(files.clone())),
            (one.clone(), Dropped::Shadertoy),
        ]);
        assert_eq!(
            grouped.batch.len(),
            3,
            "a folder of exports and a loose export join one batch: {grouped:?}"
        );
        assert!(grouped.single.is_empty(), "nothing else: {grouped:?}");
        Ok(())
    }

    #[test]
    fn a_drop_folder_must_exist_and_be_neither_the_library_nor_the_imports() -> Result<()> {
        let scratch = Scratch::new("drop-check")?;
        let library = scratch.0.join("scenes");
        let imports = scratch.0.join("user-scenes/shadertoy-imports");
        let downloads = scratch.0.join("downloads");
        for dir in [&library, &imports, &downloads] {
            std::fs::create_dir_all(dir)?;
        }
        assert_eq!(
            check_drop_folder(&downloads, &library, &imports),
            Ok(downloads.clone()),
            "a folder of its own"
        );
        let refused = |folder: &Path| check_drop_folder(folder, &library, &imports).err();
        assert!(
            refused(Path::new("")).is_some_and(|why| why.contains("Type")),
            "nothing typed"
        );
        assert!(
            refused(&scratch.0.join("gone")).is_some_and(|why| why.contains("not a folder")),
            "a folder that does not exist"
        );
        assert!(
            refused(&downloads.join("../scenes")).is_some_and(|why| why.contains("library")),
            "the library, however it is spelled"
        );
        assert!(
            refused(&imports).is_some_and(|why| why.contains("imports are written")),
            "the imports' own folder"
        );
        let inside = library.join("drops");
        std::fs::create_dir_all(&inside)?;
        assert!(
            refused(&scratch.0).is_some_and(|why| why.contains("holds the library")),
            "a folder holding the library would list its scenes twice"
        );
        assert!(
            refused(&inside).is_some_and(|why| why.contains("holds the library")),
            "so would one inside it"
        );
        Ok(())
    }

    #[test]
    fn only_json_that_starts_like_an_export_is_sniffed_as_one() -> Result<()> {
        let scratch = Scratch::new("sniff")?;
        let dir = &scratch.0;
        let write = |name: &str, text: &str| -> Result<PathBuf> {
            let path = dir.join(name);
            std::fs::write(&path, text)?;
            Ok(path)
        };
        assert!(
            sniff_export(&write("a.json", "{\"Shader\":{\"ver\":\"0.1\"}}")?),
            "the Shader key"
        );
        assert!(
            sniff_export(&write("b.json", "[{\"info\":{},\"renderpass\":[]}]")?),
            "the renderpass key"
        );
        assert!(
            !sniff_export(&write("c.json", "{\"name\":\"app\",\"version\":\"1\"}")?),
            "unrelated JSON"
        );
        assert!(
            !sniff_export(&dir.join("missing.json")),
            "a file that is gone"
        );
        // The key past the bounded read is not found.
        let long = format!("{{\"pad\":\"{}\",\"Shader\":{{}}}}", "x".repeat(70 * 1024));
        assert!(
            !sniff_export(&write("d.json", &long)?),
            "only the first 64 KiB is read"
        );
        Ok(())
    }
}
