// ============================================================================
// Module:       awkward_paths (integration test)
// Description:  A library, a playlist and the Editor on paths Windows treats
//               specially: over 260 characters, `\\?\`, UNC, and names that
//               end in a dot or a space.
//
// Dependencies: anyhow; strobe-app (Library, editor, intake, resolve);
//               strobe-scene; strobe-playlist
// ============================================================================

//! The same small show is made, found, edited, saved and read back under each
//! kind of path. Names that end in a dot or a space can be made on Windows
//! only through a `\\?\` path (a file server or WSL makes them too), and the
//! ordinary form of such a path names something else, so they are tested in
//! that form.

use anyhow::{Context as _, Result, anyhow};
use std::fs;
use std::path::{Path, PathBuf};
use strobe_app::editor::{self, Doc};
use strobe_app::intake;
use strobe_app::library::Library;
use strobe_app::show::resolve;
use strobe_playlist::SceneRef;

/// A folder of this test's own, removed when it is dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("strobe-{name}-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        Ok(Self(root))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(verbatim(&self.0));
    }
}

/// `path` in the form Windows takes literally; as it is elsewhere.
fn verbatim(path: &Path) -> PathBuf {
    if cfg!(windows) {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}

/// Makes a library, a playlist and an edit under `root` and reads them back.
fn whole_show(root: &Path) -> Result<()> {
    let incoming = root.join("incoming").join("Glow.synScene");
    fs::create_dir_all(incoming.join("images"))?;
    fs::write(
        incoming.join("scene.json"),
        r#"{ "TITLE": "Glow", "WIDTH": 64, "HEIGHT": 36, "CONTROLS": [] }"#,
    )?;
    let glsl = "vec4 renderMain() { return vec4(1.0); }\n";
    fs::write(incoming.join("main.glsl"), glsl)?;
    let library_dir = root.join("library");
    fs::create_dir_all(&library_dir)?;
    let copied = intake::copy_scene(&incoming, &library_dir).map_err(|e| anyhow!(e))?;
    assert!(copied.is_dir(), "copied in: {}", copied.display());

    let library = Library::scan(&library_dir).map_err(|e| anyhow!(e))?;
    let entry = library.entries.first().context("the scene is listed")?;
    assert_eq!(entry.dir, copied, "where it was copied to");
    strobe_scene::SceneFolder::load(&entry.dir)?;

    let mut doc = Doc::open(&entry.dir, &entry.name)?;
    let tab = doc
        .tab_index("main.glsl")
        .and_then(|index| doc.tabs.get_mut(index))
        .context("the shader is a tab")?;
    let edited = glsl.replace("1.0", "0.5");
    tab.text.clone_from(&edited);
    let backups = root.join("backups");
    assert_eq!(doc.save(&backups)?, 1, "one file saved");
    assert_eq!(
        fs::read_to_string(entry.dir.join("main.glsl"))?,
        edited,
        "the edit is on the disk"
    );
    assert_eq!(
        editor::latest_backup(&backups, &entry.dir, "main.glsl").as_deref(),
        Some(glsl),
        "and what it replaced is kept"
    );

    let sets = root.join("sets");
    fs::create_dir_all(&sets)?;
    let file = sets.join("friday.toml");
    fs::write(
        &file,
        "name = \"Friday\"\n\n[[sections]]\nname = \"One\"\n\n[[sections.cues]]\n\
         scene = \"../library/Glow.synScene\"\nduration = \"30s\"\n",
    )?;
    let playlist = strobe_playlist::file::load(&file)?;
    strobe_playlist::file::save(&playlist, &file)?;
    strobe_playlist::file::write_autosave(&playlist, &file)?;
    let again = strobe_playlist::file::load(&file)?;
    let scene = again
        .sections
        .first()
        .and_then(|section| section.cues.first())
        .map(|cue| &cue.scene)
        .context("the cue")?;
    assert!(matches!(scene, SceneRef::Path(_)), "a path: {scene:?}");
    let found = resolve::scene_dir(&library, &sets, scene).map_err(|e| anyhow!(e))?;
    strobe_scene::SceneFolder::load(&found.dir)
        .with_context(|| format!("from the playlist: {}", found.dir.display()))?;
    strobe_playlist::file::clear_autosave(&file)?;
    Ok(())
}

/// A folder under `root` whose path is longer than Windows' old limit.
fn long(root: &Path) -> PathBuf {
    let mut deep = root.to_path_buf();
    for level in 0..6 {
        deep.push(format!(
            "{level} a folder with a name of about fifty characters"
        ));
    }
    deep
}

#[test]
fn a_show_works_on_a_path_over_260_characters() -> Result<()> {
    let folder = Folder::new("long-path")?;
    let deep = long(&folder.0);
    assert!(deep.as_os_str().len() > 300, "long enough");
    whole_show(&deep)
}

#[test]
fn a_show_works_on_a_verbatim_path() -> Result<()> {
    let folder = Folder::new("verbatim")?;
    whole_show(&verbatim(&folder.0).join("short"))?;
    whole_show(&long(&verbatim(&folder.0)))
}

#[test]
fn a_show_works_where_names_end_in_a_dot_or_a_space() -> Result<()> {
    let folder = Folder::new("trailing")?;
    for name in ["Set 1.", "Set 2 ", "etc..."] {
        whole_show(&verbatim(&folder.0).join(name)).with_context(|| format!("in {name:?}"))?;
    }
    Ok(())
}

/// Over the machine's own administrative share, where this account may use
/// it. Nothing is shared for the test.
#[test]
fn a_show_works_on_a_network_path() -> Result<()> {
    let folder = Folder::new("network")?;
    let local = folder.0.display().to_string();
    let Some((drive, rest)) = local.split_once(':').filter(|_| cfg!(windows)) else {
        eprintln!("skipped: UNC paths are Windows'");
        return Ok(());
    };
    let unc = PathBuf::from(format!(r"\\localhost\{drive}${rest}"));
    if !unc.is_dir() {
        eprintln!("skipped: {} cannot be reached", unc.display());
        return Ok(());
    }
    whole_show(&unc)?;
    whole_show(&long(&unc))
}
