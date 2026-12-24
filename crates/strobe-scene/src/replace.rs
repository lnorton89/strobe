// ============================================================================
// Module:       strobe_scene::replace
// Description:  Putting a finished file in the place of an old one, past a
//               program that has the old one open for a moment.
//
// Dependencies: std::fs
// ============================================================================

//! The rename that ends an atomic save (D1290).
//!
//! Every save writes a file beside the old one and renames it into place.
//! On Windows that rename fails while another program has the old file open
//! without sharing it for deletion: a virus scanner or a search indexer
//! reading what was just written, OneDrive uploading it, a backup. They let
//! go in milliseconds, and until they do the save used to fail outright: a
//! setting changed at that moment was lost, and a preset or a scene edit had
//! to be saved again.

use std::path::Path;
use std::time::{Duration, Instant};

/// How long a save the operator is waiting for keeps trying: long enough for
/// a scanner, short enough that a frame is late and not a show stopped.
pub const BRIEF: Duration = Duration::from_millis(200);

/// Windows' `ERROR_ACCESS_DENIED`, `ERROR_SHARING_VIOLATION` and
/// `ERROR_LOCK_VIOLATION`: what a rename over an open file answers.
const HELD: [i32; 3] = [5, 32, 33];

/// Renames `temporary` over `path`, trying again for up to `patience` while
/// Windows says that `path` is in use. Any other failure, a folder in the
/// file's place and a file marked read-only are returned at once.
///
/// # Errors
///
/// The rename's own error. `temporary` is then still there.
pub fn replace(temporary: &Path, path: &Path, patience: Duration) -> std::io::Result<()> {
    /// The wait between two tries.
    const WAIT: Duration = Duration::from_millis(20);
    let deadline = Instant::now() + patience;
    loop {
        let result = std::fs::rename(temporary, path);
        let held = result.as_ref().is_err_and(|error| {
            cfg!(windows)
                && error
                    .raw_os_error()
                    .is_some_and(|code| HELD.contains(&code))
        });
        if !held || path.is_dir() {
            return result;
        }
        if std::fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the file is marked read-only (Properties in Explorer)",
            ));
        }
        if Instant::now() >= deadline {
            return result;
        }
        std::thread::sleep(WAIT);
    }
}

/// Copies the file `from` to `to`, its bytes only. `std::fs::copy` takes the
/// read-only mark along, so a scene copied from a disc, a USB stick or some
/// archives could then not be tagged, edited or given a thumbnail (D1290).
///
/// # Errors
///
/// The first read or write that fails.
pub fn copy_bytes(from: &Path, to: &Path) -> std::io::Result<u64> {
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::File::create(to)?;
    std::io::copy(&mut source, &mut target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn scratch(name: &str) -> Result<std::path::PathBuf> {
        let dir =
            std::env::temp_dir().join(format!("strobe-replace-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn a_new_file_takes_the_old_ones_place_and_a_folder_is_refused_at_once() -> Result<()> {
        let dir = scratch("plain")?;
        let (new, old) = (dir.join("new, #1"), dir.join("\u{e9}t\u{e9} 100%.json"));
        std::fs::write(&new, "new")?;
        std::fs::write(&old, "old")?;
        replace(&new, &old, BRIEF)?;
        assert_eq!(std::fs::read_to_string(&old)?, "new", "replaced");
        assert!(!new.exists(), "and the temporary file is gone");

        std::fs::write(&new, "newer")?;
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("inside"))?;
        let began = Instant::now();
        assert!(
            replace(&new, &folder, Duration::from_secs(30)).is_err(),
            "no file goes in a folder's place"
        );
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "and nobody waits for that to change"
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_program_is_reading_is_replaced_once_it_lets_go() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = scratch("held")?;
        let (new, old) = (dir.join("new"), dir.join("old"));
        std::fs::write(&new, "new")?;
        std::fs::write(&old, "old")?;
        // FILE_SHARE_READ alone, as a scanner opens it.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&old)?;
        assert!(
            replace(&new, &old, Duration::ZERO).is_err(),
            "one try fails: this is the fault"
        );
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            drop(held);
        });
        let result = replace(&new, &old, Duration::from_secs(10));
        reader
            .join()
            .map_err(|_| anyhow::anyhow!("the reader died"))?;
        result?;
        assert_eq!(std::fs::read_to_string(&old)?, "new", "replaced after it");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_file_is_left_alone_and_the_reason_said() -> Result<()> {
        // What a file copied from a disc is, and what a person marks on purpose.
        let dir = scratch("read-only")?;
        let (new, old) = (dir.join("new"), dir.join("old"));
        std::fs::write(&new, "new")?;
        std::fs::write(&old, "old")?;
        let writable = std::fs::metadata(&old)?.permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&old, locked)?;
        let began = Instant::now();
        let refused = replace(&new, &old, Duration::from_secs(30));
        let text = std::fs::read_to_string(&old)?;
        std::fs::set_permissions(&old, writable)?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(text, "old", "untouched");
        assert!(
            refused.is_err_and(|error| error.to_string().contains("read-only")),
            "\"Access is denied\" does not say what to do"
        );
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "nor is it waited for"
        );
        Ok(())
    }
}
