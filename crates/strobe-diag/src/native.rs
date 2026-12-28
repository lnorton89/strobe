// ============================================================================
// Module:       strobe_diag::native
// Description:  The only unsafe code in strobe-diag: leaf wrappers for the
//               crash handler's callback object, Windows' power request and
//               its animation setting, the display's power state, the
//               session's lock state and a mouse event that wakes a display
//               (D1167), the priority of the calling thread,
//               the error mode of a helper, the console control handler
//               of a console-less release build, and the hidden window that
//               hears the Windows session end (D1291).
//
// Dependencies: crash-handler; windows-sys (Windows); crate::console,
//               crate::display_power, crate::session_end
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
//! `PowerSettingRegisterNotification`, `WTSQuerySessionInformationW` and
//! `SendInput` find a display that is off and wake it (D1167,
//! [`crate::display_power`]). `MonitorFromPoint` and `GetMonitorInfoW` say
//! what the taskbar leaves of a monitor (D1368, [`crate::work_area`]).
//! `RegisterClassW` and the four calls after it
//! make the window that hears a shutdown (D1291, [`crate::session_end`]).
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

/// `MonitorFromPoint`, then `GetMonitorInfoW`: the part of the monitor nearest
/// `point` that the taskbar and other docked bars leave free, as left, top,
/// right and bottom in the virtual desktop's pixels (D1368).
#[cfg(windows)]
pub(crate) fn work_area(point: [i32; 2]) -> Option<[i32; 4]> {
    use windows_sys::Win32::Graphics::Gdi::MONITORINFO;
    let empty = windows_sys::Win32::Foundation::RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).ok()?,
        rcMonitor: empty,
        rcWork: empty,
        dwFlags: 0,
    };
    monitor_info(monitor_near(point), &mut info).then_some([
        info.rcWork.left,
        info.rcWork.top,
        info.rcWork.right,
        info.rcWork.bottom,
    ])
}

/// `MonitorFromPoint`: the monitor nearest `point`.
#[cfg(windows)]
fn monitor_near([x, y]: [i32; 2]) -> windows_sys::Win32::Graphics::Gdi::HMONITOR {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let point = windows_sys::Win32::Foundation::POINT { x, y };
    // SAFETY: the call takes a point by value and a documented flag, no
    // pointers, and with that flag always answers with a monitor. The handle
    // it returns is only ever given to `GetMonitorInfoW`, which refuses one
    // that has gone.
    unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) }
}

/// `GetMonitorInfoW`: fills `info` in for `monitor`; false when Windows
/// refused.
#[cfg(windows)]
fn monitor_info(
    monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR,
    info: &mut windows_sys::Win32::Graphics::Gdi::MONITORINFO,
) -> bool {
    // SAFETY: `info` is an exclusive reference to a live, aligned
    // `MONITORINFO` whose `cbSize` the only caller, `work_area`, set to that
    // struct's size, which is the call's documented contract, so it writes
    // inside it. A monitor that has gone is refused with a 0 return.
    unsafe { windows_sys::Win32::Graphics::Gdi::GetMonitorInfoW(monitor, info) != 0 }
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

/// A registration for the console display's state; dropping it ends it.
#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct DisplayRegistration(windows_sys::Win32::System::Power::HPOWERNOTIFY);

#[cfg(windows)]
impl DisplayRegistration {
    /// Registers [`display_state_changed`]. Windows calls it once with the
    /// current state and again on each change. An `Err` is the error code.
    pub(crate) fn new() -> Result<Self, u32> {
        register_display_state().map(Self)
    }
}

#[cfg(windows)]
impl Drop for DisplayRegistration {
    fn drop(&mut self) {
        unregister_display_state(self.0);
    }
}

/// `PowerSettingRegisterNotification(GUID_CONSOLE_DISPLAY_STATE)` with
/// [`display_state_changed`] as the callback.
#[cfg(windows)]
fn register_display_state() -> Result<windows_sys::Win32::System::Power::HPOWERNOTIFY, u32> {
    use windows_sys::Win32::System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, PowerSettingRegisterNotification,
    };
    use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
    use windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;
    const SUBSCRIBE: DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(display_state_changed),
        Context: std::ptr::null_mut(),
    };
    let setting = GUID_CONSOLE_DISPLAY_STATE;
    let subscribe: &'static DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS = &SUBSCRIBE;
    let mut handle: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: with DEVICE_NOTIFY_CALLBACK the recipient is documented to be a
    // pointer to DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS; `subscribe` is one, and
    // `'static`, so it outlives the registration whether or not the system
    // copies it. The callback is a `'static` function with the documented
    // signature that uses no context and touches only an atomic, so it is
    // sound on the system's own threads. `setting` is a live local the call only
    // reads, and `handle` a live, writable one it fills. A failure is a
    // non-zero return, which is checked; `handle` is used only on success.
    let code = unsafe {
        PowerSettingRegisterNotification(
            &raw const setting,
            DEVICE_NOTIFY_CALLBACK,
            std::ptr::from_ref(subscribe).cast_mut().cast(),
            &raw mut handle,
        )
    };
    if code == 0 {
        Ok(handle as HPOWERNOTIFY)
    } else {
        Err(code)
    }
}

