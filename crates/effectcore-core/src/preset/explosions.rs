use super::recipe::{DARK_EARTH, EARTH, PALE, Place, Recipe, burst, colored, smooth, straight};
use crate::{Param, Project};

/// A flash and a short puff of light smoke, but hardly any dirt.
pub(super) fn offensive_grenade() -> Project {
    let mut recipe = Recipe::new(2.5, 30, [6.0, 5.0]);
    recipe
        .burn(
            Place::ball(0.35, 0.42).uneven(0.2, 4.0, 1.0),
            &[
                (Param::Strength, burst(0, 2)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2600.0.into()),
                (Param::Lift, 6.0.into()),
                (Param::Spread, 22.0.into()),
                (Param::Uneven, 0.8.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 40.0.into()),
            (Param::SootYield, 0.0.into()),
            (Param::Expansion, 1.8.into()),
        ])
        .emit(
            Place::ball(0.4, 0.6).uneven(0.3, 3.0, 1.0),
            &colored(
                PALE,
                [
                    (Param::Strength, burst(1, 3)),
                    (Param::Dust, 26.0.into()),
                    (Param::Heat, 420.0.into()),
                    (Param::Lift, 5.0.into()),
                    (Param::Spread, 12.0.into()),
                    (Param::Uneven, 1.0.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.1, 0.1),
            &colored(
                DARK_EARTH,
                [
                    (Param::Count, 30.0.into()),
                    (Param::Speed, 9.0.into()),
                    (Param::Size, 0.03.into()),
                    (Param::Life, 1.2.into()),
                ],
            ),
        )
        .ground(&colored(
            EARTH,
            [(Param::Dust, 5.0.into()), (Param::Threshold, 5.0.into())],
        ))
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 50.0), (10, 12.0), (30, 2.0)])),
            (Param::Scale, 1.6.into()),
        ])
        .simulation(&[
            (Param::Cooling, 5.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::DustFade, smooth(&[(0, 0.1), (20, 0.6), (60, 2.2)])),
        ]);
    recipe.finish()
}

