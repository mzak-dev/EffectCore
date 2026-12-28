//! Turns frames of the simulation into volumes that a game can draw.
//!
//! Such a file has bytes for smoke, fire, sun and sky, layer by layer from the bottom to the top, and in every layer
//! all frames beside each other.

use effectcore_core::{Look, Playing, RenderSettings};
use glam::Vec3;

use crate::solver::Grid;

/// Direction in which the light of the sun flies.
const SUN: Vec3 = Vec3::new(0.62, -0.616, -0.485);
/// Part of the light that is lost in smoke; the rest goes on after it was scattered.
const SHADE: f32 = 0.35;
/// The same for the light of the sky.
const SKY_SHADE: f32 = 0.2;
/// Light lost per meter in smoke of density 1, and in burning gas, as in `scene.wgsl`.
const EXTINCTION: f32 = 9.0;
const FLAME: f32 = 2.5;
/// How much light a shader gives a fire of 1.
const GAME_FIRE: f32 = 2.0;

/// What the light meets in one frame, for every cell.
#[derive(Debug, Clone, Default)]
pub(crate) struct Fields {
    /// Light lost per meter.
    pub(crate) smoke: Vec<f32>,
    /// Light given off per meter.
    pub(crate) fire: Vec<f32>,
    /// Color of the smoke times its amount, and the amount, for all cells together.
    pub(crate) color: [f64; 4],
}

/// Reads a frame as the shaders of the solver pack it. The rows are filled up to 64 cells.
pub(crate) fn unpack(matter: &[u32], dust: Option<&[u32]>, grid: &Grid, render: &RenderSettings) -> Fields {
    let [width, height, depth] = grid.cells.map(|cells| cells as usize);
    let sides = Vec3::from(grid.size());
    let thinness = crate::renderer::USUAL_SIDE / sides.element_product().cbrt();
    let extinction = render.density * EXTINCTION * thinness;
    let row = width.next_multiple_of(64);
    let mut fields = Fields {
        smoke: Vec::with_capacity(width * height * depth),
        fire: Vec::with_capacity(width * height * depth),
        color: [0.0; 4],
    };
    for line in 0..height * depth {
        for cell in line * row..line * row + width {
            let [soot, heat] =
                [0, 16].map(|shift| half::f16::from_bits((matter[cell] >> shift & 0xffff) as u16).to_f32());
            let soot = soot * extinction;
            let mut smoke = soot;
            let mut color = Vec3::splat(soot * render.brightness);
            if let Some(dust) = dust {
                let [red, green, blue, root] = dust[cell].to_le_bytes().map(|byte| f32::from(byte) / 255.0);
                let square = (root * root).min(0.97);
                let dirt = 2.0 * square / (1.0 - square) * extinction;
                smoke += dirt;
                color += Vec3::new(red, green, blue) / root.max(1.0e-4) * dirt;
            }
            for (sum, part) in fields.color.iter_mut().zip(color.extend(smoke).to_array()) {
                *sum += f64::from(part);
            }
            let temperature = heat + render.fire_shift;
            let flame = FLAME * thinness * smooth_step(900.0, 1500.0, temperature);
            let glow = 1.6 * (temperature / 2000.0).powi(4) * smooth_step(800.0, 1450.0, temperature) * render.fire;
            fields.smoke.push(smoke);
            fields.fire.push(glow * (smoke + flame));
        }
    }
    fields
}

