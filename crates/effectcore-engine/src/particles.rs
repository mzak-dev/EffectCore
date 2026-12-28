//! Sparks, clods and burning drops: small things that fly on their own.
//!
//! Where one is depends only on its node, its number and the time, so nothing has to be remembered between frames.

use std::f32::consts::TAU;

use effectcore_core::{Form, ParticleSettings, Settings};
use glam::{Mat3, Vec3};

use crate::solver::AMBIENT;

/// Seconds from one step of the flight to the next.
const STEP: f32 = 1.0 / 90.0;
/// Share of the time of a frame for which the picture is exposed.
const SHUTTER: f32 = 0.5;
/// Most particles in an effect that leave dust behind.
pub(crate) const MAX_TRAILS: usize = 48;

/// The same as `Particle` in `splat.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Particle {
    /// Where it was when the exposure began.
    pub(crate) start: [f32; 3],
    pub(crate) radius: f32,
    pub(crate) end: [f32; 3],
    pub(crate) temperature: f32,
    pub(crate) color: [f32; 3],
    /// Differs from one to the next.
    pub(crate) seed: f32,
    /// How torn it is, and the two angles by which it has turned.
    pub(crate) torn: f32,
    pub(crate) turn: f32,
    pub(crate) tumble: f32,
    padding: f32,
}

/// The same as `Trail` in `solver.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Trail {
    start: [f32; 3],
    radius: f32,
    end: [f32; 3],
    amount: f32,
    color: [f32; 3],
    padding: f32,
}

/// All particles at a time in seconds. In a loop with a `period`, those of the round before are still there.
pub(crate) fn all_at(settings: &Settings, time: f32, frame: f32, period: Option<f32>) -> Vec<Particle> {
    let mut all = Vec::new();
    for source in &settings.particles {
        for index in 0..source.count {
            let Some((flight, age)) = Flight::new(source, index, time, period) else {
                continue;
            };
            let (end, flown) = flight.fly(age);
            // It gets smaller at the end instead of vanishing at once.
            let left = 1.0 - age / flight.life;
            all.push(Particle {
                start: flight.at((age - frame * SHUTTER).max(0.0)).to_array(),
                radius: flight.size * (left * 4.0).min(1.0),
                end: end.to_array(),
                temperature: AMBIENT + (source.temperature - AMBIENT) * (-source.cooling * age).exp(),
                color: source.color,
                seed: flight.seed,
                torn: source.torn,
                turn: flight.seed * TAU + flown * (flight.seed - 0.5) * 14.0,
                tumble: flight.seed * 40.0 + flown * (4.0 + 9.0 * (flight.seed * 7.0).fract()),
                padding: 0.0,
            });
        }
    }
    all
}

/// What the largest particles leave behind between two times in seconds.
pub(crate) fn trails(settings: &Settings, from: f32, to: f32, period: Option<f32>) -> Vec<Trail> {
    let count = settings.particles.iter().filter(|source| source.trail > 0.0).count();
    let mut all = Vec::new();
    for source in settings.particles.iter().filter(|source| source.trail > 0.0) {
        #[expect(clippy::cast_possible_truncation, reason = "at most 48")]
        let most = (MAX_TRAILS / count) as u32;
        for index in 0..source.count.min(most) {
            let Some((flight, age)) = Flight::new(source, index, to, period) else {
                continue;
            };
            let speed = (flight.at(age) - flight.at((age - STEP).max(0.0))).length() / STEP;
            // What lies on the floor leaves nothing behind.
            let whole = source.trail * (1.0 - age / flight.life).powi(3) * (speed / 2.0).min(1.0);
            // Torn ones smoke in puffs and stop early, each at its own time.
            let burning = 0.15 + 0.5 * chance(source.seed, index, 9);
            let puff = 0.5 + 0.5 * (age * 34.0 + flight.seed * TAU).sin();
            let short = (1.0 - age / burning).max(0.0) * puff * 2.0;
            let amount = whole * (1.0 + source.torn * (short - 1.0));
            all.push(Trail {
                start: flight.at((age - (to - from)).max(0.0)).to_array(),
                radius: flight.size * 4.0,
                end: flight.at(age).to_array(),
                amount,
                color: source.color,
                padding: 0.0,
            });
        }
    }
    all
}

