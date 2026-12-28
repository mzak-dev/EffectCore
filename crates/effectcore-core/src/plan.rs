use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{Graph, Node, NodeId, NodeKind, Param};

/// Most emitters in an effect.
pub const MAX_EMITTERS: usize = 8;
/// Most [particle](ParticleSettings) nodes in an effect.
pub const MAX_PARTICLES: usize = 8;
/// Most forces in an effect.
pub const MAX_FORCES: usize = 4;

/// Length and speed of an effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timeline {
    /// Number of frames.
    pub frames: u32,
    /// Frames per second.
    pub rate: u32,
    /// Whether playing starts again after the last frame.
    pub loops: bool,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            frames: 150,
            rate: 30,
            loops: true,
        }
    }
}

/// Why a graph gives no effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlanError {
    /// Nothing is drawn.
    #[error("there is no render node")]
    NoRender,
    /// The render node has nothing to draw.
    #[error("no simulation leads to the render node")]
    NoSimulation,
    /// More than [`MAX_EMITTERS`].
    #[error("there are too many emitters")]
    TooManyEmitters,
    /// More than [`MAX_PARTICLES`].
    #[error("there are too many nodes with particles")]
    TooManyParticles,
    /// More than [`MAX_FORCES`].
    #[error("there are too many forces")]
    TooManyForces,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct EmitterPlan {
    emitter: Node,
    shape: Node,
    /// The nearest one to the emitter.
    noise: Option<Node>,
}

/// An effect as the engine sees it: only the nodes that matter, in their roles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Length and speed.
    pub timeline: Timeline,
    emitters: Vec<EmitterPlan>,
    particles: Vec<EmitterPlan>,
    ground: Option<Node>,
    combustion: Option<Node>,
    forces: Vec<Node>,
    simulation: Node,
    light: Option<Node>,
    render: Node,
}

/// The form of a [`ShapeSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// A ball, or an ellipsoid when it is flat.
    Ball,
    /// A box.
    Box,
    /// A ring that lies on its side; the radius is that of its middle, and its height is its thickness.
    Ring,
}

/// A place that lets something out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeSettings {
    /// Its form.
    pub form: Form,
    /// Middle in meters; the ground is at 0.
    pub position: [f32; 3],
    /// Half of the size in meters.
    pub half_size: [f32; 3],
    /// How far the edge moves in meters.
    pub noise_amount: f32,
    /// Bumps per meter.
    pub noise_scale: f32,
    /// Changes per second.
    pub noise_speed: f32,
}

/// What comes out of a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmitterSettings {
    /// Where.
    pub shape: ShapeSettings,
    /// Factor from 0 to 1 for everything else.
    pub strength: f32,
    /// Smoke per second.
    pub smoke: f32,
    /// Temperature in kelvins.
    pub temperature: f32,
    /// Fuel per second.
    pub fuel: f32,
    /// Speed upwards in meters per second.
    pub lift: f32,
    /// Speed away from the middle in meters per second.
    pub spread: f32,
    /// Speed along the ground in meters per second.
    pub push: f32,
    /// Direction of that in radians.
    pub heading: f32,
    /// How much the speed differs from one direction to another.
    pub uneven: f32,
    /// Dust per second.
    pub dust: f32,
    /// Part of red, green and blue light the dust gives back.
    pub color: [f32; 3],
}

/// Small things that fly out of a place. All of this stays the same for the whole effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleSettings {
    /// Number of the node, which decides about the chances.
    pub seed: u32,
    /// Where they start.
    pub shape: ShapeSettings,
    /// How many.
    pub count: u32,
    /// Seconds until the first one starts.
    pub delay: f32,
    /// Seconds from the first one to the last one.
    pub duration: f32,
    /// In how many bursts they fly out; each one gets its share of them.
    pub bursts: u32,
    /// Seconds from the start of one burst to that of the next.
    pub interval: f32,
    /// Largest speed in meters per second.
    pub speed: f32,
    /// How much slower the slowest one is, from 0 to 1.
    pub variation: f32,
    /// Direction along the ground in radians.
    pub heading: f32,
    /// Direction above the horizon in radians.
    pub elevation: f32,
    /// Largest angle to that direction in radians.
    pub cone: f32,
    /// Largest radius in meters.
    pub size: f32,
    /// Factor for the gravity.
    pub gravity: f32,
    /// Share of the speed lost per second.
    pub drag: f32,
    /// Share of the speed that is left after hitting the floor.
    pub bounce: f32,
    /// Longest time in seconds until one is gone.
    pub life: f32,
    /// Temperature at the start in kelvins; hot ones glow.
    pub temperature: f32,
    /// How fast they cool.
    pub cooling: f32,
    /// Part of red, green and blue light they give back.
    pub color: [f32; 3],
    /// Dust per second that the largest ones leave behind.
    pub trail: f32,
    /// How much they look like torn sheets that tumble and glow in places, from 0 for round clods to 1. Their trails
    /// are short and broken.
    pub torn: f32,
}

