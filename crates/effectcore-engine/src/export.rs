//! Writes effects into files for a game.
//!
//! This runs in a process of its own, beside the engine that draws for the window.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead as _, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use color_eyre::eyre::{Result, WrapErr, bail, eyre};
use effectcore_core::{
    ExportEffect, ExportEvent, ExportJob, ExportOptions, FlipbookOptions, Form, Look, ParticleSettings, Playing,
    Preset, Project, View, VolumeOptions, file_name,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use glam::Vec3;
use serde_json::json;

use crate::flipbook::{self, Flipbook};
use crate::gpu::{AdapterChoice, Gpu};
use crate::player::{moment, open_solver};
use crate::solver::Grid;
use crate::volume::{self, Cut, Frame, Sheet};

/// Version of the description beside the volume.
const VERSION: u32 = 1;
/// Version of the description beside a flipbook.
const FLIPBOOK_VERSION: u32 = 1;

/// Frames that are worked on at once.
const TOGETHER: usize = 8;
/// The light in a game is usually stronger than here, so the smoke gets darker to look the same.
const GAME_LIGHT: f64 = 1.5;

const USAGE: &str = "\
effectcore-engine export --to <folder> (--all | --effect <name>... | --project <file>...)
    [--frames 16|36|64|100] [--cells 32|64|96|128] [--scale <factor>] [--density <factor>]
    [--loop | --once] [--replace]
effectcore-engine export --to <folder> (--all | --effect <name>... | --project <file>...) --flipbook <columns>x<rows>
    [--size 1024|2048|4096] [--range <first>-<last>] [--view <yaw>,<pitch>,<distance>] [--single-frames]
    [--hold-particles] [--loop | --once] [--replace]

--flipbook makes an image with pictures beside each other instead, seen straight from the front unless there is a
--view, with angles in degrees. The smoke and the fire fill the pictures; --hold-particles makes room for all sparks.";

/// Reads the arguments after `export`, or a job from the standard input when there is only `-`, and does the work.
pub(crate) fn run(arguments: &[String]) -> Result<()> {
    let is_cancelled = Arc::new(AtomicBool::new(false));
    if arguments == ["-"] {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .wrap_err("there is no job")?;
        let job: ExportJob = serde_json::from_str(&line).wrap_err("the job cannot be read")?;
        let flag = Arc::clone(&is_cancelled);
        // The editor closes the input to cancel, and so does its end.
        std::thread::Builder::new()
            .name("effectcore-cancel".to_owned())
            .spawn(move || {
                let _ = std::io::stdin().lock().read_line(&mut String::new());
                flag.store(true, Ordering::Relaxed);
            })
            .wrap_err("the thread that waits for the end could not be started")?;
        let tell = |event: &ExportEvent| {
            // Nobody reads it when the editor is gone.
            if let Ok(line) = serde_json::to_string(event) {
                let _ = writeln!(std::io::stdout(), "{line}");
            }
        };
        let last = match export(&job, &is_cancelled, &tell) {
            Ok(()) => ExportEvent::Finished,
            Err(error) => {
                tracing::error!(?error, "the export did not work");
                ExportEvent::Failed(format!("{error:#}"))
            }
        };
        tell(&last);
        return Ok(());
    }
    let job = parse(arguments)?;
    let tell = |event: &ExportEvent| {
        if let ExportEvent::Written { effect, bytes, seconds } = event {
            let _ = writeln!(
                std::io::stdout(),
                "{:>2}/{}  {:<28} {:>6.1} MB  {seconds:>5.1} s",
                effect + 1,
                job.effects.len(),
                job.effects[*effect].name,
                *bytes as f64 / 1.0e6
            );
        }
    };
    export(&job, &is_cancelled, &tell)
}

fn parse(arguments: &[String]) -> Result<ExportJob> {
    let mut options = VolumeOptions::default();
    let mut flipbook = FlipbookOptions::default();
    let mut is_flipbook = false;
    let mut effects = Vec::new();
    let mut folder = None;
    let mut replaces = false;
    let mut add = |name: &str, project: &Project| -> Result<()> {
        let plan = project
            .plan()
            .wrap_err_with(|| format!("{name} is not a whole effect"))?;
        effects.push(ExportEffect {
            name: name.to_owned(),
            plan,
            options: ExportOptions::Volume(VolumeOptions::default()),
        });
        Ok(())
    };
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or_else(|| eyre!("{argument} needs a value"));
        match argument.as_str() {
            "--to" => folder = Some(PathBuf::from(value()?)),
            "--all" => {
                for preset in Preset::ALL {
                    add(preset.label(), &Project::from(preset))?;
                }
            }
            "--effect" => {
                let name = value()?;
                let preset = Preset::find(name).ok_or_else(|| eyre!("there is no example {name}"))?;
                add(name, &Project::from(preset))?;
            }
            "--project" => {
                let path = Path::new(value()?);
                let json = fs::read_to_string(path).wrap_err_with(|| format!("{} cannot be read", path.display()))?;
                let project =
                    Project::from_json(&json).wrap_err_with(|| format!("{} is no project", path.display()))?;
                add(&path.file_stem().unwrap_or_default().to_string_lossy(), &project)?;
            }
            "--frames" => {
                let frames: u32 = value()?.parse().wrap_err("--frames needs a number")?;
                options.columns = frames.isqrt();
                if options.columns.pow(2) != frames {
                    bail!("the frames have to fill a square: 16, 36, 64 or 100");
                }
            }
            "--cells" => options.cells = value()?.parse().wrap_err("--cells needs a number")?,
            "--scale" => options.scale = value()?.parse().wrap_err("--scale needs a number")?,
            "--density" => options.density = value()?.parse().wrap_err("--density needs a number")?,
            "--loop" => (options.loops, flipbook.loops) = (Some(true), Some(true)),
            "--once" => (options.loops, flipbook.loops) = (Some(false), Some(false)),
            "--flipbook" => {
                is_flipbook = true;
                [flipbook.columns, flipbook.rows] = numbers(value()?, 'x')?;
            }
            "--size" => flipbook.size = value()?.parse().wrap_err("--size needs a number")?,
            "--range" => {
                let [first, last] = numbers(value()?, '-')?;
                (flipbook.first, flipbook.last) = (first, Some(last));
            }
            "--view" => {
                let [yaw, pitch, distance]: [f32; 3] = numbers(value()?, ',')?;
                flipbook.view = Some(View {
                    yaw: yaw.to_radians(),
                    pitch: pitch.to_radians(),
                    distance,
                });
            }
            "--hold-particles" => flipbook.holds_particles = true,
            "--single-frames" => flipbook.has_single_frames = true,
            "--replace" => replaces = true,
            _ => bail!("unknown argument {argument}\n\n{USAGE}"),
        }
    }
    let folder = folder.ok_or_else(|| eyre!("{USAGE}"))?;
    for effect in &mut effects {
        effect.options = if is_flipbook {
            ExportOptions::Flipbook(flipbook.clone())
        } else {
            ExportOptions::Volume(options.clone())
        };
    }
    if effects.is_empty() {
        bail!("there is nothing to export\n\n{USAGE}");
    }
    Ok(ExportJob {
        effects,
        folder,
        replaces,
    })
}

