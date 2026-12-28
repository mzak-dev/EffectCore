//! Commands for people and programs that write effects as files, without the editor.
//!
//! `nodes` tells what there is, `examples` gives something to start with, `check` finds mistakes in a file, and
//! `preview` draws it and measures what a picture does not show.

use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use color_eyre::eyre::{Result, WrapErr, bail, eyre};
use effectcore_core::{Handle, Key, NodeKind, Param, ParamKind, Plan, PortType, Preset, Project, file_name, review};
use effectcore_protocol::{Camera, EngineState};
use serde_json::{Map, Value as Json, json};

use crate::export::{numbers, write_png};
use crate::gpu::{AdapterChoice, Gpu};
use crate::player::{Player, moment, open_solver};
use crate::renderer::Lens;
use crate::solver::Grid;
use crate::volume;

pub(crate) const USAGE: &str = "\
effectcore-engine nodes [<kind>...]          what nodes and values there are, as JSON
effectcore-engine examples                   the names of the examples
effectcore-engine examples <name>            an example as a project, to start from
effectcore-engine check <file>               what is wrong with a project; needs no graphics card
effectcore-engine preview <file or example> --to <file.png>
    [--frames <count> | --at <frame>,<frame>...] [--view <yaw>,<pitch>,<distance>] [--draft]
effectcore-engine export                     tells how to make flipbooks and volumes

The editor, effectcore.exe, starts this program for itself with other arguments.";

/// Width of the image of a preview, and most pictures beside each other in it.
const WIDTH: u32 = 1600;
const COLUMNS: u32 = 4;
const MOST_PICTURES: u32 = 40;
/// Megabytes on the graphics card for frames.
const MEMORY: u32 = 4096;
/// Where the solver begins to dissolve smoke, so that no box shows: beyond this share of the way from the middle to a
/// wall, and of the way up. A little further in than in `solver.wgsl`, where it begins slowly.
const NEAR_SIDE: f64 = 0.84;
const NEAR_TOP: f64 = 0.82;
/// Share of the most smoke there ever is that may be there, and that may be left at the end.
const MOST_AT_SIDES: f64 = 0.03;
const MOST_AT_TOP: f64 = 0.04;
const MOST_AT_END: f64 = 0.06;

/// Writes JSON with one line for every part of the outer object or list, which is short and still easy to read.
fn print(value: &Json) -> Result<()> {
    let lines = |parts: &[Json], indent: &str| {
        let parts: Vec<String> = parts.iter().map(|part| format!("{indent}  {part}")).collect();
        if parts.is_empty() {
            "[]".to_owned()
        } else {
            format!("[\n{}\n{indent}]", parts.join(",\n"))
        }
    };
    let text = match value {
        Json::Array(parts) => lines(parts, ""),
        Json::Object(parts) => {
            let parts: Vec<String> = parts
                .iter()
                .map(|(name, part)| match part {
                    Json::Array(list) if list.iter().any(|part| part.is_object() || part.is_string()) => {
                        format!("  {}: {}", json!(name), lines(list, "  "))
                    }
                    Json::Object(map) => {
                        let map: Vec<String> = map
                            .iter()
                            .map(|(name, part)| format!("    {}: {part}", json!(name)))
                            .collect();
                        format!("  {}: {{\n{}\n  }}", json!(name), map.join(",\n"))
                    }
                    _ => format!("  {}: {part}", json!(name)),
                })
                .collect();
            format!("{{\n{}\n}}", parts.join(",\n"))
        }
        other => other.to_string(),
    };
    writeln!(std::io::stdout(), "{text}").wrap_err("nobody reads the output")
}

/// Tells which commands there are.
pub(crate) fn help() -> Result<()> {
    writeln!(std::io::stdout(), "{USAGE}").wrap_err("nobody reads the output")
}

/// Tells what went wrong in one line.
pub(crate) fn end(result: Result<()>) -> ExitCode {
    let Err(error) = result else { return ExitCode::SUCCESS };
    let _ = writeln!(std::io::stderr(), "error: {error:#}");
    ExitCode::FAILURE
}