#[cfg(windows)]
fn unregister_display_state(handle: windows_sys::Win32::System::Power::HPOWERNOTIFY) {
    use windows_sys::Win32::System::Power::PowerSettingUnregisterNotification;
    // SAFETY: `handle` came from a successful registration and is ended
    // exactly once, from its owner's `Drop`. A callback still running touches
    // only an atomic, so it needs nothing this frees.
    let _code = unsafe { PowerSettingUnregisterNotification(handle) };
}

/// The routine Windows calls, on a thread of its own, when the display's
/// state changes. It hands the value to [`crate::display_power::reported`], which
/// stores it in an atomic.
#[cfg(windows)]
extern "system" fn display_state_changed(
    _context: *const core::ffi::c_void,
    kind: u32,
    setting: *const core::ffi::c_void,
) -> u32 {
    use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
    use windows_sys::Win32::UI::WindowsAndMessaging::PBT_POWERSETTINGCHANGE;
    if kind == PBT_POWERSETTINGCHANGE
        && let Some(change) = power_setting(setting)
        && change.PowerSetting.data1 == GUID_CONSOLE_DISPLAY_STATE.data1
    {
        // The value is a little-endian DWORD of 0, 1 or 2: its first byte.
        let [state] = change.Data;
        crate::display_power::reported(state);
    }
    0
}

/// A copy of the `POWERBROADCAST_SETTING` at `setting`, or `None` for null.
#[cfg(windows)]
fn power_setting(
    setting: *const core::ffi::c_void,
) -> Option<windows_sys::Win32::System::Power::POWERBROADCAST_SETTING> {
    use windows_sys::Win32::System::Power::POWERBROADCAST_SETTING;
    // SAFETY: only `display_state_changed` calls this, with the pointer the
    // system passed it for PBT_POWERSETTINGCHANGE, documented to be a
    // POWERBROADCAST_SETTING valid for the length of the callback. The one
    // setting registered carries a DWORD, so the whole struct (24 bytes with
    // its padding) is readable. It is copied before the callback returns, and
    // null is checked by `as_ref`.
    unsafe { setting.cast::<POWERBROADCAST_SETTING>().as_ref() }.copied()
}

/// Makes the hidden window and answers its messages for the life of the
/// calling thread. `false` when Windows would not make it. A message-only
/// window is not told that the session ends, so this is an ordinary
/// top-level one that is never shown.
#[cfg(windows)]
pub(crate) fn run_session_window() -> bool {
    let name: Vec<u16> = "StrobeSessionEnd\0".encode_utf16().collect();
    if !register_session_class(&name) || !create_session_window(&name) {
        return false;
    }
    while let Some(message) = next_message() {
        dispatch(&message);
    }
    true
}