/// Reads a few numbers with something between them.
pub(crate) fn numbers<T: FromStr, const COUNT: usize>(text: &str, between: char) -> Result<[T; COUNT]> {
    let numbers: Option<Vec<T>> = text.split(between).map(|part| part.parse().ok()).collect();
    numbers
        .and_then(|numbers| numbers.try_into().ok())
        .ok_or_else(|| eyre!("{text} should be {COUNT} numbers with {between} between them"))
}

/// Tells what is wrong with the options of an effect.
fn check(options: &ExportOptions) -> Result<()> {
    match options {
        ExportOptions::Volume(options) => {
            if !(2..=10).contains(&options.columns)
                || !(16..=128).contains(&options.cells)
                || !(0.05..=20.0).contains(&options.scale)
                || !(0.1..=10.0).contains(&options.density)
            {
                bail!(
                    "4 to 100 frames, 16 to 128 cells, a scale from 0.05 to 20 and a density from 0.1 to 10 are possible"
                );
            }
        }
        ExportOptions::Flipbook(options) => {
            if !options.is_possible() {
                bail!("1 to 16 columns and rows, at most 4096 pixels and at least 16 for a picture are possible");
            }
            if let Some(view) = options.view
                && !(view.yaw.is_finite() && view.pitch.is_finite() && (0.1..=1000.0).contains(&view.distance))
            {
                bail!("this view is not possible");
            }
        }
    }
    Ok(())
}