/// Tells what nodes and values there are.
pub(crate) fn nodes(arguments: &[String]) -> Result<()> {
    let mut kinds = Vec::new();
    for word in arguments {
        kinds.push(serde_json::from_value(json!(word)).wrap_err("there is no such node")?);
    }
    if kinds.is_empty() {
        kinds.extend(NodeKind::ALL);
    }
    for kind in kinds {
        print(&describe_kind(kind)?)?;
    }
    Ok(())
}

fn describe_kind(kind: NodeKind) -> Result<Json> {
    let port = |ty: PortType| format!("{ty:?}").to_lowercase();
    let inputs: Vec<Json> = (0..)
        .zip(kind.inputs())
        .map(|(input, (ty, _))| json!({ "input": input, "takes": port(*ty), "many": kind.takes_many(input) }))
        .collect();
    let mut values = Map::new();
    for spec in kind.params() {
        let mut value = json!({
            "min": decimal(spec.min),
            "max": decimal(spec.max),
            "default": decimal(spec.default),
            "keys": spec.is_keyable(),
            "about": about(kind, spec.param),
        });
        if !spec.unit.is_empty() {
            value["unit"] = spec.unit.into();
        }
        if matches!(spec.kind, ParamKind::Choice(_)) {
            value["choices"] = choices(spec.param).into();
        }
        let word = serde_json::to_value(spec.param)?;
        values.insert(word.as_str().unwrap_or_default().to_owned(), value);
    }
    Ok(json!({
        "kind": kind,
        "purpose": kind.purpose(),
        "inputs": inputs,
        "output": kind.output().map(port),
        "values": values,
    }))
}

