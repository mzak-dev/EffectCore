//! Plays an effect: decides which frame is simulated and which one is drawn.

use std::time::{Duration, Instant};

use color_eyre::eyre::Result;
use effectcore_core::{Plan, Settings};
use effectcore_protocol::{EngineState, FrameHeader, Problem};

use crate::gpu::Gpu;
use crate::memory::Memory;
use crate::particles::{self, Trail};
use crate::renderer::{Lens, Renderer};
use crate::solver::{Grid, Solver};

/// How long the picture stands still while the simulation works its way to the wanted frame.
const HOLD: Duration = Duration::from_millis(800);
/// How often to look whether the graphics card is full.
const TIDY: Duration = Duration::from_secs(1);

/// The effect, its simulation and the place on the timeline.
#[derive(Debug)]
pub(crate) struct Player {
    plan: Option<Plan>,
    /// Whether the plan makes dust, which takes a while to find out.
    has_dust: bool,
    plans: u32,
    solver: Option<Solver>,
    memory: Memory,
    /// When the memory was compared with what is free on the graphics card.
    tidied: Instant,

    renderer: Renderer,
    /// The frame to show.
    head: u32,
    seek_number: Option<u32>,
    is_playing: bool,
    /// When the next frame is due.
    due: Instant,
    /// The frame that is ready on the way to the head.
    reached: Option<u32>,
    /// The frame the renderer has.
    shown: Option<u32>,
    /// Since when the head is not reached.
    late_since: Option<Instant>,
    /// Whether the last picture is out of date.
    is_dirty: bool,
    state: Option<EngineState>,
    problem: Option<Problem>,
    substeps: u32,
    simulation_ms: f32,
}

