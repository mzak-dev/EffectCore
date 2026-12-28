use crate::{Graph, Interpolation, Key, Link, NodeId, NodeKind, Param, Project, Timeline, Value, file_name};

mod explosions;
mod fires;
mod impacts;
mod recipe;
mod weapons;

/// The effects to start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// A plume of warm smoke.
    Smoke,
    /// Fuel that goes up in a fireball.
    SmallExplosion,
    /// A grenade that works by its pressure: a flash and light smoke.
    OffensiveGrenade,
    /// A grenade that works by its splinters: dirt, sparks and dark smoke.
    FragmentationGrenade,
    /// A bottle that breaks and spreads burning fuel.
    MolotovCocktail,
    /// What burns on after it.
    MolotovPuddle,
    /// A shell of a mortar with 81 mm.
    MortarShell,
    /// A small bomb of an aircraft.
    Bomb50,
    /// A medium bomb of an aircraft.
    Bomb125,
    /// A large bomb of an aircraft.
    Bomb250,
    /// A very large bomb of an aircraft.
    Bomb500,
    /// One shot of a rifle.
    RifleShot,
    /// Eight shots of a machine gun.
    MachineGunBurst,
    /// A shot of a tank gun with a muzzle brake.
    TankGun,
    /// A shell leaves a mortar.
    MortarMuzzle,
    /// A bullet hits earth.
    SoilHit,
    /// A bullet hits concrete.
    ConcreteHit,
    /// A bullet hits metal.
    MetalHit,
    /// A bullet hits wood.
    WoodHit,
    /// A bullet hits water.
    WaterHit,
    /// A shell hits armor.
    ArmorHit,
    /// A campfire or a crate that burns.
    SmallFire,
    /// A building or a pool of fuel that burns.
    LargeFire,
    /// A wreck that burns.
    BurningVehicle,
    /// The flames and the smoke behind an airplane in flight.
    BurningAirplane,
    /// Dark smoke that rises for long.
    SmokeColumn,
    /// A cloud to hide in.
    SmokeGrenade,
    /// A vehicle goes up.
    VehicleExplosion,
}

/// A part of the list of presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetGroup {
    /// The first steps.
    Basics,
    /// Grenades, shells and bombs.
    Explosions,
    /// Muzzles.
    Weapons,
    /// Hits of bullets and shells.
    Impacts,
    /// Fires and smoke that last.
    Fires,
}

impl PresetGroup {
    /// All of them, in the order of the list.
    pub const ALL: [Self; 5] = [
        Self::Basics,
        Self::Explosions,
        Self::Weapons,
        Self::Impacts,
        Self::Fires,
    ];

    /// Name in the editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::Basics => "Podstawowe",
            Self::Explosions => "Wybuchy",
            Self::Weapons => "Broń",
            Self::Impacts => "Trafienia",
            Self::Fires => "Pożary i dym",
        }
    }
}

impl Preset {
    /// All of them, in the order of the list.
    pub const ALL: [Self; 28] = [
        Self::Smoke,
        Self::SmallExplosion,
        Self::OffensiveGrenade,
        Self::FragmentationGrenade,
        Self::MolotovCocktail,
        Self::MolotovPuddle,
        Self::MortarShell,
        Self::Bomb50,
        Self::Bomb125,
        Self::Bomb250,
        Self::Bomb500,
        Self::RifleShot,
        Self::MachineGunBurst,
        Self::TankGun,
        Self::MortarMuzzle,
        Self::SoilHit,
        Self::ConcreteHit,
        Self::MetalHit,
        Self::WoodHit,
        Self::WaterHit,
        Self::ArmorHit,
        Self::SmallFire,
        Self::LargeFire,
        Self::BurningVehicle,
        Self::BurningAirplane,
        Self::SmokeColumn,
        Self::SmokeGrenade,
        Self::VehicleExplosion,
    ];