/// Dust that fast air lifts from the floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundSettings {
    /// Dust per second.
    pub dust: f32,
    /// Slowest air that lifts dust, in meters per second.
    pub threshold: f32,
    /// Part of red, green and blue light it gives back.
    pub color: [f32; 3],
}

/// How fuel burns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombustionSettings {
    /// Fuel burns above this temperature in kelvins.
    pub ignition: f32,
    /// Share of the fuel that burns per second when it is hot.
    pub rate: f32,
    /// Kelvins that one unit of fuel gives.
    pub heat: f32,
    /// Oxygen that one unit of fuel needs.
    pub oxygen_need: f32,
    /// Soot that one unit of fuel gives without enough oxygen.
    pub soot_yield: f32,
    /// Factor for how much hot gas expands; 1 is what physics says.
    pub expansion: f32,
}

/// A force that stirs the air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForceSettings {
    /// Acceleration in meters per second squared.
    pub strength: f32,
    /// Swirls per meter.
    pub scale: f32,
    /// Changes per second.
    pub speed: f32,
}

/// The simulation itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimulationSettings {
    /// Cells along each side of a cube; other boxes have about as many cells.
    pub resolution: u32,
    /// Sides of the box along the ground in meters.
    pub width: f32,
    /// Its height in meters.
    pub height: f32,
    /// Factor for how fast hot gas rises.
    pub buoyancy: f32,
    /// How much small swirls are kept alive.
    pub vorticity: f32,
    /// How fast hot gas cools.
    pub cooling: f32,
    /// Share of the smoke that disappears per second.
    pub dissipation: f32,
    /// Weight of dust compared with that of soot, as a factor.
    pub dust_weight: f32,
    /// Speed in meters per second at which dust sinks through the air.
    pub dust_fall: f32,
    /// Share of the dust that disappears per second.
    pub dust_fade: f32,
    /// Speed in meters per second along x at which the air as a whole moves through the box.
    pub wind: f32,

    /// Least number of steps per frame.
    pub substeps: u32,
}

/// The light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightSettings {
    /// Direction of the sun around the vertical axis in radians.
    pub angle: f32,
    /// Height of the sun above the horizon in radians.
    pub height: f32,
    /// Factor for the sun.
    pub sun: f32,
    /// Factor for the sky.
    pub sky: f32,
}

/// The picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderSettings {
    /// Factor for the density of the smoke.
    pub density: f32,
    /// Factor for the brightness of the picture.
    pub exposure: f32,
    /// Factor for the brightness of the fire.
    pub fire: f32,
    /// Added to the temperature that gives the fire its color, in kelvins.
    pub fire_shift: f32,
    /// Part of the light the smoke gives back, 1 for white smoke.
    pub brightness: f32,
    /// Grass in daylight instead of the dark floor with lines.
    pub has_grass: bool,
    /// How much larger than simulated the whole effect is.
    pub magnification: f32,
}

/// All numbers of one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// At most [`MAX_EMITTERS`].
    pub emitters: Vec<EmitterSettings>,
    /// At most [`MAX_PARTICLES`].
    pub particles: Vec<ParticleSettings>,
    /// `None` when the floor is clean.
    pub ground: Option<GroundSettings>,
    /// `None` when nothing burns.
    pub combustion: Option<CombustionSettings>,
    /// At most [`MAX_FORCES`].
    pub forces: Vec<ForceSettings>,
    /// The simulation.
    pub simulation: SimulationSettings,
    /// The light.
    pub light: LightSettings,
    /// The picture.
    pub render: RenderSettings,
}

impl Settings {
    /// Whether the simulation does the same with both.
    pub fn simulates_same_as(&self, other: &Self) -> bool {
        let trails = |settings: &Self| {
            let mut particles = settings.particles.clone();
            particles.retain(|particle| particle.trail > 0.0);
            particles
        };
        self.emitters == other.emitters
            && self.ground == other.ground
            && trails(self) == trails(other)
            && self.combustion == other.combustion
            && self.forces == other.forces
            && self.simulation == other.simulation
    }
}

