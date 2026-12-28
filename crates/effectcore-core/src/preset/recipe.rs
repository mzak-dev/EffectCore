use crate::{Graph, Interpolation, Key, Link, NodeId, NodeKind, Param, Project, Timeline, Value};

/// Distance between the columns and the rows of nodes in the editor.
const COLUMN: f32 = 200.0;
const ROW: f32 = 130.0;

/// Colors of dust: dry earth, dark wet earth and light smoke of an explosive.
pub(super) const EARTH: [f32; 3] = [0.36, 0.27, 0.18];
pub(super) const DARK_EARTH: [f32; 3] = [0.17, 0.125, 0.085];
pub(super) const PALE: [f32; 3] = [0.62, 0.6, 0.57];

fn color([red, green, blue]: [f32; 3]) -> [(Param, Value); 3] {
    [
        (Param::Red, red.into()),
        (Param::Green, green.into()),
        (Param::Blue, blue.into()),
    ]
}

/// Values and a color.
pub(super) fn colored<const N: usize>(tint: [f32; 3], values: [(Param, Value); N]) -> Vec<(Param, Value)> {
    values.into_iter().chain(color(tint)).collect()
}

/// Puts the nodes of an effect together, in rows from the shapes on the left to the picture on the right.
#[derive(Debug)]
pub(super) struct Recipe {
    graph: Graph,
    timeline: Timeline,
    rows: u8,
    forces: u8,
    combustion: Option<NodeId>,
    simulation: NodeId,
    render: NodeId,
}

/// Where something comes out, in meters.
#[derive(Debug, Clone)]
pub(super) struct Place {
    form: f32,
    position: [Value; 3],
    radius: Value,
    flatness: f32,
    noise: Option<[f32; 3]>,
}

impl Place {
    pub(super) fn ball(height: f32, radius: impl Into<Value>) -> Self {
        Self {
            form: 0.0,
            position: [0.0.into(), height.into(), 0.0.into()],
            radius: radius.into(),
            flatness: 0.0,
            noise: None,
        }
    }

    /// A ring that lies on the floor and can grow.
    pub(super) fn ring(radius: impl Into<Value>, thickness: f32) -> Self {
        Self {
            form: 2.0,
            flatness: 1.0 - thickness,
            ..Self::ball(0.0, radius)
        }
    }

    pub(super) fn at(mut self, x: impl Into<Value>, y: impl Into<Value>, z: impl Into<Value>) -> Self {
        self.position = [x.into(), y.into(), z.into()];
        self
    }

    pub(super) fn flat(mut self, flatness: f32) -> Self {
        self.flatness = flatness;
        self
    }

    /// Uneven by this many meters, with this many bumps per meter, which change this fast.
    pub(super) fn uneven(mut self, amount: f32, scale: f32, speed: f32) -> Self {
        self.noise = Some([amount, scale, speed]);
        self
    }
}

