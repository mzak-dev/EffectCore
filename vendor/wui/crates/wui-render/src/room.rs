use std::cell::Cell;
use std::io;
use std::os::windows::io::{AsRawHandle as _, BorrowedHandle, OwnedHandle};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded};
use wgpu::hal::api::Dx12;
use windows::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Threading::WaitForSingleObject;

/// Longest wait for one handle; a window that was resized may have a new one.
const ROUND_MS: u32 = 1000;

/// Knows whether the system has room for another frame of a window. A thread waits for it, so that nobody else has to.
#[derive(Debug)]
pub(crate) struct Room {
    questions: Sender<OwnedHandle>,
    answers: Receiver<bool>,
    is_asked: Cell<bool>,
    /// There is room for a frame that was not drawn yet. The system says so only once.
    is_free: Cell<bool>,
}

impl Room {
    /// Starts the thread, which calls `wake` after every answer and ends after the room is dropped.
    pub(crate) fn watch(wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (questions, inbox) = bounded(1);
        let (outbox, answers) = bounded(1);
        std::thread::Builder::new().name("wui-room".to_owned()).spawn(move || {
            for handle in inbox {
                if outbox.send(wait(&handle)).is_err() {
                    return;
                }
                wake();
            }
        })?;
        Ok(Self {
            questions,
            answers,
            is_asked: Cell::new(false),
            is_free: Cell::new(false),
        })
    }

    /// Whether there is room, which is awaited at most for `patience`.
    pub(crate) fn is_free(&self, surface: &wgpu::Surface<'_>, patience: Duration) -> bool {
        if self.is_free.get() {
            return true;
        }
        if !self.is_asked.get() {
            // Without a handle or its thread there is nothing to wait for, and drawing is better than a dead window.
            let Some(handle) = handle_of(surface) else { return true };
            if self.questions.try_send(handle).is_err() {
                return true;
            }
            self.is_asked.set(true);
        }
        if let Ok(answer) = self.answers.recv_timeout(patience) {
            self.is_asked.set(false);
            self.is_free.set(answer);
        }
        self.is_free.get()
    }

    /// A frame takes the room.
    pub(crate) fn fill(&self) {
        self.is_free.set(false);
    }
}

/// A handle of its own, as the one of the surface is closed when the window changes its size.
#[expect(unsafe_code, reason = "wgpu shows its handle only this way")]
fn handle_of(surface: &wgpu::Surface<'_>) -> Option<OwnedHandle> {
    // SAFETY: the surface is only looked at.
    let surface = unsafe { surface.as_hal::<Dx12>() }?;
    // SAFETY: the handle is used only while the surface is borrowed.
    let handle = unsafe { surface.waitable_handle() }?;
    // SAFETY: the handle is open as long as the surface is not configured again, which needs this thread.
    let handle = unsafe { BorrowedHandle::borrow_raw(handle.0) };
    handle.try_clone_to_owned().ok()
}

/// Whether the system had room in time. Answers yes after an error, as a late frame is better than none.
#[expect(unsafe_code, reason = "there is no safe function to wait for a handle")]
fn wait(handle: &OwnedHandle) -> bool {
    // SAFETY: the handle is open as long as it is borrowed.
    unsafe { WaitForSingleObject(HANDLE(handle.as_raw_handle()), ROUND_MS) != WAIT_TIMEOUT }
}