/// What a value does, for everyone who does not see the editor.
fn about(kind: NodeKind, param: Param) -> &'static str {
    use NodeKind as N;
    match (kind, param) {
        (_, Param::Form) => "a ring lies on the ground; its radius is that of its middle",
        (_, Param::PositionX | Param::PositionZ) => "place of the middle along the ground",
        (_, Param::PositionY) => "height of the middle; the ground is at 0",
        (_, Param::Radius) => "half of the size",
        (_, Param::Flatness) => "0 is as high as wide, close to 1 is a disc",
        (N::Noise, Param::Amount) => "how far the edge moves",
        (N::Noise, Param::Scale) => "bumps per meter: more is finer",
        (N::Noise | N::Turbulence, Param::Speed) => "how often the pattern changes",
        (N::Emitter, Param::Strength) => "factor for everything that comes out; 0 is off",
        (_, Param::Smoke) => "smoke that comes out ready; burning fuel makes soot in addition",
        (N::Emitter, Param::Heat) => "temperature of what comes out; the air has 293",
        (_, Param::Fuel) => "needs heat above the ignition and a combustion node",
        (_, Param::Lift) => "speed upwards",
        (_, Param::Spread) => "speed away from the middle",
        (_, Param::Push) => "speed along the ground, towards the heading",
        (_, Param::Heading) => "direction along the ground; 0 is along x, 90 along z",
        (N::Particles, Param::Uneven) => "0 for round clods, 1 for torn sheets that tumble and glow in places",
        (_, Param::Uneven) => "how much the speed differs between directions, which gives a blast its jets",
        (N::Ground, Param::Dust) => "dust that fast air lifts from the floor",
        (_, Param::Dust) => "dust that comes out, in the color of this node",
        (_, Param::Red | Param::Green | Param::Blue) => "part of this light that the dust or the particle gives back",
        (_, Param::Ignition) => "fuel burns above this temperature",
        (_, Param::BurnRate) => "share of the hot fuel that burns: less makes long flames, more a flash",
        (_, Param::BurnHeat) => "how much hotter one unit of fuel makes the gas",
        (_, Param::OxygenNeed) => "more makes fuel run out of air, so it burns further out and with more soot",
        (_, Param::SootYield) => "soot from one unit of fuel, most of it where air is missing; 0 burns clean",
        (_, Param::Expansion) => "how much burning gas swells; 1 is what physics says",
        (N::Turbulence, Param::Strength) => "how hard the air is stirred",
        (_, Param::Scale) => "swirls per meter: more is finer",
        (_, Param::Count) => "how many particles in all",
        (_, Param::Delay) => "time until the first one flies",
        (_, Param::Duration) => "time from the first one to the last one of a burst",
        (_, Param::Bursts) => "in how many bursts they fly; each gets its share of them",
        (_, Param::Interval) => "time from one burst to the next",
        (_, Param::Speed) => "speed of the fastest one",
        (_, Param::Variation) => "how much slower the slowest one is; 0 is all the same",
        (_, Param::Elevation) => "direction above the horizon; 90 is straight up",
        (_, Param::Cone) => "largest angle to that direction",
        (_, Param::Size) => "radius of the largest one",
        (_, Param::Gravity) => "factor for the weight; below 0 they rise",
        (_, Param::Drag) => "share of the speed that the air takes",
        (_, Param::Bounce) => "share of the speed that is left after hitting the floor",
        (_, Param::Life) => "longest time until one is gone",
        (N::Particles, Param::Heat) => "temperature at the start; from about 1000 on they glow",
        (_, Param::Trail) => "dust that the largest ones leave behind",
        (_, Param::Threshold) => "slowest air that lifts dust",
        (_, Param::Resolution) => "cells of the grid along each side",
        (N::Simulation, Param::Width) => "both sides of the box along the ground",
        (N::Simulation, Param::Height) => "height of the box; smoke dissolves in its upper part",
        (_, Param::Buoyancy) => "how fast hot gas rises; 1 is what physics says",
        (_, Param::Vorticity) => "keeps small swirls alive",
        (_, Param::Cooling) => "how fast it gets cold, and stops glowing",
        (_, Param::Dissipation) => "share of the smoke that disappears",
        (_, Param::DustWeight) => "how much dust pulls the air down",
        (_, Param::DustFall) => "speed at which dust sinks through the air",
        (_, Param::DustFade) => "share of the dust that disappears",
        (_, Param::Wind) => "speed of all air along x",
        (_, Param::Substeps) => "least steps per frame; more only when something fast looks broken",
        (_, Param::Warmup) => "time that is simulated before the first frame, for loops",
        (_, Param::Seam) => "time in which the end goes over into the beginning, for loops",
        (_, Param::Angle) => "direction of the sun around the effect",
        (N::Light, Param::Height) => "height of the sun above the horizon",
        (_, Param::Sun) => "brightness of the sun",
        (_, Param::Sky) => "brightness of the sky",
        (_, Param::Density) => "how solid the smoke looks",
        (_, Param::Exposure) => "brightness of the whole picture",
        (_, Param::Fire) => "brightness of the fire",
        (_, Param::Brightness) => "light that smoke gives back: 0.05 is black, 0.98 white",
        (_, Param::FireShift) => "above 0 makes the fire more yellow, below 0 more red",
        (_, Param::Backdrop) => "only for the picture, never exported",
        (_, Param::Magnification) => "makes everything larger after the simulation, also the box; lengths above stay",
        _ => "",
    }
}

/// The choices of the editor in English; the value is the index.
fn choices(param: Param) -> &'static [&'static str] {
    match param {
        Param::Form => &["ball", "box", "ring"],
        Param::Resolution => &["64 cells", "128 cells", "192 cells"],
        Param::Backdrop => &["dark grid", "grass"],
        _ => &[],
    }
}

/// Lists the examples, or writes one as a project.
pub(crate) fn examples(arguments: &[String]) -> Result<()> {
    match arguments {
        [] => {
            let list = Preset::ALL.map(|preset| {
                let timeline = Project::from(preset).timeline;
                json!({
                    "name": file_name(preset.label()),
                    "label": preset.label(),
                    "group": format!("{:?}", preset.group()).to_lowercase(),
                    "meaning": format!("{preset:?}"),
                    "seconds": f64::from(timeline.frames) / f64::from(timeline.rate),
                })
            });
            print(&json!(list))
        }
        [name] => {
            let preset = Preset::find(name).ok_or_else(|| eyre!("there is no example {name}"))?;
            writeln!(std::io::stdout(), "{}", write_short(&Project::from(preset))?).wrap_err("nobody reads the output")
        }
        _ => bail!("{USAGE}"),
    }
}

