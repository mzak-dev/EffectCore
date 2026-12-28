use std::any::Any;
use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use crossbeam_channel::{Receiver, unbounded};

use crate::app::App;

type Payload = Box<dyn Any + Send>;
type Work = Box<dyn FnOnce() + Send>;
type Once = Box<dyn FnOnce(Payload, &mut App)>;
type Many = Rc<dyn Fn(Payload, &mut App)>;

/// Tells the event loop that there is something to do. Shared, because senders can be older than the event loop.
#[derive(Clone, Default)]
struct Waker(Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>);

impl Waker {
    fn wake(&self) {
        if let Some(wake) = self.0.get() {
            wake();
        }
    }
}

/// Something that arrived from another thread.
struct Arrival {
    handler: u64,
    payload: Payload,
}

/// Background work whose result will be delivered to the UI. Dropping it discards the result.
#[must_use = "dropping a task discards its result; call detach() to let it finish"]
#[derive(Debug)]
pub struct Task {
    active: Rc<Cell<bool>>,
    detached: bool,
}

impl Task {
    /// A task and the flag that tells whether its result is still wanted.
    pub(crate) fn new() -> (Self, Rc<Cell<bool>>) {
        let active = Rc::new(Cell::new(true));
        let task = Self {
            active: Rc::clone(&active),
            detached: false,
        };
        (task, active)
    }

    /// Lets the work deliver its result without keeping the handle.
    pub fn detach(mut self) {
        self.detached = true;
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        if !self.detached {
            self.active.set(false);
        }
    }
}

/// Sends messages from any thread to a handler running in the UI.
pub struct Sender<M> {
    handler: u64,
    queue: crossbeam_channel::Sender<Arrival>,
    waker: Waker,
    marker: PhantomData<fn(M)>,
}

impl<M> Clone for Sender<M> {
    fn clone(&self) -> Self {
        Self {
            handler: self.handler,
            queue: self.queue.clone(),
            waker: self.waker.clone(),
            marker: PhantomData,
        }
    }
}

impl<M> fmt::Debug for Sender<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender")
            .field("handler", &self.handler)
            .finish_non_exhaustive()
    }
}

impl<M: Send + 'static> Sender<M> {
    /// Queues a message and wakes the UI. Messages sent after the app has closed are dropped.
    pub fn send(&self, message: M) {
        let arrival = Arrival {
            handler: self.handler,
            payload: Box::new(message),
        };
        if self.queue.send(arrival).is_ok() {
            self.waker.wake();
        }
    }
}

/// Worker threads and the way back from them. A browser has no threads for it, so the work is done there between
/// frames.
pub(crate) struct Executor {
    work: crossbeam_channel::Sender<Work>,
    #[cfg(target_family = "wasm")]
    jobs: Receiver<Work>,
    queue: crossbeam_channel::Sender<Arrival>,
    arrivals: Receiver<Arrival>,
    waker: Waker,
    once: HashMap<u64, (Rc<Cell<bool>>, Once)>,
    many: HashMap<u64, Many>,
    next: u64,
    /// Finished work is counted so tests can wait until everything has arrived.
    running: usize,
}

#[cfg(not(target_family = "wasm"))]
const WORKERS: usize = 4;

impl Executor {
    pub(crate) fn new() -> Self {
        let (work, jobs) = unbounded::<Work>();
        #[cfg(not(target_family = "wasm"))]
        for number in 0..WORKERS {
            let jobs = jobs.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("wui-worker-{number}"))
                .spawn(move || {
                    for job in jobs {
                        job();
                    }
                });
            if let Err(error) = spawned {
                tracing::error!(%error, "a worker thread could not be started");
            }
        }
        let (queue, arrivals) = unbounded();
        Self {
            work,
            #[cfg(target_family = "wasm")]
            jobs,
            queue,
            arrivals,
            waker: Waker::default(),
            once: HashMap::new(),
            many: HashMap::new(),
            next: 0,
            running: 0,
        }
    }

    /// Senders that exist already use it too.
    pub(crate) fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        if self.waker.0.set(Box::new(wake)).is_err() {
            tracing::error!("the application runs in an event loop already");
        }
    }

    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub(crate) fn spawn<R: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(R, &mut App) + 'static,
    ) -> Task {
        let handler = self.next_id();
        let (task, active) = Task::new();
        let callback: Once = Box::new(move |payload, cx| {
            if let Ok(result) = payload.downcast::<R>() {
                done(*result, cx);
            }
        });
        self.once.insert(handler, (active, callback));
        self.running += 1;
        let (queue, waker) = (self.queue.clone(), self.waker.clone());
        let job: Work = Box::new(move || {
            // A panic must still produce an arrival, or the work would count as running forever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let payload: Payload = if let Ok(result) = result {
                Box::new(result)
            } else {
                tracing::error!("background work panicked");
                Box::new(())
            };
            if queue.send(Arrival { handler, payload }).is_ok() {
                waker.wake();
            }
        });
        if self.work.send(job).is_err() {
            tracing::error!("no worker threads are running");
        }
        #[cfg(target_family = "wasm")]
        self.waker.wake();
        task
    }

    pub(crate) fn channel<M: Send + 'static>(&mut self, handler: impl Fn(M, &mut App) + 'static) -> Sender<M> {
        let id = self.next_id();
        self.many.insert(
            id,
            Rc::new(move |payload, cx| {
                if let Ok(message) = payload.downcast::<M>() {
                    handler(*message, cx);
                }
            }),
        );
        Sender {
            handler: id,
            queue: self.queue.clone(),
            waker: self.waker.clone(),
            marker: PhantomData,
        }
    }

    /// The next arrival as a call to make, if there is one.
    pub(crate) fn poll(&mut self) -> Option<Box<dyn FnOnce(&mut App)>> {
        #[cfg(target_family = "wasm")]
        if let Ok(job) = self.jobs.try_recv() {
            job();
        }
        let Arrival { handler, payload } = self.arrivals.try_recv().ok()?;
        if let Some((active, callback)) = self.once.remove(&handler) {
            self.running -= 1;
            return Some(Box::new(move |cx| {
                if active.get() {
                    callback(payload, cx);
                }
            }));
        }
        let callback = Rc::clone(self.many.get(&handler)?);
        Some(Box::new(move |cx| callback(payload, cx)))
    }

    /// Whether background work is still running.
    pub(crate) fn is_busy(&self) -> bool {
        self.running > 0 || !self.arrivals.is_empty()
    }
}