/// Writes all files of a job. Every file gets its name only when it is whole.
fn export(job: &ExportJob, is_cancelled: &AtomicBool, tell: &dyn Fn(&ExportEvent)) -> Result<()> {
    for effect in &job.effects {
        check(&effect.options)?;
    }
    let mut files = HashSet::new();
    if let Some(effect) = job.effects.iter().find(|effect| !files.insert(job.files(effect))) {
        bail!("{} would get a file that another effect has", effect.name);
    }
    if !job.replaces
        && let Some(file) = job.existing_files().first()
    {
        bail!("{} is there already", file.display());
    }
    fs::create_dir_all(&job.folder).wrap_err_with(|| format!("{} could not be made", job.folder.display()))?;
    let gpu = Gpu::open(AdapterChoice::Fast)?;
    for (effect, source) in job.effects.iter().enumerate() {
        let started = Instant::now();
        // Compressing takes the last part of the time.
        let progress = |share: f32| tell(&ExportEvent::Progress { effect, share });
        progress(0.0);
        let paths = job.files(source);
        let mut files = Files::default();
        let is_whole = match &source.options {
            ExportOptions::Volume(options) => match make(&gpu, source, options, is_cancelled, &progress)? {
                Some((sheet, description)) => {
                    files.write(&paths[0], |file| compress(file, &sheet.bytes, is_cancelled))?
                        && write_json(&mut files, &paths[1], &description)?
                }
                None => false,
            },
            ExportOptions::Flipbook(options) => {
                let is_over = || is_cancelled.load(Ordering::Relaxed);
                match flipbook::make(&gpu, &source.plan, options, &is_over, &progress)? {
                    Some(book) => write_flipbook(&mut files, &paths, &source.name, options, &book, is_cancelled)?,
                    None => false,
                }
            }
        };
        if !is_whole {
            return Ok(());
        }
        files.finish()?;
        let sizes = paths.iter().filter_map(|path| fs::metadata(path).ok());
        let bytes = sizes.map(|data| data.len()).sum();
        tell(&ExportEvent::Written {
            effect,
            bytes,
            seconds: started.elapsed().as_secs_f32(),
        });
    }
    Ok(())
}

/// Files that have another name until all of them are whole. Those that never are get removed.
#[derive(Debug, Default)]
struct Files {
    /// The names now and at the end.
    parts: Vec<(PathBuf, PathBuf)>,
    /// A folder that was not there before.
    made: Option<PathBuf>,
}

impl Files {
    /// Writes a file. Returns what `write` does: whether it came to the end.
    fn write(&mut self, path: &Path, write: impl FnOnce(&mut BufWriter<File>) -> Result<bool>) -> Result<bool> {
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".part");
        let part = path.with_file_name(name);
        let context = || format!("{} could not be written", path.display());
        if let Some(folder) = path.parent()
            && !folder.exists()
        {
            fs::create_dir_all(folder).wrap_err_with(context)?;
            self.made = Some(folder.to_owned());
        }
        let mut file = BufWriter::new(File::create(&part).wrap_err_with(context)?);
        self.parts.push((part, path.to_owned()));
        let is_whole = write(&mut file).wrap_err_with(context)?;
        file.flush().wrap_err_with(context)?;
        Ok(is_whole)
    }

    fn finish(mut self) -> Result<()> {
        while let Some((part, path)) = self.parts.last() {
            fs::rename(part, path).wrap_err_with(|| format!("{} could not be written", path.display()))?;
            self.parts.pop();
        }
        Ok(())
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for (part, _) in &self.parts {
            let _ = fs::remove_file(part);
        }
        // One with something in it stays.
        if let Some(folder) = &self.made {
            let _ = fs::remove_dir(folder);
        }
    }
}

