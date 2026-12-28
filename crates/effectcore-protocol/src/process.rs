use std::io;
use std::os::windows::io::AsRawHandle as _;
use std::process::Child;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible};
use windows::core::BOOL;

/// Cycles of the processor this thread has used since it began. Time in which it waited or in which other programs had
/// the processor does not count.
pub fn thread_cycles() -> u64 {
    let mut cycles = 0;
    // SAFETY: the call has no conditions, and its result stands for the own thread.
    let thread = unsafe { GetCurrentThread() };
    // SAFETY: the handle of the own thread is always valid, and nothing is kept.
    let result = unsafe { QueryThreadCycleTime(thread, &raw mut cycles) };
    debug_assert!(result.is_ok(), "a thread may ask about itself");
    cycles
}

/// Lets this thread go before the ordinary threads of other programs. For the thread of a window, which works only for
/// a few milliseconds at a time.
///
/// # Errors
///
/// Returns an error when the system refuses; the thread stays an ordinary one.
pub fn prefer_this_thread() -> io::Result<()> {
    // SAFETY: the call has no conditions, and its result stands for the own thread.
    let thread = unsafe { GetCurrentThread() };
    // SAFETY: the handle of the own thread is always valid.
    unsafe { SetThreadPriority(thread, THREAD_PRIORITY_HIGHEST) }?;
    Ok(())
}

/// Bytes of main memory a child process uses now; `None` when it has ended. Does not wait for the process.
pub fn memory_of(child: &Child) -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    // SAFETY: the handle is open as long as `child` exists, and the size is the one of the structure.
    let is_known = unsafe { K32GetProcessMemoryInfo(HANDLE(child.as_raw_handle()), &raw mut counters, size) };
    (is_known.as_bool() && counters.WorkingSetSize > 0).then_some(counters.WorkingSetSize as u64)
}

/// Whether a window of this process is minimized. Only asks the system and never the window, so it does not wait for
/// it.
pub fn is_minimized() -> bool {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        let mut process = 0;
        // SAFETY: the system passes a window, and the number is written to a variable of this function.
        unsafe { GetWindowThreadProcessId(window, Some(&raw mut process)) };
        // SAFETY: the call only asks about the window.
        let is_visible = unsafe { IsWindowVisible(window) }.as_bool();
        // SAFETY: the call only asks about the window.
        let is_minimized = unsafe { IsIconic(window) }.as_bool();
        let is_it = process == std::process::id() && is_visible && is_minimized;
        if is_it {
            // SAFETY: `found` is the address of a variable that lives until `EnumWindows` returns.
            unsafe { *(found.0 as *mut bool) = true };
        }
        BOOL::from(!is_it)
    }
    let mut found = false;
    // SAFETY: the function fits, and `found` lives longer than the call.
    let result = unsafe { EnumWindows(Some(look), LPARAM(&raw mut found as isize)) };
    // Stopping early counts as an error.
    debug_assert!(found || result.is_ok(), "{result:?}");
    found
}