impl Recipe {
    /// Length in seconds, frames per second, and width and height of the box in meters.
    pub(super) fn new(seconds: f32, rate: u32, [width, height]: [f32; 2]) -> Self {
        let mut graph = Graph::default();
        let simulation = graph.add(NodeKind::Simulation, 4.0 * COLUMN, 0.0);
        let light = graph.add(NodeKind::Light, 4.0 * COLUMN, ROW);
        let render = graph.add(NodeKind::Render, 5.0 * COLUMN, 0.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "effects are short"
        )]
        let frames = (seconds * rate as f32).round() as u32;
        let mut recipe = Self {
            graph,
            timeline: Timeline {
                frames,
                rate,
                loops: true,
            },
            rows: 0,
            forces: 0,
            combustion: None,
            simulation,
            render,
        };
        recipe.link(simulation, render, 0);
        recipe.link(light, render, 1);
        recipe.set(
            simulation,
            &[(Param::Width, width.into()), (Param::Height, height.into())],
        );
        recipe.set(render, &[(Param::Backdrop, 1.0.into())]);
        recipe
    }

    /// Smoke, dust or gas out of a place.
    pub(super) fn emit(&mut self, place: Place, values: &[(Param, Value)]) -> &mut Self {
        let emitter = self.add_with_shape(NodeKind::Emitter, place);
        self.link(emitter, self.simulation, 0);
        // Nothing comes out that was not asked for.
        self.set(
            emitter,
            &[
                (Param::Smoke, 0.0.into()),
                (Param::Heat, 293.0.into()),
                (Param::Lift, 0.0.into()),
            ],
        );
        self.set(emitter, values);
        self
    }

    /// Fuel out of a place, which burns.
    pub(super) fn burn(&mut self, place: Place, values: &[(Param, Value)]) -> &mut Self {
        let combustion = self.combustion.unwrap_or_else(|| {
            let node = self.graph.add(NodeKind::Combustion, 3.0 * COLUMN, 0.0);
            self.link(node, self.simulation, 0);
            node
        });
        self.combustion = Some(combustion);
        let emitter = self.add_with_shape(NodeKind::Emitter, place);
        self.link(emitter, combustion, 0);
        self.set(emitter, &[(Param::Smoke, 0.0.into())]);
        self.set(emitter, values);
        self
    }

    /// How the fuel burns.
    pub(super) fn combustion(&mut self, values: &[(Param, Value)]) -> &mut Self {
        if let Some(combustion) = self.combustion {
            self.set(combustion, values);
        }
        self
    }

    pub(super) fn particles(&mut self, place: Place, values: &[(Param, Value)]) -> &mut Self {
        let particles = self.add_with_shape(NodeKind::Particles, place);
        self.link(particles, self.simulation, 0);
        self.set(particles, values);
        self
    }

    pub(super) fn ground(&mut self, values: &[(Param, Value)]) -> &mut Self {
        let ground = self
            .graph
            .add(NodeKind::Ground, 2.0 * COLUMN, f32::from(self.rows) * ROW);
        self.rows += 1;
        self.link(ground, self.simulation, 0);
        self.set(ground, values);
        self
    }

    pub(super) fn turbulence(&mut self, values: &[(Param, Value)]) -> &mut Self {
        self.forces += 1;
        let turbulence = self
            .graph
            .add(NodeKind::Turbulence, 3.0 * COLUMN, f32::from(self.forces) * ROW);
        self.link(turbulence, self.simulation, 1);
        self.set(turbulence, values);
        self
    }

    pub(super) fn simulation(&mut self, values: &[(Param, Value)]) -> &mut Self {
        self.set(self.simulation, values);
        self
    }

    pub(super) fn render(&mut self, values: &[(Param, Value)]) -> &mut Self {
        self.set(self.render, values);
        self
    }

    pub(super) fn finish(self) -> Project {
        Project::new(self.graph, self.timeline)
    }

    fn add_with_shape(&mut self, kind: NodeKind, place: Place) -> NodeId {
        let y = f32::from(self.rows) * ROW;
        self.rows += 1;
        let shape = self.graph.add(NodeKind::Shape, 0.0, y);
        let [x, height, z] = place.position;
        self.set(
            shape,
            &[
                (Param::Form, place.form.into()),
                (Param::PositionX, x),
                (Param::PositionY, height),
                (Param::PositionZ, z),
                (Param::Radius, place.radius),
                (Param::Flatness, place.flatness.into()),
            ],
        );
        let node = self.graph.add(kind, 2.0 * COLUMN, y);
        let mut last = shape;
        if let Some([amount, scale, speed]) = place.noise {
            last = self.graph.add(NodeKind::Noise, COLUMN, y);
            self.link(shape, last, 0);
            self.set(
                last,
                &[
                    (Param::Amount, amount.into()),
                    (Param::Scale, scale.into()),
                    (Param::Speed, speed.into()),
                ],
            );
        }
        self.link(last, node, 0);
        node
    }

    fn link(&mut self, from: NodeId, to: NodeId, input: usize) {
        let connected = self.graph.connect(Link { from, to, input });
        debug_assert_eq!(connected, Ok(()), "a preset is wired correctly");
    }

    fn set(&mut self, id: NodeId, values: &[(Param, Value)]) {
        for (param, value) in values {
            let place = self.graph.node_mut(id).and_then(|node| node.value_mut(*param));
            debug_assert!(place.is_some(), "{param:?} belongs to another node");
            if let Some(place) = place {
                place.clone_from(value);
            }
        }
    }
}

/// On from a frame on, and off after a number of frames.
pub(super) fn burst(first: u32, frames: u32) -> Value {
    let key = |frame, value| Key::new(frame, value, Interpolation::Constant);
    let start = (first > 0).then(|| key(0, 0.0));
    Value::keyed(start.into_iter().chain([key(first, 1.0), key(first + frames, 0.0)]))
}

/// Goes smoothly through these values at these frames.
pub(super) fn smooth(keys: &[(u32, f32)]) -> Value {
    through(keys, Interpolation::Smooth)
}

/// Goes straight through these values at these frames.
pub(super) fn straight(keys: &[(u32, f32)]) -> Value {
    through(keys, Interpolation::Linear)
}

fn through(keys: &[(u32, f32)], interpolation: Interpolation) -> Value {
    Value::keyed(keys.iter().map(|&(frame, value)| Key::new(frame, value, interpolation)))
}