    /// Name in the editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::Smoke => "Dym",
            Self::SmallExplosion => "Mały wybuch",
            Self::OffensiveGrenade => "Granat ofensywny",
            Self::FragmentationGrenade => "Granat odłamkowy",
            Self::MolotovCocktail => "Koktajl Mołotowa",
            Self::MolotovPuddle => "Płonąca kałuża",
            Self::MortarShell => "Pocisk moździerzowy",
            Self::Bomb50 => "Bomba 50 kg",
            Self::Bomb125 => "Bomba 125 kg",
            Self::Bomb250 => "Bomba 250 kg",
            Self::Bomb500 => "Bomba 500 kg",
            Self::RifleShot => "Strzał z karabinu",
            Self::MachineGunBurst => "Seria z karabinu maszynowego",
            Self::TankGun => "Strzał z działa czołgu",
            Self::MortarMuzzle => "Wylot moździerza",
            Self::SoilHit => "Trafienie w ziemię",
            Self::ConcreteHit => "Trafienie w beton",
            Self::MetalHit => "Trafienie w metal",
            Self::WoodHit => "Trafienie w drewno",
            Self::WaterHit => "Trafienie w wodę",
            Self::ArmorHit => "Pocisk w pancerz",
            Self::SmallFire => "Pożar mały",
            Self::LargeFire => "Pożar duży",
            Self::BurningVehicle => "Płonący pojazd",
            Self::BurningAirplane => "Płonący samolot w locie",
            Self::SmokeColumn => "Słup dymu",
            Self::SmokeGrenade => "Granat dymny",
            Self::VehicleExplosion => "Wybuch pojazdu",
        }
    }

    /// The one with this name in the editor, or with its name as a file, like `maly_wybuch`.
    pub fn find(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.label() == name || file_name(preset.label()) == name)
    }

    /// Where it is in the list.
    pub fn group(self) -> PresetGroup {
        match self {
            Self::Smoke | Self::SmallExplosion => PresetGroup::Basics,
            Self::OffensiveGrenade
            | Self::FragmentationGrenade
            | Self::MolotovCocktail
            | Self::MolotovPuddle
            | Self::MortarShell
            | Self::Bomb50
            | Self::Bomb125
            | Self::Bomb250
            | Self::Bomb500 => PresetGroup::Explosions,
            Self::RifleShot | Self::MachineGunBurst | Self::TankGun | Self::MortarMuzzle => PresetGroup::Weapons,
            Self::SoilHit | Self::ConcreteHit | Self::MetalHit | Self::WoodHit | Self::WaterHit | Self::ArmorHit => {
                PresetGroup::Impacts
            }
            Self::SmallFire
            | Self::LargeFire
            | Self::BurningVehicle
            | Self::BurningAirplane
            | Self::SmokeColumn
            | Self::SmokeGrenade
            | Self::VehicleExplosion => PresetGroup::Fires,
        }
    }

    /// The whole effect.
    pub fn project(self) -> Project {
        match self {
            Self::Smoke => Project::new(basic(false), Timeline::default()),
            Self::SmallExplosion => Project::new(basic(true), Timeline::default()),
            Self::OffensiveGrenade => explosions::offensive_grenade(),
            Self::FragmentationGrenade => explosions::fragmentation_grenade(),
            Self::MolotovCocktail => explosions::molotov(),
            Self::MolotovPuddle => explosions::molotov_puddle(),
            Self::MortarShell => explosions::mortar_shell(),
            Self::Bomb50 => explosions::bomb(50.0),
            Self::Bomb125 => explosions::bomb(125.0),
            Self::Bomb250 => explosions::bomb(250.0),
            Self::Bomb500 => explosions::bomb(500.0),
            Self::RifleShot => weapons::rifle(),
            Self::MachineGunBurst => weapons::machine_gun(),
            Self::TankGun => weapons::tank_gun(),
            Self::MortarMuzzle => weapons::mortar_muzzle(),
            Self::SoilHit => impacts::soil(),
            Self::ConcreteHit => impacts::concrete(),
            Self::MetalHit => impacts::metal(),
            Self::WoodHit => impacts::wood(),
            Self::WaterHit => impacts::water(),
            Self::ArmorHit => impacts::armor(),
            Self::SmallFire => fires::small(),
            Self::LargeFire => fires::large(),
            Self::BurningVehicle => fires::vehicle(),
            Self::BurningAirplane => fires::airplane(),
            Self::SmokeColumn => fires::smoke_column(),
            Self::SmokeGrenade => fires::smoke_grenade(),
            Self::VehicleExplosion => fires::vehicle_explosion(),
        }
    }

    /// Its nodes.
    pub fn graph(self) -> Graph {
        self.project().graph
    }
}