/// Returns whether it came to the end.
pub(crate) fn write_png(
    file: &mut BufWriter<File>,
    [width, height]: [u32; 2],
    pixels: &[u8],
    is_cancelled: &AtomicBool,
) -> Result<bool> {
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    for part in pixels.chunks(1 << 20) {
        if is_cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        stream.write_all(part)?;
    }
    stream.finish()?;
    Ok(true)
}

/// Writes a flipbook and its description. Returns whether it came to the end.
fn write_flipbook(
    files: &mut Files,
    paths: &[PathBuf],
    name: &str,
    options: &FlipbookOptions,
    book: &Flipbook,
    is_cancelled: &AtomicBool,
) -> Result<bool> {
    let [image, json, singles @ ..] = paths else {
        bail!("there is no name for the files");
    };
    let sheet = |file: &mut BufWriter<File>| write_png(file, [book.width, book.height], &book.pixels, is_cancelled);
    if !files.write(image, sheet)? {
        return Ok(false);
    }
    for (number, path) in (0..).zip(singles) {
        let picture = book.picture(number);
        if !files.write(path, |file| write_png(file, [book.cell; 2], &picture, is_cancelled))? {
            return Ok(false);
        }
    }
    let file_of = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let description = json!({
        "format": "effectcore-flipbook",
        "version": FLIPBOOK_VERSION,
        "name": name,
        "image": file_of(image),
        "frames_folder": singles.first().and_then(|path| path.parent()).map(file_of),
        "columns": options.columns,
        "rows": options.rows,
        "frames": options.count(),
        "order": "left to right, top to bottom",
        "cell": [book.cell, book.cell],
        "size": [book.width, book.height],
        "fps": book.rate,
        "seconds": book.seconds,
        "loops": book.loops,
        "alpha": "straight",
        "color_space": "srgb",
        "origin": book.origin,
        "meters": book.meters,
    });
    write_json(files, json, &description)
}

fn write_json(files: &mut Files, path: &Path, description: &serde_json::Value) -> Result<bool> {
    let description = serde_json::to_vec_pretty(description).wrap_err("the description cannot be written")?;
    files.write(path, |file| {
        file.write_all(&description)?;
        Ok(true)
    })
}

/// Returns whether it came to the end.
fn compress(file: &mut BufWriter<File>, bytes: &[u8], is_cancelled: &AtomicBool) -> Result<bool> {
    let mut gzip = GzEncoder::new(file, Compression::new(6));
    for part in bytes.chunks(1 << 20) {
        if is_cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        gzip.write_all(part)?;
    }
    gzip.finish()?;
    Ok(true)
}

/// Does the same with everything in a list at once, each in a thread.
fn together<T: Sync, R: Send>(list: &[T], work: impl Fn(&T) -> R + Sync) -> Result<Vec<R>> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = list.iter().map(|item| scope.spawn(|| work(item))).collect();
        threads
            .into_iter()
            .map(|thread| thread.join().map_err(|_| eyre!("a frame could not be worked on")))
            .collect()
    })
}

/// What a simulated frame adds to a frame of the volume.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Part {
    frame: usize,
    share: f32,
    is_peak: bool,
}

/// For every simulated frame, where it goes. `times` are in frames of the effect.
fn parts(times: &[f32], frames: u32, loops: bool, warmup: u32, seam: u32) -> Vec<Vec<Part>> {
    let mut all = vec![Vec::new(); (warmup + frames + seam) as usize];
    let mut add = |shown: u32, part: Part| {
        let here = (warmup + shown) as usize;
        if shown < seam {
            // The first frames come out of those after the end.
            let share = (shown as f32 + 0.5) / seam as f32;
            let scaled = |share: f32| Part {
                share: part.share * share,
                ..part
            };
            all[here].push(scaled(share));
            all[here + frames as usize].push(scaled(1.0 - share));
        } else {
            all[here].push(part);
        }
    };
    let last = frames - 1;
    for (frame, time) in times.iter().enumerate() {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a place on the timeline"
        )]
        let low = (time.floor() as u32).min(last);
        let next = if loops { (low + 1) % frames } else { (low + 1).min(last) };
        let share = if low == last && !loops { 0.0 } else { time.fract() };
        let before = times[frame.saturating_sub(1)];
        let after = times[(frame + 1).min(times.len() - 1)];
        let is_sparse = !loops && after - before > 2.0;
        for (shown, share) in [(low, 1.0 - share), (next, share)] {
            if share > 0.0 {
                add(
                    shown,
                    Part {
                        frame,
                        share,
                        is_peak: is_sparse,
                    },
                );
            }
        }
        if is_sparse {
            // Half of the way to the neighbors, for the fire only.
            for shown in 0..frames {
                let place = shown as f32;
                if place > f32::midpoint(before, *time)
                    && place <= f32::midpoint(*time, after)
                    && shown != low
                    && shown != next
                {
                    add(
                        shown,
                        Part {
                            frame,
                            share: 0.0,
                            is_peak: true,
                        },
                    );
                }
            }
        }
    }
    all
}

