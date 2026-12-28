//! Reads of the machine: CPU usage, window list, screen state.

use super::*;

/// The cumulative counters of one process, read with proc_pid_rusage(RUSAGE_INFO_V4).
#[derive(Clone, Copy, Debug)]
pub(super) struct Usage {
    /// User plus system time, in mach absolute units.
    pub(super) cpu_units: u64,
    /// Package idle and interrupt wakeups.
    pub(super) wakeups: u64,
    pub(super) instructions: u64,
    /// Billed energy, in nanojoules.
    pub(super) energy_nj: u64,
    /// The physical footprint that Activity Monitor shows, in bytes.
    pub(super) footprint: u64,
}

#[cfg(target_os = "macos")]
pub(super) fn read_usage(pid: i32) -> Result<Usage> {
    let mut raw = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: proc_pid_rusage writes one rusage_info_v4 into the buffer when it returns 0.
    let result =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, raw.as_mut_ptr().cast()) };
    ensure!(
        result == 0,
        "proc_pid_rusage({pid}) failed: {}",
        io::Error::last_os_error()
    );
    // SAFETY: the call returned 0 above, so every field is written.
    let raw = unsafe { raw.assume_init() };
    Ok(Usage {
        cpu_units: raw.ri_user_time.saturating_add(raw.ri_system_time),
        wakeups: raw.ri_pkg_idle_wkups.saturating_add(raw.ri_interrupt_wkups),
        instructions: raw.ri_instructions,
        energy_nj: raw.ri_billed_energy,
        footprint: raw.ri_phys_footprint,
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn read_usage(_pid: i32) -> Result<Usage> {
    anyhow::bail!("the comparison measures macOS apps only")
}

#[cfg(target_os = "macos")]
#[repr(C)]
pub(super) struct Timebase {
    pub(super) numer: u32,
    pub(super) denom: u32,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

/// The mach timebase: units * numer / denom is nanoseconds.
#[cfg(target_os = "macos")]
pub(super) fn timebase() -> Result<(u32, u32)> {
    let mut base = Timebase { numer: 0, denom: 0 };
    // SAFETY: mach_timebase_info writes two u32 into the struct it is given.
    let result = unsafe { mach_timebase_info(&mut base) };
    ensure!(result == 0 && base.denom != 0, "mach_timebase_info failed");
    Ok((base.numer, base.denom))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn timebase() -> Result<(u32, u32)> {
    anyhow::bail!("the comparison measures macOS apps only")
}

/// The CPU seconds of a process, as ps reports them (one-second resolution).
pub(super) fn ps_cpu_seconds(pid: i32) -> Result<f64> {
    let out = Command::new("ps")
        .args(["-o", "cputime=", "-p", &pid.to_string()])
        .output()
        .context("starting ps")?;
    parse_cputime(String::from_utf8_lossy(&out.stdout).trim())
}

pub(super) fn window_server_pid() -> Result<i32> {
    let out = Command::new("pgrep")
        .args(["-x", "WindowServer"])
        .output()
        .context("starting pgrep")?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .context("WindowServer is not running")?
        .trim()
        .parse()
        .context("the WindowServer pid")
}

/// The pid of the frontmost process, from System Events.
pub(super) fn frontmost_pid() -> Result<i32> {
    let out = Command::new("osascript")
        .args([
            "-e",
            "tell application \"System Events\" to get unix id of first process whose frontmost is true",
        ])
        .output()
        .context("starting osascript")?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .context("the frontmost pid")
}

/// Whether a window of the pid is on screen: a minimized or hidden window is not.
#[cfg(target_os = "macos")]
pub(super) fn window_on_screen(pid: i32) -> Result<bool> {
    Ok(owns_window_on_screen(&window_list::list()?, pid))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn window_on_screen(_pid: i32) -> Result<bool> {
    anyhow::bail!("the comparison measures macOS apps only")
}

/// Whether the main display sleeps.
#[cfg(target_os = "macos")]
pub(super) fn display_asleep() -> bool {
    window_list::display_asleep()
}

#[cfg(not(target_os = "macos"))]
pub(super) fn display_asleep() -> bool {
    false
}

/// Whether the login session's screen is locked.
#[cfg(target_os = "macos")]
pub(super) fn screen_locked() -> bool {
    window_list::screen_locked()
}

#[cfg(not(target_os = "macos"))]
pub(super) fn screen_locked() -> bool {
    false
}

/// Whether one of the windows is on screen and belongs to the pid.
#[cfg(any(target_os = "macos", test))]
pub(super) fn owns_window_on_screen(windows: &[(i32, bool)], pid: i32) -> bool {
    windows.iter().any(|&(owner, shown)| owner == pid && shown)
}

/// The windows on screen, read with CGWindowListCopyWindowInfo: the owner pid and the on-screen flag of each.
#[cfg(target_os = "macos")]
mod window_list {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;

    use anyhow::{Result, ensure};

    /// A CoreFoundation object reference.
    type Ref = *const c_void;

    /// kCFStringEncodingUTF8.
    const UTF8: u32 = 0x0800_0100;
    /// kCFNumberSInt32Type.
    const SINT32: i32 = 3;
    /// kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements.
    const ON_SCREEN_ONLY: u32 = 1 | (1 << 4);
    /// kCGNullWindowID: all windows.
    const NULL_WINDOW: u32 = 0;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> Ref;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsAsleep(display: u32) -> u32;
        fn CGSessionCopyCurrentDictionary() -> Ref;
    }

    /// Whether the main display sleeps: a sleeping display stops the frames, so the run measures no drawing.
    pub fn display_asleep() -> bool {
        // SAFETY: both calls take plain values and return plain values.
        unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 }
    }

    /// Whether the screen is locked: a run behind the lock screen is not a visible one.
    pub fn screen_locked() -> bool {
        // SAFETY: the call takes no arguments and returns a retained dictionary or null.
        let session = unsafe { CGSessionCopyCurrentDictionary() };
        if session.is_null() {
            return false;
        }
        let locked = key(c"CGSSessionScreenIsLocked").is_ok_and(|locked_key| {
            // SAFETY: session is a live dictionary and locked_key a live CFString; the value is borrowed.
            let value = unsafe { CFDictionaryGetValue(session, locked_key) };
            // SAFETY: the key holds a CFBoolean when present.
            let locked = !value.is_null() && unsafe { CFBooleanGetValue(value) } != 0;
            release(locked_key);
            locked
        });
        release(session);
        locked
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(alloc: Ref, text: *const c_char, encoding: u32) -> Ref;
        fn CFArrayGetCount(array: Ref) -> isize;
        fn CFArrayGetValueAtIndex(array: Ref, index: isize) -> Ref;
        fn CFDictionaryGetValue(dict: Ref, key: Ref) -> Ref;
        fn CFNumberGetValue(number: Ref, kind: i32, out: *mut c_void) -> u8;
        fn CFBooleanGetValue(boolean: Ref) -> u8;
        fn CFRelease(value: Ref);
    }

    /// The owner pid and the on-screen flag of every window the list holds.
    pub fn list() -> Result<Vec<(i32, bool)>> {
        let owner = key(c"kCGWindowOwnerPID")?;
        let shown = key(c"kCGWindowIsOnscreen");
        let windows = shown.and_then(|shown_key| {
            let found = read(owner, shown_key);
            release(shown_key);
            found
        });
        release(owner);
        windows
    }

    /// Creates a CFString key. The caller releases it.
    fn key(text: &CStr) -> Result<Ref> {
        // SAFETY: the call copies the NUL-terminated UTF-8 text and returns a new reference or null.
        let made = unsafe { CFStringCreateWithCString(ptr::null(), text.as_ptr(), UTF8) };
        ensure!(!made.is_null(), "CFStringCreateWithCString failed");
        Ok(made)
    }

    /// Releases a reference that this module created.
    fn release(value: Ref) {
        // SAFETY: value is a reference this module owns and releases once.
        unsafe { CFRelease(value) };
    }

    /// Reads the window list. The array is released here; the dictionary values are borrowed.
    fn read(owner: Ref, shown: Ref) -> Result<Vec<(i32, bool)>> {
        // SAFETY: the option and window id are plain values; the call returns a retained array or null.
        let array = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY, NULL_WINDOW) };
        ensure!(!array.is_null(), "CGWindowListCopyWindowInfo failed");
        let mut windows = Vec::new();
        // SAFETY: array is a live CFArray.
        let count = unsafe { CFArrayGetCount(array) };
        for index in 0..count {
            // SAFETY: index is below the count, so the array holds a dictionary at it.
            let dict = unsafe { CFArrayGetValueAtIndex(array, index) };
            // SAFETY: dict is a live dictionary and both keys are live CFStrings.
            let (pid_ref, shown_ref) = unsafe {
                (
                    CFDictionaryGetValue(dict, owner),
                    CFDictionaryGetValue(dict, shown),
                )
            };
            if pid_ref.is_null() || shown_ref.is_null() {
                continue;
            }
            let mut pid: i32 = 0;
            // SAFETY: pid is an i32 and SINT32 names that type, so the call writes four bytes into it.
            let converted = unsafe { CFNumberGetValue(pid_ref, SINT32, (&raw mut pid).cast()) };
            if converted == 0 {
                continue;
            }
            // SAFETY: shown_ref is a CFBoolean from the dictionary.
            let on_screen = unsafe { CFBooleanGetValue(shown_ref) } != 0;
            windows.push((pid, on_screen));
        }
        // SAFETY: the copy call returned this array retained, so it is released once.
        unsafe { CFRelease(array) };
        Ok(windows)
    }
}
