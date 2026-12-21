// ============================================================================
// Module:       strobe_shadertoy::convert::write
// Description:  Puts a converted scene on disk atomically: a hidden temporary
//               folder, then one rename.
//
// Dependencies: std::fs; super::Converted
// ============================================================================

//! Writing a scene folder.
//!
//! A half-written scene must never be visible to the scene library, which
//! lists any folder holding a `main.glsl`. So the files go into a hidden
//! sibling folder first (`main.glsl` last of all, in case something lists
//! that folder anyway), and a single `rename` moves it to its real name.
//! A crash leaves at worst a `.name.importing` folder, which the next
//! import of the same scene clears.

use super::{Converted, names};
use std::fs;
use std::path::{Path, PathBuf};

/// Why a scene could not be written.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// The scene folder is already there and replacing was not asked for.
    #[error("{0} already exists (use --force to replace it)")]
    AlreadyExists(PathBuf),
    /// A file-system operation failed.
    #[error("{action} {path}: {source}")]
    Io {
        /// What was being done.
        action: &'static str,
        /// To what.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The new scene could not be moved in, and the old one could not be
    /// put back either: it is still whole, under a hidden name.
    #[error(
        "rename {staging}: {source}; the previous scene could not be put back \
         ({restore}) and is kept at {kept}"
    )]
    NotRestored {
        /// The new scene that could not be moved in.
        staging: PathBuf,
        /// Why it could not.
        source: std::io::Error,
        /// Where the previous scene is.
        kept: PathBuf,
        /// Why it could not be put back.
        restore: std::io::Error,
    },
}

fn io(action: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> WriteError {
    let path = path.to_path_buf();
    move |source| WriteError::Io {
        action,
        path,
        source,
    }
}

/// Writes `converted` as a folder inside `library`, returning its path.
/// With `replace`, an existing scene of the same name is swapped out.
pub fn write(converted: &Converted, library: &Path, replace: bool) -> Result<PathBuf, WriteError> {
    let target = library.join(&converted.folder_name);
    if target.exists() && !replace {
        return Err(WriteError::AlreadyExists(target));
    }
    fs::create_dir_all(library).map_err(io("create", library))?;

    let staging = library.join(format!(".{}.importing", converted.folder_name));
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(io("clear", &staging))?;
    }
    fs::create_dir_all(&staging).map_err(io("create", &staging))?;

    let result = fill(converted, &staging).and_then(|()| swap_in(&staging, &target));
    if result.is_err() {
        // Best effort: the error being returned matters more.
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| target)
}

/// Writes every file under `staging`, `main.glsl` last.
fn fill(converted: &Converted, staging: &Path) -> Result<(), WriteError> {
    let ordered = converted
        .files
        .iter()
        .filter(|(path, _)| path.as_str() != "main.glsl")
        .chain(
            converted
                .files
                .iter()
                .filter(|(path, _)| path.as_str() == "main.glsl"),
        );
    for (relative, bytes) in ordered {
        let path = staging.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io("create", parent))?;
        }
        fs::write(&path, bytes).map_err(io("write", &path))?;
    }
    Ok(())
}

/// Copies what the user added to the scene at `old` into `staging` before
/// the swap (D919, D1149): every file, at any depth, that the converter does
/// not write itself ([`names::is_generated_file`]) and the fresh import has
/// no file of the same name for, and the scene's `TAGS` and `IMAGE_PATH`
/// (members of `scene.json`) with the picture file. A hidden entry at the
/// top is not carried.
fn carry_over(old: &Path, staging: &Path) -> Result<(), WriteError> {
    let entries = fs::read_dir(old).map_err(io("read", old))?;
    for entry in entries {
        let entry = entry.map_err(io("read", old))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            carry_tree(&entry.path(), &staging.join(entry.file_name()), &name)?;
        }
    }
    carry_scene_members(old, staging);
    Ok(())
}

/// Copies the file `from`, `relative` inside its scene, or the folder and
/// everything under it, leaving out what the converter writes and never
/// writing over a file already at `to`.
fn carry_tree(from: &Path, to: &Path, relative: &str) -> Result<(), WriteError> {
    if from.is_dir() {
        for entry in fs::read_dir(from).map_err(io("read", from))? {
            let entry = entry.map_err(io("read", from))?;
            let name = entry.file_name();
            let inside = format!("{relative}/{}", name.to_string_lossy());
            carry_tree(&entry.path(), &to.join(&name), &inside)?;
        }
        return Ok(());
    }
    if names::is_generated_file(relative) || to.exists() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(io("create", parent))?;
    }
    fs::copy(from, to).map(|_| ()).map_err(io("copy", from))
}