/// Simulates an effect and makes its volume. `None` when it was cancelled.
fn make(
    gpu: &Gpu,
    source: &ExportEffect,
    options: &VolumeOptions,
    is_cancelled: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<Option<(Sheet, serde_json::Value)>> {
    let plan = &source.plan;
    let frames = plan.timeline.frames.max(2);
    let rate = plan.timeline.rate.max(1) as f32;
    let first = plan.at(0.0);
    let grid = Grid::new(
        first.simulation.resolution,
        first.simulation.width,
        first.simulation.height,
    );
    let (mut solver, _) = open_solver(
        gpu,
        grid.resolution,
        |resolution| Grid::new(resolution, first.simulation.width, first.simulation.height),
        plan.has_dust(),
        &mut || (),
    )?;
    let grid = *solver.grid();

    let (warmup, plan_seam) = plan.loop_frames();
    let loops = options.loops.unwrap_or(plan_seam > 0);
    // An effect that was not made as a loop still goes over into its start.
    let seam = match (loops, plan_seam) {
        (false, _) => 0,
        (true, 0) => frames / 5,
        (true, seam) => seam,
    };
    let columns = options.columns;
    let count = columns * columns;
    let seconds = if loops {
        frames as f32 / rate
    } else {
        (frames - 1) as f32 / rate
    };
    let playing = volume::playing(count, seconds, loops);
    let scale = first.render.magnification * options.scale;
    let cut = Cut {
        cells: options.cells as usize,
        size: grid.size().map(|side| side * scale),
        scale,
    };
    let look = look_for(&cut);

    let times: Vec<f32> = volume::times(&playing, count, seconds)
        .iter()
        .map(|time| time * rate)
        .collect();
    let parts = parts(&times, frames, loops, warmup, seam);
    let last_use: Vec<usize> = (0..count as usize)
        .map(|frame| {
            let uses = |parts: &Vec<Part>| parts.iter().any(|part| part.frame == frame);
            parts.iter().rposition(uses).unwrap_or(0)
        })
        .collect();
    let end = last_use.iter().max().copied().unwrap_or(0);

    let mut sheet = Sheet::new(columns as usize, cut.cells);
    let mut open: Vec<Frame> = vec![Frame::default(); count as usize];
    let mut color = [0.0; 4];
    let mut pictures = Vec::new();
    for index in 0..=end {
        if is_cancelled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if index > 0 {
            solver.advance(gpu, &moment(plan), plan.timeline.rate, &mut || ())?;
        }
        if !parts[index].is_empty() {
            pictures.push((index, solver.read_picture(gpu, &mut || ())?));
        }
        if pictures.len() < TOGETHER && index < end {
            continue;
        }
        let results = together(&pictures, |(index, (matter, dust))| {
            let shown = (*index as f32 - warmup as f32).max(0.0);
            let fields = volume::unpack(matter, dust.as_deref(), &grid, &plan.at(shown).render);
            let [smoke, fire] = [&fields.smoke, &fields.fire].map(|values| volume::cut(values, &grid, &cut));
            (*index, smoke, fire, fields.color)
        })?;
        pictures.clear();
        let mut ready = Vec::new();
        for (index, smoke, fire, light) in results {
            for (sum, part) in color.iter_mut().zip(light) {
                *sum += part;
            }
            for part in &parts[index] {
                open[part.frame].add(&smoke, &fire, part.share, part.is_peak);
            }
            let is_ready = |number: &usize| last_use[*number] == index;
            ready.extend(
                (0..open.len())
                    .filter(is_ready)
                    .map(|number| (number, std::mem::take(&mut open[number]))),
            );
        }
        for ready in ready.chunks(TOGETHER) {
            for (number, frame) in together(ready, |(number, frame)| {
                (*number, frame.bake(&cut, &look, options.density))
            })? {
                sheet.put(number, &frame);
            }
        }
        progress(index as f32 / end.max(1) as f32 * 0.9);
    }
    let particles: Vec<_> = first
        .particles
        .iter()
        .map(|source| describe_particles(source, cut.scale))
        .collect();
    let smoke = [0, 1, 2].map(|part| encode_srgb(color[part] / color[3].max(1.0e-9) / GAME_LIGHT));
    let description = json!({
        "format": "effectcore-volume",
        "version": VERSION,
        "name": source.name,
        "data": format!("{}.vol.gz", file_name(&source.name)),
        "columns": columns,
        "rows": columns,
        "frames": count,
        "cells": cut.cells,
        "channels": ["smoke", "fire", "sun", "sky"],
        "layout": "RGBA8; layers from the bottom to the top, rows along z, columns along x, frames row by row",
        "size": cut.size,
        "scale": cut.scale,
        "seconds": seconds,
        "loops": loops,
        "playing": describe_playing(&playing),
        "shader": {
            "thick": look.thick,
            "gain": look.gain,
            "rough": look.rough,
            "glow": look.glow,
            "burn": look.burn,
            "smoke": smoke,
        },
        "particles": particles,
    });
    Ok(Some((sheet, description)))
}

/// Large clouds are thinner, so the numbers in the file stay in their range.
fn look_for(cut: &Cut) -> Look {
    let rough = 0.4;
    let edge = rough * 0.5;
    Look {
        thick: 70.0 / cut.size.iter().copied().fold(0.1, f32::max),
        gain: edge + (1.0 - edge) * 0.45,
        rough,
        glow: 7.0,
        burn: 1.0,
    }
}

fn describe_playing(playing: &Playing) -> serde_json::Value {
    match playing {
        Playing::Loop { rate } => json!({ "rate": rate }),
        Playing::Once { mid, quick, slow } => json!({ "rate": 0.0, "mid": mid, "quick": quick, "slow": slow }),
    }
}

/// Sparks and clods are not part of the volume, so the game gets what it needs to throw them itself.
fn describe_particles(source: &ParticleSettings, scale: f32) -> serde_json::Value {
    let (heading_sin, heading_cos) = source.heading.sin_cos();
    let (up_sin, up_cos) = source.elevation.sin_cos();
    let scaled = |values: [f32; 3]| (Vec3::from(values) * scale).to_array();
    json!({
        "count": source.count,
        "delay": source.delay,
        "duration": source.duration,
        "bursts": source.bursts,
        "interval": source.interval,
        "form": match source.shape.form {
            Form::Ball => "ball",
            Form::Box => "box",
            Form::Ring => "ring",
        },
        "position": scaled(source.shape.position),
        "half_size": scaled(source.shape.half_size),
        "direction": [heading_cos * up_cos, up_sin, heading_sin * up_cos],
        "spread_degrees": source.cone.to_degrees(),
        "speed": [source.speed * (1.0 - source.variation) * scale, source.speed * scale],
        "gravity": 9.81 * source.gravity * scale,
        "drag": source.drag,
        "bounce": source.bounce,
        "life": [source.life * 0.4, source.life],
        "radius": [source.size * 0.25 * scale, source.size * scale],
        "temperature": source.temperature,
        "cooling": source.cooling,
        "color": source.color.map(|part| encode_srgb(f64::from(part))),
        "leaves_dust": source.trail > 0.0,
        "torn": source.torn,
    })
}

fn encode_srgb(light: f64) -> f64 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use effectcore_core::{NodeKind, Param};

    use super::*;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("effectcore-export-{name}-{}", std::process::id()))
    }

    /// A short and coarse version of an example.
    fn small(preset: Preset, frames: u32) -> ExportEffect {
        let mut project = Project::from(preset);
        project.timeline.frames = frames;
        let id = project
            .graph
            .first(NodeKind::Simulation)
            .expect("the example has it")
            .id;
        let node = project.graph.node_mut(id).expect("found above");
        *node.value_mut(Param::Resolution).expect("the node has it") = 0.0.into();
        ExportEffect {
            name: preset.label().to_owned(),
            plan: project.plan().expect("a whole effect"),
            options: ExportOptions::Volume(VolumeOptions {
                cells: 32,
                ..VolumeOptions::default()
            }),
        }
    }

    fn small_flipbook(preset: Preset, has_single_frames: bool) -> ExportEffect {
        let options = FlipbookOptions {
            columns: 4,
            rows: 3,
            size: 512,
            has_single_frames,
            ..FlipbookOptions::default()
        };
        ExportEffect {
            options: ExportOptions::Flipbook(options),
            ..small(preset, 40)
        }
    }

    fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
        let file = std::io::BufReader::new(File::open(path).expect("there"));
        let mut reader = png::Decoder::new(file).read_info().expect("a PNG");
        assert!(reader.info().srgb.is_some(), "it says how its colors are meant");
        let mut pixels = vec![0; reader.output_buffer_size().expect("small")];
        let info = reader.next_frame(&mut pixels).expect("whole");
        assert_eq!(
            (info.color_type, info.bit_depth),
            (png::ColorType::Rgba, png::BitDepth::Eight)
        );
        (info.width, info.height, pixels)
    }

    #[test]
    fn a_flipbook_is_as_its_description_says() {
        let job = job("flipbook", small_flipbook(Preset::SmallExplosion, true));
        export(&job, &AtomicBool::new(false), &|_| ()).expect("exported");
        let files = job.files(&job.effects[0]);
        assert_eq!(files.len(), 2 + 12);
        let (width, height, pixels) = read_png(&files[0]);
        let description: serde_json::Value =
            serde_json::from_slice(&fs::read(&files[1]).expect("there")).expect("JSON");
        // Four cells of 128 pixels across, three down.
        assert_eq!((width, height), (512, 384));
        assert_eq!(description["size"], json!([width, height]));
        assert_eq!(description["cell"], json!([128, 128]));
        assert_eq!(
            [&description["columns"], &description["rows"], &description["frames"]],
            [4, 3, 12]
        );
        assert_eq!(
            (&description["alpha"], &description["loops"]),
            (&json!("straight"), &json!(false))
        );
        assert_eq!(description["version"], FLIPBOOK_VERSION);

        let pixel = |x: u32, y: u32| {
            let at = ((y * width + x) * 4) as usize;
            [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
        };
        for number in 0..12 {
            let (left, top) = (number % 4 * 128, number / 4 * 128);
            // The order: every cell is the picture with its number.
            let (across, down, single) = read_png(&files[2 + number as usize]);
            assert_eq!((across, down), (128, 128));
            let is_same = (0..128 * 128)
                .all(|index: u32| single[(index * 4) as usize..][..4] == pixel(left + index % 128, top + index / 128));
            assert!(is_same, "picture {number} is somewhere else");
            for along in 0..128 {
                for [x, y] in [[along, 0], [along, 127], [0, along], [127, along]] {
                    assert!(pixel(left + x, top + y)[3] < 4, "picture {number} is cut off");
                }
            }
        }
        let most = |number: u32| {
            let cells =
                (0..128 * 128).map(|index| pixel(number % 4 * 128 + index % 128, number / 4 * 128 + index / 128));
            cells.map(|pixel| pixel[3]).max().expect("pixels")
        };
        assert_eq!(most(0), 0, "it begins with nothing");
        assert!(most(1) > 200, "and then it burns");
        fs::remove_dir_all(&job.folder).expect("removed");
    }

    #[test]
    fn a_cancelled_flipbook_leaves_nothing() {
        let job = job("cancelled-flipbook", small_flipbook(Preset::SmallExplosion, true));
        for limit in [0.3, 0.7, 0.9] {
            let is_cancelled = AtomicBool::new(false);
            let tell = |event: &ExportEvent| {
                if matches!(event, ExportEvent::Progress { share, .. } if *share >= limit - 1.0e-3) {
                    is_cancelled.store(true, Ordering::Relaxed);
                }
            };
            export(&job, &is_cancelled, &tell).expect("ended");
            let left = fs::read_dir(&job.folder).map_or(0, Iterator::count);
            assert_eq!(left, 0, "cancelled at {limit}");
        }
        let _ = fs::remove_dir_all(&job.folder);
    }

    fn job(name: &str, effect: ExportEffect) -> ExportJob {
        ExportJob {
            effects: vec![effect],
            folder: folder(name),
            replaces: false,
        }
    }

    fn unzip(path: &Path) -> Vec<u8> {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(File::open(path).expect("there"))
            .read_to_end(&mut bytes)
            .expect("whole");
        bytes
    }

    #[test]
    fn a_volume_is_as_its_description_says() {
        let job = job("whole", small(Preset::SmallExplosion, 40));
        export(&job, &AtomicBool::new(false), &|_| ()).expect("exported");
        let files = job.files(&job.effects[0]);
        let bytes = unzip(&files[0]);
        assert_eq!(bytes.len(), 32 * 32 * 32 * 64 * 4);
        let description: serde_json::Value =
            serde_json::from_slice(&fs::read(&files[1]).expect("there")).expect("JSON");
        assert_eq!(
            (&description["cells"], &description["frames"]),
            (&json!(32), &json!(64))
        );
        // The first frame is empty, and later there are smoke and fire.
        let brightest = |frame: usize, channel: usize| {
            let (column, row) = (frame % 8, frame / 8);
            let cells = (0..32 * 32 * 32).map(|cell| {
                let (x, z, y) = (cell % 32, cell / 32 % 32, cell / 32 / 32);
                bytes[(y * 256 * 256 + (row * 32 + z) * 256 + column * 32 + x) * 4 + channel]
            });
            cells.max().expect("cells")
        };
        assert_eq!((brightest(0, 0), brightest(0, 1)), (0, 0));
        assert!((1..30).any(|frame| brightest(frame, 1) > 60) && brightest(40, 0) > 100);

        let again = export(&job, &AtomicBool::new(false), &|_| ()).expect_err("it is there already");
        assert!(again.to_string().contains("there already"));
        fs::remove_dir_all(&job.folder).expect("removed");
    }

    #[test]
    fn cancelling_leaves_nothing() {
        let job = job("cancelled", small(Preset::Smoke, 40));
        let is_cancelled = AtomicBool::new(false);
        let cancel_at = |limit: f32| {
            let tell = |event: &ExportEvent| {
                if matches!(event, ExportEvent::Progress { share, .. } if *share >= limit) {
                    is_cancelled.store(true, Ordering::Relaxed);
                }
            };
            is_cancelled.store(false, Ordering::Relaxed);
            export(&job, &is_cancelled, &tell).expect("ended");
            assert_eq!(fs::read_dir(&job.folder).expect("there").count(), 0);
        };
        cancel_at(0.4);
        // While the file is written.
        cancel_at(0.9);
        fs::remove_dir_all(&job.folder).expect("removed");
    }

    #[test]
    fn every_frame_gets_a_whole_share() {
        for (frames, loops, seam) in [(150, false, 0), (20, false, 0), (90, true, 15), (90, true, 0)] {
            let seconds = frames as f32 / 30.0;
            let playing = volume::playing(64, seconds, loops);
            let times: Vec<f32> = volume::times(&playing, 64, seconds - if loops { 0.0 } else { 1.0 / 30.0 })
                .iter()
                .map(|time| time * 30.0)
                .collect();
            let parts = parts(&times, frames, loops, 10, seam);
            for frame in 0..64 {
                let sum: f32 = parts
                    .iter()
                    .flatten()
                    .filter(|part| part.frame == frame)
                    .map(|part| part.share)
                    .sum();
                assert!((sum - 1.0).abs() < 1.0e-3, "frame {frame} of {frames} gets {sum}");
            }
            if !loops {
                // A flash of one frame is always somewhere.
                assert!(parts[10..].iter().all(|parts| !parts.is_empty()), "a frame is lost");
            }
        }
    }
}
