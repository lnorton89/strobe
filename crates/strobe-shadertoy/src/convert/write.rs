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

use super::Converted;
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
