// ponytail: Windows only; other systems need shm_open and a semaphore behind the same two types.

use std::ffi::c_void;
use std::io;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject,
};
use windows::core::HSTRING;

use crate::Error;

fn system(action: &'static str) -> impl FnOnce(windows::core::Error) -> Error {
    move |error| Error::System {
        action,
        source: io::Error::from(error),
    }
}

/// Refuses something that was there before: another program could have made it to listen or to meddle. Has to follow
/// right after the call that created it.
fn only_new(handle: OwnedHandle, action: &'static str) -> Result<OwnedHandle, Error> {
    // SAFETY: only reads a number that belongs to this thread.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err(system(action)(ERROR_ALREADY_EXISTS.into()));
    }
    Ok(handle)
}

/// A handle that is closed when dropped.
#[derive(Debug)]
struct OwnedHandle(HANDLE);

// SAFETY: handles of file mappings and events may be used from every thread of the process.
unsafe impl Send for OwnedHandle {}
// SAFETY: the system synchronizes calls with the same handle.
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and nobody else closes it.
        let closed = unsafe { CloseHandle(self.0) };
        debug_assert!(closed.is_ok(), "a handle is closed only once");
    }
}

/// A named block of memory that two processes can see. It is zeroed when created and not backed by a file.
#[derive(Debug)]
pub struct SharedMemory {
    start: NonNull<u8>,
    len: usize,
    _mapping: OwnedHandle,
}

// SAFETY: the memory stays mapped as long as the value exists, whichever thread uses it.
unsafe impl Send for SharedMemory {}
// SAFETY: safe methods only give out atomics; the others make the caller responsible for exclusive access.
unsafe impl Sync for SharedMemory {}

impl SharedMemory {
    /// Creates a block.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when the system has not enough memory or the name is taken.
    pub fn create(name: &str, len: usize) -> Result<Self, Error> {
        let size = len as u64;
        #[expect(clippy::cast_possible_truncation, reason = "the two halves of the size")]
        let (high, low) = ((size >> 32) as u32, size as u32);
        // SAFETY: the name outlives the call, and no file is given.
        let mapping = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                high,
                low,
                &HSTRING::from(name),
            )
        };
        let action = "creating shared memory";
        let mapping = only_new(OwnedHandle(mapping.map_err(system(action))?), action)?;
        Self::map(mapping, len)
    }

    /// Opens a block that another process has created with at least `len` bytes.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when there is no such block or it is smaller.
    pub fn open(name: &str, len: usize) -> Result<Self, Error> {
        // SAFETY: the name outlives the call.
        let mapping = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &HSTRING::from(name)) };
        Self::map(OwnedHandle(mapping.map_err(system("opening shared memory"))?), len)
    }

    fn map(mapping: OwnedHandle, len: usize) -> Result<Self, Error> {
        // SAFETY: the handle is valid; the system refuses views larger than the block.
        let view = unsafe { MapViewOfFile(mapping.0, FILE_MAP_ALL_ACCESS, 0, 0, len) };
        let start = NonNull::new(view.Value.cast::<u8>()).ok_or_else(|| Error::System {
            action: "mapping shared memory",
            source: io::Error::last_os_error(),
        })?;
        Ok(Self {
            start,
            len,
            _mapping: mapping,
        })
    }

    fn at(&self, offset: usize, len: usize, align: usize) -> *mut u8 {
        let is_inside = offset.checked_add(len).is_some_and(|end| end <= self.len);
        assert!(
            is_inside && offset.is_multiple_of(align),
            "place outside of the shared memory"
        );
        // SAFETY: the offset was checked to be inside of the block.
        unsafe { self.start.as_ptr().add(offset) }
    }

    /// An atomic number at a place that is only used as one.
    ///
    /// # Panics
    ///
    /// Panics when the place is outside of the block or not aligned.
    pub fn atomic_u32(&self, offset: usize) -> &AtomicU32 {
        let place = self.at(offset, size_of::<AtomicU32>(), align_of::<AtomicU32>());
        // SAFETY: the place is inside of the block, aligned, and lives as long as `self`.
        unsafe { AtomicU32::from_ptr(place.cast()) }
    }

    /// Like [`atomic_u32`](Self::atomic_u32), with 64 bits.
    ///
    /// # Panics
    ///
    /// Panics when the place is outside of the block or not aligned.
    pub fn atomic_u64(&self, offset: usize) -> &AtomicU64 {
        let place = self.at(offset, size_of::<AtomicU64>(), align_of::<AtomicU64>());
        // SAFETY: the place is inside of the block, aligned, and lives as long as `self`.
        unsafe { AtomicU64::from_ptr(place.cast()) }
    }

    /// Bytes to read.
    ///
    /// # Safety
    ///
    /// No thread of any process may write to them while the result is in use.
    ///
    /// # Panics
    ///
    /// Panics when the bytes are outside of the block.
    pub unsafe fn bytes(&self, offset: usize, len: usize) -> &[u8] {
        let place = self.at(offset, len, 1);
        // SAFETY: the place is inside of the block; the caller guarantees that nobody writes.
        unsafe { std::slice::from_raw_parts(place, len) }
    }

    /// Bytes to write.
    ///
    /// # Safety
    ///
    /// No thread of any process may use them in another way while the result is in use.
    ///
    /// # Panics
    ///
    /// Panics when the bytes are outside of the block.
    #[expect(clippy::mut_from_ref, reason = "the caller guarantees exclusive access")]
    pub unsafe fn bytes_mut(&self, offset: usize, len: usize) -> &mut [u8] {
        let place = self.at(offset, len, 1);
        // SAFETY: the place is inside of the block; the caller guarantees exclusive access.
        unsafe { std::slice::from_raw_parts_mut(place, len) }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.start.as_ptr().cast::<c_void>(),
        };
        // SAFETY: the view was mapped by `map`, and all references into it have ended.
        let unmapped = unsafe { UnmapViewOfFile(view) };
        debug_assert!(unmapped.is_ok(), "a view is unmapped only once");
    }
}

/// Wakes one waiting thread, also in another process. Several calls before the thread wakes up count as one.
#[derive(Debug)]
pub struct Signal(OwnedHandle);

impl Signal {
    /// Creates a signal.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when the system refuses or the name is taken.
    pub fn create(name: &str) -> Result<Self, Error> {
        // SAFETY: the name outlives the call.
        let event = unsafe { CreateEventW(None, false, false, &HSTRING::from(name)) };
        let action = "creating a signal";
        only_new(OwnedHandle(event.map_err(system(action))?), action).map(Self)
    }

    /// Opens a signal of another process.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when there is none with this name.
    pub fn open(name: &str) -> Result<Self, Error> {
        let access = EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
        // SAFETY: the name outlives the call.
        let event = unsafe { OpenEventW(access, false, &HSTRING::from(name)) };
        Ok(Self(OwnedHandle(event.map_err(system("opening a signal"))?)))
    }

    /// Wakes the waiting thread, or the next one that waits. Never blocks.
    pub fn set(&self) {
        // SAFETY: the handle is valid.
        let set = unsafe { SetEvent(self.0.0) };
        debug_assert!(set.is_ok(), "the signal is open");
    }

    /// Waits for the signal; returns whether it came in time.
    pub fn wait(&self, timeout: Duration) -> bool {
        let milliseconds = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the handle is valid.
        unsafe { WaitForSingleObject(self.0.0, milliseconds) == WAIT_OBJECT_0 }
    }
}
