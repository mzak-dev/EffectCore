//! Pictures of an effect beside each other in one image, for games that show it as a flat animation.

use std::sync::LazyLock;

use color_eyre::eyre::{Result, bail};
use effectcore_core::{FlipbookOptions, Plan, View};
use effectcore_protocol::{Camera, EngineState, MAX_HEIGHT};
use glam::Vec3;

use crate::gpu::Gpu;
use crate::player::Player;
use crate::renderer::{Lens, place_of_effect};

/// Megabytes on the graphics card for frames, so that most effects are simulated only once.
const MEMORY: u32 = 4096;
/// Pixels along each side of the pictures that find out where the effect is.
const PROBE: u32 = 512;
/// Half of the view of those pictures: 45 degrees to each side.
const PROBE_HALF: f32 = 2.5;
/// How often the camera goes back when the effect does not even fit into that.
const RETREATS: u32 = 4;
/// Alpha below which nobody sees that something is cut off.
const VISIBLE: u8 = 4;
/// Empty part of a picture along each edge, so that neighbors do not shine through when it is drawn small.
const MARGIN: f32 = 0.03;

/// A finished image and what a game has to know about it.
#[derive(Debug)]
pub(crate) struct Flipbook {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Pixels along each side of a picture.
    pub(crate) cell: u32,
    /// Straight RGBA in sRGB, row by row.
    pub(crate) pixels: Vec<u8>,
    pub(crate) rate: f32,
    pub(crate) seconds: f32,
    pub(crate) loops: bool,
    /// Where the effect stands on the ground, from the top left corner of a picture at 0 to the bottom right one at 1.
    pub(crate) origin: [f32; 2],
    /// How wide a picture is there.
    pub(crate) meters: f32,
}

impl Flipbook {
    /// A picture on its own.
    pub(crate) fn picture(&self, number: u32) -> Vec<u8> {
        let columns = self.width / self.cell;
        let (left, top) = (number % columns * self.cell, number / columns * self.cell);
        let rows = (top..top + self.cell).flat_map(|y| {
            let start = ((y * self.width + left) * 4) as usize;
            &self.pixels[start..start + (self.cell * 4) as usize]
        });
        rows.copied().collect()
    }
}

/// The frames of the effect that are shown, and how many of the pictures pass in a second.
fn frames(options: &FlipbookOptions, plan: &Plan) -> Result<(Vec<u32>, f32, bool)> {
    let end = plan.timeline.frames.saturating_sub(1);
    let (first, last) = (options.first, options.last.unwrap_or(end).min(end));
    if first >= last {
        bail!("the first frame has to come before the last one");
    }
    let count = options.count();
    let loops = options.loops.unwrap_or(plan.loop_frames().1 > 0);
    // After the last picture of a loop comes the first one again, and not a second copy of it.
    let (way, steps) = if loops {
        (last - first + 1, count)
    } else {
        (last - first, count - 1)
    };
    // ponytail: the nearest frame, half a frame off at most; mix two of them if an animation is seen to stutter.
    let frames = (0..count)
        .map(|number| first + (number * way * 2 + steps) / (steps * 2))
        .map(|frame| frame.min(last));
    let rate = plan.timeline.rate.max(1) as f32 * steps as f32 / way as f32;
    Ok((frames.collect(), rate, loops))
}

