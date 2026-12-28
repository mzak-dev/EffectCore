use super::recipe::{EARTH, PALE, Place, Recipe, burst, colored, smooth, straight};
use crate::{Param, Project, Value};

/// Frames per second of a shot, which is over quickly.
const RATE: u32 = 60;

/// On for some frames, again and again.
fn bursts(first: impl IntoIterator<Item = u32>, frames: u32) -> Value {
    use crate::{Interpolation, Key};
    let key = |frame, value| Key::new(frame, value, Interpolation::Constant);
    Value::keyed(
        first
            .into_iter()
            .flat_map(|first| [key(first, 1.0), key(first + frames, 0.0)]),
    )
}

/// A source that flies out of the muzzle with every shot, which draws a jet instead of a ball.
fn flying(shots: &[u32], [from, to]: [f32; 2], frames: u32) -> Value {
    let keys: Vec<_> = shots
        .iter()
        .flat_map(|&shot| [(shot, from), (shot + frames, to)])
        .collect();
    straight(&keys)
}

/// The barrel points along x. The camera of the editor looks at it from the side.
struct Muzzle {
    seconds: f32,
    /// Width and height of the box in meters.
    size: [f32; 2],
    /// Frames in which a shot is fired.
    shots: Vec<u32>,
    /// Smoke per second of one shot.
    smoke: f32,
}

/// The flash, a jet of smoke to the front and sparks of a gun with a caliber of about 8 mm.
fn small_arm(muzzle: &Muzzle) -> Project {
    let [width, _] = muzzle.size;
    let (x, height) = (-0.32 * width, 0.6);
    let shots = |delay, frames| bursts(muzzle.shots.iter().map(move |shot| shot + delay), frames);
    let jet = |length| flying(&muzzle.shots, [x, x + length], 3);
    let mut recipe = Recipe::new(muzzle.seconds, RATE, muzzle.size);
    recipe
        .burn(
            Place::ball(height, 0.11)
                .at(jet(0.6), height, 0.0)
                .uneven(0.06, 9.0, 8.0),
            &[
                (Param::Strength, shots(0, 2)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2900.0.into()),
                (Param::Push, 45.0.into()),
                (Param::Spread, 7.0.into()),
                (Param::Uneven, 1.0.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 32.0.into()),
            (Param::SootYield, 0.0.into()),
            (Param::Expansion, 2.2.into()),
        ])
        .emit(
            Place::ball(height, 0.12)
                .at(jet(0.75), height, 0.0)
                .uneven(0.08, 7.0, 6.0),
            &colored(
                PALE,
                [
                    (Param::Strength, shots(2, 2)),
                    (Param::Dust, muzzle.smoke.into()),
                    (Param::Heat, 380.0.into()),
                    (Param::Push, 24.0.into()),
                    (Param::Spread, 3.0.into()),
                    (Param::Uneven, 1.0.into()),
                ],
            ),
        )
        .turbulence(&[(Param::Strength, 9.0.into()), (Param::Scale, 5.0.into())])
        .simulation(&[
            (Param::Cooling, 5.0.into()),
            (Param::DustWeight, 0.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::Buoyancy, 0.3.into()),
        ])
        .render(&[
            (Param::Brightness, 0.32.into()),
            (Param::Density, 2.2.into()), // Seen from 30 m, a shot of the natural size gets lost.
            (Param::Magnification, 2.0.into()),
        ]);
    let last = muzzle.shots.last().copied().unwrap_or(0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive number"
    )]
    let end = (muzzle.seconds * RATE as f32) as u32;
    recipe.simulation(&[(Param::DustFade, smooth(&[(0, 0.6), (last + 10, 0.8), (end, 7.0)]))]);
    let count: u8 = muzzle.shots.len().try_into().unwrap_or(u8::MAX);
    let interval = last as f32 / (RATE * u32::from(count).saturating_sub(1).max(1)) as f32;
    recipe.particles(
        Place::ball(height, 0.02).at(x, height, 0.0),
        &[
            (Param::Count, (14.0 * f32::from(count)).into()),
            (Param::Bursts, f32::from(count).into()),
            (Param::Interval, interval.into()),
            (Param::Speed, 22.0.into()),
            (Param::Elevation, 0.0.into()),
            (Param::Cone, 16.0.into()),
            (Param::Size, 0.008.into()),
            (Param::Heat, 2300.0.into()),
            (Param::Cooling, 6.0.into()),
            (Param::Drag, 5.0.into()),
            (Param::Life, 0.16.into()),
        ],
    );
    recipe.finish()
}

pub(super) fn rifle() -> Project {
    small_arm(&Muzzle {
        seconds: 1.2,
        size: [3.0, 2.2],
        shots: vec![0],
        smoke: 14.0,
    })
}

/// Eight shots at 800 a minute, whose smoke adds up.
pub(super) fn machine_gun() -> Project {
    small_arm(&Muzzle {
        seconds: 2.2,
        size: [3.6, 2.4],
        shots: (0..8).map(|shot| shot * 9 / 2).collect(),
        smoke: 9.0,
    })
}