impl Player {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            plan: None,
            has_dust: false,
            plans: 0,
            solver: None,
            memory: Memory::new(),
            tidied: Instant::now(),
            renderer: Renderer::new(gpu),
            head: 0,
            seek_number: None,
            is_playing: false,
            due: Instant::now(),
            reached: None,
            shown: None,
            late_since: None,
            is_dirty: false,
            state: None,
            problem: None,
            substeps: 0,
            simulation_ms: 0.0,
        }
    }

    /// Takes over what the editor wants to see.
    pub(crate) fn set_state(&mut self, state: EngineState) {
        self.is_dirty |= self.state.is_none_or(|old| !old.shows_same_as(&state));
        if state.is_playing() && !self.is_playing {
            self.due = Instant::now();
        }
        self.is_playing = state.is_playing();
        self.memory
            .set_limits(u64::from(state.memory_limit) << 20, state.is_hidden());

        if self.seek_number != Some(state.seek_number) {
            self.seek_number = Some(state.seek_number);
            self.head = state.seek_frame;
        }
        self.state = Some(state);
    }

    /// Takes over another effect. What was simulated stays as long as it is the same.
    pub(crate) fn set_plan(&mut self, bytes: &[u8]) {
        self.plans = self.plans.wrapping_add(1);
        self.is_dirty = true;
        let plan: Plan = match serde_json::from_slice(bytes) {
            Ok(plan) => plan,
            Err(error) => {
                tracing::error!(%error, "the effect cannot be read");
                self.problem = Some(Problem::UnreadablePlan);
                return;
            }
        };
        if self.problem == Some(Problem::UnreadablePlan) {
            self.problem = None;
        }
        let first = self.plan.as_ref().map_or(Some(0), |old| old.first_difference(&plan));
        if let Some(first) = first {
            // The frame itself comes from the numbers before it.
            self.memory.forget_after(first);
            if let Some(solver) = &mut self.solver
                && solver.frames() > first
            {
                solver.invalidate();
            }
            let (warmup, seam) = plan.loop_frames();
            let first_shown = first.saturating_sub(warmup);
            if seam > 0 || self.reached.is_some_and(|reached| reached > first_shown) {
                self.reached = None;
                self.late_since = None;
            }
            // Playing goes on from there, instead of standing still until it has caught up.
            if self.is_playing {
                self.head = self.head.min(first_shown);
            }
        }
        // The end of a loop is part of its first frames.
        if self
            .plan
            .as_ref()
            .is_some_and(|old| (old.loop_frames(), old.timeline.frames) != (plan.loop_frames(), plan.timeline.frames))
        {
            self.reached = None;
        }
        self.has_dust = plan.has_dust();
        self.plan = Some(plan);
    }

    /// Gives memory back when the graphics card is almost full. Costs nothing most of the time.
    pub(crate) fn tidy(&mut self, gpu: &Gpu) {
        if self.tidied.elapsed() < TIDY {
            return;
        }
        self.tidied = Instant::now();
        if self.memory.used() > 0 && self.memory.make_room(gpu.free_memory()) {
            tracing::info!(
                left = self.memory.used() >> 20,
                "the graphics card is almost full; frames were forgotten"
            );
        }
        // Frees what was forgotten, also when there is nothing else to do.
        if let Err(error) = gpu.device.poll(wgpu::PollType::Poll) {
            tracing::warn!(%error, "nothing was freed");
        }
    }

    /// Whether another effect may come. While a slider moves there is one every few milliseconds, and starting anew for
    /// each of them would never reach the wanted frame.
    pub(crate) fn takes_plan(&self) -> bool {
        self.is_playing || self.late_since.is_none_or(|since| since.elapsed() > HOLD)
    }

    /// Time until there is something to do, or `None` when nothing is planned.
    pub(crate) fn idle_time(&self) -> Option<Duration> {
        if self.plan.is_none() || self.state.is_none() {
            return None;
        }
        if self.reached != Some(self.head) || self.is_dirty {
            return Some(Duration::ZERO);
        }
        self.is_playing
            .then(|| self.due.saturating_duration_since(Instant::now()))
    }

    /// Whether only the editor holds things up: the wanted frame is ready, but it takes no picture.
    pub(crate) fn is_waiting(&self) -> bool {
        self.reached == Some(self.head)
    }

    /// Does the next bit of work: at most one frame of the simulation. Returns whether there is something to draw.
    pub(crate) fn work(&mut self, gpu: &Gpu, wants_frame: bool, beat: &mut dyn FnMut()) -> Result<bool> {
        let (Some(plan), Some(_)) = (&self.plan, &self.state) else {
            return Ok(false);
        };
        let timeline = plan.timeline;
        let last = timeline.frames.saturating_sub(1);
        self.head = self.head.min(last);
        let now = Instant::now();
        // A frame that was not seen yet is not skipped, so a slow simulation plays slowly instead of jumping.
        if self.is_playing && now >= self.due && self.reached == Some(self.head) && !self.is_dirty && wants_frame {
            let step = Duration::from_secs(1) / timeline.rate.max(1);
            self.due = (self.due + step).max(now);
            if self.head < last {
                self.head += 1;
            } else if timeline.loops {
                self.head = 0;
            }
        }
        if self.reached != Some(self.head) {
            self.simulate(gpu, beat)?;
        }
        Ok(self.is_dirty)
    }

    /// Shows the frame at the head if it is remembered, or else simulates one more on the way there.
    fn simulate(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        let Some(plan) = &self.plan else { return Ok(()) };
        let simulation = plan.at(0.0).simulation;
        let wanted = Grid::new(simulation.resolution, simulation.width, simulation.height);
        let has_dust = self.has_dust;
        let is_smaller = self.problem == Some(Problem::SmallerGrid);
        let fits = |solver: &Solver| {
            let grid = solver.grid();
            let is_enough = is_smaller && grid.resolution < wanted.resolution;
            let same_box = Grid::new(grid.resolution, simulation.width, simulation.height);
            solver.has_dust() == has_dust && (*grid == wanted || (is_enough && *grid == same_box))
        };
        if !self.solver.as_ref().is_some_and(fits) {
            // The old one makes room first.
            self.solver = None;
            self.memory.clear();
            let open = |resolution| Grid::new(resolution, simulation.width, simulation.height);
            let (solver, problem) = open_solver(gpu, wanted.resolution, open, has_dust, beat)?;
            self.solver = Some(solver);
            self.problem = problem;
        }
        let Some(solver) = &mut self.solver else { return Ok(()) };
        let (warmup, seam) = plan.loop_frames();
        let target = warmup + self.head;
        // The first frames of a loop come out of those after its end.
        let after_end = target + plan.timeline.frames;
        let is_first_round = self.is_playing && self.memory.len() < warmup + plan.timeline.frames;
        let is_seam = self.head < seam && !is_first_round && !self.memory.is_full();
        if let Some(picture) = self.memory.picture(target) {
            let shown = match self.memory.picture(after_end) {
                Some(later) if is_seam => {
                    let share = (self.head as f32 + 0.5) / seam as f32;
                    Some(solver.mix(gpu, [later, picture], share, beat)?)
                }
                None if is_seam => None,
                _ => Some(picture.clone()),
            };
            if let Some(shown) = shown {
                self.renderer.show(gpu, &shown, solver.grid());
                self.reached = Some(self.head);
                self.shown = self.reached;
                self.late_since = None;
                self.is_dirty = true;
                return Ok(());
            }
        }
        let goal = if self.memory.picture(target).is_some() {
            after_end
        } else {
            target
        };
        let is_usable = !solver.is_stale() && solver.frames() <= goal;
        match self.memory.checkpoint(goal) {
            Some(checkpoint) if !is_usable || checkpoint.frame > solver.frames() => {
                solver.restore(gpu, checkpoint, beat)?;
            }
            _ if !is_usable => solver.reset(gpu, beat)?,
            _ => {}
        }
        // Where the solver starts may be a frame that is not remembered yet.
        if solver.frames() < goal && !self.memory.wants(solver.frames()) {
            let started = Instant::now();
            self.substeps = solver.advance(gpu, &moment(plan), plan.timeline.rate, beat)?;
            self.simulation_ms = started.elapsed().as_secs_f32() * 1000.0;
        }
        let picture = solver.picture(gpu, beat)?;
        let is_unseen = solver.frames() < warmup;
        self.memory.add(gpu, solver, &picture, is_unseen, beat)?;
        let is_late = self.late_since.get_or_insert_with(Instant::now).elapsed() > HOLD;
        let is_there = solver.frames() == target && !is_seam;
        // The wanted frame, or how far it is on the way there.
        let last = plan.timeline.frames.saturating_sub(1);
        let frame = solver.frames().saturating_sub(warmup).min(last);
        self.reached = (is_there || frame != self.head).then_some(frame);
        if is_there {
            self.late_since = None;
        }
        // Someone who changes a value sees the same frame change, and not the way to it.
        if is_there || is_late || self.is_playing || self.shown.is_none() {
            self.renderer.show(gpu, &picture, solver.grid());
            self.shown = Some(frame);
            self.is_dirty = true;
        }
        Ok(())
    }

    /// Works until a frame is ready, and draws it as the lens shows it. `is_wanted` gets to know how many frames are
    /// remembered; the work ends without a picture when it returns `false`.
    pub(crate) fn picture_of(
        &mut self,
        gpu: &Gpu,
        frame: u32,
        state: &mut EngineState,
        lens: Lens,
        pixels: &mut [u8],
        is_wanted: &mut dyn FnMut(u32) -> bool,
    ) -> Result<bool> {
        state.seek(frame);
        self.set_state(*state);
        self.renderer.lens = lens;
        while self.reached != Some(frame) {
            self.tidy(gpu);
            self.work(gpu, true, &mut || ())?;
            if !is_wanted(self.memory.len()) {
                return Ok(false);
            }
        }
        Ok(self.draw(gpu, pixels, &mut || ())?.is_some())
    }

    /// Sides of the box in meters, once something was simulated.
    pub(crate) fn sides(&self) -> Option<[f32; 3]> {
        self.solver.as_ref().map(|solver| solver.grid().size())
    }

    /// Draws the frame that was simulated last.
    pub(crate) fn draw(&mut self, gpu: &Gpu, pixels: &mut [u8], beat: &mut dyn FnMut()) -> Result<Option<FrameHeader>> {
        let (Some(plan), Some(state), Some(frame)) = (&self.plan, &self.state, self.shown) else {
            return Ok(None);
        };
        let settings = plan.at(frame as f32);
        let step = 1.0 / plan.timeline.rate as f32;
        let period = (plan.loop_frames().1 > 0).then_some(plan.timeline.frames as f32 * step);
        let particles = particles::all_at(&settings, frame as f32 * step, step, period);
        let mut header = self.renderer.render(gpu, state, &settings, &particles, pixels, beat)?;
        header.frame = frame;
        header.substeps = self.substeps;
        header.simulation_ms = self.simulation_ms;
        header.ready_from = 0;
        header.ready_to = self
            .memory
            .len()
            .saturating_sub(plan.loop_frames().0)
            .min(plan.timeline.frames);
        header.plans = self.plans;
        header.memory = megabytes(self.memory.used());
        header.memory_limit = megabytes(self.memory.limit());

        header.set_problem(self.problem);
        if let Some(solver) = &mut self.solver {
            let stats = solver.take_stats();
            header.submissions += stats.submissions;
            header.gpu_ms += stats.sum.as_secs_f32() * 1000.0;
            header.longest_submission_ms = header.longest_submission_ms.max(stats.longest.as_secs_f32() * 1000.0);
        }
        self.is_dirty = false;
        Ok(Some(header))
    }
}

