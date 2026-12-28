//! Measures in the real window whether the engine can hold it up.
//!
//! The window draws all the time and the camera turns, while the engine works, gives the GPU too much to do, hangs and
//! crashes. Two things are written down: the time from one frame of the window to the next, and how long a message from
//! another thread waits until the window handles it. Both contain everything that can block the thread of the window,
//! also other programs that keep the computer busy. The own work of the thread is written down beside them, and what
//! the long gaps come from: own work, a processor that was busy with something else, or no room for a frame on the
//! screen or the graphics card.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use effectcore_protocol::{DebugCommand, FrameHeader, thread_cycles};

use crate::supervisor::EngineStatus;

/// Time between two messages that measure how fast the window reacts.
const WAKE_PAUSE: Duration = Duration::from_millis(4);

/// A gap between two frames that a person may see: more than one refresh of a 60 Hz screen.
const LONG_GAP_MS: f32 = 20.0;

/// Cycles of a processor that works for a millisecond. The counter runs at the same speed all the time.
fn cycles_per_ms() -> f32 {
    let measure = || {
        let (started, cycles) = (Instant::now(), thread_cycles());
        while started.elapsed() < Duration::from_millis(4) {
            std::hint::spin_loop();
        }
        (thread_cycles() - cycles) as f32 / milliseconds(started.elapsed())
    };
    // Another program can only make it look slower.
    (0..5).map(|_| measure()).fold(1.0, f32::max)
}

/// Median, 99th percentile and maximum of some times.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Summary {
    /// How many times were measured.
    pub count: usize,
    /// Median in milliseconds.
    pub median: f32,
    /// 99th percentile in milliseconds.
    pub p99: f32,
    /// Maximum in milliseconds.
    pub max: f32,
}

impl Summary {
    /// Summarizes times in milliseconds.
    pub fn new(times: &[f32]) -> Self {
        let mut sorted = times.to_vec();
        sorted.sort_by(f32::total_cmp);
        let at = |percent: usize| {
            let rank = (sorted.len() * percent).div_ceil(100).max(1);
            sorted.get(rank - 1).copied().unwrap_or_default()
        };
        Self {
            count: sorted.len(),
            median: at(50),
            p99: at(99),
            max: at(100),
        }
    }
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:.2} | {:.2} | {:.2}", self.median, self.p99, self.max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Until the engine draws.
    Start,
    /// The window draws, but the camera stands still and no frames come.
    Still,
    Normal,
    LongGpuJobs,
    Hang,
    RestartAfterHang,
    Crash,
    RestartAfterCrash,
}

impl Phase {
    /// The next phase, and how long this one takes; those without a time end when the engine draws again.
    const fn plan(self) -> (Option<Self>, Option<Duration>) {
        match self {
            Self::Start => (Some(Self::Still), None),
            Self::Still => (Some(Self::Normal), Some(Duration::from_secs(4))),
            Self::Normal => (Some(Self::LongGpuJobs), Some(Duration::from_secs(8))),
            Self::LongGpuJobs => (Some(Self::Hang), Some(Duration::from_secs(8))),
            Self::Hang => (Some(Self::RestartAfterHang), Some(Duration::from_secs(5))),
            Self::RestartAfterHang => (Some(Self::Crash), None),
            Self::Crash => (Some(Self::RestartAfterCrash), Some(Duration::from_secs(3))),
            Self::RestartAfterCrash => (None, None),
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Still => "still picture",
            Self::Normal => "normal, camera turning",
            Self::LongGpuJobs => "long GPU jobs",
            Self::Hang => "engine hung",
            Self::RestartAfterHang => "restart after hang",
            Self::Crash => "engine crashed",
            Self::RestartAfterCrash => "restart after crash",
        }
    }
}

/// Time between two long jobs for the GPU, which take about one second each.
const JOB_PAUSE: Duration = Duration::from_millis(1600);
/// Frames after which a new engine counts as working.
const WARM: usize = 20;

/// What the editor should do now.
#[derive(Debug, Default)]
pub(crate) struct Step {
    pub(crate) turns_camera: bool,
    pub(crate) misbehavior: Option<DebugCommand>,
    pub(crate) restarts: bool,
    pub(crate) is_over: bool,
}

/// Measurements in progress.
#[derive(Debug)]
pub struct Bench {
    report: PathBuf,
    phase: Phase,
    started: Instant,
    last_draw: Option<Instant>,
    next_job: Instant,
    /// From the start of the phase until the editor knew that something is wrong.
    noticed: Option<Duration>,
    draws: Vec<f32>,
    cycles_per_ms: f32,
    last_cycles: u64,
    /// Own work of the thread from one frame to the next.
    works: Vec<f32>,
    /// The longest delay of a message since the last frame.
    late_wake: f32,
    /// How many long gaps came from own work, a busy processor and no room for a frame.
    gaps: [u32; 3],
    wakes: Vec<f32>,
    engine: Vec<f32>,
    longest_submissions: Vec<f32>,
    latencies: Vec<f32>,
    text: String,
    is_over: bool,
}

fn milliseconds(time: Duration) -> f32 {
    time.as_secs_f32() * 1000.0
}