/// `RegisterClassW` for the hidden window. `name` ends in a zero.
#[cfg(windows)]
fn register_session_class(name: &[u16]) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{RegisterClassW, WNDCLASSW};
    let class = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(session_window),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: std::ptr::null_mut(),
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: `class` is a live local the call only reads; its name points at
    // `name`, which the one caller ends with a zero and which outlives the
    // call (Windows copies it); the window procedure is a `'static` function
    // with the documented signature; the null fields are documented as "none".
    // A refusal is a 0 return.
    unsafe { RegisterClassW(&raw const class) != 0 }
}

/// `CreateWindowExW` for the hidden window, 0 by 0 and never shown.
#[cfg(windows)]
fn create_session_window(name: &[u16]) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::CreateWindowExW;
    let none = std::ptr::null_mut();
    // SAFETY: `name` is a live, zero-ended string naming the class just
    // registered; it serves as the title too. The style is 0 (not visible),
    // and the parent, menu, instance and parameter are null, each documented
    // as "none". The window belongs to the calling thread, which runs its
    // messages. A refusal is a null return.
    let window = unsafe {
        CreateWindowExW(
            0,
            name.as_ptr(),
            name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            none,
            none,
            none,
            std::ptr::null(),
        )
    };
    !window.is_null()
}

/// `GetMessageW`: this thread's next message, or `None` at the end (`WM_QUIT`
/// or an error).
#[cfg(windows)]
fn next_message() -> Option<windows_sys::Win32::UI::WindowsAndMessaging::MSG> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};
    let mut message = MSG::default();
    // SAFETY: `message` is a live, writable MSG the call fills; the null
    // window means any of this thread's, and the zeros mean any message.
    let got = unsafe { GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0) };
    (got > 0).then_some(message)
}

/// `DispatchMessageW`: hands `message` to its window's procedure.
#[cfg(windows)]
fn dispatch(message: &windows_sys::Win32::UI::WindowsAndMessaging::MSG) {
    use windows_sys::Win32::UI::WindowsAndMessaging::DispatchMessageW;
    // SAFETY: `message` is a live MSG that `GetMessageW` filled on this
    // thread; the call only reads it.
    let _answer = unsafe { DispatchMessageW(std::ptr::from_ref(message)) };
}

/// The hidden window's procedure: [`crate::session_end::answer`]s what it
/// knows and leaves the rest to Windows.
#[cfg(windows)]
extern "system" fn session_window(
    window: windows_sys::Win32::Foundation::HWND,
    message: u32,
    first: windows_sys::Win32::Foundation::WPARAM,
    second: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    crate::session_end::answer(message, first)
        .unwrap_or_else(|| default_answer(window, message, first, second))
}

/// `DefWindowProcW`: Windows' own answer to a message.
#[cfg(windows)]
fn default_answer(
    window: windows_sys::Win32::Foundation::HWND,
    message: u32,
    first: windows_sys::Win32::Foundation::WPARAM,
    second: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW;
    // SAFETY: only `session_window` calls this, with the four arguments
    // Windows gave it, unchanged, on the thread that owns the window.
    unsafe { DefWindowProcW(window, message, first, second) }
}

/// `GetSystemMetrics(SM_REMOTESESSION)`: whether this session is being shown
/// over Remote Desktop.
#[cfg(windows)]
pub(crate) fn is_remote_session() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    // SAFETY: the call takes a documented index and no pointers, and has no
    // precondition; it returns 0 for a session on the console.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

/// Memory the session query returned, freed when dropped.
#[cfg(windows)]
struct SessionInfo {
    buffer: windows_sys::core::PWSTR,
    bytes: u32,
}

#[cfg(windows)]
impl Drop for SessionInfo {
    fn drop(&mut self) {
        free_session_info(self.buffer);
    }
}