/// Smoke, or fuel that burns.
fn basic(explodes: bool) -> Graph {
    let mut graph = Graph::default();
    let shape = graph.add(NodeKind::Shape, 0.0, 20.0);
    let noise = graph.add(NodeKind::Noise, 200.0, 20.0);
    let emitter = graph.add(NodeKind::Emitter, 400.0, 20.0);
    let turbulence = graph.add(NodeKind::Turbulence, 600.0, 150.0);
    let simulation = graph.add(NodeKind::Simulation, 800.0, 40.0);
    let light = graph.add(NodeKind::Light, 800.0, 170.0);
    let render = graph.add(NodeKind::Render, 1000.0, 80.0);
    connect(&mut graph, shape, noise, 0);
    connect(&mut graph, noise, emitter, 0);
    connect(&mut graph, turbulence, simulation, 1);
    connect(&mut graph, simulation, render, 0);
    connect(&mut graph, light, render, 1);
    if explodes {
        let combustion = graph.add(NodeKind::Combustion, 600.0, 20.0);
        connect(&mut graph, emitter, combustion, 0);
        connect(&mut graph, combustion, simulation, 0);
        let smooth = |keys: &[(u32, f32)]| {
            Value::keyed(
                keys.iter()
                    .map(|&(frame, value)| Key::new(frame, value, Interpolation::Smooth)),
            )
        };
        for (id, param, value) in [
            (shape, Param::PositionY, 0.45.into()),
            (shape, Param::Radius, 0.33.into()),
            (noise, Param::Amount, 0.28.into()),
            (emitter, Param::Smoke, 0.0.into()),
            (emitter, Param::Heat, 1200.0.into()),
            (emitter, Param::Fuel, 60.0.into()),
            (emitter, Param::Lift, 4.0.into()),
            (emitter, Param::Spread, 9.0.into()),
            (
                emitter,
                Param::Strength,
                Value::keyed([
                    Key::new(0, 1.0, Interpolation::Constant),
                    Key::new(4, 0.0, Interpolation::Constant),
                ]),
            ),
            (combustion, Param::Expansion, 1.6.into()),
            // The stirring dies down, so that the cloud can roll up into a mushroom.
            (turbulence, Param::Strength, smooth(&[(0, 24.0), (12, 14.0), (30, 2.5)])),
            (turbulence, Param::Scale, 3.0.into()),
            (simulation, Param::Vorticity, smooth(&[(0, 0.9), (40, 0.5)])),
            (simulation, Param::Buoyancy, smooth(&[(0, 0.65), (25, 0.28), (60, 0.1)])),
            (simulation, Param::Dissipation, smooth(&[(0, 0.2), (60, 0.7)])),
            (simulation, Param::Cooling, 0.8.into()),
            (simulation, Param::Substeps, 2.0.into()),
            (render, Param::Brightness, 0.14.into()),
        ] {
            set(&mut graph, id, param, value);
        }
    } else {
        connect(&mut graph, emitter, simulation, 0);
    }
    graph
}

fn connect(graph: &mut Graph, from: NodeId, to: NodeId, input: usize) {
    let connected = graph.connect(Link { from, to, input });
    debug_assert_eq!(connected, Ok(()), "a preset is wired correctly");
}

fn set(graph: &mut Graph, id: NodeId, param: Param, value: Value) {
    let place = graph.node_mut(id).and_then(|node| node.value_mut(param));
    debug_assert!(place.is_some(), "{param:?} belongs to another node");
    if let Some(place) = place {
        *place = value;
    }
}