impl Plan {
    /// Takes what matters out of a graph.
    ///
    /// # Errors
    ///
    /// Returns an error when the graph gives no picture.
    pub fn compile(graph: &Graph, timeline: Timeline) -> Result<Self, PlanError> {
        let render = graph.first(NodeKind::Render).ok_or(PlanError::NoRender)?;
        let simulation = graph.sources(render.id, 0).next().ok_or(PlanError::NoSimulation)?;
        let light = graph.sources(render.id, 1).next();
        let mut emitters: Vec<EmitterPlan> = Vec::new();
        let mut particles: Vec<EmitterPlan> = Vec::new();
        let mut ground = None;
        let mut combustion = None;
        // A combustion node passes the emission on, so it is looked through.
        let mut open: Vec<&Node> = graph.sources(simulation.id, 0).collect();
        // Many ways can lead to the same node; following all of them could take forever.
        let mut seen = HashSet::new();
        while let Some(node) = open.pop() {
            if !seen.insert(node.id) {
                continue;
            }
            if node.kind == NodeKind::Combustion {
                combustion.get_or_insert_with(|| node.clone());
                open.extend(graph.sources(node.id, 0));
            } else if node.kind == NodeKind::Ground {
                ground.get_or_insert_with(|| node.clone());
            } else if let Some((shape, noise)) = shape_of(graph, node.id) {
                let list = if node.kind == NodeKind::Particles {
                    &mut particles
                } else {
                    &mut emitters
                };
                list.push(EmitterPlan {
                    emitter: node.clone(),
                    shape: shape.clone(),
                    noise: noise.cloned(),
                });
            }
        }
        // The order of the links must not change the result.
        emitters.sort_by_key(|plan| plan.emitter.id);
        particles.sort_by_key(|plan| plan.emitter.id);
        let mut forces: Vec<Node> = graph.sources(simulation.id, 1).cloned().collect();
        forces.sort_by_key(|node| node.id);
        if emitters.len() > MAX_EMITTERS {
            return Err(PlanError::TooManyEmitters);
        }
        if particles.len() > MAX_PARTICLES {
            return Err(PlanError::TooManyParticles);
        }
        if forces.len() > MAX_FORCES {
            return Err(PlanError::TooManyForces);
        }
        Ok(Self {
            timeline,
            emitters,
            particles,
            ground,
            combustion,
            forces,
            simulation: simulation.clone(),
            light: light.cloned(),
            render: render.clone(),
        })
    }

