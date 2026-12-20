// ============================================================================
// Module:       strobe_diag::threads
// Description:  Lowering the calling thread's priority, for background work
//               (a picture decoder) that must not starve the render thread.
//
// Dependencies: crate::native (Windows' SetThreadPriority)
// ============================================================================

//! Background threads that stay out of the render thread's way.
//!
//! [`lower_current_priority`] puts the calling thread one step below normal
//! on Windows, so a long decode on an old laptop yields the core to the frame
//! loop and the graphics driver's own worker threads (G-10). Elsewhere it
//! does nothing and says so.

/// Lowers the calling thread to below-normal priority. Returns whether the
/// system did it: `false` off Windows or when Windows refused.
pub fn lower_current_priority() -> bool {
    #[cfg(windows)]
    {
        crate::native::lower_current_thread_priority()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_thread_can_lower_itself_without_affecting_this_one() -> anyhow::Result<()> {
        let lowered = std::thread::spawn(lower_current_priority).join();
        let lowered = lowered.map_err(|_| anyhow::anyhow!("the worker panicked"))?;
        assert_eq!(
            lowered,
            cfg!(windows),
            "Windows takes the change on a thread's own handle; elsewhere there is no change"
        );
        Ok(())
    }
}