/// A long flash with two jets out of the muzzle brake, and dust from the ground under the barrel.
pub(super) fn tank_gun() -> Project {
    let (x, height) = (-4.2, 2.1);
    let mut recipe = Recipe::new(4.0, RATE, [15.0, 7.5]);
    recipe
        .burn(
            Place::ball(height, 0.42)
                .at(flying(&[0], [x, x + 3.4], 4), height, 0.0)
                .uneven(0.3, 2.2, 6.0),
            &[
                (Param::Strength, burst(0, 4)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2400.0.into()),
                (Param::Push, 95.0.into()),
                (Param::Spread, 16.0.into()),
                (Param::Uneven, 0.9.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 18.0.into()),
            (Param::SootYield, 0.35.into()),
            (Param::Expansion, 2.0.into()),
        ]);
    // The jets of the muzzle brake go to the sides and a little back.
    for (heading, side) in [(110.0, 0.35), (250.0, -0.35)] {
        recipe.burn(
            Place::ball(height, 0.27)
                .at(
                    flying(&[0], [x - 0.2, x - 0.8], 4),
                    height,
                    flying(&[0], [side, side * 5.5], 4),
                )
                .uneven(0.18, 3.0, 6.0),
            &[
                (Param::Strength, burst(0, 4)),
                (Param::Fuel, 45.0.into()),
                (Param::Heat, 2300.0.into()),
                (Param::Push, 48.0.into()),
                (Param::Heading, heading.into()),
                (Param::Spread, 7.0.into()),
                (Param::Uneven, 0.8.into()),
            ],
        );
    }
    recipe
        .emit(
            Place::ball(height, 0.5)
                .at(flying(&[2], [x + 0.2, x + 4.4], 10), height, 0.0)
                .uneven(0.35, 1.8, 3.0),
            &colored(
                PALE,
                [
                    (Param::Strength, straight(&[(0, 0.0), (2, 1.0), (14, 0.0)])),
                    (Param::Dust, 55.0.into()),
                    (Param::Heat, 420.0.into()),
                    (Param::Push, 42.0.into()),
                    (Param::Spread, 8.0.into()),
                    (Param::Uneven, 1.1.into()),
                ],
            ),
        )
        .emit(
            Place::ball(0.0, 1.5)
                .at(x + 1.4, 0.0, 0.0)
                .flat(0.85)
                .uneven(0.5, 1.4, 1.0),
            &colored(
                EARTH,
                [
                    (Param::Strength, straight(&[(1, 0.0), (4, 1.0), (22, 0.0)])),
                    (Param::Dust, 12.0.into()),
                    (Param::Lift, 1.6.into()),
                    (Param::Push, 5.0.into()),
                    (Param::Spread, 9.0.into()),
                    (Param::Uneven, 1.0.into()),
                ],
            ),
        )
        .particles(
            Place::ball(height, 0.1).at(x, height, 0.0),
            &[
                (Param::Count, 60.0.into()),
                (Param::Speed, 60.0.into()),
                (Param::Elevation, 0.0.into()),
                (Param::Cone, 18.0.into()),
                (Param::Size, 0.03.into()),
                (Param::Heat, 2300.0.into()),
                (Param::Cooling, 4.0.into()),
                (Param::Drag, 5.0.into()),
                (Param::Life, 0.35.into()),
            ],
        )
        .ground(&colored(
            EARTH,
            [(Param::Dust, 9.0.into()), (Param::Threshold, 3.0.into())],
        ))
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 40.0), (30, 10.0), (90, 2.0)])),
            (Param::Scale, 1.0.into()),
        ])
        .simulation(&[
            (Param::Cooling, 4.5.into()),
            (Param::Vorticity, 0.45.into()),
            (Param::Buoyancy, 0.3.into()),
            (Param::DustWeight, 0.5.into()),
            (Param::DustFade, smooth(&[(0, 0.1), (90, 0.5), (190, 1.6), (239, 6.0)])),
            (Param::Dissipation, smooth(&[(0, 0.2), (90, 0.8), (239, 5.0)])),
        ])
        .render(&[(Param::Brightness, 0.17.into())]);
    recipe.finish()
}

/// A flash out of the tube, a ring of smoke that rises, and dust around the base plate.
pub(super) fn mortar_muzzle() -> Project {
    let height = 1.25;
    let mut recipe = Recipe::new(2.4, RATE, [3.6, 5.4]);
    recipe
        .burn(
            Place::ball(height, 0.13)
                .at(0.0, flying(&[0], [height, height + 0.8], 3), 0.0)
                .uneven(0.09, 6.0, 8.0),
            &[
                (Param::Strength, burst(0, 3)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2300.0.into()),
                (Param::Lift, 34.0.into()),
                (Param::Spread, 6.0.into()),
                (Param::Uneven, 0.8.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 28.0.into()),
            (Param::SootYield, 0.1.into()),
            (Param::Expansion, 2.0.into()),
        ])
        .emit(
            Place::ball(height, 0.2)
                .at(0.0, flying(&[1], [height, height + 1.1], 9), 0.0)
                .uneven(0.12, 4.0, 4.0),
            &colored(
                PALE,
                [
                    (Param::Strength, straight(&[(0, 0.0), (2, 1.0), (14, 0.0)])),
                    (Param::Dust, 50.0.into()),
                    (Param::Heat, 400.0.into()),
                    (Param::Lift, 15.0.into()),
                    (Param::Spread, 2.5.into()),
                    (Param::Uneven, 0.7.into()),
                ],
            ),
        )
        .emit(
            Place::ring(smooth(&[(0, 0.2), (16, 0.75)]), 0.1),
            &colored(
                EARTH,
                [
                    (Param::Strength, straight(&[(0, 1.0), (16, 0.0)])),
                    (Param::Dust, 14.0.into()),
                    (Param::Lift, 0.7.into()),
                    (Param::Spread, 3.0.into()),
                    (Param::Uneven, 0.9.into()),
                ],
            ),
        )
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 12.0), (40, 4.0)])),
            (Param::Scale, 3.0.into()),
        ])
        .simulation(&[
            (Param::Cooling, 6.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::DustFade, smooth(&[(0, 0.3), (60, 0.9), (143, 6.0)])),
        ])
        .render(&[(Param::Brightness, 0.2.into()), (Param::Density, 1.6.into())]);
    recipe.finish()
}