/// Simulates an effect and draws all of its pictures. `None` when it was cancelled.
pub(crate) fn make(
    gpu: &Gpu,
    plan: &Plan,
    options: &FlipbookOptions,
    is_cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
) -> Result<Option<Flipbook>> {
    let (frames, rate, loops) = frames(options, plan)?;
    let cell = options.cell();
    let mut player = Player::new(gpu);
    player.set_plan(&serde_json::to_vec(plan)?);

    let mut state = EngineState::new(PROBE, PROBE);
    state.memory_limit = MEMORY;
    state.camera = camera(options.view);
    let mut lens = Lens {
        half: PROBE_HALF,
        is_transparent: true,
        has_particles: options.holds_particles,
        ..Lens::default()
    };
    let (warmup, seam) = plan.loop_frames();
    let all = (warmup + seam + frames[frames.len() - 1] + 1) as f32;
    let mut done = 0.0_f32;
    let mut is_wanted = |remembered: u32| {
        done = done.max((remembered as f32 / all).min(1.0) * 0.6);
        progress(done);
        !is_cancelled()
    };

    // One view for all pictures, in which none of them is cut off.
    let mut pixels = vec![0; (PROBE * PROBE * 4) as usize];
    let mut bounds = Bounds::NONE;
    for retreat in 0..=RETREATS {
        bounds = Bounds::NONE;
        for frame in &frames {
            if !player.picture_of(gpu, *frame, &mut state, lens, &mut pixels, &mut is_wanted)? {
                return Ok(None);
            }
            bounds.add(&pixels);
        }
        if bounds == Bounds::NONE && !lens.has_particles {
            // There are only sparks.
            lens.has_particles = true;
            continue;
        }
        if !bounds.touches_edge() || retreat == RETREATS {
            break;
        }
        state.camera.distance *= 1.6;
    }
    lens.has_particles = true;
    let margin = (cell as f32 * MARGIN).max(2.0);
    (lens.middle, lens.half) = bounds.view(cell as f32 / (cell as f32 - 2.0 * margin));

    // Twice as large, so that thin smoke is smooth and sparks have no steps.
    let factor = if cell * 2 <= MAX_HEIGHT { 2 } else { 1 };
    (state.width, state.height) = (cell * factor, cell * factor);
    let (width, height) = (options.columns * cell, options.rows * cell);
    let mut sheet = vec![0_u8; (width * height * 4) as usize];
    let mut pixels = vec![0; (cell * factor * cell * factor * 4) as usize];
    for (number, frame) in (0_u32..).zip(&frames) {
        if !player.picture_of(gpu, *frame, &mut state, lens, &mut pixels, &mut |_| !is_cancelled())? {
            return Ok(None);
        }
        let picture = finish(&pixels, cell as usize, factor as usize);
        let (left, top) = (number % options.columns * cell, number / options.columns * cell);
        for (y, row) in (top..).zip(picture.chunks_exact((cell * 4) as usize)) {
            let start = ((y * width + left) * 4) as usize;
            sheet[start..start + row.len()].copy_from_slice(row);
        }
        progress(0.6 + 0.3 * (number + 1) as f32 / frames.len() as f32);
    }
    let sides = Vec3::from(player.sides().unwrap_or([1.0; 3]));
    let (origin, meters) = place_of_effect(&state.camera, &lens, sides);
    Ok(Some(Flipbook {
        width,
        height,
        cell,
        pixels: sheet,
        rate,
        seconds: frames.len() as f32 / rate,
        loops,
        origin,
        meters: meters * plan.at(0.0).render.magnification,
    }))
}

fn camera(view: Option<View>) -> Camera {
    view.map_or_else(
        || Camera {
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        },
        |View { yaw, pitch, distance }| Camera { yaw, pitch, distance },
    )
}

/// The part of the pictures of [`PROBE`] pixels in which something is seen, in pixels: left, top, right and bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    low: [u32; 2],
    high: [u32; 2],
}

impl Bounds {
    const NONE: Self = Self {
        low: [PROBE; 2],
        high: [0; 2],
    };

    fn add(&mut self, pixels: &[u8]) {
        for (index, pixel) in (0_u32..).zip(pixels.as_chunks::<4>().0) {
            if pixel[3] >= VISIBLE {
                let place = [index % PROBE, index / PROBE];
                for axis in 0..2 {
                    self.low[axis] = self.low[axis].min(place[axis]);
                    self.high[axis] = self.high[axis].max(place[axis]);
                }
            }
        }
    }

    fn touches_edge(&self) -> bool {
        self.low.contains(&0) || self.high.contains(&(PROBE - 1))
    }

    /// Middle and half of the smallest square around it, made larger by a factor.
    fn view(&self, factor: f32) -> ([f32; 2], f32) {
        if self.low[0] > self.high[0] {
            return ([0.0; 2], 1.0);
        }
        // Something in a neighboring pixel may have been missed.
        let place = |pixel: f32| (pixel / PROBE as f32 * 2.0 - 1.0) * PROBE_HALF;
        let low = self.low.map(|pixel| place(pixel as f32 - 1.0));
        let high = self.high.map(|pixel| place(pixel as f32 + 2.0));
        let half = f32::max(high[0] - low[0], high[1] - low[1]) * 0.5;
        (
            [f32::midpoint(low[0], high[0]), -f32::midpoint(low[1], high[1])],
            half * factor,
        )
    }
}

static LIGHT: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|code| {
        let code = code as f32 / 255.0;
        if code <= 0.04045 {
            code / 12.92
        } else {
            ((code + 0.055) / 1.055).powf(2.4)
        }
    })
});

