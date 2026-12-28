//! Remembers simulated frames, so that they can be played again and changed without starting over.

use color_eyre::eyre::Result;
use effectcore_protocol::USUAL_MEMORY_LIMIT;

use crate::gpu::Gpu;
use crate::solver::{Checkpoint, Picture, Solver, checkpoint_memory, picture_memory};

/// Bytes that stay free on the graphics card for everything else.
const RESERVE: u64 = 1 << 29;
/// Frames from one checkpoint to the next.
const DISTANCE: u32 = 30;

/// The frames of an effect from the first one on, as far as there is room. Losing them only costs simulating them
/// again.
#[derive(Debug)]
pub(crate) struct Memory {
    // ponytail: a full memory takes no more frames; the rest is simulated from the last checkpoint every time.
    /// `None` for frames nobody will see.
    pictures: Vec<Option<Picture>>,
    /// In the order of their frames.
    checkpoints: Vec<Checkpoint>,
    is_full: bool,
    /// Bytes of a picture and of a checkpoint.
    sizes: (u64, u64),
    /// Most bytes the editor allows.
    allowed: u64,
    /// Most bytes with regard to what else is on the graphics card, from the first frame on.
    share: Option<u64>,
    /// Remembers nothing while nobody looks.
    is_hidden: bool,
}

impl Memory {
    pub(crate) fn new() -> Self {
        Self {
            pictures: Vec::new(),
            checkpoints: Vec::new(),
            is_full: false,
            sizes: (0, 0),
            allowed: u64::from(USUAL_MEMORY_LIMIT) << 20,
            share: None,
            is_hidden: false,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.pictures.clear();
        self.checkpoints.clear();
        self.share = None;
        self.is_full = self.is_hidden;
    }

    /// Takes over how much the editor allows and whether anybody looks.
    pub(crate) fn set_limits(&mut self, allowed: u64, is_hidden: bool) {
        if self.is_hidden != is_hidden {
            self.is_hidden = is_hidden;
            self.clear();
        }
        if self.allowed != allowed {
            self.allowed = allowed;
            self.share = None;
            self.is_full = self.is_hidden;
            self.shrink_to(allowed);
        }
    }

    /// Bytes that are in use.
    pub(crate) fn used(&self) -> u64 {
        let (small, large) = self.sizes;
        self.pictures.iter().flatten().count() as u64 * small + self.checkpoints.len() as u64 * large
    }

    /// Most bytes it may use.
    pub(crate) fn limit(&self) -> u64 {
        self.share.unwrap_or(u64::MAX).min(self.allowed)
    }

    /// Gives half of it back when other programs need the graphics card. Returns whether it did.
    pub(crate) fn make_room(&mut self, free: Option<u64>) -> bool {
        let is_low = free.is_some_and(|free| free < RESERVE) && self.used() > 0;
        if is_low {
            // ponytail: stays that small until the effect or the limit changes, so that it does not grow and shrink in
            // turns.
            let half = self.used() / 2;
            self.share = Some(half);
            self.shrink_to(half);
        }
        is_low
    }

    /// Forgets the last frames until the rest fits.
    fn shrink_to(&mut self, most: u64) {
        while self.used() > most {
            self.is_full = true;
            self.pictures.pop();
            let len = self.len();
            self.checkpoints.retain(|checkpoint| checkpoint.frame <= len);
            if self.pictures.is_empty() {
                self.checkpoints.clear();
            }
        }
    }

    /// Forgets everything after a frame.
    pub(crate) fn forget_after(&mut self, frame: u32) {
        let kept = frame as usize + 1;
        self.is_full &= self.pictures.len() <= kept;
        self.pictures.truncate(kept);
        self.checkpoints.retain(|checkpoint| checkpoint.frame <= frame);
    }

    /// Remembered frames; they start at 0.
    #[expect(clippy::cast_possible_truncation, reason = "fewer than a timeline has frames")]
    pub(crate) fn len(&self) -> u32 {
        self.pictures.len() as u32
    }

    pub(crate) fn picture(&self, frame: u32) -> Option<&Picture> {
        self.pictures.get(frame as usize)?.as_ref()
    }

    /// The last checkpoint that is not after a frame.
    pub(crate) fn checkpoint(&self, frame: u32) -> Option<&Checkpoint> {
        self.checkpoints.iter().rfind(|checkpoint| checkpoint.frame <= frame)
    }

    pub(crate) fn is_full(&self) -> bool {
        self.is_full
    }

    /// Whether this frame comes next and there is room.
    pub(crate) fn wants(&self, frame: u32) -> bool {
        !self.is_full && frame == self.len()
    }

    /// Remembers the frame the solver has just reached, but without its picture when that `is_unseen`.
    pub(crate) fn add(
        &mut self,
        gpu: &Gpu,
        solver: &mut Solver,
        picture: &Picture,
        is_unseen: bool,
        beat: &mut dyn FnMut(),
    ) -> Result<()> {
        let frame = solver.frames();
        if !self.wants(frame) {
            return Ok(());
        }
        let (grid, has_dust) = (solver.grid(), solver.has_dust());
        self.sizes = (picture_memory(grid, has_dust), checkpoint_memory(grid, has_dust));
        let (small, large) = self.sizes;
        let free = gpu.free_memory();
        self.share.get_or_insert_with(|| free.map_or(u64::MAX, |free| free / 4));
        // Always with room for the checkpoint at the end.
        let needed = small + 2 * large;
        self.is_full = self.used() + needed > self.limit() || free.is_some_and(|free| free < needed + RESERVE);
        let is_known = self.checkpoints.last().is_some_and(|last| last.frame == frame);
        if !is_known && (self.is_full || (frame > 0 && frame.is_multiple_of(DISTANCE))) {
            self.checkpoints.push(solver.save(gpu, beat)?);
        }
        if !self.is_full {
            self.pictures.push((!is_unseen).then(|| picture.clone()));
        }
        Ok(())
    }
}