impl Bench {
    /// Prepares measurements whose results go into the file `report`.
    pub fn new(report: PathBuf) -> Self {
        let mut text = "Times in ms: median | 99th percentile | maximum\n\n".to_owned();
        text.push_str("| phase | window frame | own work | wake-up | engine frame | longest GPU piece | camera to window | engine frames/s | noticed after | gaps over 20 ms: own work, busy processor, no room |\n");
        text.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
        Self {
            report,
            phase: Phase::Start,
            started: Instant::now(),
            last_draw: None,
            next_job: Instant::now(),
            noticed: None,
            draws: Vec::new(),
            cycles_per_ms: cycles_per_ms(),
            last_cycles: thread_cycles(),
            works: Vec::new(),
            late_wake: 0.0,
            gaps: [0; 3],
            wakes: Vec::new(),
            engine: Vec::new(),
            longest_submissions: Vec::new(),
            latencies: Vec::new(),
            text,
            is_over: false,
        }
    }

    /// Sends the time to the window again and again from another thread, until the process ends.
    pub(crate) fn start_wakes(send: impl Fn(Instant) + Send + 'static) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name("effectcore-bench".to_owned())
            .spawn(move || {
                #[expect(clippy::infinite_loop, reason = "ends with the process")]
                loop {
                    send(Instant::now());
                    std::thread::sleep(WAKE_PAUSE);
                }
            })?;
        Ok(())
    }

    pub(crate) fn record_wake(&mut self, delay: Duration) {
        let delay = milliseconds(delay);
        self.wakes.push(delay);
        self.late_wake = self.late_wake.max(delay);
    }

    pub(crate) fn record_engine_frame(&mut self, header: &FrameHeader, latency: Duration) {
        self.engine.push(header.total_ms);
        self.longest_submissions.push(header.longest_submission_ms);
        self.latencies.push(milliseconds(latency));
    }

    pub(crate) fn record_status(&mut self, status: &EngineStatus) {
        if matches!(status, EngineStatus::Unresponsive | EngineStatus::Stopped) {
            self.noticed.get_or_insert(self.started.elapsed());
        }
    }

    /// Called for every frame of the window.
    pub(crate) fn on_draw(&mut self) -> Step {
        let now = Instant::now();
        if let Some(last) = self.last_draw.replace(now) {
            let (gap, cycles) = (milliseconds(now - last), thread_cycles());
            let work = (cycles - self.last_cycles) as f32 / self.cycles_per_ms;
            self.last_cycles = cycles;
            self.draws.push(gap);
            self.works.push(work);
            let late = std::mem::take(&mut self.late_wake);
            if gap > LONG_GAP_MS {
                let cause = if work > gap / 2.0 {
                    0
                } else if late > gap / 2.0 {
                    1
                } else {
                    2
                };
                self.gaps[cause] += 1;
            }
        }
        let mut step = Step {
            turns_camera: self.phase != Phase::Still,
            ..Step::default()
        };
        if self.is_over {
            return step;
        }
        let (next, length) = self.phase.plan();
        let is_done = match length {
            Some(length) => self.started.elapsed() >= length,
            None => self.engine.len() >= WARM,
        };
        if is_done {
            self.finish_phase();
            let Some(next) = next else {
                self.is_over = true;
                step.is_over = true;
                self.write();
                return step;
            };
            self.phase = next;
            step.restarts = matches!(next, Phase::RestartAfterHang | Phase::RestartAfterCrash);
            step.misbehavior = match next {
                Phase::Hang => Some(DebugCommand::HangCpu),
                Phase::Crash => Some(DebugCommand::Crash),
                _ => None,
            };
        }
        if self.phase == Phase::LongGpuJobs && now >= self.next_job {
            self.next_job = now + JOB_PAUSE;
            step.misbehavior = Some(DebugCommand::LongGpuJob);
        }
        step
    }

    fn finish_phase(&mut self) {
        let elapsed = self.started.elapsed().as_secs_f32();
        let noticed = self
            .noticed
            .take()
            .map_or_else(|| "-".to_owned(), |time| format!("{:.0} ms", milliseconds(time)));
        let [own, busy, no_room] = std::mem::take(&mut self.gaps);
        let result = writeln!(
            self.text,
            "| {} ({elapsed:.1} s) | {} | {} | {} | {} | {} | {} | {:.0} | {noticed} | {own}, {busy}, {no_room} |",
            self.phase.label(),
            Summary::new(&self.draws),
            Summary::new(&self.works),
            Summary::new(&self.wakes),
            Summary::new(&self.engine),
            Summary::new(&self.longest_submissions),
            Summary::new(&self.latencies),
            self.engine.len() as f32 / elapsed,
        );
        debug_assert!(result.is_ok(), "writing into a string works");
        for times in [
            &mut self.draws,
            &mut self.works,
            &mut self.wakes,
            &mut self.engine,
            &mut self.longest_submissions,
            &mut self.latencies,
        ] {
            times.clear();
        }
        self.started = Instant::now();
    }

    fn write(&self) {
        // The measurements are over, so it does not matter that this holds up the window.
        if let Err(error) = std::fs::write(&self.report, &self.text) {
            tracing::error!(%error, "the report could not be written");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_ranks_the_times() {
        let times: Vec<f32> = (1..=200_u8).rev().map(f32::from).collect();
        let summary = Summary::new(&times);
        assert_eq!(
            (summary.count, summary.median, summary.p99, summary.max),
            (200, 100.0, 198.0, 200.0)
        );
        assert_eq!(Summary::new(&[]), Summary::default());
    }
}