/// How one particle starts.
struct Flight<'settings> {
    source: &'settings ParticleSettings,
    position: Vec3,
    velocity: Vec3,
    size: f32,
    life: f32,
    seed: f32,
}

impl<'settings> Flight<'settings> {
    /// The flight and the age of a particle, or `None` when it is not there at this time.
    fn new(source: &'settings ParticleSettings, index: u32, time: f32, period: Option<f32>) -> Option<(Self, f32)> {
        let chance = |use_for: u32| chance(source.seed, index, use_for);
        let burst = (index % source.bursts) as f32 * source.interval;
        let mut age = time - source.delay - burst - source.duration * chance(0);
        if let Some(period) = period {
            age = age.rem_euclid(period);
        }
        let life = source.life * (0.4 + 0.6 * chance(1));
        if age < 0.0 || age >= life {
            return None;
        }
        let ball = direction(chance(2) * 2.0 - 1.0, chance(3) * TAU);
        let half = Vec3::from(source.shape.half_size);
        let offset = match source.shape.form {
            Form::Ball => ball * half * chance(4).cbrt(),
            Form::Box => (Vec3::new(chance(2), chance(3), chance(4)) * 2.0 - 1.0) * half,
            Form::Ring => Vec3::new(ball.x, 0.0, ball.z).normalize_or(Vec3::X) * half,
        };
        let mut position = Vec3::from(source.shape.position) + offset;
        position.y = position.y.max(0.0);
        // Every direction inside of the cone is as likely as any other.
        let tilt = 1.0 - chance(5) * (1.0 - source.cone.cos());
        let around = direction(tilt, chance(6) * TAU);
        let (heading_sin, heading_cos) = source.heading.sin_cos();
        let (up_sin, up_cos) = source.elevation.sin_cos();
        let axis = Vec3::new(heading_cos * up_cos, up_sin, heading_sin * up_cos);
        let side = axis.any_orthonormal_vector();
        let velocity = Mat3::from_cols(side, axis, side.cross(axis)) * around;
        // The first ones are the largest, so that the ones with a trail are seen.
        let order = index as f32 / source.count.max(1) as f32;
        Some((
            Self {
                source,
                position,
                velocity: velocity * source.speed * (1.0 - source.variation * chance(7)),
                size: source.size * (0.25 + 0.75 * (1.0 - order).powi(2)),
                life,
                seed: chance(8),
            },
            age,
        ))
    }

    /// The place at an age in seconds.
    // ponytail: flies the whole way anew for every frame; a few thousand particles take a few milliseconds.
    fn at(&self, age: f32) -> Vec3 {
        self.fly(age).0
    }

    /// The place at an age in seconds, and for how many of them it was in the air.
    fn fly(&self, age: f32) -> (Vec3, f32) {
        let mut flown = 0.0;
        let (mut position, mut velocity) = (self.position, self.velocity);
        let mut left = age;
        while left > 0.0 {
            let step = left.min(STEP);
            left -= step;
            velocity.y -= 9.81 * self.source.gravity * step;
            velocity *= (-self.source.drag * step).exp();
            position += velocity * step;
            if position.y > 0.0 {
                flown += step;
            }
            if position.y < 0.0 {
                position.y = 0.0;
                velocity.y *= -self.source.bounce;
                velocity.x *= 0.6 * self.source.bounce.sqrt();
                velocity.z *= 0.6 * self.source.bounce.sqrt();
                if velocity.length_squared() < 0.05 {
                    break;
                }
            }
        }
        (position, flown)
    }
}

/// A direction with this height and this angle around the vertical axis.
fn direction(height: f32, angle: f32) -> Vec3 {
    let across = (1.0 - height * height).max(0.0).sqrt();
    let (sin, cos) = angle.sin_cos();
    Vec3::new(cos * across, height, sin * across)
}

