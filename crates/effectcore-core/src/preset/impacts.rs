use super::recipe::{DARK_EARTH, EARTH, PALE, Place, Recipe, burst, colored, smooth, straight};
use crate::{Param, Project};

/// Frames per second of a hit, which is over quickly.
const RATE: u32 = 60;

/// How a surface breaks when a bullet hits it. The surface lies flat, and what breaks off flies up.
struct Hit {
    seconds: f32,
    tint: [f32; 3],
    /// Dust per second, its speed upwards and to the sides, and how fast it falls.
    dust: f32,
    /// How high the dust is thrown in a tenth of a second, in meters.
    reach: f32,
    lift: f32,
    spread: f32,
    fall: f32,
    /// Pieces that break off, their size in meters and their color.
    chips: f32,
    chip: f32,
    chip_tint: [f32; 3],
    sparks: f32,
}

fn hit(hit: &Hit) -> Recipe {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive number"
    )]
    let last = (hit.seconds * RATE as f32) as u32 - 1;
    let mut recipe = Recipe::new(hit.seconds, RATE, [2.6, 2.6]);
    recipe
        .emit(
            Place::ball(0.0, straight(&[(0, 0.08), (7, 0.17)]))
                .at(0.0, straight(&[(0, 0.03), (7, hit.reach)]), 0.0)
                .uneven(0.09, 7.0, 3.0),
            &colored(
                hit.tint,
                [
                    (Param::Strength, straight(&[(0, 1.0), (3, 1.0), (8, 0.0)])),
                    (Param::Dust, hit.dust.into()),
                    (Param::Lift, hit.lift.into()),
                    (Param::Spread, hit.spread.into()),
                    (Param::Uneven, 1.5.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.02, 0.03),
            &colored(
                hit.chip_tint,
                [
                    (Param::Count, hit.chips.into()),
                    (Param::Speed, 5.5.into()),
                    (Param::Cone, 50.0.into()),
                    (Param::Size, hit.chip.into()),
                    (Param::Life, 0.9.into()),
                ],
            ),
        )
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 14.0), (24, 4.0), (last, 1.5)])),
            (Param::Scale, 4.0.into()),
        ])
        .simulation(&[
            (Param::Cooling, 6.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::DustWeight, 0.4.into()),
            (Param::DustFall, hit.fall.into()),
            (Param::DustFade, smooth(&[(0, 0.2), (last / 2, 1.4), (last, 14.0)])),
        ])
        .render(&[
            (Param::Density, 1.8.into()),
            // Seen from 30 m, a hit of the natural size gets lost.
            (Param::Magnification, 2.0.into()),
        ]);
    if hit.sparks > 0.0 {
        recipe.particles(
            Place::ball(0.03, 0.02),
            &[
                (Param::Count, hit.sparks.into()),
                (Param::Speed, 11.0.into()),
                (Param::Cone, 75.0.into()),
                (Param::Size, 0.008.into()),
                (Param::Heat, 2400.0.into()),
                (Param::Cooling, 2.2.into()),
                (Param::Drag, 1.5.into()),
                (Param::Bounce, 0.5.into()),
                (Param::Life, 0.6.into()),
            ],
        );
    }
    recipe
}

pub(super) fn soil() -> Project {
    hit(&Hit {
        seconds: 1.3,
        tint: EARTH,
        dust: 60.0,
        reach: 0.75,
        lift: 15.0,
        spread: 5.0,
        fall: 0.3,
        chips: 45.0,
        chip: 0.024,
        chip_tint: DARK_EARTH,
        sparks: 0.0,
    })
    .finish()
}

/// Wide pale dust, sharp chips and a few sparks.
pub(super) fn concrete() -> Project {
    hit(&Hit {
        seconds: 1.5,
        tint: PALE,
        dust: 48.0,
        reach: 0.4,
        lift: 9.0,
        spread: 10.0,
        fall: 0.1,
        chips: 36.0,
        chip: 0.02,
        chip_tint: [0.5, 0.49, 0.46],
        sparks: 7.0,
    })
    .finish()
}

