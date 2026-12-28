use serde::{Deserialize, Serialize};

/// What a link carries. Only ports of the same type fit together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortType {
    /// A shape in space.
    Shape,
    /// Smoke, heat and fuel that come out of a shape.
    Emission,
    /// Something that moves the air.
    Force,
    /// The simulated smoke and fire.
    Simulation,
    /// Light that falls on them.
    Light,
}

/// The kinds of nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// A ball or a box.
    Shape,
    /// Makes the edge of a shape uneven.
    Noise,
    /// Lets smoke, heat and fuel out of a shape.
    Emitter,
    /// Lets the fuel of emitters burn.
    Combustion,
    /// Stirs the air.
    Turbulence,
    /// Sparks, clods and burning drops that fly out of a shape.
    Particles,
    /// Dust that fast air lifts from the floor.
    Ground,
    /// The simulation itself.
    Simulation,
    /// The sun and the sky.
    Light,
    /// Draws the picture.
    Render,
}

/// What has to be done again when a parameter changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Affects {
    /// The simulation from the first frame that differs.
    Simulation,
    /// Only the picture.
    Picture,
}

/// The parameters of all nodes. A node has the ones in [`NodeKind::params`].
#[expect(
    missing_docs,
    reason = "the names and the labels in `NodeKind::params` say what they are"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Param {
    Form,
    PositionX,
    PositionY,
    PositionZ,
    Radius,
    Flatness,
    Amount,
    Scale,
    Speed,
    Strength,
    Smoke,
    Heat,
    Fuel,
    Lift,
    Spread,
    Ignition,
    BurnRate,
    BurnHeat,
    OxygenNeed,
    SootYield,
    Expansion,
    Resolution,
    Buoyancy,
    Vorticity,
    Cooling,
    Dissipation,
    Substeps,
    Angle,
    Height,
    Sun,
    Sky,
    Density,
    Exposure,
    Fire,
    FireShift,
    Brightness,
    Width,

    Push,
    Heading,
    Uneven,
    Dust,
    Red,
    Green,
    Blue,
    DustWeight,
    DustFall,
    DustFade,
    Threshold,
    Count,
    Delay,
    Duration,
    Variation,
    Elevation,
    Cone,
    Size,
    Gravity,
    Drag,
    Bounce,
    Life,
    Trail,
    Warmup,
    Seam,
    Backdrop,
    Magnification,
    Bursts,
    Interval,
    Wind,
}

/// How a parameter is changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamKind {
    /// Any number between the limits.
    Number,
    /// One of these; the value is the index.
    Choice(&'static [&'static str]),
}

/// Everything about a parameter except for its value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamSpec {
    /// Which one.
    pub param: Param,
    /// Name in the editor.
    pub label: &'static str,
    /// Unit in the editor, may be empty.
    pub unit: &'static str,
    /// Smallest value.
    pub min: f32,
    /// Largest value.
    pub max: f32,
    /// Value in a new node.
    pub default: f32,
    /// Kind of value.
    pub kind: ParamKind,
    /// What a change makes necessary.
    pub affects: Affects,
    /// Whether it stays the same for the whole effect.
    pub is_fixed: bool,
}

impl ParamSpec {
    /// Whether keys make sense.
    pub fn is_keyable(&self) -> bool {
        self.kind == ParamKind::Number && !self.is_fixed
    }

    /// The value at a share from 0 to 1 of the way along a slider. Where a value can be a hundred times another one,
    /// the small ones get more room.
    pub fn at_share(&self, share: f32) -> f32 {
        self.min + (self.max - self.min) * share.clamp(0.0, 1.0).powf(self.bend())
    }

    /// The opposite of [`Self::at_share`].
    pub fn share_of(&self, value: f32) -> f32 {
        ((value - self.min) / (self.max - self.min))
            .clamp(0.0, 1.0)
            .powf(self.bend().recip())
    }

    fn bend(&self) -> f32 {
        let is_wide = self.min >= 0.0 && self.default > self.min && (self.max - self.min) > 12.0 * self.default;
        if is_wide { 2.5 } else { 1.0 }
    }
}

const fn number(param: Param, label: &'static str, unit: &'static str, range: (f32, f32, f32)) -> ParamSpec {
    ParamSpec {
        param,
        label,
        unit,
        min: range.0,
        max: range.1,
        default: range.2,
        kind: ParamKind::Number,
        affects: Affects::Simulation,
        is_fixed: false,
    }
}