/// A number from 0 to 1 that is always the same for the same input.
fn chance(node: u32, index: u32, use_for: u32) -> f32 {
    // PCG by Melissa O'Neill.
    let mut value = index
        .wrapping_mul(16)
        .wrapping_add(use_for)
        .wrapping_add(node.wrapping_mul(0x9e37_79b9));
    for _ in 0..2 {
        value = value.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        value = ((value >> ((value >> 28) + 4)) ^ value).wrapping_mul(277_803_737);
        value ^= value >> 22;
    }
    (value >> 8) as f32 / 16_777_216.0
}

#[cfg(test)]
mod tests {
    use effectcore_core::{Graph, Link, NodeKind, Param, Plan, Preset, Timeline};

    use super::*;

    fn settings(values: &[(Param, f32)]) -> Settings {
        let mut graph: Graph = Preset::Smoke.graph();
        let shape = graph.first(NodeKind::Shape).expect("smoke has one").id;
        let simulation = graph.first(NodeKind::Simulation).expect("smoke has one").id;
        let particles = graph.add(NodeKind::Particles, 0.0, 0.0);
        for (from, to) in [(shape, particles), (particles, simulation)] {
            graph.connect(Link { from, to, input: 0 }).expect("fits");
        }
        for (param, value) in values {
            let node = graph.node_mut(particles).expect("just added");
            *node.value_mut(*param).expect("particles have it") = (*value).into();
        }
        Plan::compile(&graph, Timeline::default()).expect("whole").at(0.0)
    }

    #[test]
    fn particles_fall_stay_on_the_floor_and_vanish() {
        let settings = settings(&[(Param::Life, 4.0), (Param::Bounce, 0.4)]);
        let at = |time| all_at(&settings, time, 1.0 / 30.0, None);
        assert_eq!(at(1.0), at(1.0), "the same every time");
        let height = |time| at(time).iter().fold(0.0_f32, |most, one| most.max(one.end[1]));
        assert!(height(0.4) > height(0.02) && height(3.0) < height(0.4));
        assert!((0..50).all(|i| at(i as f32 * 0.1).iter().all(|one| one.end[1] >= 0.0)));
        assert_eq!(at(4.2).len(), 0);
        assert!(trails(&settings, 0.0, 0.1, None).is_empty(), "no trail was asked for");
    }

    #[test]
    fn torn_pieces_tumble_until_they_lie_still_and_smoke_only_at_first() {
        let settings = settings(&[
            (Param::Count, 1.0),
            (Param::Life, 20.0),
            (Param::Duration, 0.0),
            (Param::Uneven, 1.0),
            (Param::Trail, 20.0),
        ]);
        let tumble = |time| all_at(&settings, time, 0.01, None)[0].tumble;
        assert!(tumble(0.2) > tumble(0.1));
        assert!((tumble(6.0) - tumble(5.0)).abs() < 1.0e-3, "it lies on the floor");
        let smoke = |time| trails(&settings, time - 0.05, time, None)[0].amount;
        assert!((1..5).any(|i| smoke(i as f32 * 0.05) > 0.0));
        assert!((14..30).all(|i| smoke(i as f32 * 0.05) <= 0.0));
    }

    #[test]
    fn every_burst_gets_its_share() {
        let settings = settings(&[
            (Param::Count, 80.0),
            (Param::Bursts, 8.0),
            (Param::Interval, 0.5),
            (Param::Duration, 0.0),
            (Param::Life, 0.4),
        ]);
        for burst in 0..8 {
            let start = burst as f32 * 0.5;
            assert_eq!(all_at(&settings, start + 0.01, 0.01, None).len(), 10, "burst {burst}");
            assert_eq!(
                all_at(&settings, start + 0.45, 0.01, None).len(),
                0,
                "after burst {burst}"
            );
        }
    }

    #[test]
    fn a_loop_ends_as_it_starts() {
        let settings = settings(&[(Param::Duration, 2.0), (Param::Trail, 5.0)]);
        let at = |time| all_at(&settings, time, 1.0 / 30.0, Some(2.0));
        assert!(!at(0.0).is_empty(), "those of the round before are there");
        assert_eq!(at(0.0).len(), at(2.0).len());
        assert_ne!(trails(&settings, 0.9, 1.0, Some(2.0)).len(), 0);
    }
}