    /// Frames that are simulated before the first one that is shown, and frames after the last one that go over into
    /// the first ones, so that a loop has no visible end.
    pub fn loop_frames(&self) -> (u32, u32) {
        let frames = |param, most: u32| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the limits of the parameters are small and not negative"
            )]
            let count = (self.simulation.at(param, 0.0) * self.timeline.rate as f32).round() as u32;
            count.min(most)
        };
        (
            frames(Param::Warmup, u32::MAX),
            frames(Param::Seam, self.timeline.frames),
        )
    }

    /// The numbers at a time in frames, which may lie between two of them. What comes before the first frame that is
    /// shown is like that frame.
    pub fn at(&self, time: f32) -> Settings {
        let emitters = self.emitters.iter().map(|plan| {
            let emitter = |param| plan.emitter.at(param, time);
            EmitterSettings {
                shape: shape_settings(plan, time),
                strength: emitter(Param::Strength),
                smoke: emitter(Param::Smoke),
                temperature: emitter(Param::Heat),
                fuel: emitter(Param::Fuel),
                lift: emitter(Param::Lift),
                spread: emitter(Param::Spread),
                push: emitter(Param::Push),
                heading: emitter(Param::Heading).to_radians(),
                uneven: emitter(Param::Uneven),
                dust: emitter(Param::Dust),
                color: color_of(&plan.emitter, time),
            }
        });
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the limits of the parameter are small and not negative"
        )]
        let particles = self.particles.iter().map(|plan| {
            let node = |param| plan.emitter.at(param, 0.0);
            ParticleSettings {
                seed: plan.emitter.id.0,
                shape: shape_settings(plan, 0.0),
                count: node(Param::Count).round() as u32,
                delay: node(Param::Delay),
                duration: node(Param::Duration),
                bursts: (node(Param::Bursts).round() as u32).max(1),
                interval: node(Param::Interval),
                speed: node(Param::Speed),
                variation: node(Param::Variation),
                heading: node(Param::Heading).to_radians(),
                elevation: node(Param::Elevation).to_radians(),
                cone: node(Param::Cone).to_radians(),
                size: node(Param::Size),
                gravity: node(Param::Gravity),
                drag: node(Param::Drag),
                bounce: node(Param::Bounce),
                life: node(Param::Life),
                temperature: node(Param::Heat),
                cooling: node(Param::Cooling),
                color: color_of(&plan.emitter, 0.0),
                trail: node(Param::Trail),
                torn: node(Param::Uneven),
            }
        });
        let ground = self.ground.as_ref().map(|node| GroundSettings {
            dust: node.at(Param::Dust, time),
            threshold: node.at(Param::Threshold, time),
            color: color_of(node, time),
        });
        let combustion = self.combustion.as_ref().map(|node| CombustionSettings {
            ignition: node.at(Param::Ignition, time),
            rate: node.at(Param::BurnRate, time),
            heat: node.at(Param::BurnHeat, time),
            oxygen_need: node.at(Param::OxygenNeed, time),
            soot_yield: node.at(Param::SootYield, time),
            expansion: node.at(Param::Expansion, time),
        });
        let forces = self.forces.iter().map(|node| ForceSettings {
            strength: node.at(Param::Strength, time),
            scale: node.at(Param::Scale, time),
            speed: node.at(Param::Speed, time),
        });
        let simulation = |param| self.simulation.at(param, time);
        let resolution = match simulation(Param::Resolution) {
            choice if choice < 0.5 => 64,
            choice if choice < 1.5 => 128,
            _ => 192,
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the limits of the parameter are 1 and 8"
        )]
        let substeps = simulation(Param::Substeps).round() as u32;
        let light = self.light.as_ref();
        // Without a light node it is dark, except for fire.
        let of_light = |param| light.map_or(0.0, |node| node.at(param, time));
        let render = |param| self.render.at(param, time);
        Settings {
            emitters: emitters.collect(),
            particles: particles.collect(),
            ground,
            combustion,
            forces: forces.collect(),
            simulation: SimulationSettings {
                resolution,
                width: simulation(Param::Width),
                height: simulation(Param::Height),
                buoyancy: simulation(Param::Buoyancy),
                vorticity: simulation(Param::Vorticity),
                cooling: simulation(Param::Cooling),
                dissipation: simulation(Param::Dissipation),
                dust_weight: simulation(Param::DustWeight),
                dust_fall: simulation(Param::DustFall),
                dust_fade: simulation(Param::DustFade),
                wind: simulation(Param::Wind),
                substeps,
            },
            light: LightSettings {
                angle: of_light(Param::Angle).to_radians(),
                height: of_light(Param::Height).to_radians(),
                sun: of_light(Param::Sun),
                sky: of_light(Param::Sky),
            },
            render: RenderSettings {
                density: render(Param::Density),
                exposure: render(Param::Exposure),
                fire: render(Param::Fire),
                fire_shift: render(Param::FireShift),
                brightness: render(Param::Brightness),
                has_grass: render(Param::Backdrop) > 0.5,
                magnification: render(Param::Magnification),
            },
        }
    }

    /// Whether anything in the effect makes dust.
    pub fn has_dust(&self) -> bool {
        (0..self.timeline.frames).any(|frame| {
            let settings = self.at(frame as f32);
            settings.emitters.iter().any(|emitter| emitter.dust > 0.0)
                || settings.particles.iter().any(|particles| particles.trail > 0.0)
                || settings.ground.is_some_and(|ground| ground.dust > 0.0)
        })
    }

    /// The first frame the simulation has to do again after a change, or `None` when all frames stay valid.
    pub fn first_difference(&self, new: &Self) -> Option<u32> {
        if self.timeline.rate != new.timeline.rate || self.loop_frames().0 != new.loop_frames().0 {
            return Some(0);
        }
        let warmup = self.loop_frames().0;
        let last = self.timeline.frames.max(new.timeline.frames) + self.loop_frames().1.max(new.loop_frames().1);
        let first = (0..last).find(|frame| {
            let time = *frame as f32;
            !self.at(time).simulates_same_as(&new.at(time))
        })?;
        // The steps on the way to a frame already use numbers between it and the one before. Frames before the first
        // one that is shown are all like it.
        Some(if first == 0 { 0 } else { warmup + first - 1 })
    }
}

