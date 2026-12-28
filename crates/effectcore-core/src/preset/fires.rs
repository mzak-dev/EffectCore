use super::recipe::{PALE, Place, Recipe, burst, colored, smooth, straight};
use crate::{Param, Project};

/// Something that burns steadily, as a loop.
struct Fire {
    /// Width and height of the box in meters.
    size: [f32; 2],
    /// Radius of what burns, and its height in the middle.
    radius: f32,
    height: f32,
    flatness: f32,
    /// How much burns, and the soot it leaves.
    strength: f32,
    soot: f32,
    /// Share of the smoke that vanishes in a second.
    fade: f32,
    /// How often sparks rise in a loop.
    sparks: f32,
}

/// Lengths grow with the radius, times with its root, as with real fires.
fn fire(fire: &Fire) -> Recipe {
    let slow = fire.radius.sqrt();
    let mut recipe = Recipe::new(3.0, 30, fire.size);
    recipe
        .burn(
            Place::ball(fire.height, fire.radius).flat(fire.flatness).uneven(
                0.4 * fire.radius,
                1.9 / fire.radius,
                0.8 / slow,
            ),
            &[
                (Param::Strength, fire.strength.into()),
                (Param::Fuel, 34.0.into()),
                (Param::Heat, 1300.0.into()),
                (Param::Lift, slow.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, (8.0 / slow).into()),
            (Param::BurnHeat, 2300.0.into()),
            (Param::SootYield, fire.soot.into()),
            (Param::OxygenNeed, 0.7.into()),
            (Param::Expansion, 1.2.into()),
        ])
        .particles(
            Place::ball(fire.height + 0.3 * fire.radius, 0.7 * fire.radius),
            &[
                (Param::Count, fire.sparks.into()),
                (Param::Duration, 3.0.into()),
                (Param::Speed, (3.2 * slow).into()),
                (Param::Cone, 25.0.into()),
                (Param::Size, (0.012 * slow).into()),
                (Param::Gravity, (-0.06).into()),
                (Param::Heat, 1900.0.into()),
                (Param::Cooling, 0.7.into()),
                (Param::Drag, 0.6.into()),
                (Param::Life, 1.6.into()),
            ],
        )
        .turbulence(&[
            (Param::Strength, (7.0 * slow).into()),
            (Param::Scale, (1.6 / fire.radius).into()),
            (Param::Speed, (1.5 / slow).into()),
        ])
        .simulation(&[
            (Param::Cooling, (1.4 / slow).into()),
            (Param::Vorticity, 0.6.into()),
            (Param::Dissipation, fire.fade.into()),
            (Param::Buoyancy, 0.9.into()),
            (Param::Warmup, 4.0.into()),
            (Param::Seam, 1.0.into()),
        ])
        .render(&[(Param::Brightness, 0.13.into())]);
    recipe
}

pub(super) fn small() -> Project {
    fire(&Fire {
        size: [3.0, 4.2],
        radius: 0.5,
        height: 0.1,
        flatness: 0.6,
        strength: 0.3,
        soot: 0.5,
        fade: 0.9,
        sparks: 24.0,
    })
    .finish()
}

pub(super) fn large() -> Project {
    fire(&Fire {
        size: [11.0, 16.0],
        radius: 2.0,
        height: 0.3,
        flatness: 0.75,
        strength: 0.3,
        soot: 1.0,
        fade: 0.45,
        sparks: 90.0,
    })
    .finish()
}

/// Two fires, one out of the engine and one out of the cabin, under one heavy column of smoke.
pub(super) fn vehicle() -> Project {
    let mut recipe = fire(&Fire {
        size: [10.0, 15.0],
        radius: 1.1,
        height: 1.3,
        flatness: 0.4,
        strength: 0.32,
        soot: 1.9,
        fade: 0.3,
        sparks: 50.0,
    });
    recipe.burn(
        Place::ball(0.8, 0.6)
            .at(-1.9, 0.9, 0.2)
            .flat(0.3)
            .uneven(0.25, 2.6, 1.0),
        &[
            (Param::Strength, 0.3.into()),
            (Param::Fuel, 34.0.into()),
            (Param::Heat, 1300.0.into()),
            (Param::Lift, 1.0.into()),
        ],
    );
    recipe.finish()
}

/// An airplane that flies on while it burns. The box moves with it, so that the wind blows along x.
pub(super) fn airplane() -> Project {
    let mut recipe = Recipe::new(2.0, 30, [22.0, 8.0]);
    recipe
        .burn(
            Place::ball(4.0, 0.42).at(-8.6, 4.0, 0.0).uneven(0.25, 2.4, 4.0),
            &[
                (Param::Strength, 1.0.into()),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 1500.0.into()),
                (Param::Smoke, 45.0.into()),
                (Param::Uneven, 0.7.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 13.0.into()),
            (Param::BurnHeat, 2300.0.into()),
            (Param::SootYield, 3.0.into()),
            (Param::OxygenNeed, 0.7.into()),
            (Param::Expansion, 0.8.into()),
        ])
        .turbulence(&[
            (Param::Strength, 45.0.into()),
            (Param::Scale, 0.8.into()),
            (Param::Speed, 3.0.into()),
        ])
        .simulation(&[
            (Param::Cooling, 4.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::Dissipation, 2.6.into()),
            (Param::Buoyancy, 0.4.into()),
            (Param::Wind, 24.0.into()),
            (Param::Warmup, 2.0.into()),
            (Param::Seam, 0.7.into()),
        ])
        .render(&[(Param::Brightness, 0.13.into())]);
    recipe.finish()
}