fn smooth_step(from: f32, to: f32, value: f32) -> f32 {
    let share = ((value - from) / (to - from)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// The box of the volume; the effect stands in the middle of its bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cut {
    /// Cells along each side.
    pub(crate) cells: usize,
    /// Sides in meters.
    pub(crate) size: [f32; 3],
    /// How much larger than simulated the effect is.
    pub(crate) scale: f32,
}

/// How much of which cell goes into each new cell along one side.
struct Shares(Vec<Vec<(usize, f32)>>);

impl Shares {
    /// From `count` cells with this side, the first of which begins at `start`, to `cells` new ones in a range.
    fn new(count: usize, cell: f32, start: f32, cells: usize, range: [f32; 2], has_floor: bool) -> Self {
        let step = (range[1] - range[0]) / cells as f32;
        let reach = step.max(cell);
        let shares = (0..cells).map(|index| {
            let middle = range[0] + (index as f32 + 0.5) * step;
            let mut shares: Vec<(usize, f32)> = Vec::new();
            let mut sum = 0.0;
            #[expect(clippy::cast_possible_truncation, reason = "a few hundred cells at most")]
            let first = ((middle - reach - start) / cell - 0.5).ceil() as i32;
            for source in first.. {
                let share = 1.0 - ((start + (source as f32 + 0.5) * cell - middle) / reach).abs();
                if share < 0.0 {
                    break;
                }
                sum += share;
                // Below the floor it goes on as above, everywhere else there is nothing outside of the box.
                let source = if has_floor { source.max(0) } else { source };
                if let Some(source) = usize::try_from(source).ok().filter(|source| *source < count) {
                    shares.push((source, share));
                }
            }
            for (_, share) in &mut shares {
                *share /= sum;
            }
            shares
        });
        Self(shares.collect())
    }
}

/// Averages the cells of an effect into those of the volume; x runs fastest, then y, then z.
pub(crate) fn cut(values: &[f32], grid: &Grid, cut: &Cut) -> Vec<f32> {
    let [width, height, depth] = grid.cells.map(|cells| cells as usize);
    let n = cut.cells;
    let range = |axis: usize, low: f32, high: f32| [low, high].map(|part| part * cut.size[axis] / cut.scale);
    let (across, up, along) = (range(0, -0.5, 0.5), range(1, 0.0, 1.0), range(2, -0.5, 0.5));
    let side = grid.size()[0];
    let x_shares = Shares::new(width, grid.cell, side * -0.5, n, across, false);
    let y_shares = Shares::new(height, grid.cell, 0.0, n, up, true);
    let z_shares = Shares::new(depth, grid.cell, side * -0.5, n, along, false);
    let rows: Vec<f32> = values
        .chunks_exact(width)
        .flat_map(|row| {
            let sum = |shares: &Vec<(usize, f32)>| shares.iter().map(|(cell, share)| row[*cell] * share).sum::<f32>();
            x_shares.0.iter().map(sum)
        })
        .collect();
    let mut layers = vec![0.0; n * n * depth];
    for (layer, target) in rows.chunks_exact(n * height).zip(layers.chunks_exact_mut(n * n)) {
        for (shares, row) in y_shares.0.iter().zip(target.chunks_exact_mut(n)) {
            add_shares(row, layer, shares);
        }
    }
    let mut result = vec![0.0; n * n * n];
    for (shares, layer) in z_shares.0.iter().zip(result.chunks_exact_mut(n * n)) {
        add_shares(layer, &layers, shares);
    }
    result
}

/// Adds parts of rows, which are as long as the target, to it.
fn add_shares(target: &mut [f32], source: &[f32], shares: &[(usize, f32)]) {
    let len = target.len();
    for (index, share) in shares {
        for (sum, value) in target.iter_mut().zip(&source[index * len..][..len]) {
            *sum += value * share;
        }
    }
}

/// One frame of the volume while it comes together.
#[derive(Debug, Clone, Default)]
pub(crate) struct Frame {
    pub(crate) smoke: Vec<f32>,
    pub(crate) fire: Vec<f32>,
}

impl Frame {
    /// Adds a share of a simulated frame. With `is_peak` the brightest fire counts, so that a flash is not lost between
    /// two frames.
    pub(crate) fn add(&mut self, smoke: &[f32], fire: &[f32], share: f32, is_peak: bool) {
        self.smoke.resize(smoke.len(), 0.0);
        self.fire.resize(fire.len(), 0.0);
        for (sum, value) in self.smoke.iter_mut().zip(smoke) {
            *sum += value * share;
        }
        for (sum, value) in self.fire.iter_mut().zip(fire) {
            *sum = if is_peak { sum.max(*value) } else { *sum + value * share };
        }
    }

    /// Smoke, fire, sun and sky as bytes, in the order of the fields.
    pub(crate) fn bake(&self, cut: &Cut, look: &Look, density: f32) -> Vec<[u8; 4]> {
        // Everything is per meter, and the meters have grown.
        let factor = density / cut.scale;
        let lost: Vec<f32> = self
            .smoke
            .iter()
            .map(|smoke| (smoke * factor).min(look.thick))
            .collect();
        let (sun, sky) = light(&lost, cut);
        let bytes = lost.iter().enumerate().map(|(index, lost)| {
            let wanted = self.smoke[index] * factor;
            // Where the volume cannot be as dense, the fire would shine through.
            let hidden = if wanted > look.thick { look.thick / wanted } else { 1.0 };
            let fire = self.fire[index] * factor * hidden;
            let fire = (fire / (GAME_FIRE * look.glow)).sqrt() / look.burn;
            [stored_smoke(lost / look.thick, look), fire, sun[index], sky[index]].map(byte)
        });
        let mut bytes: Vec<[u8; 4]> = bytes.collect();
        // Light in empty air is never seen, and without it the file is much smaller.
        let is_near = near_matter(&bytes, cut.cells);
        for (cell, _) in bytes.iter_mut().zip(is_near).filter(|(_, is_near)| !is_near) {
            [cell[2], cell[3]] = [255; 2];
        }
        bytes
    }
}

/// Whether there is smoke or fire in a cell or so close to it that the filter of a texture mixes them.
fn near_matter(bytes: &[[u8; 4]], n: usize) -> Vec<bool> {
    const NEAR: usize = 2;
    let mut is_near: Vec<bool> = bytes.iter().map(|cell| cell[0] > 0 || cell[1] > 0).collect();
    for step in [1, n, n * n] {
        let old = is_near.clone();
        for (index, is_near) in is_near.iter_mut().enumerate() {
            let place = index / step % n;
            let first = index - place.min(NEAR) * step;
            let last = index + (n - 1 - place).min(NEAR) * step;
            *is_near = (first..=last).step_by(step).any(|index| old[index]);
        }
    }
    is_near
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "cut to the range of a byte"
)]
fn byte(share: f32) -> u8 {
    (share.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The number from which a shader gets this part of the densest smoke back while noise of medium strength eats at the
/// edges: `smoothstep(0, 0.45, (min(number * gain, 1) - edge) / (1 - edge))`, where `edge` is the noise times `rough`.
fn stored_smoke(share: f32, look: &Look) -> f32 {
    let edge = look.rough * 0.5;
    let share = share.clamp(0.0, 1.0);
    let step = 0.5 - ((1.0 - 2.0 * share).asin() / 3.0).sin();
    // Very thin smoke fades out instead of ending at the edge.
    let start = (share / 0.02).min(1.0);
    (edge + (1.0 - edge) * 0.45 * step) * start / look.gain
}

/// How much light of the sun and of the sky arrives in every cell.
fn light(lost: &[f32], cut: &Cut) -> (Vec<f32>, Vec<f32>) {
    let n = cut.cells;
    let [width, height, depth] = cut.size.map(|side| side / n as f32);
    let at = |x: usize, y: usize, z: usize| x + n * (y + n * z);
    let mut sun = vec![1.0_f32; n * n * n];
    let path = width / SUN.x;
    // The light comes from below x, from above and from beyond z.
    let (up, along) = (-SUN.y * path / height, -SUN.z * path / depth);
    for x in 1..n {
        for z in 0..n {
            for y in 0..n {
                let before = |y: usize, z: usize| {
                    if y < n && z < n {
                        let cell = at(x - 1, y, z);
                        sun[cell] * (-lost[cell] * path * SHADE).exp()
                    } else {
                        1.0
                    }
                };
                sun[at(x, y, z)] = between(before, y as f32 + up, z as f32 + along);
            }
        }
    }
    let mut sky = vec![1.0_f32; n * n * n];
    let mut layer = vec![1.0_f32; n * n];
    for y in (0..n - 1).rev() {
        for z in 0..n {
            for x in 0..n {
                layer[x + n * z] *= (-lost[at(x, y + 1, z)] * height * SKY_SHADE).exp();
            }
        }
        // Some of it comes from the sides.
        let old = layer.clone();
        for z in 0..n {
            for x in 0..n {
                let near = |x: usize, z: usize| if x < n && z < n { old[x + n * z] } else { 1.0 };
                let sides = near(x.wrapping_sub(1), z) + near(x + 1, z) + near(x, z.wrapping_sub(1)) + near(x, z + 1);
                layer[x + n * z] = 0.6 * old[x + n * z] + 0.1 * sides;
                sky[at(x, y, z)] = layer[x + n * z];
            }
        }
    }
    (sun, sky)
}

/// A value between four neighbors; the place is not negative.
fn between(value: impl Fn(usize, usize) -> f32, y: f32, z: f32) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "not negative and small"
    )]
    let (low_y, low_z) = (y.floor() as usize, z.floor() as usize);
    let (share_y, share_z) = (y.fract(), z.fract());
    let row = |z| value(low_y, z) * (1.0 - share_y) + value(low_y + 1, z) * share_y;
    row(low_z) * (1.0 - share_z) + row(low_z + 1) * share_z
}

