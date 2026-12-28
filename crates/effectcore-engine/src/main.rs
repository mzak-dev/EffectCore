//! The engine of EffectCore: a process of its own that draws effects for the editor.
//!
//! `effectcore-engine <shared memory> <signal of the editor> <fast|economical>`; the editor starts it. It has its own
//! graphics device, so whatever goes wrong here cannot take the window of the editor down. It ends when the editor
//! does, which closes its standard input.
//!
//! `effectcore-engine export …` writes effects into files instead, see [`export`], and `nodes`, `examples`, `check` and
//! `preview` help to write effects without the editor, see [`author`].

#![warn(clippy::panic, clippy::expect_used)]

mod author;
mod export;
mod flipbook;
mod gpu;
mod memory;
mod misbehavior;
mod particles;
mod player;
mod renderer;
mod solver;
mod volume;
mod work;

use std::io::Read as _;
use std::process::ExitCode;
use std::time::Duration;

use color_eyre::eyre::{Result, WrapErr, bail};
use effectcore_protocol::{EngineLink, EngineState, Hello};
use tracing_subscriber::EnvFilter;

use crate::gpu::{AdapterChoice, Gpu};
use crate::player::Player;

/// What the commands log. Vulkan's loader complains about the overlays of other programs whenever it starts.
const TOOL_LOG: &str = "warn,wgpu_hal::vulkan::instance=off";

/// Longest sleep between two heartbeats.
const NAP: Duration = Duration::from_millis(100);

fn main() -> Result<ExitCode> {
    color_eyre::install()?;
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let is_tool = arguments
        .first()
        .is_some_and(|first| ["nodes", "examples", "check", "preview", "export"].contains(&first.as_str()));
    // The editor sends this into a file.
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new(if is_tool { TOOL_LOG } else { "info" })),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    if let Some((command, rest)) = arguments.split_first() {
        let result = match command.as_str() {
            "help" | "--help" | "-h" => Some(author::help()),
            "export" => Some(export::run(rest)),
            "nodes" => Some(author::nodes(rest)),
            "examples" => Some(author::examples(rest)),
            "check" => Some(author::check(rest)),
            "preview" => Some(author::preview(rest)),
            _ => None,
        };
        if let Some(result) = result {
            // Where in the engine something was noticed does not help whoever wrote the file.
            return Ok(author::end(result));
        }
    }
    let [name, app_signal, adapter] = arguments.as_slice() else {
        bail!("{}", author::USAGE);
    };
    let choice = match adapter.as_str() {
        "fast" => AdapterChoice::Fast,
        "economical" => AdapterChoice::Economical,
        other => bail!("unknown choice of a graphics card: {other}"),
    };
    let link = EngineLink::open(name, app_signal).wrap_err("the editor cannot be reached")?;
    std::thread::Builder::new()
        .name("effectcore-parent".to_owned())
        .spawn(exit_with_parent)
        .wrap_err("the thread that watches the editor could not be started")?;
    run(link, choice)?;
    Ok(ExitCode::SUCCESS)
}

/// Nobody writes to the standard input; it ends together with the editor, also when that crashes.
fn exit_with_parent() {
    let mut buf = [0; 16];
    while matches!(std::io::stdin().read(&mut buf), Ok(1..)) {}
    std::process::exit(0);
}

fn run(mut link: EngineLink, choice: AdapterChoice) -> Result<()> {
    let gpu = Gpu::open(choice)?;
    let mut player = Player::new(&gpu);
    let info = &gpu.info;
    link.introduce(&Hello {
        engine_version: env!("CARGO_PKG_VERSION").to_owned(),
        adapter: info.name.clone(),
        backend: format!("{:?}", info.backend),
        driver: format!("{} {}", info.driver, info.driver_info).trim().to_owned(),
        process_id: std::process::id(),
        light_grid_size: renderer::LIGHT_GRID,
    });
    let mut current: Option<EngineState> = None;
    loop {
        link.beat();
        if player.takes_plan()
            && let Some(plan) = link.take_plan()
        {
            player.set_plan(plan);
        }
        if let Some(state) = link.take_state() {
            let command = state.new_debug_command(current.as_ref());
            current = Some(state);
            player.set_state(state);
            if let Some(command) = command {
                misbehavior::misbehave(command, &gpu, &mut || link.beat())?;
            }
        }
        player.tidy(&gpu);
        let wants_frame = link.wants_frame();
        match player.idle_time() {
            Some(Duration::ZERO) => {
                let has_picture = player.work(&gpu, wants_frame, &mut || link.beat())?;
                // Drawing faster than the editor shows would only heat the room.
                if has_picture && wants_frame {
                    let header = {
                        let (pixels, beat) = link.pixels();
                        player.draw(&gpu, pixels, &mut || beat())?
                    };
                    if let Some(header) = header {
                        link.publish_frame(&header);
                    }
                } else if !wants_frame && player.is_waiting() {
                    link.wait(NAP);
                }
            }
            time => link.wait(time.map_or(NAP, |time| time.min(NAP))),
        }
    }
}