/// Writes a project the way one would by hand: a node in a line, plain numbers, and no places in the editor.
fn write_short(project: &Project) -> Result<String> {
    let graph = &project.graph;
    let mut nodes = Vec::new();
    for node in graph.nodes() {
        let mut values = Map::new();
        for spec in node.kind.params() {
            let Some(value) = node.value(spec.param) else { continue };
            let keys: Vec<Json> = value.keys().iter().map(shorten_key).collect::<Result<_>>()?;
            let word = serde_json::to_value(spec.param)?;
            let value = if keys.is_empty() {
                json!(decimal(value.constant))
            } else {
                json!({ "keys": keys })
            };
            values.insert(word.as_str().unwrap_or_default().to_owned(), value);
        }
        nodes.push(json!({ "id": node.id, "kind": node.kind, "values": values }));
    }
    let list = |parts: Vec<Json>| {
        let parts: Vec<String> = parts.iter().map(|part| format!("      {part}")).collect();
        parts.join(",\n")
    };
    let links = graph.links().iter().map(|link| json!(link)).collect();
    Ok(format!(
        "{{\n  \"format\": \"effectcore\",\n  \"version\": 1,\n  \"timeline\": {},\n  \"graph\": {{\n    \"nodes\": \
         [\n{}\n    ],\n    \"links\": [\n{}\n    ]\n  }}\n}}",
        json!(project.timeline),
        list(nodes),
        list(links),
    ))
}

fn shorten_key(key: &Key) -> Result<Json> {
    let mut short = serde_json::to_value(key)?;
    short["value"] = json!(decimal(key.value));
    if let Json::Object(parts) = &mut short {
        for (name, handle) in [("before", key.before), ("after", key.after)] {
            if handle == Handle::default() {
                parts.remove(name);
            }
        }
    }
    Ok(short)
}

/// Reads a project, or takes the example with this name, and tells what is odd about it.
fn open(source: &str) -> Result<(Project, Vec<String>)> {
    let path = Path::new(source);
    if !path.exists()
        && let Some(preset) = Preset::find(source)
    {
        return Ok((preset.into(), Vec::new()));
    }
    let json = fs::read_to_string(path).wrap_err_with(|| format!("{source} cannot be read"))?;
    review(&json).wrap_err_with(|| format!("{source} is wrong"))
}

/// Tells what is wrong with a file.
pub(crate) fn check(arguments: &[String]) -> Result<()> {
    let [source] = arguments else { bail!("{USAGE}") };
    let (project, notes) = open(source)?;
    let plan = project.plan();
    let mut report = json!({
        "works": plan.is_ok(),
        "notes": notes,
        "nodes": project.graph.nodes().len(),
        "frames": project.timeline.frames,
        "seconds": f64::from(project.timeline.frames) / f64::from(project.timeline.rate),
    });
    if let Ok(plan) = &plan {
        report["box_meters"] = json!(size_of_box(plan));
    }
    print(&report)?;
    plan.map(|_| ()).wrap_err_with(|| format!("{source} gives no picture"))
}

/// Width and height in the world.
fn size_of_box(plan: &Plan) -> [f64; 2] {
    let first = plan.at(0.0);
    [first.simulation.width, first.simulation.height].map(|side| round(f64::from(side * first.render.magnification)))
}

/// What is asked of a preview.
#[derive(Debug)]
struct Wanted {
    source: String,
    to: PathBuf,
    count: u32,
    at: Vec<u32>,
    camera: Camera,
    is_draft: bool,
}