/// All frames beside each other, as they are in the file.
#[derive(Debug)]
pub(crate) struct Sheet {
    columns: usize,
    cells: usize,
    pub(crate) bytes: Vec<u8>,
}

impl Sheet {
    pub(crate) fn new(columns: usize, cells: usize) -> Self {
        Self {
            columns,
            cells,
            bytes: vec![0; cells * (cells * columns).pow(2) * 4],
        }
    }

    /// Puts a frame in its place: row by row, and from left to right.
    pub(crate) fn put(&mut self, index: usize, frame: &[[u8; 4]]) {
        let n = self.cells;
        let side = n * self.columns;
        let (column, row) = (index % self.columns, index / self.columns);
        for (line, cells) in frame.chunks_exact(n).enumerate() {
            let (y, z) = (line % n, line / n);
            let start = (y * side * side + (row * n + z) * side + column * n) * 4;
            self.bytes[start..start + n * 4].copy_from_slice(cells.as_flattened());
        }
    }
}

/// How a volume with a box of its own is played: a third of the frames for the quick start, unless the effect is so
/// short that there are enough for all of it.
pub(crate) fn playing(frames: u32, seconds: f32, loops: bool) -> Playing {
    /// Seconds that count as the start.
    const START: f32 = 0.8;
    if loops {
        return Playing::Loop {
            rate: frames as f32 / seconds,
        };
    }
    let last = (frames - 1) as f32;
    let mid = (last * 0.41).round();
    let quick = START.max(seconds * mid / last * 0.4).min(seconds * mid / last);
    Playing::Once {
        mid,
        quick,
        slow: seconds - quick,
    }
}