const fn choice(param: Param, label: &'static str, names: &'static [&'static str], default: f32) -> ParamSpec {
    ParamSpec {
        kind: ParamKind::Choice(names),
        ..number(param, label, "", (0.0, (names.len() - 1) as f32, default))
    }
}

const fn picture(spec: ParamSpec) -> ParamSpec {
    ParamSpec {
        affects: Affects::Picture,
        ..spec
    }
}

const fn fixed(spec: ParamSpec) -> ParamSpec {
    ParamSpec { is_fixed: true, ..spec }
}

const SHAPE: &[ParamSpec] = &[
    choice(Param::Form, "Kształt", &["Kula", "Pudełko", "Pierścień"], 0.0),
    number(Param::PositionX, "Położenie X", "m", (-20.0, 20.0, 0.0)),
    number(Param::PositionY, "Wysokość", "m", (0.0, 40.0, 0.35)),
    number(Param::PositionZ, "Położenie Z", "m", (-20.0, 20.0, 0.0)),
    number(Param::Radius, "Promień", "m", (0.01, 20.0, 0.3)),
    number(Param::Flatness, "Spłaszczenie", "", (0.0, 0.99, 0.0)),
];
const NOISE: &[ParamSpec] = &[
    number(Param::Amount, "Siła", "m", (0.0, 6.0, 0.12)),
    number(Param::Scale, "Gęstość wzoru", "1/m", (0.05, 40.0, 5.0)),
    number(Param::Speed, "Zmienność", "1/s", (0.0, 12.0, 1.2)),
];
const EMITTER: &[ParamSpec] = &[
    number(Param::Strength, "Intensywność", "", (0.0, 1.0, 1.0)),
    number(Param::Smoke, "Dym", "1/s", (0.0, 60.0, 3.0)),
    number(Param::Heat, "Temperatura", "K", (293.0, 3000.0, 420.0)),
    number(Param::Fuel, "Paliwo", "1/s", (0.0, 60.0, 0.0)),
    number(Param::Lift, "Prędkość w górę", "m/s", (-40.0, 150.0, 1.5)),
    number(Param::Spread, "Prędkość na boki", "m/s", (0.0, 150.0, 0.0)),
    number(Param::Push, "Prędkość w poziomie", "m/s", (0.0, 150.0, 0.0)),
    number(Param::Heading, "Kierunek w poziomie", "°", (0.0, 360.0, 0.0)),
    number(Param::Uneven, "Poszarpanie", "", (0.0, 2.0, 0.0)),
    number(Param::Dust, "Kurz", "1/s", (0.0, 60.0, 0.0)),
    number(Param::Red, "Kurz: czerwony", "", (0.0, 1.0, 0.36)),
    number(Param::Green, "Kurz: zielony", "", (0.0, 1.0, 0.27)),
    number(Param::Blue, "Kurz: niebieski", "", (0.0, 1.0, 0.18)),
];
const COMBUSTION: &[ParamSpec] = &[
    number(Param::Ignition, "Temperatura zapłonu", "K", (320.0, 1500.0, 600.0)),
    number(Param::BurnRate, "Szybkość spalania", "1/s", (0.0, 40.0, 10.0)),
    number(Param::BurnHeat, "Ciepło spalania", "K", (0.0, 6000.0, 2600.0)),
    number(Param::OxygenNeed, "Zużycie tlenu", "", (0.0, 4.0, 1.0)),
    number(Param::SootYield, "Sadza", "", (0.0, 4.0, 1.2)),
    number(Param::Expansion, "Rozprężanie", "×", (0.0, 3.0, 1.0)),
];
const TURBULENCE: &[ParamSpec] = &[
    number(Param::Strength, "Siła", "m/s²", (0.0, 200.0, 1.2)),
    number(Param::Scale, "Gęstość wirów", "1/m", (0.03, 30.0, 1.8)),
    number(Param::Speed, "Zmienność", "1/s", (0.0, 6.0, 0.8)),
];
const PARTICLES: &[ParamSpec] = &[
    fixed(picture(number(Param::Count, "Liczba", "", (0.0, 1500.0, 60.0)))),
    fixed(picture(number(Param::Delay, "Początek", "s", (0.0, 10.0, 0.0)))),
    fixed(picture(number(Param::Duration, "Czas wyrzutu", "s", (0.0, 20.0, 0.05)))),
    fixed(picture(number(Param::Bursts, "Liczba wyrzutów", "", (1.0, 30.0, 1.0)))),
    fixed(picture(number(
        Param::Interval,
        "Odstęp wyrzutów",
        "s",
        (0.0, 5.0, 0.1),
    ))),
    fixed(picture(number(Param::Speed, "Prędkość", "m/s", (0.0, 150.0, 8.0)))),
    fixed(picture(number(
        Param::Variation,
        "Różnice prędkości",
        "",
        (0.0, 1.0, 0.6),
    ))),
    fixed(picture(number(
        Param::Heading,
        "Kierunek w poziomie",
        "°",
        (0.0, 360.0, 0.0),
    ))),
    fixed(picture(number(
        Param::Elevation,
        "Kąt w górę",
        "°",
        (-90.0, 90.0, 90.0),
    ))),
    fixed(picture(number(Param::Cone, "Rozrzut", "°", (0.0, 180.0, 70.0)))),
    fixed(picture(number(Param::Size, "Wielkość", "m", (0.002, 1.0, 0.03)))),
    fixed(picture(number(Param::Gravity, "Ciężar", "×", (-0.5, 2.0, 1.0)))),
    fixed(picture(number(Param::Drag, "Opór powietrza", "1/s", (0.0, 12.0, 0.4)))),
    fixed(picture(number(Param::Bounce, "Odbicie", "", (0.0, 0.9, 0.2)))),
    fixed(picture(number(Param::Life, "Czas życia", "s", (0.05, 20.0, 1.2)))),
    fixed(picture(number(Param::Heat, "Temperatura", "K", (293.0, 3500.0, 293.0)))),
    fixed(picture(number(Param::Cooling, "Stygnięcie", "1/s", (0.0, 8.0, 0.8)))),
    fixed(picture(number(Param::Red, "Czerwony", "", (0.0, 1.0, 0.16)))),
    fixed(picture(number(Param::Green, "Zielony", "", (0.0, 1.0, 0.12)))),
    fixed(picture(number(Param::Blue, "Niebieski", "", (0.0, 1.0, 0.08)))),
    fixed(number(Param::Trail, "Smuga dymu", "1/s", (0.0, 60.0, 0.0))),
    fixed(number(Param::Uneven, "Poszarpanie", "", (0.0, 1.0, 0.0))),
];
const GROUND: &[ParamSpec] = &[
    number(Param::Dust, "Kurz z ziemi", "1/s", (0.0, 60.0, 8.0)),
    number(Param::Threshold, "Od prędkości", "m/s", (0.0, 40.0, 2.0)),
    number(Param::Red, "Czerwony", "", (0.0, 1.0, 0.42)),
    number(Param::Green, "Zielony", "", (0.0, 1.0, 0.33)),
    number(Param::Blue, "Niebieski", "", (0.0, 1.0, 0.23)),
];
const SIMULATION: &[ParamSpec] = &[
    choice(Param::Resolution, "Siatka", &["64³", "128³", "192³"], 1.0),
    fixed(number(Param::Width, "Szerokość sceny", "m", (0.3, 80.0, 4.0))),
    fixed(number(Param::Height, "Wysokość sceny", "m", (0.3, 80.0, 4.0))),
    number(Param::Buoyancy, "Wypór", "×", (0.0, 3.0, 1.0)),
    number(Param::Vorticity, "Podkreślenie wirów", "", (0.0, 3.0, 0.35)),
    number(Param::Cooling, "Stygnięcie", "1/s", (0.0, 20.0, 0.4)),
    number(Param::Dissipation, "Zanikanie dymu", "1/s", (0.0, 8.0, 0.12)),
    number(Param::DustWeight, "Ciężar kurzu", "×", (0.0, 4.0, 0.3)),
    number(Param::DustFall, "Opadanie kurzu", "m/s", (0.0, 6.0, 0.1)),
    number(Param::DustFade, "Zanikanie kurzu", "1/s", (0.0, 8.0, 0.1)),
    number(Param::Wind, "Wiatr wzdłuż osi X", "m/s", (-40.0, 40.0, 0.0)),
    fixed(number(Param::Substeps, "Najmniej podkroków", "", (1.0, 8.0, 1.0))),
    fixed(picture(number(Param::Warmup, "Rozbieg pętli", "s", (0.0, 10.0, 0.0)))),
    fixed(picture(number(Param::Seam, "Zszycie pętli", "s", (0.0, 4.0, 0.0)))),
];
const LIGHT: &[ParamSpec] = &[
    picture(number(Param::Angle, "Kąt światła", "°", (0.0, 360.0, 138.0))),
    picture(number(Param::Height, "Wysokość światła", "°", (5.0, 90.0, 43.0))),
    picture(number(Param::Sun, "Słońce", "×", (0.0, 3.0, 1.0))),
    picture(number(Param::Sky, "Niebo", "×", (0.0, 3.0, 1.0))),
];
const RENDER: &[ParamSpec] = &[
    picture(number(Param::Density, "Gęstość", "×", (0.0, 6.0, 1.0))),
    picture(number(Param::Exposure, "Ekspozycja", "×", (0.0, 3.0, 1.0))),
    picture(number(Param::Fire, "Jasność ognia", "×", (0.0, 6.0, 1.0))),
    picture(number(Param::Brightness, "Jasność dymu", "", (0.05, 0.98, 0.92))),
    picture(number(Param::FireShift, "Barwa ognia", "K", (-800.0, 800.0, 0.0))),
    picture(choice(Param::Backdrop, "Podłoże", &["Siatka", "Trawa"], 0.0)),
    // Everything keeps its shape and its time.
    fixed(picture(number(
        Param::Magnification,
        "Skala efektu (1 = naturalna)",
        "×",
        (0.25, 4.0, 1.0),
    ))),
];

impl NodeKind {
    /// All kinds, in the order of a menu.
    pub const ALL: [Self; 10] = [
        Self::Shape,
        Self::Noise,
        Self::Emitter,
        Self::Combustion,
        Self::Turbulence,
        Self::Particles,
        Self::Ground,
        Self::Simulation,
        Self::Light,
        Self::Render,
    ];

    /// Name in the editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::Shape => "Kształt",
            Self::Noise => "Szum",
            Self::Emitter => "Emiter",
            Self::Combustion => "Spalanie",
            Self::Turbulence => "Turbulencja",
            Self::Particles => "Cząstki",
            Self::Ground => "Podłoże",
            Self::Simulation => "Symulacja",
            Self::Light => "Światło",
            Self::Render => "Render",
        }
    }

    /// What it does, in a few words for people and programs that write files.
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Shape => "a place in space: a ball, a box or a ring",
            Self::Noise => "makes the edge of a shape uneven, and moves it",
            Self::Emitter => "lets smoke, heat, fuel, dust and speed out of a shape",
            Self::Combustion => "burns the fuel of the emitters behind it; without it, fuel does nothing",
            Self::Turbulence => "a force that stirs the air",
            Self::Particles => "throws sparks, clods or drops out of a shape",
            Self::Ground => "dust that fast air lifts from the floor",
            Self::Simulation => "the box in which everything happens, and how the air behaves",
            Self::Light => "the sun and the sky",
            Self::Render => "the look of the picture; an effect needs exactly one",
        }
    }

    /// Its parameters in the order of the editor.
    pub fn params(self) -> &'static [ParamSpec] {
        match self {
            Self::Shape => SHAPE,
            Self::Noise => NOISE,
            Self::Emitter => EMITTER,
            Self::Combustion => COMBUSTION,
            Self::Turbulence => TURBULENCE,
            Self::Particles => PARTICLES,
            Self::Ground => GROUND,
            Self::Simulation => SIMULATION,
            Self::Light => LIGHT,
            Self::Render => RENDER,
        }
    }

    /// One of its parameters.
    pub fn param(self, param: Param) -> Option<&'static ParamSpec> {
        self.params().iter().find(|spec| spec.param == param)
    }

    /// Types and names of its inputs.
    pub fn inputs(self) -> &'static [(PortType, &'static str)] {
        match self {
            Self::Shape | Self::Turbulence | Self::Ground | Self::Light => &[],
            Self::Noise | Self::Emitter | Self::Particles => &[(PortType::Shape, "Kształt")],
            Self::Combustion => &[(PortType::Emission, "Emisja")],
            Self::Simulation => &[(PortType::Emission, "Emisja"), (PortType::Force, "Siły")],
            Self::Render => &[(PortType::Simulation, "Symulacja"), (PortType::Light, "Światło")],
        }
    }

    /// Whether an input takes several links instead of one.
    pub fn takes_many(self, input: usize) -> bool {
        self.inputs()
            .get(input)
            .is_some_and(|(ty, _)| matches!(ty, PortType::Emission | PortType::Force))
    }

    /// Type of its output.
    pub fn output(self) -> Option<PortType> {
        match self {
            Self::Shape | Self::Noise => Some(PortType::Shape),
            Self::Emitter | Self::Combustion | Self::Particles | Self::Ground => Some(PortType::Emission),
            Self::Turbulence => Some(PortType::Force),
            Self::Simulation => Some(PortType::Simulation),
            Self::Light => Some(PortType::Light),
            Self::Render => None,
        }
    }
}