/// Little fire, a sharp kick of dirt, sparks and splinters, and then dark smoke.
pub(super) fn fragmentation_grenade() -> Project {
    let mut recipe = Recipe::new(3.5, 30, [10.0, 8.5]);
    recipe
        .burn(
            Place::ball(0.25, 0.36).uneven(0.25, 4.0, 1.0),
            &[
                (Param::Strength, burst(0, 2)),
                (Param::Fuel, 60.0.into()),
                (Param::Heat, 2000.0.into()),
                (Param::Lift, 10.0.into()),
                (Param::Spread, 18.0.into()),
                (Param::Uneven, 1.2.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 30.0.into()),
            (Param::SootYield, 2.5.into()),
            (Param::Expansion, 1.5.into()),
        ])
        .emit(
            Place::ball(0.1, 0.55).uneven(0.25, 3.2, 1.0),
            &colored(
                DARK_EARTH,
                [
                    (Param::Strength, straight(&[(0, 1.0), (3, 1.0), (8, 0.0)])),
                    (Param::Dust, 60.0.into()),
                    (Param::Lift, 38.0.into()),
                    (Param::Spread, 20.0.into()),
                    (Param::Uneven, 1.8.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.1, 0.15),
            &colored(
                DARK_EARTH,
                [
                    (Param::Count, 140.0.into()),
                    (Param::Speed, 20.0.into()),
                    (Param::Cone, 48.0.into()),
                    (Param::Size, 0.065.into()),
                    (Param::Life, 2.2.into()),
                    (Param::Trail, 45.0.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.2, 0.1),
            &[
                (Param::Count, 45.0.into()),
                (Param::Speed, 40.0.into()),
                (Param::Cone, 88.0.into()),
                (Param::Size, 0.009.into()),
                (Param::Heat, 2300.0.into()),
                (Param::Cooling, 2.5.into()),
                (Param::Drag, 2.5.into()),
                (Param::Life, 0.55.into()),
            ],
        )
        .ground(&colored(
            EARTH,
            [(Param::Dust, 34.0.into()), (Param::Threshold, 2.5.into())],
        ))
        .turbulence(&[
            (Param::Strength, smooth(&[(0, 40.0), (10, 14.0), (40, 2.5)])),
            (Param::Scale, 1.4.into()),
        ])
        .simulation(&[
            (Param::Cooling, 6.0.into()),
            (Param::Vorticity, 0.5.into()),
            (Param::DustWeight, 1.0.into()),
            (Param::DustFall, 0.25.into()),
            (Param::DustFade, smooth(&[(0, 0.05), (30, 0.4), (75, 1.4), (104, 5.0)])),
            (Param::Dissipation, smooth(&[(0, 0.1), (60, 1.2), (104, 5.0)])),
        ])
        .render(&[(Param::Brightness, 0.16.into())]);
    recipe.finish()
}

/// Glass breaks, fuel splashes over the ground and burns with heavy smoke.
pub(super) fn molotov() -> Project {
    let mut recipe = Recipe::new(7.0, 30, [7.0, 7.5]);
    recipe
        .burn(
            Place::ball(0.15, straight(&[(5, 0.2), (10, 0.9), (17, 1.25)]))
                .flat(0.85)
                .uneven(0.5, 1.6, 0.7),
            &[
                (
                    Param::Strength,
                    straight(&[
                        (0, 0.0),
                        (4, 0.0),
                        (5, 1.0),
                        (13, 0.8),
                        (29, 0.2),
                        (120, 0.18),
                        (160, 0.0),
                    ]),
                ),
                (Param::Fuel, 34.0.into()),
                (Param::Heat, 1300.0.into()),
                (Param::Lift, straight(&[(5, 4.0), (17, 1.0)])),
                (Param::Spread, straight(&[(5, 8.0), (15, 0.0)])),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 8.0.into()),
            (Param::BurnHeat, 2300.0.into()),
            (Param::SootYield, 0.75.into()),
            (Param::OxygenNeed, 0.7.into()),
            (Param::Expansion, 1.2.into()),
        ])
        .particles(
            Place::ball(0.2, 0.15),
            &[
                (Param::Count, 90.0.into()),
                // The glass breaks before the fuel catches fire.
                (Param::Delay, 0.17.into()),
                (Param::Speed, 7.0.into()),
                (Param::Cone, 85.0.into()),
                (Param::Size, 0.05.into()),
                (Param::Heat, 1900.0.into()),
                (Param::Cooling, 0.35.into()),
                (Param::Bounce, 0.0.into()),
                (Param::Life, 2.0.into()),
            ],
        )
        .particles(
            Place::ball(0.2, 0.1),
            &[
                (Param::Count, 150.0.into()),
                (Param::Speed, 9.0.into()),
                (Param::Cone, 75.0.into()),
                (Param::Size, 0.035.into()),
                (Param::Red, 0.75.into()),
                (Param::Green, 1.0.into()),
                (Param::Blue, 0.85.into()),
                (Param::Life, 1.4.into()),
            ],
        )
        .turbulence(&[
            (Param::Strength, 7.0.into()),
            (Param::Scale, 1.6.into()),
            (Param::Speed, 1.5.into()),
        ])
        .simulation(&[
            (Param::Cooling, 1.3.into()),
            (Param::Vorticity, 0.6.into()),
            (Param::Dissipation, smooth(&[(0, 0.5), (130, 0.5), (200, 3.0)])),
            (Param::Buoyancy, 0.9.into()),
        ])
        .render(&[(Param::Brightness, 0.12.into())]);
    recipe.finish()
}

/// The puddle a broken bottle leaves, burning without an end.
pub(super) fn molotov_puddle() -> Project {
    let mut recipe = Recipe::new(3.0, 30, [6.6, 7.6]);
    recipe
        .burn(
            Place::ball(0.1, 1.2).flat(0.9).uneven(0.5, 1.6, 0.7),
            &[
                (Param::Strength, 0.18.into()),
                (Param::Fuel, 34.0.into()),
                (Param::Heat, 1300.0.into()),
                (Param::Lift, 1.0.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, 8.0.into()),
            (Param::BurnHeat, 2300.0.into()),
            (Param::SootYield, 0.75.into()),
            (Param::OxygenNeed, 0.7.into()),
            (Param::Expansion, 1.2.into()),
        ])
        .turbulence(&[
            (Param::Strength, 7.0.into()),
            (Param::Scale, 1.6.into()),
            (Param::Speed, 1.5.into()),
        ])
        .simulation(&[
            (Param::Cooling, 1.3.into()),
            (Param::Vorticity, 0.6.into()),
            (Param::Dissipation, 0.6.into()),
            (Param::Buoyancy, 0.9.into()),
            (Param::Warmup, 2.0.into()),
            (Param::Seam, 1.0.into()),
        ])
        .render(&[(Param::Brightness, 0.12.into())]);
    recipe.finish()
}

/// The numbers in which bursts in the ground differ. Lengths grow with `scale`, speeds with its root.
struct GroundBurst {
    /// 1 for a shell of a mortar.
    scale: f32,
    seconds: f32,
    /// Width and height of the box in meters.
    size: [f32; 2],
    /// Frames in which the fuel comes out.
    flash: u32,
    /// Fuel per second, the share of it that burns in a second, and the soot it leaves.
    fire: f32,
    burn: f32,
    soot: f32,
    /// Dust per second in the column, and its speed; that is speed upwards and to the sides for a scale of 1.
    dirt: f32,
    column: f32,
    spread: f32,
    /// Frames in which the dirt comes out.
    kick: u32,
    /// Dust per second in the ring on the ground, and how far it gets for a scale of 1.
    ring: f32,
    reach: f32,
    clods: f32,
    cloud: Cloud,
}

/// What becomes of the column once the burst itself is over.
#[derive(Clone, Copy)]
struct Cloud {
    /// Width of the place the dirt comes out of, for a scale of 1.
    root: f32,
    /// Temperature of the dirt, which carries it up later.
    heat: f32,
    buoyancy: f32,
    /// Sinking speed of the dust for a scale of 1, and how heavy it makes the air.
    fall: f32,
    weight: f32,
    /// Wind in the end for a scale of 1, which lets the cloud drift.
    wind: f32,
    /// Strength of the late eddies and how many fit in a meter for a scale of 1; they break the cap up.
    eddies: f32,
    fineness: f32,
    /// How much faster than usual it fades in the end.
    fade: f32,
}

impl Cloud {
    /// It rises evenly and falls back.
    const PLAIN: Self = Self {
        root: 0.8,
        heat: 380.0,
        buoyancy: 1.0,
        fall: 0.3,
        weight: 1.0,
        wind: 0.0,
        eddies: 3.0,
        fineness: 0.8,
        fade: 1.0,
    };
}

fn ground_burst(burst_of: &GroundBurst) -> Project {
    let GroundBurst {
        scale,
        seconds,
        size,
        flash,
        fire,
        burn,
        soot,
        dirt,
        column,
        spread,
        kick,
        ring,
        reach,
        clods,
        cloud,
    } = *burst_of;
    let fast = scale.sqrt();
    // The same moments of a larger burst come later.
    let frame = |count: f32| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive number"
        )]
        let frame = (count * fast).round() as u32;
        frame
    };
    let mut recipe = Recipe::new(seconds, 30, size);
    recipe
        .burn(
            Place::ball(0.4 * scale, 0.7 * scale).uneven(0.75 * scale, 2.6 / scale, 1.0),
            &[
                (Param::Strength, burst(0, flash)),
                (Param::Fuel, fire.into()),
                (Param::Heat, 2300.0.into()),
                (Param::Lift, (12.0 * fast).into()),
                (Param::Spread, (22.0 * fast).into()),
                (Param::Uneven, 1.0.into()),
            ],
        )
        .combustion(&[
            (Param::BurnRate, (burn / fast).into()),
            (Param::SootYield, soot.into()),
            (Param::Expansion, 1.6.into()),
        ])
        .emit(
            Place::ball(0.0, cloud.root * scale).uneven(0.35 * scale, 2.0 / scale, 1.0),
            &colored(
                DARK_EARTH,
                [
                    (Param::Strength, straight(&[(0, 1.0), (kick / 2, 1.0), (kick, 0.0)])),
                    (Param::Dust, (dirt / fast).into()),
                    (Param::Heat, cloud.heat.into()),
                    (Param::Lift, (column * fast).into()),
                    (Param::Spread, (spread * fast).into()),
                    (Param::Uneven, 1.4.into()),
                ],
            ),
        )
        .emit(
            Place::ring(
                smooth(&[
                    (0, 1.2 * scale),
                    (frame(5.0), 0.6 * reach * scale),
                    (frame(16.0), reach * scale),
                ]),
                0.1,
            )
            .uneven(0.25 * scale, 1.5 / scale, 1.0),
            &colored(
                EARTH,
                [
                    (Param::Strength, straight(&[(0, 0.0), (1, 1.0), (frame(16.0), 0.0)])),
                    (Param::Dust, (ring / fast).into()),
                    (Param::Lift, (2.2 * fast).into()),
                    (Param::Spread, (9.0 * fast).into()),
                    (Param::Uneven, 0.8.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.1, 0.6 * scale),
            &colored(
                DARK_EARTH,
                [
                    (Param::Count, clods.into()),
                    (Param::Speed, (20.0 * fast).into()),
                    (Param::Cone, 42.0.into()),
                    (Param::Size, (0.09 * fast).into()),
                    (Param::Drag, 0.35.into()),
                    (Param::Life, (2.6 * fast).into()),
                    (Param::Trail, 45.0.into()),
                ],
            ),
        )
        .particles(
            Place::ball(0.4 * scale, 0.3 * scale),
            &[
                (Param::Count, (45.0 * fast).into()),
                (Param::Speed, (34.0 * fast).into()),
                (Param::Cone, 85.0.into()),
                (Param::Size, (0.016 * fast).into()),
                (Param::Heat, 2200.0.into()),
                (Param::Cooling, (1.8 / fast).into()),
                (Param::Drag, 1.8.into()),
                (Param::Life, (0.9 * fast).into()),
            ],
        )
        .ground(&colored(
            EARTH,
            [
                (Param::Dust, (22.0 / fast).into()),
                (Param::Threshold, (3.0 * fast).into()),
            ],
        ))
        .turbulence(&[
            (
                Param::Strength,
                smooth(&[(0, 60.0), (frame(12.0), 22.0), (frame(45.0), cloud.eddies)]),
            ),
            (Param::Scale, (cloud.fineness / scale).into()),
            (Param::Speed, (0.8 / fast).into()),
        ])
        .simulation(&[
            (Param::Cooling, (3.0 / fast).into()),
            (Param::Vorticity, 0.45.into()),
            (Param::Buoyancy, cloud.buoyancy.into()),
            (
                Param::Wind,
                smooth(&[(frame(8.0), 0.0), (frame(60.0), cloud.wind * fast)]),
            ),
            (Param::DustWeight, cloud.weight.into()),
            (Param::DustFall, (cloud.fall * fast).into()),
            (
                Param::DustFade,
                smooth(&[
                    (0, 0.02),
                    (frame(45.0), 0.25 / fast),
                    (frame(110.0), 1.1 * cloud.fade / fast),
                    (frame(148.0), 5.0 * cloud.fade / fast),
                ]),
            ),
            (
                Param::Dissipation,
                smooth(&[
                    (0, 0.05),
                    (frame(45.0), 0.3 / fast),
                    (frame(110.0), 1.1 * cloud.fade / fast),
                    (frame(148.0), 5.0 * cloud.fade / fast),
                ]),
            ),
        ])
        .render(&[(Param::Brightness, 0.18.into())]);
    recipe.finish()
}

pub(super) fn mortar_shell() -> Project {
    ground_burst(&GroundBurst {
        scale: 1.0,
        seconds: 5.0,
        size: [10.0, 10.0],
        flash: 2,
        fire: 60.0,
        burn: 22.0,
        soot: 1.5,
        dirt: 40.0,
        column: 44.0,
        spread: 12.0,
        kick: 10,
        ring: 24.0,
        reach: 3.6,
        clods: 220.0,
        cloud: Cloud::PLAIN,
    })
}

/// A bomb of an aircraft with a mass in kilograms. Lengths grow with the third root of the mass; besides, a larger one
/// burns longer, digs up more earth and pushes a wider ring of dust. Every size leaves another cloud: a low dome, a
/// slanting plume with a frayed top, and a mushroom.
pub(super) fn bomb(mass: f32) -> Project {
    let ratio = mass / 50.0;
    let scale = 1.7 * ratio.cbrt();
    // 0 for the smallest and 1 for the largest bomb.
    let share = ratio.log10();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive number"
    )]
    let frames = |count: f32| count.round() as u32;
    let usual = GroundBurst {
        scale,
        seconds: 5.0 * scale.sqrt(),
        size: [(10.5 + share) * scale, (10.5 + 6.0 * share) * scale],
        flash: frames(2.0 + 6.0 * share),
        fire: 60.0,
        burn: 22.0 - 13.0 * share,
        soot: 0.7 + 0.8 * share,
        dirt: 50.0 + 30.0 * share,
        column: 46.0 + 52.0 * share,
        spread: 12.0,
        kick: frames(9.0 + 18.0 * share),
        ring: 20.0 + 24.0 * share,
        reach: 3.3 + 1.3 * share,
        clods: 220.0 + 260.0 * share,
        cloud: Cloud::PLAIN,
    };
    ground_burst(&if mass < 100.0 {
        usual
    } else if mass < 200.0 {
        // The earth is thrown aside more than up and comes down as a wide, low dome.
        GroundBurst {
            size: [14.5 * scale, 9.5 * scale],
            column: 20.0,
            spread: 50.0,
            reach: 4.6,
            cloud: Cloud {
                root: 1.5,
                heat: 320.0,
                buoyancy: 0.5,
                fall: 0.55,
                weight: 1.6,
                eddies: 5.0,
                fade: 1.3,
                ..Cloud::PLAIN
            },
            ..usual
        }
    } else if mass < 400.0 {
        // A narrow jet that the wind bends over and frays.
        GroundBurst {
            size: [18.0 * scale, 18.0 * scale],
            column: 125.0,
            spread: 5.0,
            ring: 22.0,
            reach: 3.0,
            cloud: Cloud {
                root: 0.7,
                heat: 650.0,
                fall: 0.15,
                weight: 0.6,
                wind: 2.0,
                eddies: 11.0,
                fineness: 1.3,
                fade: 2.6,
                ..Cloud::PLAIN
            },
            ..usual
        }
    } else {
        // So much heat that a cap rolls up above a thin stem.
        GroundBurst {
            size: [18.0 * scale, 18.0 * scale],
            flash: 12,
            soot: 1.8,
            column: 72.0,
            spread: 8.0,
            kick: 34,
            ring: 26.0,
            reach: 4.4,
            cloud: Cloud {
                root: 0.9,
                heat: 900.0,
                buoyancy: 2.2,
                fall: 0.08,
                weight: 0.3,
                eddies: 1.5,
                fineness: 0.4,
                fade: 1.8,
                ..Cloud::PLAIN
            },
            ..usual
        }
    })
}