/// Smoke of something that burns out of sight.
pub(super) fn smoke_column() -> Project {
    let mut recipe = Recipe::new(4.0, 30, [12.0, 24.0]);
    recipe
        .emit(
            Place::ball(0.0, 1.1).flat(0.5).uneven(0.5, 1.2, 0.6),
            &[
                (Param::Smoke, 16.0.into()),
                (Param::Heat, 950.0.into()),
                (Param::Lift, 9.0.into()),
                (Param::Uneven, 0.5.into()),
            ],
        )
        .turbulence(&[
            (Param::Strength, 5.0.into()),
            (Param::Scale, 0.6.into()),
            (Param::Speed, 0.6.into()),
        ])
        .simulation(&[
            (Param::Cooling, 0.12.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::Dissipation, 0.35.into()),
            (Param::Warmup, 7.0.into()),
            (Param::Seam, 1.5.into()),
        ])
        .render(&[(Param::Brightness, 0.15.into())]);
    recipe.finish()
}

/// A grenade that hisses for a while and lays a low cloud.
pub(super) fn smoke_grenade() -> Project {
    let mut recipe = Recipe::new(10.0, 30, [14.0, 7.0]);
    recipe
        .emit(
            Place::ball(0.1, 0.22).uneven(0.1, 5.0, 3.0),
            &colored(
                PALE,
                [
                    (Param::Strength, smooth(&[(0, 0.0), (8, 1.0), (165, 1.0), (195, 0.0)])),
                    (Param::Dust, 60.0.into()),
                    (Param::Heat, 325.0.into()),
                    (Param::Lift, 7.0.into()),
                    (Param::Spread, 3.0.into()),
                    (Param::Uneven, 1.0.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.1, 0.05),
            &[
                (Param::Count, 90.0.into()),
                (Param::Duration, 5.5.into()),
                (Param::Speed, 3.0.into()),
                (Param::Cone, 40.0.into()),
                (Param::Size, 0.012.into()),
                (Param::Heat, 2000.0.into()),
                (Param::Life, 0.4.into()),
            ],
        )
        .turbulence(&[
            (Param::Strength, 5.0.into()),
            (Param::Scale, 0.8.into()),
            (Param::Speed, 0.8.into()),
        ])
        .simulation(&[
            (Param::Cooling, 0.8.into()),
            (Param::Vorticity, 0.4.into()),
            (Param::DustWeight, 0.12.into()),
            (
                Param::DustFade,
                smooth(&[(0, 0.03), (180, 0.08), (240, 0.6), (299, 5.0)]),
            ),
        ])
        .render(&[(Param::Density, 1.6.into())]);
    recipe.finish()
}

/// The fuel and the ammunition of a vehicle go up at once.
pub(super) fn vehicle_explosion() -> Project {
    let mut recipe = Recipe::new(5.5, 30, [17.0, 21.0]);
    recipe
        .burn(
            Place::ball(1.4, straight(&[(0, 0.8), (6, 1.7)])).uneven(0.8, 1.0, 1.5),
            &[
                (Param::Strength, burst(0, 7)),
                (Param::Fuel, 55.0.into()),
                (Param::Heat, 1900.0.into()),
                (Param::Lift, 15.0.into()),
                (Param::Spread, 19.0.into()),
                (Param::Uneven, 0.9.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 6.0.into()),
            (Param::SootYield, 1.4.into()),
            (Param::Expansion, 1.5.into()),
        ])
        .particles(
            Place::ball(1.2, 0.8),
            &colored(
                [0.036, 0.031, 0.028],
                [
                    (Param::Count, 80.0.into()),
                    (Param::Speed, 23.0.into()),
                    (Param::Variation, 0.75.into()),
                    (Param::Cone, 70.0.into()),
                    (Param::Size, 0.38.into()),
                    (Param::Heat, 1850.0.into()),
                    (Param::Cooling, 0.45.into()),
                    (Param::Life, 3.6.into()),
                    (Param::Trail, 30.0.into()),
                    (Param::Uneven, 1.0.into()),
                ],
            ),
        )
        .particles(
            Place::ball(1.2, 0.5),
            &[
                (Param::Count, 160.0.into()),
                (Param::Speed, 32.0.into()),
                (Param::Cone, 85.0.into()),
                (Param::Size, 0.03.into()),
                (Param::Heat, 2200.0.into()),
                (Param::Cooling, 0.5.into()),
                (Param::Drag, 1.3.into()),
                (Param::Life, 1.4.into()),
            ],
        )
        .ground(&[(Param::Dust, 10.0.into()), (Param::Threshold, 5.0.into())])
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 45.0), (20, 16.0), (70, 4.0)])),
            (Param::Scale, 0.6.into()),
        ])
        .simulation(&[
            (Param::Cooling, 1.3.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::Buoyancy, 0.6.into()),
            (Param::DustFade, smooth(&[(0, 0.1), (90, 0.6), (164, 5.0)])),
            (Param::Dissipation, smooth(&[(0, 0.05), (90, 0.4), (164, 5.0)])),
        ])
        .render(&[(Param::Brightness, 0.13.into())]);
    recipe.finish()
}
