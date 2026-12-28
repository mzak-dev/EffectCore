//! Opens the EffectCore editor.
//!
//! `effectcore [--debug] [--economical] [--effect <name>] [--bench <file>] [<project>]`: `--debug` shows buttons that
//! make the engine misbehave, `--economical` runs the engine on the graphics card that draws the window, and `--bench`
//! measures how the window copes with a misbehaving engine and ends. `--effect` starts with another effect of the list,
//! and a project is opened and shown anew whenever another program changes its file.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![warn(clippy::panic, clippy::expect_used)]

use std::fs::File;
use std::path::PathBuf;

use color_eyre::eyre::{Result, WrapErr, bail, eyre};
use effectcore_app::bench::Bench;
use effectcore_app::{Adapter, Editor, EditorOptions, EngineOptions};
use effectcore_core::Preset;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use wui::{App, Size, WindowOptions};

/// Days for which log files are kept.
const LOG_FILES: usize = 7;

fn main() -> Result<()> {
    color_eyre::install()?;
    let folder = log_folder()?;
    let (log, _guard) = tracing_appender::non_blocking(
        tracing_appender::rolling::Builder::new()
            .rotation(tracing_appender::rolling::Rotation::DAILY)
            .filename_prefix("effectcore")
            .filename_suffix("log")
            .max_log_files(LOG_FILES)
            .build(&folder)
            .wrap_err("the log could not be opened")?,
    );
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(tracing_subscriber::fmt::layer().with_ansi(false).with_writer(log))
        .with(cfg!(debug_assertions).then(|| tracing_subscriber::fmt::layer().with_writer(std::io::stderr)))
        .init();

    let mut options = EditorOptions {
        engine: EngineOptions::beside_app(),
        plays: true,
        shows_debug_buttons: false,
        preset: Preset::Smoke,
        file: None,
        preferences: folder.parent().map(|folder| folder.join("preferences.json")),
        bench: None,
    };
    options.engine.log = File::create(folder.join("engine.log"))
        .inspect_err(|error| tracing::warn!(%error, "the engine has no log"))
        .ok();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--debug") => options.shows_debug_buttons = true,
            Some("--economical") => options.engine.adapter = Adapter::Economical,
            Some("--effect") => {
                let name = arguments.next().ok_or_else(|| eyre!("--effect needs a name"))?;
                options.preset = name
                    .to_str()
                    .and_then(Preset::find)
                    .ok_or_else(|| eyre!("there is no effect {}", name.display()))?;
            }
            Some("--bench") => {
                let report = arguments.next().ok_or_else(|| eyre!("--bench needs a file"))?;
                options.bench = Some(Bench::new(PathBuf::from(report)));
            }
            Some(name) if name.starts_with("--") => bail!("unknown argument {name}"),
            _ => options.file = Some(PathBuf::from(argument)),
        }
    }

    let window = WindowOptions {
        title: "EffectCore".to_owned(),
        size: Size::new(1400.0, 840.0),
        min_size: Size::new(720.0, 460.0),
    };
    // Other programs that keep every core busy would make the window stutter.
    if let Err(error) = effectcore_protocol::prefer_this_thread() {
        tracing::warn!(%error, "the window has to share the processor");
    }
    wui::run(App::new(), window, |cx| {
        if let Err(error) = Editor::open(options, cx) {
            tracing::error!(%error, "the editor could not be opened");
            cx.quit();
        }
    })
    .wrap_err("the window could not be opened")
}

fn log_folder() -> Result<PathBuf> {
    let folders =
        directories::ProjectDirs::from("dev", "mzak", "EffectCore").ok_or_else(|| eyre!("there is no home folder"))?;
    let folder = folders.data_local_dir().join("logs");
    std::fs::create_dir_all(&folder).wrap_err_with(|| format!("{} could not be made", folder.display()))?;
    Ok(folder)
}