impl Wanted {
    fn parse(arguments: &[String]) -> Result<Self> {
        let mut source = None;
        let mut to = None;
        let mut wanted = Self {
            source: String::new(),
            to: PathBuf::new(),
            count: 12,
            at: Vec::new(),
            camera: Camera::default(),
            is_draft: false,
        };
        let mut arguments = arguments.iter();
        while let Some(argument) = arguments.next() {
            let mut value = || arguments.next().ok_or_else(|| eyre!("{argument} needs a value"));
            match argument.as_str() {
                "--to" => to = Some(PathBuf::from(value()?)),
                "--frames" => wanted.count = value()?.parse().wrap_err("--frames needs a number")?,
                "--at" => {
                    let frames: Result<Vec<u32>, _> = value()?.split(',').map(|part| part.trim().parse()).collect();
                    wanted.at = frames.wrap_err("--at needs frames with commas between them")?;
                    wanted.at.sort_unstable();
                    wanted.at.dedup();
                }
                "--view" => {
                    let [yaw, pitch, distance]: [f32; 3] = numbers(value()?, ',')?;
                    if !(yaw.is_finite() && (-90.0..=90.0).contains(&pitch) && (0.1..=1000.0).contains(&distance)) {
                        bail!("this view is not possible");
                    }
                    wanted.camera = Camera {
                        yaw: yaw.to_radians(),
                        pitch: pitch.to_radians(),
                        distance,
                    };
                }
                "--draft" => wanted.is_draft = true,
                name if source.is_none() && !name.starts_with("--") => source = Some(name.to_owned()),
                _ => bail!("unknown argument {argument}\n\n{USAGE}"),
            }
        }
        if !(1..=MOST_PICTURES).contains(&wanted.count) || wanted.at.len() > MOST_PICTURES as usize {
            bail!("1 to {MOST_PICTURES} pictures are possible");
        }
        wanted.source = source.ok_or_else(|| eyre!("{USAGE}"))?;
        wanted.to = to.ok_or_else(|| eyre!("--to is missing\n\n{USAGE}"))?;
        Ok(wanted)
    }

    /// The frames that are drawn. More of them are at the start of an effect that does not repeat, where most happens.
    fn frames(&self, frames: u32, loops: bool) -> Result<Vec<u32>> {
        let last = frames - 1;
        if let Some(late) = self.at.iter().find(|frame| **frame > last) {
            bail!("there is no frame {late}, the last one is {last}");
        }
        if !self.at.is_empty() {
            return Ok(self.at.clone());
        }
        let count = self.count.min(frames);
        let bend = if loops { 1.0 } else { 2.0 };
        let mut list: Vec<u32> = Vec::new();
        for number in 0..count {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a frame")]
            let frame = (((number + 1) as f32 / count as f32).powf(bend) * last as f32).round() as u32;
            // Every picture shows another frame, and enough are left for those that come.
            let least = list.last().map_or(0, |before| before + 1);
            list.push(frame.clamp(least, last - (count - 1 - number)));
        }
        Ok(list)
    }
}

/// Draws some frames of an effect into one image and tells what a picture does not show.
pub(crate) fn preview(arguments: &[String]) -> Result<()> {
    let wanted = Wanted::parse(arguments)?;
    let (mut project, mut notes) = open(&wanted.source)?;
    if wanted.is_draft {
        let id = project.graph.first(NodeKind::Simulation).map(|node| node.id);
        if let Some(node) = id.and_then(|id| project.graph.node_mut(id))
            && let Some(resolution) = node.value_mut(Param::Resolution)
        {
            *resolution = 0.0.into();
        }
    }
    let plan = project
        .plan()
        .wrap_err_with(|| format!("{} gives no picture", wanted.source))?;
    let is_loop = plan.loop_frames().1 > 0;
    let frames = wanted.frames(plan.timeline.frames, is_loop)?;
    let gpu = Gpu::open(AdapterChoice::Fast)?;

    let columns = COLUMNS.min(u32::try_from(frames.len())?);
    let cell = [WIDTH / columns, WIDTH / columns * 27 / 32];
    let image = draw(&gpu, &plan, &frames, wanted.camera, cell, columns)?;
    let rows = u32::try_from(frames.len())?.div_ceil(columns);
    if let Some(folder) = wanted.to.parent() {
        fs::create_dir_all(folder).wrap_err_with(|| format!("{} could not be made", folder.display()))?;
    }
    let mut file = BufWriter::new(
        File::create(&wanted.to).wrap_err_with(|| format!("{} could not be written", wanted.to.display()))?,
    );
    write_png(
        &mut file,
        [cell[0] * columns, cell[1] * rows],
        &image,
        &AtomicBool::new(false),
    )?;
    file.flush().wrap_err("the image could not be written")?;

    let measured = measure(&gpu, &plan, &frames)?;
    judge(&plan, &measured, is_loop, &mut notes);
    let rate = f64::from(plan.timeline.rate);
    let most = most_smoke(&measured).max(f64::MIN_POSITIVE);
    let pictures: Vec<Json> = measured
        .iter()
        .map(|now| {
            json!({
                "frame": now.frame,
                "seconds": round(f64::from(now.frame) / rate),
                "smoke": round(now.smoke / most),
                "fire": round(now.fire),
                "top_meters": round(now.top),
                "width_meters": round(now.width),
                "smoke_at_sides": round(now.at_sides / most),
                "smoke_at_top": round(now.at_top / most),
            })
        })
        .collect();
    print(&json!({
        "image": wanted.to,
        "order": format!("left to right, top to bottom, {columns} in a row"),
        "notes": notes,
        "box_meters": size_of_box(&plan),
        "loops_without_a_seam": is_loop,
        "last_frame": plan.timeline.frames - 1,
        "pictures": pictures,
    }))
}