/// Whether this process's session is the active one, and whether it is
/// locked (`None` when Windows does not know). `None` when it would not say
/// anything.
#[cfg(windows)]
pub(crate) fn session_state() -> Option<(bool, Option<bool>)> {
    use windows_sys::Win32::System::RemoteDesktop::{
        WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSActive,
    };
    let level = session_level1(&session_info(&query_session()?)?);
    let locked = match level.SessionFlags.cast_unsigned() {
        WTS_SESSIONSTATE_LOCK => Some(true),
        WTS_SESSIONSTATE_UNLOCK => Some(false),
        _ => None,
    };
    Some((level.SessionState == WTSActive, locked))
}

/// `WTSQuerySessionInformationW(WTSSessionInfoEx)` on this session.
#[cfg(windows)]
fn query_session() -> Option<SessionInfo> {
    use windows_sys::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSQuerySessionInformationW,
        WTSSessionInfoEx,
    };
    let mut buffer: windows_sys::core::PWSTR = std::ptr::null_mut();
    let mut bytes: u32 = 0;
    // SAFETY: the two out-pointers are live, aligned, writable locals nothing
    // else references; the server and session are the documented "this one"
    // constants. A failure is a 0 return, which is checked before `buffer` is
    // used. On success the buffer is ours to free, which `SessionInfo` does.
    let ok = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &raw mut buffer,
            &raw mut bytes,
        )
    };
    (ok != 0 && !buffer.is_null()).then_some(SessionInfo { buffer, bytes })
}

/// A copy of the `WTSINFOEXW` in `info`, or `None` if it is too short.
#[cfg(windows)]
fn session_info(
    info: &SessionInfo,
) -> Option<windows_sys::Win32::System::RemoteDesktop::WTSINFOEXW> {
    use windows_sys::Win32::System::RemoteDesktop::WTSINFOEXW;
    if (info.bytes as usize) < std::mem::size_of::<WTSINFOEXW>() {
        return None;
    }
    // SAFETY: `info` owns a non-null buffer of `bytes` readable bytes from a
    // WTSSessionInfoEx query, documented to hold a WTSINFOEXW, and the length
    // was just checked. The type is integers and UTF-16 arrays, for which any
    // bytes are valid; the read makes no assumption about alignment.
    Some(unsafe { info.buffer.cast::<WTSINFOEXW>().read_unaligned() })
}

/// The level 1 record of a `WTSINFOEXW`.
#[cfg(windows)]
fn session_level1(
    info: &windows_sys::Win32::System::RemoteDesktop::WTSINFOEXW,
) -> windows_sys::Win32::System::RemoteDesktop::WTSINFOEX_LEVEL1_W {
    // SAFETY: the union has this one member, made of integers and arrays of
    // integers, so any bytes are a valid value of it.
    unsafe { info.Data.WTSInfoExLevel1 }
}

#[cfg(windows)]
fn free_session_info(buffer: windows_sys::core::PWSTR) {
    use windows_sys::Win32::System::RemoteDesktop::WTSFreeMemory;
    // SAFETY: `buffer` came from a successful WTSQuerySessionInformationW and
    // is freed exactly once, from its owner's `Drop`; nothing reads it after.
    unsafe { WTSFreeMemory(buffer.cast()) };
}

/// Sends relative mouse `moves` as one batch of input, with no buttons.
/// Whether Windows took all of them.
#[cfg(windows)]
pub(crate) fn send_mouse_moves(moves: &[(i32, i32)]) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    let inputs: Vec<INPUT> = moves
        .iter()
        .map(|&(dx, dy)| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect();
    send_input(&inputs) as usize == inputs.len()
}

/// `SendInput(inputs)`: how many events were inserted.
#[cfg(windows)]
fn send_input(inputs: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT]) -> u32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, SendInput};
    let (Ok(count), Ok(size)) = (
        u32::try_from(inputs.len()),
        i32::try_from(std::mem::size_of::<INPUT>()),
    ) else {
        return 0;
    };
    // SAFETY: the pointer and count describe the live slice `inputs`, which
    // the call only reads, and `size` is the size of its element, as the
    // contract asks. Its one caller fills in the mouse member that the type
    // field names. A refusal is a count of 0, which the caller reads.
    unsafe { SendInput(count, inputs.as_ptr(), size) }
}
