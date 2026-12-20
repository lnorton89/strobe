// ============================================================================
// Module:       strobe_diag::native
// Description:  The only unsafe code in strobe-diag: leaf wrappers for the
//               crash handler's callback object, Windows' power request and
//               its animation setting, the priority of the calling thread,
//               the error mode of a helper, and the console control handler
//               of a console-less release build.
//
// Dependencies: crash-handler; windows-sys (Windows); crate::console
// ============================================================================

//! The native unsafe leaves.
//!
//! `crash-handler` exposes exactly one unsafe entry point that this crate
//! needs: `make_crash_event`, which turns a closure into the object that
//! the signal handler (Linux/macOS) or exception filter (Windows) calls.
//! Attaching that object to the process, [`crash_handler::CrashHandler::attach`],
//! is a safe function, and so is everything else in [`crate::crash`].
//!
//! On Windows, `SetThreadExecutionState` is another (D556): how a
//! fullscreen show keeps the system and display awake ([`crate::power`]).
//! `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` is the third (D715):
//! whether the person asked Windows for less motion
//! ([`crate::accessibility`]).
//!
//! This file follows the same leaf rules as `strobe-gfx/src/gl/`: one
//! named, private-to-the-crate, **safe** function per unsafe operation;
//! the block holds that one call and nothing else; the `SAFETY` comment
//! states the real reasoning. `strobe_conventions::unsafe_boundary`
//! allows unsafe in this file and in the GL module and nowhere else.

use crash_handler::{CrashContext, CrashEvent, CrashEventResult};

/// Wraps `on_crash` as the object `CrashHandler::attach` takes.
///
/// The closure is invoked in a compromised context: on a signal handler's
/// alternate stack on Unix, inside an exception filter on Windows, after
/// the process has already violated some invariant. Callers must keep it
/// to work that cannot deadlock or depend on state the crash may have
/// corrupted.
pub(crate) fn crash_event<F>(on_crash: F) -> Box<dyn CrashEvent>
where
    F: Fn(&CrashContext) -> CrashEventResult + Send + Sync + 'static,
{
    // SAFETY: `make_crash_event` is unsafe only because the closure runs
    // in a compromised context, where calling non-async-signal-safe
    // functions or taking locks the crashed thread holds can deadlock or
    // misbehave. Its sole caller, `crash::start_monitor`, passes a closure
    // that takes no lock without `try_lock`, allocates nothing (its notes
    // are formatted into a buffer reserved at start-up, R-04), does its I/O
    // on two already-connected local sockets (the dump request waits for
    // the monitor's acknowledgement; the notes are sent without a reply)
    // plus a log flush that polls until a timeout, and never unwinds (see
    // `crash::on_crash`). The function itself
    // has no other preconditions: the closure is `Send + Sync + 'static`
    // by its bounds, so it may be called from any thread for the life of
    // the process.
    unsafe { crash_handler::make_crash_event(on_crash) }
}

/// `SetThreadExecutionState(flags)`: sets the calling thread's power
/// requirements and returns the previous ones, or 0 when Windows refused.
#[cfg(windows)]
pub(crate) fn set_thread_execution_state(flags: u32) -> u32 {
    // SAFETY: the function takes a flags value and no pointers, so it has
    // no memory-safety precondition: an invalid combination is refused with
    // a 0 return, which the caller checks. It changes only this thread's
    // power request, which the system drops when the thread exits.
    unsafe { windows_sys::Win32::System::Power::SetThreadExecutionState(flags) }
}

/// `GetCurrentThread()`: a pseudo-handle for the calling thread, valid only
/// on it and needing no `CloseHandle`.
#[cfg(windows)]
fn current_thread() -> *mut core::ffi::c_void {
    // SAFETY: the function takes no arguments and returns a pseudo-handle
    // that always means the calling thread; it cannot fail.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThread() }
}