/// The number as somebody writes it: 0.18 and not 0.18000000715.
fn decimal(value: f32) -> f64 {
    (f64::from(value) * 1.0e6).round() / 1.0e6
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// The frames beside each other, seen as in the editor.
fn draw(
    gpu: &Gpu,
    plan: &Plan,
    frames: &[u32],
    camera: Camera,
    [width, height]: [u32; 2],
    columns: u32,
) -> Result<Vec<u8>> {
    let mut player = Player::new(gpu);
    player.set_plan(&serde_json::to_vec(plan)?);
    let mut state = EngineState::new(width, height);
    state.memory_limit = MEMORY;
    state.camera = camera;
    let across = (width * columns * 4) as usize;
    let rows = frames.len().div_ceil(columns as usize);
    let mut image = vec![0_u8; across * height as usize * rows];
    let mut pixels = vec![0; (width * height * 4) as usize];
    for (number, frame) in (0_u32..).zip(frames) {
        player.picture_of(gpu, *frame, &mut state, Lens::default(), &mut pixels, &mut |_| true)?;
        let left = (number % columns * width * 4) as usize;
        let top = (number / columns * height) as usize;
        for (y, row) in (top..).zip(pixels.chunks_exact((width * 4) as usize)) {
            image[y * across + left..][..row.len()].copy_from_slice(row);
        }
    }
    // Places without a picture are not transparent.
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    Ok(image)
}

/// Numbers of one frame, in the size of the finished effect.
#[derive(Debug, Clone, Default, PartialEq)]
struct Measured {
    frame: u32,
    /// Light that all smoke takes away together, without a useful unit.
    smoke: f64,
    /// The same for the light that the fire gives.
    fire: f64,
    /// How high and how wide what is seen reaches.
    top: f64,
    width: f64,
    /// The part of the smoke that dissolves because it is near the four walls, or the ceiling.
    at_sides: f64,
    at_top: f64,
}

/// Simulates the effect once more and measures some frames. The player cannot do it, as it remembers only pictures.
fn measure(gpu: &Gpu, plan: &Plan, frames: &[u32]) -> Result<Vec<Measured>> {
    let first = plan.at(0.0);
    let [width, height] = [first.simulation.width, first.simulation.height];
    let open = |resolution| Grid::new(resolution, width, height);
    let (mut solver, _) = open_solver(gpu, first.simulation.resolution, open, plan.has_dust(), &mut || ())?;
    let grid = *solver.grid();
    let (warmup, _) = plan.loop_frames();
    let mut index = 0;
    let mut measured = Vec::new();
    for frame in frames {
        while index < warmup + frame {
            solver.advance(gpu, &moment(plan), plan.timeline.rate, &mut || ())?;
            index += 1;
        }
        let (matter, dust) = solver.read_picture(gpu, &mut || ())?;
        let fields = volume::unpack(&matter, dust.as_deref(), &grid, &plan.at(*frame as f32).render);
        let cells = grid.cells.map(|cells| cells as usize);
        let meters = f64::from(grid.cell * first.render.magnification);
        measured.push(Measured {
            frame: *frame,
            ..measure_fields(&fields.smoke, &fields.fire, cells, meters)
        });
    }
    Ok(measured)
}

fn measure_fields(smoke: &[f32], fire: &[f32], [width, height, depth]: [usize; 3], meters: f64) -> Measured {
    let mut measured = Measured::default();
    // What is much thinner than the densest part is hardly seen.
    let visible = smoke
        .iter()
        .zip(fire)
        .map(|(smoke, fire)| smoke + fire)
        .fold(0.0, f32::max)
        * 0.02;
    let mut low = usize::MAX;
    let mut high = 0;
    for (index, (smoke, fire)) in smoke.iter().zip(fire).enumerate() {
        let (x, y, z) = (index % width, index / width % height, index / width / height);
        let amount = f64::from(*smoke);
        measured.smoke += amount;
        measured.fire += f64::from(*fire);
        let from_middle = |place: usize, count: usize| ((place as f64 + 0.5) / count as f64 * 2.0 - 1.0).abs();
        if from_middle(x, width).max(from_middle(z, depth)) > NEAR_SIDE {
            measured.at_sides += amount;
        } else if (y as f64 + 0.5) / height as f64 > NEAR_TOP {
            measured.at_top += amount;
        }
        if smoke + fire > visible {
            measured.top = measured.top.max((y + 1) as f64 * meters);
            (low, high) = (low.min(x), high.max(x + 1));
        }
    }
    measured.width = high.saturating_sub(low) as f64 * meters;
    let cell = meters.powi(3);
    for sum in [
        &mut measured.smoke,
        &mut measured.fire,
        &mut measured.at_sides,
        &mut measured.at_top,
    ] {
        *sum *= cell;
    }
    measured
}

fn most_smoke(measured: &[Measured]) -> f64 {
    measured.iter().map(|now| now.smoke).fold(0.0, f64::max)
}

/// Finds what makes an effect useless in a game although every picture may look fine.
fn judge(plan: &Plan, measured: &[Measured], is_loop: bool, notes: &mut Vec<String>) {
    if measured.iter().any(|now| !(now.smoke + now.fire).is_finite()) {
        notes.push("the simulation breaks: raise `substeps` or lower the speeds and the heat".to_owned());
        return;
    }
    let most = most_smoke(measured);
    let most_fire = measured.iter().map(|now| now.fire).fold(0.0, f64::max);
    if most + most_fire <= 0.0 {
        let has_particles = plan.at(0.0).particles.iter().any(|source| source.count > 0);
        notes.push(if has_particles {
            "there is no smoke and no fire in these frames, only particles".to_owned()
        } else {
            "nothing is seen in these frames".to_owned()
        });
        return;
    }
    if let Some(now) = measured.iter().find(|now| now.at_sides > most * MOST_AT_SIDES) {
        notes.push(format!(
            "smoke comes to the walls in frame {} and dissolves there: raise `width` of the simulation, or \
             `dissipation`, or lower the speeds",
            now.frame
        ));
    }
    if let Some(now) = measured.iter().find(|now| now.at_top > most * MOST_AT_TOP) {
        notes.push(format!(
            "smoke comes to the ceiling in frame {} and dissolves there: raise `height` of the simulation, unless it is a column \
             that should go on",
            now.frame
        ));
    }
    if let Some(end) = measured.last()
        && !is_loop
        && end.frame + 1 == plan.timeline.frames
        && end.smoke > most * MOST_AT_END
    {
        notes.push(format!(
            "{:.0} % of the smoke is still there in the last frame and would vanish at once: raise `dissipation` or \
             `dust_fade` towards the end, add frames, or make a loop with `warmup` and `seam`",
            end.smoke / most * 100.0
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(arguments: &[&str]) -> Result<Wanted> {
        let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
        Wanted::parse(&arguments)
    }

    #[test]
    fn every_picture_shows_another_frame() {
        let usual = wanted(&["a", "--to", "b"]).expect("whole");
        for (frames, loops) in [
            (1, false),
            (7, false),
            (13, false),
            (150, false),
            (90, true),
            (3000, false),
        ] {
            let list = usual.frames(frames, loops).expect("possible");
            assert_eq!(list.len(), 12.min(frames as usize));
            assert!(list.is_sorted_by(|a, b| a < b), "{list:?}");
            assert_eq!(list.last(), Some(&(frames - 1)), "the end is always there");
        }
        let chosen = wanted(&["a", "--to", "b", "--at", "9, 3,3"]).expect("whole");
        assert_eq!(chosen.frames(10, false).expect("possible"), [3, 9]);
        assert!(chosen.frames(9, false).is_err());
        assert!(wanted(&["a"]).is_err() && wanted(&["a", "--to", "b", "--frames", "0"]).is_err());
    }

    #[test]
    fn walls_and_sizes_are_measured() {
        let mut smoke = vec![0.0; 10 * 10 * 10];
        let at = |x: usize, y: usize, z: usize| x + 10 * (y + 10 * z);
        smoke[at(4, 5, 5)] = 2.0;
        smoke[at(0, 5, 5)] = 1.0;
        smoke[at(5, 9, 5)] = 3.0;
        let measured = measure_fields(&smoke, &[0.0; 1000], [10; 3], 1.0);
        assert!((measured.smoke - 6.0).abs() < 1.0e-9);
        assert!((measured.at_sides - 1.0).abs() < 1.0e-9 && (measured.at_top - 3.0).abs() < 1.0e-9);
        assert!((measured.top - 10.0).abs() < 1.0e-9 && (measured.width - 6.0).abs() < 1.0e-9);
    }

    #[test]
    fn every_value_is_explained() {
        for kind in NodeKind::ALL {
            for spec in kind.params() {
                assert!(!about(kind, spec.param).is_empty(), "{kind:?} {:?}", spec.param);
            }
        }
    }

    #[test]
    fn choices_have_names_for_every_value() {
        for spec in NodeKind::ALL.into_iter().flat_map(NodeKind::params) {
            if let ParamKind::Choice(names) = spec.kind {
                assert_eq!(choices(spec.param).len(), names.len(), "{:?}", spec.param);
            }
        }
    }

    #[test]
    fn a_short_example_is_the_same_effect() {
        for preset in Preset::ALL {
            let whole = Project::from(preset);
            let (short, _) = review(&write_short(&whole).expect("written")).expect("read");
            assert_eq!(short.timeline, whole.timeline);
            assert_eq!(short.graph.links(), whole.graph.links());
            for (short, whole) in short.graph.nodes().iter().zip(whole.graph.nodes()) {
                for spec in whole.kind.params() {
                    for frame in [0.0, 3.0, 17.5, 80.0] {
                        let [a, b] = [short, whole].map(|node| node.at(spec.param, frame));
                        assert!(
                            (a - b).abs() <= b.abs() * 1.0e-4 + 1.0e-5,
                            "{preset:?} {:?}: {a} {b}",
                            spec.param
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_preview_finds_what_is_cut_off() {
        let folder = std::env::temp_dir().join(format!("effectcore-preview-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("made");
        let gpu = Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card");
        let mut project = Project::from(Preset::SmallExplosion);
        project.timeline.frames = 40;
        let id = project.graph.first(NodeKind::Simulation).expect("needed").id;
        let mut judged = |width: f32, height: f32| {
            let node = project.graph.node_mut(id).expect("found above");
            for (param, value) in [(Param::Resolution, 0.0), (Param::Width, width), (Param::Height, height)] {
                *node.value_mut(param).expect("the node has it") = value.into();
            }
            let plan = project.plan().expect("a whole effect");
            let measured = measure(&gpu, &plan, &[5, 39]).expect("measured");
            let mut notes = Vec::new();
            judge(&plan, &measured, false, &mut notes);
            notes.join("\n")
        };
        let small = judged(1.0, 1.0);
        assert!(small.contains("walls"), "{small}");
        let large = judged(8.0, 8.0);
        assert!(!large.contains("walls") && !large.contains("ceiling"), "{large}");
        assert!(large.contains("last frame"), "{large}");

        let image = folder.join("a.png");
        let to = image.to_string_lossy().into_owned();
        let arguments = ["dym", "--to", &to, "--frames", "5", "--draft"].map(str::to_owned);
        preview(&arguments).expect("drawn");
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(&image).expect("there")));
        let reader = decoder.read_info().expect("a PNG");
        assert_eq!((reader.info().width, reader.info().height), (1600, 2 * 337));
        fs::remove_dir_all(&folder).expect("removed");
    }
}