/// Puts the old `scene.json`'s `TAGS` and `IMAGE_PATH` into the new one,
/// with the picture file the path names. Best effort: a scene file that
/// cannot be read keeps the fresh import's, which has neither.
fn carry_scene_members(old: &Path, staging: &Path) {
    let Ok(old_text) = fs::read_to_string(old.join("scene.json")) else {
        return;
    };
    let Ok(serde_json::Value::Object(members)) =
        serde_json::from_str::<serde_json::Value>(old_text.trim_start_matches('\u{feff}'))
    else {
        return;
    };
    let Ok(mut text) = fs::read_to_string(staging.join("scene.json")) else {
        return;
    };
    for key in ["TAGS", "IMAGE_PATH"] {
        let Some(value) = members.get(key) else {
            continue;
        };
        if key == "IMAGE_PATH"
            && let Some(picture) = value
                .as_str()
                .map(str::trim)
                .filter(|path| strobe_scene::scene::is_folder_relative(path))
        {
            let (from, to) = (old.join(picture), staging.join(picture));
            if from.is_file()
                && !to.exists()
                && let Some(parent) = to.parent()
            {
                // Best effort: a picture that is not copied leaves IMAGE_PATH unresolved, as before.
                let _ = fs::create_dir_all(parent);
                // Same: the copy is best effort.
                let _ = fs::copy(&from, &to);
            }
        }
        match strobe_scene::json_edit::set_member(&text, key, &value.to_string()) {
            Ok(edited) => text = edited,
            Err(error) => log::warn!("import: {key} of the replaced scene not kept: {error}"),
        }
    }
    if let Err(error) = fs::write(staging.join("scene.json"), text) {
        log::warn!("import: the replaced scene's tags and picture not kept: {error}");
    }
}

/// Moves `staging` to `target`, setting any existing `target` aside first
/// so a failure puts it back.
fn swap_in(staging: &Path, target: &Path) -> Result<(), WriteError> {
    if !target.exists() {
        return fs::rename(staging, target).map_err(io("rename", staging));
    }
    let old = target.with_file_name(format!(
        ".{}.replaced",
        target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    if old.exists() {
        fs::remove_dir_all(&old).map_err(io("clear", &old))?;
    }
    // Nothing has moved yet: a failure here leaves the old scene in place.
    carry_over(target, staging)?;
    fs::rename(target, &old).map_err(io("rename", target))?;
    if let Err(error) = fs::rename(staging, target) {
        // Put the previous scene back. If even that fails, say where it is:
        // it is whole, only renamed, and must not look lost.
        return Err(match fs::rename(&old, target) {
            Ok(()) => io("rename", staging)(error),
            Err(restore) => WriteError::NotRestored {
                staging: staging.to_path_buf(),
                source: error,
                kept: old,
                restore,
            },
        });
    }
    // The new scene is in place. Failing to delete the old copy (on Windows,
    // a file in it held open by a scanner or the app) must not turn that
    // into a failed import: the caller would report an error for a scene
    // that is live, and the next import clears the leftover (D600).
    if let Err(error) = fs::remove_dir_all(&old) {
        log::warn!(
            "import: the replaced scene is still at {}: {error}",
            old.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};

    fn scratch(name: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("strobe-write-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn a_swap_replaces_the_old_scene() -> Result<()> {
        let dir = scratch("swap")?;
        let (target, staging) = (dir.join("scene"), dir.join(".scene.importing"));
        fs::create_dir_all(&target)?;
        fs::write(target.join("main.glsl"), "old")?;
        fs::create_dir_all(&staging)?;
        fs::write(staging.join("main.glsl"), "new")?;
        swap_in(&staging, &target)?;
        ensure!(
            fs::read_to_string(target.join("main.glsl"))? == "new",
            "the new scene is in place"
        );
        ensure!(
            !dir.join(".scene.replaced").exists(),
            "the old copy is gone"
        );
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    /// An old copy that cannot be deleted does not fail a swap that worked.
    #[cfg(unix)]
    #[test]
    fn an_old_copy_that_cannot_be_deleted_is_not_an_error() -> Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("stuck")?;
        let (target, staging) = (dir.join("scene"), dir.join(".scene.importing"));
        let stuck = target.join("images");
        fs::create_dir_all(&stuck)?;
        fs::write(stuck.join("tex.png"), "old")?;
        fs::write(target.join("main.glsl"), "old")?;
        fs::create_dir_all(&staging)?;
        fs::write(staging.join("main.glsl"), "new")?;
        // A folder that cannot be written to cannot have its files removed.
        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o500))?;
        if fs::remove_file(stuck.join("tex.png")).is_ok() {
            // Running as root: nothing is undeletable, so nothing to test.
            let _ = fs::remove_dir_all(&dir);
            return Ok(());
        }
        let outcome = swap_in(&staging, &target);
        // Let the scratch folder be cleaned up whatever happened.
        fs::set_permissions(
            dir.join(".scene.replaced").join("images"),
            fs::Permissions::from_mode(0o700),
        )?;
        outcome?;
        ensure!(
            fs::read_to_string(target.join("main.glsl"))? == "new",
            "the new scene is in place"
        );
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