/// `SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL)`:
/// whether Windows accepted the change for the calling thread.
#[cfg(windows)]
pub(crate) fn lower_current_thread_priority() -> bool {
    use windows_sys::Win32::System::Threading::{SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    let thread = current_thread();
    // SAFETY: `thread` is the calling thread's pseudo-handle, which has the
    // access `SetThreadPriority` needs; the priority is a documented constant.
    // A refusal is a 0 return, which the caller reads.
    unsafe { SetThreadPriority(thread, THREAD_PRIORITY_BELOW_NORMAL) != 0 }
}

/// `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)`: whether Windows'
/// "Show animations in Windows" (Settings, Accessibility, Visual effects)
/// is on, or `None` when Windows refused the call.
#[cfg(windows)]
pub(crate) fn client_area_animation() -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut on: windows_sys::core::BOOL = 0;
    // SAFETY: for SPI_GETCLIENTAREAANIMATION the documented contract is
    // that `pvParam` points to one BOOL the call writes, `uiParam` is 0 and
    // no update flags are passed. `on` is a live, aligned, writable `BOOL`
    // on this stack frame for the whole call, and nothing else holds a
    // reference to it. A failure is a 0 return, which the caller checks;
    // `on` is only read after a success.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    (ok != 0).then_some(on != 0)
}

/// `GetProcessMemoryInfo` on this process: the working set and the private
/// bytes (the commit charge), or `None` when Windows refused the call.
#[cfg(windows)]
pub(crate) fn process_memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>()).ok()?,
        ..PROCESS_MEMORY_COUNTERS_EX::default()
    };
    // SAFETY: `GetCurrentProcess` returns the pseudo-handle for this
    // process, which needs no closing and is valid for the call. The
    // documented contract of `GetProcessMemoryInfo` is that `ppsmemCounters`
    // points to a writable `PROCESS_MEMORY_COUNTERS` (the `_EX` struct
    // begins with one) of `cb` bytes, and `counters` is exactly that: live,
    // aligned, on this stack frame, `cb` set to its size, referenced by
    // nothing else. A failure is a 0 return, which is checked; the struct is
    // read only after a success.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    };
    (ok != 0).then_some((counters.WorkingSetSize as u64, counters.PrivateUsage as u64))
}

/// `GetProcessHandleCount` on this process, or `None` when Windows refused.
#[cfg(windows)]
pub(crate) fn process_handle_count() -> Option<u32> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut count: u32 = 0;
    // SAFETY: `GetCurrentProcess` is the always-valid pseudo-handle. The
    // second argument must point to one writable `u32` the call fills, and
    // `count` is a live, aligned local nothing else references. A failure is
    // a 0 return, which is checked; `count` is read only after a success.
    let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut count) };
    (ok != 0).then_some(count)
}

/// `SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX |
/// SEM_NOOPENFILEERRORBOX)`: this process's faults end it quietly, with no
/// Windows Error Reporting window and no "insert a disk" box. A helper that
/// crashes in a driver must not leave a report window (and the process
/// behind it) waiting for a click nobody will make.
#[cfg(windows)]
pub(crate) fn quiet_error_mode() {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
    };
    // SAFETY: the function takes a flags value and no pointers, so it has no
    // memory-safety precondition. It changes only this process's error mode
    // (which the caller wants: no fault boxes), and the previous mode it
    // returns is not needed.
    let _previous = unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX)
    };
}

/// `TerminateProcess` on this process: ends it at once, without running
/// DLL detach routines or destructors, which is the point when the main
/// thread is stuck inside a driver and an ordinary exit would wait on it
/// (R-07, D983). Returns only when Windows refused.
#[cfg(windows)]
pub(crate) fn terminate_this_process(code: u32) {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    // SAFETY: `GetCurrentProcess` returns the always-valid pseudo-handle for
    // this process, which has PROCESS_TERMINATE access to itself. The call
    // takes a handle and an exit code and no pointers, so it has no
    // memory-safety precondition; a refusal is a 0 return, which the caller
    // handles by falling back to an ordinary exit.
    let _refused = unsafe { TerminateProcess(GetCurrentProcess(), code) };
}

/// A handle to another process that can be waited on, closed when dropped.
#[cfg(windows)]
pub(crate) struct ProcessWait(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl ProcessWait {
    /// Opens process `pid` for waiting. `None` when there is no such
    /// process (it has already ended) or it cannot be opened.
    pub(crate) fn open(pid: u32) -> Option<Self> {
        let handle = open_process_for_wait(pid);
        (!handle.is_null()).then_some(Self(handle))
    }

    /// Waits up to `milliseconds` for the process to end; `true` if it did.
    pub(crate) fn wait(&self, milliseconds: u32) -> bool {
        wait_on_handle(self.0, milliseconds)
    }
}

#[cfg(windows)]
impl Drop for ProcessWait {
    fn drop(&mut self) {
        close_handle(self.0);
    }
}

#[cfg(windows)]
fn open_process_for_wait(pid: u32) -> windows_sys::Win32::Foundation::HANDLE {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
    // SAFETY: the call takes an access mask, a flag and an id, no pointers.
    // A process that is gone or cannot be opened gives a null handle, which
    // the caller checks before use.
    unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }
}

