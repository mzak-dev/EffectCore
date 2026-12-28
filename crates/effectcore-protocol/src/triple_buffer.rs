use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::SharedMemory;

/// Bits of the control word with the slot that belongs to nobody at the moment.
const SLOT: u32 = 0b011;
/// Set while that slot holds something the consumer has not seen.
const FRESH: u32 = 0b100;

const FIRST_BACK: u32 = 0;
const FIRST_MIDDLE: u32 = 1;
const FIRST_FRONT: u32 = 2;

/// Where a triple buffer lies in the shared memory.
///
/// One of its three slots belongs to the producer, one to the consumer, and one is in the middle. Both sides only ever
/// swap their slot with the middle one, so neither can wait for the other, however slow or dead it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TripleBufferLayout {
    /// Offset of the control word.
    pub control: usize,
    /// Offset of the first slot.
    pub slots: usize,
    /// Bytes of one slot.
    pub slot_len: usize,
}

impl TripleBufferLayout {
    /// Offset behind the last slot.
    pub const fn end(&self) -> usize {
        self.slots + 3 * self.slot_len
    }

    fn offset(&self, slot: u32) -> usize {
        self.slots + slot as usize * self.slot_len
    }

    /// Prepares fresh memory, before the other side can see it.
    pub(crate) fn initialize(&self, memory: &SharedMemory) {
        memory.atomic_u32(self.control).store(FIRST_MIDDLE, Ordering::Release);
    }
}

/// The writing end of a triple buffer. There must be only one in all processes.
#[derive(Debug)]
pub struct Producer {
    memory: Arc<SharedMemory>,
    layout: TripleBufferLayout,
    back: u32,
}

impl Producer {
    pub(crate) fn new(memory: Arc<SharedMemory>, layout: TripleBufferLayout) -> Self {
        Self {
            memory,
            layout,
            back: FIRST_BACK,
        }
    }

    /// The slot to write into. It still has the bytes of an older message.
    pub fn slot(&mut self) -> &mut [u8] {
        // SAFETY: the slot was swapped out of the middle, so it belongs to the only producer.
        unsafe {
            self.memory
                .bytes_mut(self.layout.offset(self.back), self.layout.slot_len)
        }
    }

    /// Hands the slot over, in place of an older one that was not read yet.
    pub fn publish(&mut self) {
        let control = self.memory.atomic_u32(self.layout.control);
        let middle = control.swap(self.back | FRESH, Ordering::AcqRel) & SLOT;
        if middle < 3 {
            self.back = middle;
        } else {
            debug_assert!(false, "the control word is damaged");
        }
    }

    /// Whether the consumer has taken the last message.
    pub fn is_taken(&self) -> bool {
        self.memory.atomic_u32(self.layout.control).load(Ordering::Relaxed) & FRESH == 0
    }
}

/// The reading end of a triple buffer. There must be only one in all processes.
#[derive(Debug)]
pub struct Consumer {
    memory: Arc<SharedMemory>,
    layout: TripleBufferLayout,
    front: u32,
}

impl Consumer {
    pub(crate) fn new(memory: Arc<SharedMemory>, layout: TripleBufferLayout) -> Self {
        Self {
            memory,
            layout,
            front: FIRST_FRONT,
        }
    }

    /// The newest message, or `None` when it was already taken.
    pub fn take(&mut self) -> Option<&[u8]> {
        let control = self.memory.atomic_u32(self.layout.control);
        if control.load(Ordering::Relaxed) & FRESH == 0 {
            return None;
        }
        // Only the consumer clears the flag, so the middle slot is still fresh, perhaps even newer.
        let middle = control.swap(self.front, Ordering::AcqRel) & SLOT;
        if middle > 2 {
            debug_assert!(false, "the control word is damaged");
            return None;
        }
        self.front = middle;
        // SAFETY: the slot was swapped out of the middle, so it belongs to the only consumer until the next swap, for
        // which `self` has to be borrowed again.
        Some(unsafe { self.memory.bytes(self.layout.offset(self.front), self.layout.slot_len) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: TripleBufferLayout = TripleBufferLayout {
        control: 0,
        slots: 64,
        slot_len: 4096,
    };

    /// Two views of the same memory, as two processes have them.
    fn ends(name: &str) -> (Producer, Consumer) {
        let name = format!("Local\\EffectCore-test-{name}-{}", std::process::id());
        let ours = SharedMemory::create(&name, LAYOUT.end()).expect("memory is available");
        LAYOUT.initialize(&ours);
        let theirs = SharedMemory::open(&name, LAYOUT.end()).expect("the memory exists");
        (
            Producer::new(Arc::new(ours), LAYOUT),
            Consumer::new(Arc::new(theirs), LAYOUT),
        )
    }

    #[test]
    fn the_newest_message_replaces_older_ones() {
        let (mut producer, mut consumer) = ends("newest");
        assert!(consumer.take().is_none());
        for value in 1..=5 {
            producer.slot().fill(value);
            producer.publish();
        }
        assert!(!producer.is_taken());
        assert_eq!(consumer.take().map(|bytes| bytes[0]), Some(5));
        assert!(producer.is_taken());
        assert!(consumer.take().is_none());
    }

    #[test]
    fn a_consumer_that_stopped_does_not_stop_the_producer() {
        let (mut producer, mut consumer) = ends("stopped");
        producer.slot().fill(1);
        producer.publish();
        let held = consumer.take().expect("a message was published");
        for value in 2..=200 {
            producer.slot().fill(value);
            producer.publish();
        }
        assert!(held.iter().all(|byte| *byte == 1), "a slot in use was overwritten");
    }

    #[test]
    fn messages_are_never_torn_and_never_go_back() {
        const LAST: u64 = 200_000;
        let (mut producer, mut consumer) = ends("torn");
        let writer = std::thread::spawn(move || {
            for number in 1..=LAST {
                for word in producer.slot().as_chunks_mut::<8>().0 {
                    *word = number.to_le_bytes();
                }
                producer.publish();
            }
        });
        let mut last = 0;
        while last < LAST {
            let Some(bytes) = consumer.take() else {
                std::hint::spin_loop();
                continue;
            };
            let words = bytes.as_chunks::<8>().0;
            let number = u64::from_le_bytes(words[0]);
            assert!(words.iter().all(|word| *word == words[0]), "message {number} is torn");
            assert!(number > last, "message {number} came after {last}");
            last = number;
        }
        writer.join().expect("the producer does not panic");
    }
}