/// The seconds of an effect that are `seconds` long at which the frames of the volume are taken.
pub(crate) fn times(playing: &Playing, frames: u32, seconds: f32) -> Vec<f32> {
    let last = (frames - 1) as f32;
    (0..frames)
        .map(|frame| {
            let frame = frame as f32;
            match *playing {
                // A loop has to come around in the frames there are, also when that changes its speed a little.
                Playing::Loop { .. } => frame / (last + 1.0) * seconds,
                Playing::Once { mid, quick, .. } if frame <= mid => frame / mid * quick,
                Playing::Once { mid, quick, slow } => quick + (frame - mid) / (last - mid) * slow,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        thick: 7.0,
        gain: 1.5,
        rough: 0.6,
        glow: 7.0,
        burn: 1.0,
    };

    fn whole(cells: usize) -> Cut {
        Cut {
            cells,
            size: [4.0; 3],
            scale: 1.0,
        }
    }

    #[test]
    fn cutting_keeps_places_and_amounts() {
        let grid = Grid::new(32, 4.0, 4.0);
        let mut values = vec![0.0; 32 * 32 * 32];
        // Low, at small x and in the middle of z.
        for z in 14..18 {
            for y in 2..6 {
                for x in 4..8 {
                    values[x + 32 * (y + 32 * z)] = 1.0;
                }
            }
        }
        let middle = |values: &[f32], n: usize| {
            let mut sum = Vec3::ZERO;
            for (index, value) in values.iter().enumerate() {
                sum += Vec3::new((index % n) as f32, (index / n % n) as f32, (index / n / n) as f32) * *value;
            }
            (sum / values.iter().sum::<f32>() + 0.5) / n as f32
        };
        for cells in [16, 48] {
            let small = cut(&values, &grid, &whole(cells));
            let part = small.iter().sum::<f32>() / (cells as f32 / 32.0).powi(3);
            assert!((part - 64.0).abs() < 2.0, "{part} of 64 are left");
            assert!((middle(&small, cells) - middle(&values, 32)).length() < 0.01);
        }
        let larger = cut(
            &values,
            &grid,
            &Cut {
                scale: 2.0,
                ..whole(32)
            },
        );
        assert!((middle(&larger, 32).y - 0.25).abs() < 0.01, "twice as high");
    }

    #[test]
    fn a_shader_gets_the_density_back() {
        for share in [0.05, 0.3, 0.7, 1.0] {
            let edge = LOOK.rough * 0.5;
            let carved = smooth_step(
                0.0,
                0.45,
                ((stored_smoke(share, &LOOK) * LOOK.gain).min(1.0) - edge) / (1.0 - edge),
            );
            assert!((carved - share).abs() < 0.01, "{carved} instead of {share}");
        }
        assert!(stored_smoke(0.0, &LOOK).abs() < 1.0e-6);
    }

    #[test]
    fn smoke_throws_a_shadow_away_from_the_sun() {
        let cut = whole(16);
        let at = |x: usize, y: usize, z: usize| x + 16 * (y + 16 * z);
        let mut lost = vec![0.0; 16 * 16 * 16];
        for (x, y, z) in [(5, 10, 9), (5, 11, 9), (5, 10, 10), (5, 11, 10)] {
            lost[at(x, y, z)] = 50.0;
        }
        let (sun, sky) = light(&lost, &cut);
        assert!(sun[at(7, 8, 8)] < 0.5, "{}", sun[at(7, 8, 8)]);
        assert!((sun[at(3, 12, 11)] - 1.0).abs() < 1.0e-6, "in front of it is light");
        assert!(sky[at(5, 9, 9)] < 0.5 && (sky[at(5, 14, 9)] - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn frames_lie_beside_each_other_in_every_layer() {
        let mut sheet = Sheet::new(8, 4);
        let mut frame = vec![[0; 4]; 64];
        frame[1 + 4 * (2 + 4 * 3)] = [1, 2, 3, 4];
        sheet.put(8 * 5 + 6, &frame);
        // vec3((uv + vec2(column, row)) / 8, y), with x and z in uv.
        let (x, z, layer) = (6 * 4 + 1, 5 * 4 + 3, 2);
        let index = (layer * 32 * 32 + z * 32 + x) * 4;
        assert_eq!(sheet.bytes.len(), 4 * 32 * 32 * 4);
        assert_eq!(sheet.bytes[index..index + 4], [1, 2, 3, 4]);
        assert_eq!(sheet.bytes.iter().filter(|byte| **byte != 0).count(), 4);
    }

    #[test]
    fn the_start_gets_the_most_frames() {
        let playing = playing(64, 6.0, false);
        let times = times(&playing, 64, 6.0);
        assert!(times[1] < 0.04 && (times[63] - 6.0).abs() < 1.0e-4);
        assert!(times.is_sorted());
        let short = super::times(&super::playing(64, 1.0, false), 64, 1.0);
        assert!((short[26] - 26.0 / 63.0).abs() < 0.01, "evenly when there are enough");
    }
}