#[cfg(windows)]
fn wait_on_handle(handle: windows_sys::Win32::Foundation::HANDLE, milliseconds: u32) -> bool {
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    // SAFETY: `handle` is a live process handle opened with the SYNCHRONIZE
    // right (it is owned by a `ProcessWait` that outlives this call); the
    // call has no pointer arguments.
    unsafe { WaitForSingleObject(handle, milliseconds) == WAIT_OBJECT_0 }
}

#[cfg(windows)]
fn close_handle(handle: windows_sys::Win32::Foundation::HANDLE) {
    use windows_sys::Win32::Foundation::CloseHandle;
    // SAFETY: `handle` was opened by `open_process_for_wait` and is closed
    // exactly once, from the owner's `Drop`; it is not used afterwards.
    let _closed = unsafe { CloseHandle(handle) };
}

/// `GetConsoleProcessList`: whether this process is attached to a console
/// (a debug build is a console program; a release build normally is not).
#[cfg(windows)]
pub(crate) fn has_console() -> bool {
    use windows_sys::Win32::System::Console::GetConsoleProcessList;
    let mut ids = [0_u32; 1];
    // SAFETY: the documented contract is a pointer to `count` writable
    // `u32`s and that count; `ids` is a live, aligned array of exactly one on
    // this stack frame, and the call is told so. It returns the number of
    // processes on the console, or 0 when this process has none (or the
    // buffer is too small to say, which still means it has one, so the
    // caller treats any non-zero as attached); the array is never read.
    unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 1) != 0 }
}

/// `AttachConsole(ATTACH_PARENT_PROCESS)`: joins the console of the process
/// that started this one. `false` when there is none (started from
/// Explorer, a service or a scheduler) or this process has a console
/// already; the caller reads `std::io::Error::last_os_error()` to tell.
#[cfg(windows)]
pub(crate) fn attach_parent_console() -> bool {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: the call takes a process id (a documented constant here) and
    // no pointers, so it has no memory-safety precondition. It only changes
    // which console this process is attached to; a refusal is a 0 return.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

/// The routine Windows calls, on a thread of its own, for a console control
/// event. It is safe code: it only hands the event to
/// [`crate::console::control_event`], which sets a flag.
#[cfg(windows)]
extern "system" fn console_control(kind: u32) -> windows_sys::core::BOOL {
    windows_sys::core::BOOL::from(crate::console::control_event(kind))
}

/// `SetConsoleCtrlHandler(console_control, TRUE)`: adds the routine to this
/// process's handlers. `false` when Windows refused.
#[cfg(windows)]
pub(crate) fn add_console_control_handler() -> bool {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: `console_control` is a `'static` function with the signature
    // the call documents (`PHANDLER_ROUTINE`), it takes only a plain `u32`
    // and touches only an atomic, so it is sound to run on any thread for
    // the life of the process. The second argument is a plain flag; a
    // refusal is a 0 return, which the caller reads.
    unsafe { SetConsoleCtrlHandler(Some(console_control), 1) != 0 }
}

/// `SetStdHandle(which, handle)`: makes `handle` this process's standard
/// output (`true`) or standard error (`false`). `handle` must stay open for
/// the life of the process, which the caller guarantees by leaking it.
#[cfg(windows)]
pub(crate) fn set_std_handle(output: bool, handle: std::os::windows::io::RawHandle) -> bool {
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    let which = if output {
        STD_OUTPUT_HANDLE
    } else {
        STD_ERROR_HANDLE
    };
    // SAFETY: `which` is one of the two documented constants and `handle` is
    // a live handle the caller opened and never closes (it was turned into a
    // raw handle with `into_raw_handle`), so later writes through it stay
    // valid. The call itself dereferences nothing; a refusal is a 0 return.
    unsafe { SetStdHandle(which, handle) != 0 }
}