/// Makes a square picture smaller by a factor and gives transparent pixels the colors next to them.
fn finish(pixels: &[u8], side: usize, factor: usize) -> Vec<u8> {
    let light = &*LIGHT;
    // Light times alpha, and alpha, as sums over smaller and smaller squares.
    let mut levels = vec![vec![[0.0_f32; 4]; side * side]];
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (index % (side * factor) / factor, index / (side * factor) / factor);
        let alpha = f32::from(pixel[3]) / 255.0;
        let sum = &mut levels[0][y * side + x];
        for channel in 0..3 {
            sum[channel] += light[usize::from(pixel[channel])] * alpha;
        }
        sum[3] += alpha;
    }
    let samples = (factor * factor) as f32;
    let alphas: Vec<f32> = levels[0].iter().map(|sum| sum[3] / samples).collect();
    let mut across = side;
    while across > 1 {
        let half = across.div_ceil(2);
        let mut smaller = vec![[0.0_f32; 4]; half * half];
        for (index, sum) in levels[levels.len() - 1].iter().enumerate() {
            let to = &mut smaller[index / across / 2 * half + index % across / 2];
            for (to, part) in to.iter_mut().zip(sum) {
                *to += part;
            }
        }
        levels.push(smaller);
        across = half;
    }
    let mut finished = Vec::with_capacity(side * side * 4);
    for (index, alpha) in alphas.iter().enumerate() {
        let (mut x, mut y, mut across) = (index % side, index / side, side);
        let mut color = [0.0; 3];
        for level in &levels {
            let sum = level[y * across + x];
            if sum[3] > 0.0 {
                color = [0, 1, 2].map(|channel| sum[channel] / sum[3]);
                break;
            }
            (x, y, across) = (x / 2, y / 2, across.div_ceil(2));
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "rounded and between 0 and 255"
        )]
        let code = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        finished.extend(color.map(|light| code(encode_srgb(light))));
        finished.push(code(*alpha));
    }
    finished
}

fn encode_srgb(light: f32) -> f32 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use effectcore_core::{Preset, Project};

    use super::*;

    #[test]
    fn frames_are_spread_evenly() {
        let mut project = Project::from(Preset::SmallExplosion);
        project.timeline.frames = 101;
        project.timeline.rate = 30;
        let plan = project.plan().expect("a whole effect");
        let options = |first, last, loops| FlipbookOptions {
            columns: 5,
            rows: 1,
            first,
            last,
            loops: Some(loops),
            ..FlipbookOptions::default()
        };
        let (once, rate, _) = frames(&options(0, None, false), &plan).expect("possible");
        assert_eq!(once, [0, 25, 50, 75, 100]);
        assert!((rate - 1.2).abs() < 1.0e-5);
        let (part, _, _) = frames(&options(10, Some(18), false), &plan).expect("possible");
        assert_eq!(part, [10, 12, 14, 16, 18]);
        let (repeated, rate, _) = frames(&options(0, Some(49), true), &plan).expect("possible");
        assert_eq!(repeated, [0, 10, 20, 30, 40], "the end is not the start again");
        assert!((rate - 3.0).abs() < 1.0e-5);
        assert!(frames(&options(40, Some(40), false), &plan).is_err(), "nothing moves");
    }

    #[test]
    fn transparent_pixels_get_the_color_beside_them() {
        // Eight pixels across become four; only one of them is seen.
        let mut pixels = vec![0_u8; 8 * 8 * 4];
        for (x, y) in [(2, 2), (3, 2), (2, 3)] {
            pixels[(y * 8 + x) * 4..][..4].copy_from_slice(&[200, 100, 50, 255]);
        }
        let picture = finish(&pixels, 4, 2);
        let picture = picture.as_chunks::<4>().0;
        assert_eq!(
            picture[5],
            [200, 100, 50, 191],
            "the color is not darker where a part is empty"
        );
        for (index, pixel) in picture.iter().enumerate().filter(|(index, _)| *index != 5) {
            assert_eq!(*pixel, [200, 100, 50, 0], "pixel {index}");
        }
    }

    #[test]
    fn the_view_holds_everything() {
        let mut pixels = vec![0_u8; (PROBE * PROBE * 4) as usize];
        let mut bounds = Bounds::NONE;
        bounds.add(&pixels);
        assert_eq!(bounds.view(1.0), ([0.0; 2], 1.0), "an effect that is never seen");
        for [x, y] in [[300, 100], [340, 220]] {
            pixels[((y * PROBE + x) * 4 + 3) as usize] = 255;
        }
        bounds.add(&pixels);
        assert!(!bounds.touches_edge());
        let ([x, y], half) = bounds.view(1.0);
        let pixel = PROBE_HALF * 2.0 / PROBE as f32;
        assert!((x - (320.5 - 256.0) * pixel).abs() < 1.0e-4 && (y - (256.0 - 160.5) * pixel).abs() < 1.0e-4);
        assert!((half - 61.5 * pixel).abs() < 1.0e-4);
    }
}