/// What the solver needs to know about any moment, in frames since the start of the simulation.
pub(crate) fn moment(plan: &Plan) -> impl Fn(f32, f32) -> (Settings, Vec<Trail>) {
    let (warmup, seam) = plan.loop_frames();
    let rate = plan.timeline.rate as f32;
    let period = (seam > 0).then(|| plan.timeline.frames as f32 / rate);
    move |frame, step| {
        let shown = (frame - warmup as f32).max(0.0);
        let settings = plan.at(shown);
        let seconds = shown / rate;
        let trails = particles::trails(&settings, seconds, seconds + step, period);
        (settings, trails)
    }
}

fn megabytes(bytes: u64) -> u32 {
    u32::try_from(bytes >> 20).unwrap_or(u32::MAX)
}

/// Opens the wanted grid, or a smaller one when there is not enough memory.
pub(crate) fn open_solver(
    gpu: &Gpu,
    wanted: u32,
    grid: impl Fn(u32) -> Grid,
    has_dust: bool,
    beat: &mut dyn FnMut(),
) -> Result<(Solver, Option<Problem>)> {
    let mut problem = None;
    let mut size = wanted;
    loop {
        match Solver::new(gpu, grid(size), has_dust, beat) {
            Ok(solver) => return Ok((solver, problem)),
            Err(error) if size > 64 => {
                tracing::warn!(?error, size, "the grid gets smaller");
                problem = Some(Problem::SmallerGrid);
                size = if size > 128 { 128 } else { 64 };
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use effectcore_core::{Key, NodeKind, Param, Preset, Project};

    use super::*;
    use crate::gpu::AdapterChoice;

    /// Shows a frame and returns its pixels and how many frames were simulated on the way.
    fn show(gpu: &Gpu, player: &mut Player, frame: u32) -> (Vec<u8>, u32) {
        let mut state = player.state.unwrap_or_else(|| EngineState::new(320, 240));
        state.seek(frame);
        player.set_state(state);
        let mut simulated = 0;
        while player.reached != Some(frame) {
            let before = player.solver.as_ref().map(Solver::frames);
            player.work(gpu, true, &mut || ()).expect("worked");
            let after = player.solver.as_ref().map(Solver::frames);
            simulated += u32::from(after != before && after > before);
        }
        let mut pixels = vec![0; 320 * 240 * 4];
        player
            .draw(gpu, &mut pixels, &mut || ())
            .expect("drawn")
            .expect("a frame");
        (pixels, simulated)
    }

    #[test]
    fn a_changed_key_only_costs_the_frames_after_it() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let mut project = Project::from(Preset::Smoke);
        let mut set = |kind, param, key: Key| {
            let id = project.graph.first(kind).expect("the preset has it").id;
            let node = project.graph.node_mut(id).expect("found above");
            node.value_mut(param).expect("the node has it").set_key(key);
            serde_json::to_vec(&project.plan().expect("a whole effect")).expect("written")
        };
        let mut player = Player::new(&gpu);
        let key = |frame, value| Key::new(frame, value, effectcore_core::Interpolation::Constant);
        set(NodeKind::Simulation, Param::Resolution, key(0, 0.0));
        player.set_plan(&set(NodeKind::Emitter, Param::Strength, key(0, 1.0)));
        show(&gpu, &mut player, 50);
        assert_eq!(player.memory.len(), 51);
        let (early, simulated) = show(&gpu, &mut player, 20);
        assert_eq!(simulated, 0, "a remembered frame is not simulated again");

        player.set_plan(&set(NodeKind::Render, Param::Exposure, key(0, 2.0)));
        assert_eq!(player.memory.len(), 51, "the look of the picture changes no frame");
        assert!(show(&gpu, &mut player, 20).0 != early, "but it changes the picture");

        let plan = set(NodeKind::Emitter, Param::Strength, key(35, 0.0));
        player.set_plan(&plan);
        assert_eq!(player.memory.len(), 35);
        let (changed, simulated) = show(&gpu, &mut player, 45);
        assert!(
            simulated <= 16,
            "goes on from the checkpoint, not in {simulated} frames"
        );
        let mut fresh = Player::new(&gpu);
        fresh.set_plan(&plan);
        assert!(show(&gpu, &mut fresh, 45).0 == changed, "the same as from the start");
    }

    /// Drawing between the frames must not touch the simulation.
    #[test]
    fn playing_shows_the_same_as_jumping() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let plan = |preset| {
            let project = Project::from(preset);
            serde_json::to_vec(&project.plan().expect("a whole effect")).expect("written")
        };
        let mut jumping = Player::new(&gpu);
        jumping.set_plan(&plan(Preset::SmallExplosion));
        let expected = show(&gpu, &mut jumping, 22).0;

        let mut playing = Player::new(&gpu);
        let mut state = EngineState::new(320, 240);
        state.set_playing(true);
        playing.set_state(state);
        playing.set_plan(&plan(Preset::Smoke));
        let mut pixels = vec![0; 320 * 240 * 4];
        let mut play = |player: &mut Player, last: u32| {
            while player.reached != Some(last) {
                if player.work(&gpu, true, &mut || ()).expect("worked") {
                    player.draw(&gpu, &mut pixels, &mut || ()).expect("drawn");
                }
            }
        };
        play(&mut playing, 9);
        playing.set_plan(&plan(Preset::SmallExplosion));
        play(&mut playing, 40);
        assert!(show(&gpu, &mut playing, 22).0 == expected);
    }

    #[test]
    fn a_loop_without_a_visible_end() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let mut project = Project::from(Preset::Smoke);
        project.timeline.frames = 40;
        let id = project.graph.first(NodeKind::Simulation).expect("the preset has it").id;
        let node = project.graph.node_mut(id).expect("found above");
        for (param, value) in [(Param::Resolution, 0.0), (Param::Warmup, 1.0), (Param::Seam, 0.5)] {
            *node.value_mut(param).expect("the node has it") = value.into();
        }
        let mut player = Player::new(&gpu);
        player.set_plan(&serde_json::to_vec(&project.plan().expect("a whole effect")).expect("written"));
        let mut frame = |frame| show(&gpu, &mut player, frame).0;
        let difference =
            |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64;
        let (last, first, usual) = (frame(39), frame(0), frame(38));
        assert!(
            difference(&last, &first) < 2.0 * difference(&usual, &last),
            "the step at the end is {} instead of {}",
            difference(&last, &first),
            difference(&usual, &last)
        );
        assert_eq!(player.memory.len(), 30 + 40 + 1);
    }

    /// Draws sheets with frames of presets for people to look at, and prints what they cost: up close above, and as far
    /// away as the camera of a game below.
    ///
    /// `EFFECTS=Granat,Bomba cargo test --release draws_sheets -- --ignored --nocapture`
    #[test]
    #[ignore = "makes pictures for people"]
    fn draws_sheets() {
        const COUNT: u32 = 10;
        let number = |name: &str, usual: f32| std::env::var(name).map_or(usual, |text| text.parse().expect("a number"));
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/sheets");
        std::fs::create_dir_all(&folder).expect("made");
        let wanted = std::env::var("EFFECTS").unwrap_or_default();
        let is_wanted = |preset: &Preset| wanted.split(',').any(|part| preset.label().contains(part));
        for preset in Preset::ALL.into_iter().filter(is_wanted) {
            let project = Project::from(preset);
            let plan = project.plan().expect("a whole effect");
            let mut player = Player::new(&gpu);
            player.set_plan(&serde_json::to_vec(&plan).expect("written"));
            let (width, height) = (320, 270);
            let mut sheet = vec![0_u8; (width * COUNT * height * 2 * 3) as usize];
            let last = plan.timeline.frames - 1;
            let (mut simulation, mut longest, mut count) = (0.0, 0.0_f32, 0.0);
            let (mut slowest, mut drawing) = (0.0_f32, 0.0_f32);
            // Most of an explosion happens at its start.
            let bend = if plan.loop_frames().1 > 0 {
                1.0
            } else {
                number("BEND", 2.2)
            };
            for column in 0..COUNT {
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a frame")]
                let frame = (((column + 1) as f32 / COUNT as f32).powf(bend) * last as f32).round() as u32;
                let mut state = EngineState::new(width, height);
                state.seek(frame);
                state.seek_number = column + 1;
                player.set_state(state);
                while player.reached != Some(frame) {
                    player.work(&gpu, true, &mut || ()).expect("worked");
                    let stats = player.solver.as_mut().map_or_default(Solver::take_stats);
                    longest = longest.max(stats.longest.as_secs_f32() * 1000.0);
                    simulation += player.simulation_ms;
                    slowest = slowest.max(player.simulation_ms);
                    count += 1.0;
                }
                let sides = glam::Vec3::from(player.solver.as_ref().expect("simulated").grid().size());
                for row in 0..2 {
                    state.camera.distance = number("CLOSE", 5.4);
                    if row == 1 {
                        state.camera.distance = number("DISTANCE", 30.0)
                            / crate::renderer::view_scale(sides)
                            / plan.at(0.0).render.magnification;
                        state.camera.pitch = 0.62;
                    }
                    player.set_state(state);
                    let mut pixels = vec![0; (width * height * 4) as usize];
                    let header = player
                        .draw(&gpu, &mut pixels, &mut || ())
                        .expect("drawn")
                        .expect("a frame");
                    drawing = drawing.max(header.total_ms);
                    for (at, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                        let at = u32::try_from(at).expect("small");
                        let (x, y) = (column * width + at % width, row * height + at / width);
                        let to = ((y * width * COUNT + x) * 3) as usize;
                        sheet[to..to + 3].copy_from_slice(&pixel[..3]);
                    }
                }
            }
            let solver = player.solver.as_ref().expect("simulated");
            let grid = solver.grid();
            println!(
                "{} | {:?} | {:.1} s | {:.1} x {:.1} m | {:.1} ms, at most {slowest:.1} ms | picture {drawing:.1} ms | {} MB | longest piece {longest:.1} ms",
                preset.label(),
                grid.cells,
                plan.timeline.frames as f32 / plan.timeline.rate as f32,
                grid.size()[0],
                grid.size()[1],
                simulation / count,
                crate::solver::needed_memory(grid, solver.has_dust()) >> 20,
            );
            let mut image = format!("P6 {} {} 255\n", width * COUNT, height * 2).into_bytes();
            image.extend(sheet);
            std::fs::write(folder.join(format!("{}.ppm", preset.label())), image).expect("written");
        }
    }

    /// Every example gets to its end without a broken number, keeps away from the walls of its box, and leaves nothing
    /// behind, unless it is a loop.
    #[test]
    fn every_example_stays_in_its_box_and_ends() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let mut wrong = Vec::new();
        let wanted = std::env::var("EFFECTS").unwrap_or_default();
        let is_wanted = |preset: &Preset| wanted.split(',').any(|part| preset.label().contains(part));
        for preset in Preset::ALL.into_iter().filter(is_wanted) {
            let mut project = Project::from(preset);
            let id = project.graph.first(NodeKind::Simulation).expect("needed").id;
            let node = project.graph.node_mut(id).expect("found above");
            *node.value_mut(Param::Resolution).expect("the node has it") = 0.0.into();
            let plan = project.plan().expect("a whole effect");
            let mut player = Player::new(&gpu);
            player.set_plan(&serde_json::to_vec(&plan).expect("written"));
            let (mut most, mut wall, mut end) = (0.0_f32, 0.0_f32, 0.0);
            let last = plan.timeline.frames - 1;
            for frame in (0..=last).step_by(15).chain([last]) {
                show(&gpu, &mut player, frame);
                let (all, walls) = player.solver.as_ref().expect("simulated").smoke(&gpu);
                assert!(all.is_finite(), "{preset:?} breaks at frame {frame}");
                (most, wall, end) = (most.max(all), wall.max(walls), all);
            }
            println!(
                "{preset:?}: {:.1} % at the walls, {:.1} % at the end",
                wall / most * 100.0,
                end / most * 100.0
            );
            let is_loop = plan.loop_frames().1 > 0 || preset.group() == effectcore_core::PresetGroup::Basics;
            if wall > most * 0.02 || (!is_loop && end > most * 0.06) {
                wrong.push(preset);
            }
        }
        assert!(wrong.is_empty(), "cut off by the box or by the end: {wrong:?}");
    }

    #[test]
    fn lost_frames_only_cost_time() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let mut project = Project::from(Preset::Smoke);
        let id = project.graph.first(NodeKind::Simulation).expect("needed").id;
        let node = project.graph.node_mut(id).expect("found above");
        *node.value_mut(Param::Resolution).expect("the node has it") = 0.0.into();
        let mut player = Player::new(&gpu);
        player.set_plan(&serde_json::to_vec(&project.plan().expect("a whole effect")).expect("written"));
        let (before, _) = show(&gpu, &mut player, 70);
        let used = player.memory.used();
        assert!(used > 0 && player.memory.len() == 71);

        assert!(!player.memory.make_room(Some(1 << 40)), "there is enough");
        assert!(player.memory.make_room(Some(1 << 20)));
        assert!(player.memory.used() <= used / 2 && player.memory.len() > 0);
        show(&gpu, &mut player, 0);
        let (after, _) = show(&gpu, &mut player, 70);
        assert!(before == after, "the same frame out of the simulation");
        assert!(player.memory.used() <= used / 2, "it does not grow again");

        let mut state = player.state.expect("set above");
        state.memory_limit = 10;
        player.set_state(state);
        assert!(player.memory.used() <= 10 << 20 && player.memory.limit() == 10 << 20);
        state.memory_limit = 2048;
        player.set_state(state);
        show(&gpu, &mut player, 0);
        assert!(show(&gpu, &mut player, 70).0 == before);

        state = player.state.expect("set above");
        state.set_hidden(true);
        player.set_state(state);
        assert_eq!(player.memory.used(), 0, "nobody looks");
        assert!(show(&gpu, &mut player, 70).0 == before);
        assert_eq!(player.memory.used(), 0);
        state = player.state.expect("set above");
        state.set_hidden(false);
        player.set_state(state);
        show(&gpu, &mut player, 0);
        assert!(show(&gpu, &mut player, 70).0 == before);
        assert_eq!(player.memory.used(), used);
    }

    #[test]
    fn wind_carries_the_smoke_to_the_wall() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let at_the_wall = |wind: f32| {
            let mut project = Project::from(Preset::Smoke);
            let id = project.graph.first(NodeKind::Simulation).expect("needed").id;
            let node = project.graph.node_mut(id).expect("found above");
            for (param, value) in [(Param::Resolution, 0.0), (Param::Wind, wind)] {
                *node.value_mut(param).expect("the node has it") = value.into();
            }
            let mut player = Player::new(&gpu);
            player.set_plan(&serde_json::to_vec(&project.plan().expect("a whole effect")).expect("written"));
            show(&gpu, &mut player, 30);
            let (all, walls) = player.solver.as_ref().expect("simulated").smoke(&gpu);
            walls / all
        };
        let (still, windy) = (at_the_wall(0.0), at_the_wall(4.0));
        assert!(windy > still + 0.01, "{windy} with wind, {still} without");
    }

    /// Draws some frames for people to look at, and prints what they cost.
    ///
    /// `EFFECT=project.json FRAMES=10,40 cargo test --release draws_frames -- --ignored --nocapture`
    #[test]
    #[ignore = "makes pictures for people"]
    fn draws_frames() {
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/frames");
        std::fs::create_dir_all(&folder).expect("made");
        let effect = std::env::var("EFFECT").expect("the file of a project");
        let name = Path::new(&effect)
            .file_stem()
            .expect("a file")
            .to_string_lossy()
            .into_owned();
        let project = Project::from_json(&std::fs::read_to_string(&effect).expect("read")).expect("a project");
        let frames = std::env::var("FRAMES").unwrap_or_else(|_| "30,90,149".to_owned());
        let frames: Vec<u32> = frames
            .split(',')
            .map(|frame| frame.parse().expect("a number"))
            .collect();
        let mut player = Player::new(&gpu);
        let mut state = EngineState::new(640, 480);
        player.set_plan(&serde_json::to_vec(&project.plan().expect("a whole effect")).expect("written"));
        let mut pixels = vec![0; 640 * 480 * 4];
        for frame in frames {
            state.seek(frame);
            player.set_state(state);
            let (mut simulation, mut longest, mut count) = (0.0, 0.0_f32, 0.0);
            while player.reached != Some(frame) {
                player.work(&gpu, true, &mut || ()).expect("worked");
                let stats = player.solver.as_mut().map_or_default(Solver::take_stats);
                longest = longest.max(stats.longest.as_secs_f32() * 1000.0);
                simulation += player.simulation_ms;
                count += 1.0;
            }
            let header = player
                .draw(&gpu, &mut pixels, &mut || ())
                .expect("drawn")
                .expect("a frame");
            println!(
                "frame {frame}: simulation {:.1} ms, longest piece {longest:.1} ms, steps {}, picture {:.1} ms",
                simulation / count,
                header.substeps,
                header.total_ms
            );
            let mut image = b"P6 640 480 255\n".to_vec();
            image.extend(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]),
            );
            std::fs::write(folder.join(format!("{name}-{frame:03}.ppm")), image).expect("written");
        }
    }
}
