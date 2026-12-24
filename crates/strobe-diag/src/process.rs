// ============================================================================
// Module:       strobe_diag::process
// Description:  This process's memory and handle counts, sampled once a
//               minute for the perf line, so a leak shows in the log alone.
//
// Dependencies: strobe_diag::native (Windows' GetProcessMemoryInfo and
//               GetProcessHandleCount), /proc/self (Linux)
// ============================================================================

//! Process memory and handles (R-16).
//!
//! A slow leak in a four-hour show (a texture, a handle, a thread) was only
//! visible from outside the process. [`sample`] reads the working set, the
//! private bytes and the open handle count (descriptors on Linux) and
//! [`Sample::describe`] writes them as the tail of the `perf:` line. It is
//! called once a minute, never per frame, and does no more than one system
//! call or one small file read each.
//!
//! macOS has no reader yet: [`sample`] says `None` and the line has no
//! memory part.

/// Makes this process's faults end it quietly: no Windows Error Reporting
/// window, no critical-error box (Windows; nothing elsewhere). For a helper
/// that is run by something that waits for it, such as the probes of
/// `--diagnose`: a crash in a GPU driver there must end the process, not
/// leave a window waiting for a click on a machine nobody sits at.
pub fn quiet_faults() {
    #[cfg(windows)]
    crate::native::quiet_error_mode();
}

/// Starts `command` without a console window. The release build has no
/// console, so a console program it starts (PowerShell, `taskkill`) gets a
/// window of its own, which flashes over the show even when its output is
/// thrown away. `-WindowStyle Hidden` hides PowerShell's only after it has
/// been drawn. Nothing elsewhere.
pub fn no_console(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        /// `CREATE_NO_WINDOW`.
        const FLAGS: u32 = 0x0800_0000;
        command.creation_flags(FLAGS);
    }
    command
}

/// Memory and handles at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// Resident bytes (the working set).
    pub working_set: u64,
    /// Bytes this process alone holds (private bytes, commit charge).
    pub private_bytes: u64,
    /// Open handles (descriptors on Linux), when known.
    pub handles: Option<u32>,
}

impl Sample {
    /// ` mem: working set 412 MiB, private 380 MiB, 391 handles`, for the
    /// end of the perf line (it starts with a separator).
    pub fn describe(&self) -> String {
        let mut text = format!(
            ", mem: working set {}, private {}",
            crate::system::format_bytes(self.working_set),
            crate::system::format_bytes(self.private_bytes)
        );
        if let Some(handles) = self.handles {
            text.push_str(&format!(", {handles} handles"));
        }
        text
    }
}

/// This process's memory and handles now, or `None` where they cannot be
/// read.
pub fn sample() -> Option<Sample> {
    sample_here()
}

#[cfg(windows)]
fn sample_here() -> Option<Sample> {
    let (working_set, private_bytes) = crate::native::process_memory()?;
    Some(Sample {
        working_set,
        private_bytes,
        handles: crate::native::process_handle_count(),
    })
}

#[cfg(target_os = "linux")]
fn sample_here() -> Option<Sample> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let (working_set, private_bytes) = parse_statm(&statm, 4096)?;
    let handles = std::fs::read_dir("/proc/self/fd")
        .ok()
        .and_then(|entries| u32::try_from(entries.count()).ok());
    Some(Sample {
        working_set,
        private_bytes,
        handles,
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn sample_here() -> Option<Sample> {
    None
}

/// `/proc/self/statm`: pages of `size resident shared text lib data dt`.
/// The working set is `resident`; the private bytes are `data` (the
/// writable, not shared part).
#[cfg(any(target_os = "linux", test))]
fn parse_statm(text: &str, page: u64) -> Option<(u64, u64)> {
    let mut fields = text
        .split_whitespace()
        .map(|field| field.parse::<u64>().ok());
    let resident = fields.nth(1)??;
    let data = fields.nth(3)??;
    Some((resident.checked_mul(page)?, data.checked_mul(page)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn the_sample_reads_as_the_end_of_a_perf_line() -> Result<()> {
        let text = Sample {
            working_set: 412 * 1024 * 1024,
            private_bytes: 380 * 1024 * 1024,
            handles: Some(391),
        }
        .describe();
        assert_eq!(
            text, ", mem: working set 412 MiB, private 380 MiB, 391 handles",
            "the format the log is read by"
        );
        let bare = Sample {
            working_set: 2 * 1024 * 1024 * 1024,
            private_bytes: 1024 * 1024 * 1024,
            handles: None,
        }
        .describe();
        assert_eq!(
            bare, ", mem: working set 2.0 GiB, private 1.0 GiB",
            "no handle count, no handles"
        );
        Ok(())
    }

    #[test]
    fn statm_gives_resident_and_data_pages_in_bytes() -> Result<()> {
        assert_eq!(
            parse_statm("1000 250 80 10 0 400 0\n", 4096),
            Some((250 * 4096, 400 * 4096)),
            "resident is the second field and data the sixth"
        );
        assert_eq!(parse_statm("garbage", 4096), None, "not numbers");
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_process_has_a_working_set_and_handles() -> Result<()> {
        let now = sample();
        assert!(
            now.is_some_and(
                |sample| sample.working_set > 0 && sample.handles.is_some_and(|n| n > 0)
            ),
            "sampled: {now:?}"
        );
        Ok(())
    }
}
