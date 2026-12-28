//! Writes the presets as projects into a folder: `cargo run -p effectcore-core --example presets -- <folder>`.

use std::path::PathBuf;

use effectcore_core::{Preset, Project};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args_os().nth(1).ok_or("a folder is missing")?);
    std::fs::create_dir_all(&folder)?;
    for preset in Preset::ALL {
        std::fs::write(
            folder.join(format!("{}.json", preset.label())),
            Project::from(preset).to_json()?,
        )?;
    }
    Ok(())
}