/// Many sparks that jump on the ground, and only a wisp of smoke.
pub(super) fn metal() -> Project {
    let mut recipe = hit(&Hit {
        seconds: 1.0,
        tint: [0.4, 0.4, 0.42],
        dust: 7.0,
        reach: 0.2,
        lift: 5.0,
        spread: 3.0,
        fall: 0.0,
        chips: 0.0,
        chip: 0.01,
        chip_tint: [0.2, 0.2, 0.2],
        sparks: 85.0,
    });
    recipe
        .burn(
            Place::ball(0.06, 0.1).uneven(0.06, 9.0, 3.0),
            &[
                (Param::Strength, burst(0, 2)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2800.0.into()),
                (Param::Spread, 6.0.into()),
            ],
        )
        .combustion(&[(Param::BurnRate, 40.0.into()), (Param::SootYield, 0.0.into())])
        .render(&[(Param::Brightness, 0.25.into())]);
    recipe.finish()
}

/// Bright splinters and little dust.
pub(super) fn wood() -> Project {
    hit(&Hit {
        seconds: 1.2,
        tint: [0.6, 0.47, 0.3],
        dust: 34.0,
        reach: 0.5,
        lift: 9.0,
        spread: 5.0,
        fall: 0.15,
        chips: 60.0,
        chip: 0.024,
        chip_tint: [0.62, 0.44, 0.24],
        sparks: 0.0,
    })
    .finish()
}

/// A thin white column that falls back, and drops.
pub(super) fn water() -> Project {
    let mut recipe = hit(&Hit {
        seconds: 1.4,
        tint: [0.86, 0.91, 0.94],
        dust: 60.0,
        reach: 1.15,
        lift: 24.0,
        spread: 1.5,
        fall: 1.6,
        chips: 130.0,
        chip: 0.018,
        chip_tint: [0.75, 0.84, 0.9],
        sparks: 0.0,
    });
    recipe.emit(
        Place::ring(smooth(&[(0, 0.08), (14, 0.42)]), 0.06),
        &colored(
            [0.86, 0.91, 0.94],
            [
                (Param::Strength, straight(&[(0, 1.0), (14, 0.0)])),
                (Param::Dust, 30.0.into()),
                (Param::Lift, 3.0.into()),
                (Param::Spread, 1.5.into()),
                (Param::Uneven, 0.8.into()),
            ],
        ),
    );
    recipe.finish()
}

/// A shell that breaks on armor: a hard flash, a fan of sparks and dark smoke.
pub(super) fn armor() -> Project {
    let mut recipe = Recipe::new(2.6, RATE, [7.5, 6.5]);
    recipe
        .burn(
            Place::ball(0.5, 0.3).uneven(0.25, 4.0, 4.0),
            &[
                (Param::Strength, burst(0, 3)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2800.0.into()),
                (Param::Lift, 12.0.into()),
                (Param::Spread, 26.0.into()),
                (Param::Uneven, 1.4.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 26.0.into()),
            (Param::SootYield, 1.3.into()),
            (Param::Expansion, 1.6.into()),
        ])
        .particles(
            Place::ball(0.5, 0.1),
            &[
                (Param::Count, 240.0.into()),
                (Param::Speed, 34.0.into()),
                (Param::Cone, 85.0.into()),
                (Param::Size, 0.018.into()),
                (Param::Heat, 2600.0.into()),
                (Param::Cooling, 1.5.into()),
                (Param::Drag, 2.0.into()),
                (Param::Bounce, 0.45.into()),
                (Param::Life, 1.1.into()),
            ],
        )
        .particles(
            Place::ball(0.5, 0.1),
            &colored(
                [0.1, 0.1, 0.1],
                [
                    (Param::Count, 24.0.into()),
                    (Param::Speed, 14.0.into()),
                    (Param::Cone, 70.0.into()),
                    (Param::Size, 0.06.into()),
                    (Param::Life, 1.6.into()),
                    (Param::Trail, 25.0.into()),
                ],
            ),
        )
        .ground(&colored(
            EARTH,
            [(Param::Dust, 10.0.into()), (Param::Threshold, 3.0.into())],
        ))
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 40.0), (30, 10.0), (90, 2.0)])),
            (Param::Scale, 1.6.into()),
        ])
        .simulation(&[
            (Param::Cooling, 5.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::DustFade, smooth(&[(0, 0.2), (80, 0.8), (155, 6.0)])),
            (Param::Dissipation, smooth(&[(0, 0.1), (80, 0.9), (155, 6.0)])),
        ])
        .render(&[(Param::Brightness, 0.2.into())]);
    recipe.finish()
}