/// Follows the shape input of a node through noise to the shape itself.
fn shape_of(graph: &Graph, id: NodeId) -> Option<(&Node, Option<&Node>)> {
    let mut noise = None;
    let mut node = graph.sources(id, 0).next()?;
    // A graph has no circles, so this ends.
    while node.kind == NodeKind::Noise {
        noise = noise.or(Some(node));
        node = graph.sources(node.id, 0).next()?;
    }
    (node.kind == NodeKind::Shape).then_some((node, noise))
}

fn color_of(node: &Node, time: f32) -> [f32; 3] {
    [Param::Red, Param::Green, Param::Blue].map(|param| node.at(param, time))
}

fn shape_settings(plan: &EmitterPlan, time: f32) -> ShapeSettings {
    let shape = |param| plan.shape.at(param, time);
    let noise = |param| plan.noise.as_ref().map_or(0.0, |node| node.at(param, time));
    let radius = shape(Param::Radius);
    ShapeSettings {
        form: match shape(Param::Form) {
            form if form < 0.5 => Form::Ball,
            form if form < 1.5 => Form::Box,
            _ => Form::Ring,
        },
        position: [
            shape(Param::PositionX),
            shape(Param::PositionY),
            shape(Param::PositionZ),
        ],
        half_size: [radius, radius * (1.0 - shape(Param::Flatness)), radius],
        noise_amount: noise(Param::Amount),
        noise_scale: noise(Param::Scale),
        noise_speed: noise(Param::Speed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Interpolation, Key, Link, Preset, Value};

    fn plan(graph: &Graph) -> Plan {
        Plan::compile(graph, Timeline::default()).expect("a whole graph")
    }

    #[test]
    fn a_change_counts_from_the_frame_where_it_matters() {
        let graph = Preset::Smoke.graph();
        let old = plan(&graph);
        assert_eq!(old.first_difference(&old), None);

        let emitter = graph.first(NodeKind::Emitter).expect("smoke needs one").id;
        let mut keyed = graph.clone();
        *keyed
            .node_mut(emitter)
            .expect("exists")
            .value_mut(Param::Strength)
            .expect("has it") = Value::keyed([
            Key::new(40, 1.0, Interpolation::Linear),
            Key::new(60, 0.0, Interpolation::Linear),
        ]);
        assert_eq!(old.first_difference(&plan(&keyed)), Some(40));

        let mut brighter = graph.clone();
        let render = graph.first(NodeKind::Render).expect("exists").id;
        brighter
            .node_mut(render)
            .expect("exists")
            .value_mut(Param::Exposure)
            .expect("has it")
            .constant = 2.0;
        assert_eq!(old.first_difference(&plan(&brighter)), None, "only the picture changes");
        assert_ne!(old, plan(&brighter));
    }

    #[test]
    fn a_graph_without_a_way_to_the_picture_gives_an_error() {
        let mut graph = Preset::Smoke.graph();
        assert_eq!(plan(&graph).at(0.0).emitters.len(), 1);
        let simulation = graph.first(NodeKind::Simulation).expect("exists").id;
        graph.remove(simulation);
        assert_eq!(Plan::compile(&graph, Timeline::default()), Err(PlanError::NoSimulation));
    }

    #[test]
    fn many_ways_to_one_emitter_take_no_time() {
        let mut graph = Preset::Smoke.graph();
        let simulation = graph.first(NodeKind::Simulation).expect("exists").id;
        let mut last = vec![graph.first(NodeKind::Emitter).expect("exists").id];
        // Every layer doubles the number of ways.
        for _ in 0..60 {
            let layer = [(); 2].map(|()| graph.add(NodeKind::Combustion, 0.0, 0.0));
            for to in layer {
                for from in &last {
                    graph
                        .connect(Link {
                            from: *from,
                            to,
                            input: 0,
                        })
                        .expect("fits");
                }
            }
            last = layer.to_vec();
        }
        for from in last {
            graph
                .connect(Link {
                    from,
                    to: simulation,
                    input: 0,
                })
                .expect("fits");
        }
        assert_eq!(plan(&graph).at(0.0).emitters.len(), 1);
    }

    #[test]
    fn fuel_burns_only_behind_a_combustion_node() {
        assert_eq!(plan(&Preset::Smoke.graph()).at(0.0).combustion, None);
        let settings = plan(&Preset::SmallExplosion.graph()).at(0.0);
        assert!(settings.combustion.is_some() && settings.emitters[0].fuel > 0.0);
    }
}
