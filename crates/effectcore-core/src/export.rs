//! What the editor and the engine tell each other about exports.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Plan;

/// How the frames of a volume are played.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Playing {
    /// All the time.
    Loop {
        /// Frames per second.
        rate: f32,
    },
    /// Once: quickly to a frame in the middle, and then more slowly to the end.
    Once {
        /// That frame.
        mid: f32,
        /// Seconds before it.
        quick: f32,
        /// Seconds after it.
        slow: f32,
    },
}

/// Numbers for the shader that draws the volume.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// Light lost per meter in the densest smoke.
    pub thick: f32,
    /// Factor for the density in the file.
    pub gain: f32,
    /// How much noise eats away from the edges.
    pub rough: f32,
    /// Brightness of the fire.
    pub glow: f32,
    /// Factor for the fire in the file.
    pub burn: f32,
}

/// How volumes are made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeOptions {
    /// Frames in a row and in a column of a layer.
    pub columns: u32,
    /// Cells along each side of a frame.
    pub cells: u32,
    /// How much larger the effect gets.
    pub scale: f32,
    /// How much denser and brighter it gets. Games look from further away than the editor.
    pub density: f32,
    /// Whether it repeats, or `None` to do what the effect does.
    pub loops: Option<bool>,
}

impl Default for VolumeOptions {
    fn default() -> Self {
        Self {
            columns: 8,
            cells: 64,
            scale: 1.0,
            density: 1.6,
            loops: None,
        }
    }
}

impl VolumeOptions {
    /// Bytes in the memory of the graphics card, where nothing is compressed.
    pub fn raw_bytes(&self) -> u64 {
        u64::from(self.cells).pow(3) * u64::from(self.columns).pow(2) * 4
    }
}

/// How flipbooks are made: pictures of an effect beside each other in one image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlipbookOptions {
    /// Pictures in a row.
    pub columns: u32,
    /// Rows of pictures.
    pub rows: u32,
    /// Most pixels along the longer side of the image. All pictures are equal squares, so it can be a little less.
    pub size: u32,
    /// The first frame of the effect.
    pub first: u32,
    /// The last one, or `None` for the end.
    pub last: Option<u32>,
    /// Whether it repeats, or `None` to do what the effect does.
    pub loops: Option<bool>,
    /// Where it is seen from, or `None` for straight from the front.
    pub view: Option<View>,
    /// Whether the pictures are large enough for all sparks and clods, which makes the smoke and the fire small.
    /// Otherwise those that fly out of the picture fade away at its edge.
    pub holds_particles: bool,
    /// Whether every picture also gets a file of its own.
    pub has_single_frames: bool,
}

/// A direction and a distance from which an effect is seen, in the numbers of the camera of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// Angle around the vertical axis in radians.
    pub yaw: f32,
    /// Angle above the horizon in radians.
    pub pitch: f32,
    /// Distance from the middle.
    pub distance: f32,
}

impl Default for FlipbookOptions {
    fn default() -> Self {
        Self {
            columns: 8,
            rows: 8,
            size: 2048,
            first: 0,
            last: None,
            loops: None,
            view: None,
            holds_particles: false,
            has_single_frames: false,
        }
    }
}

impl FlipbookOptions {
    /// Most pictures in a row or a column.
    pub const MOST: u32 = 16;
    /// Most pixels along the side of a picture.
    pub const LARGEST_CELL: u32 = 2048;

    /// Pictures in the image.
    pub fn count(&self) -> u32 {
        self.columns * self.rows
    }

    /// Pixels along each side of a picture.
    pub fn cell(&self) -> u32 {
        (self.size / self.columns.max(self.rows).max(1)).min(Self::LARGEST_CELL)
    }

    /// Whether an image can be made with these numbers.
    pub fn is_possible(&self) -> bool {
        let sides = 1..=Self::MOST;
        sides.contains(&self.columns)
            && sides.contains(&self.rows)
            && self.count() >= 2
            && self.size <= 4096
            && self.cell() >= 16
    }
}

/// What an effect becomes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ExportOptions {
    /// A volume for a game that draws it itself.
    Volume(VolumeOptions),
    /// An image with many pictures.
    Flipbook(FlipbookOptions),
}

/// An effect to export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportEffect {
    /// Its name for people.
    pub name: String,
    /// The effect.
    pub plan: Plan,
    /// How it is made.
    pub options: ExportOptions,
}

/// Everything the engine needs for an export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportJob {
    /// The effects, one after another.
    pub effects: Vec<ExportEffect>,
    /// Where the files go.
    pub folder: PathBuf,
    /// Whether files that are there already are replaced.
    pub replaces: bool,
}

impl ExportJob {
    /// The file with the data, the one with its description, and then those of the single pictures of a flipbook.
    pub fn files(&self, effect: &ExportEffect) -> Vec<PathBuf> {
        let name = file_name(&effect.name);
        match &effect.options {
            ExportOptions::Volume(_) => ["vol.gz", "json"]
                .map(|ending| self.folder.join(format!("{name}.{ending}")))
                .to_vec(),
            ExportOptions::Flipbook(options) => {
                let mut files = ["png", "json"]
                    .map(|ending| self.folder.join(format!("{name}_flipbook.{ending}")))
                    .to_vec();
                if options.has_single_frames {
                    // The number is part of the name, so frames of a longer export never stay between these.
                    let count = options.count();
                    let folder = self.folder.join(format!("{name}_{count}_frames"));
                    files.extend((0..count).map(|frame| folder.join(format!("{frame:04}.png"))));
                }
                files
            }
        }
    }

    /// Files that would be replaced.
    pub fn existing_files(&self) -> Vec<PathBuf> {
        let files = self.effects.iter().flat_map(|effect| self.files(effect));
        files.filter(|file| file.exists()).collect()
    }
}

/// How an export is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ExportEvent {
    /// It goes on.
    Progress {
        /// Number of the effect, from 0.
        effect: usize,
        /// Part of it that is done, from 0 to 1.
        share: f32,
    },
    /// The files of an effect are there.
    Written {
        /// Number of the effect, from 0.
        effect: usize,
        /// Bytes on the disk.
        bytes: u64,
        /// How long it took.
        seconds: f32,
    },
    /// Everything is written.
    Finished,
    /// It did not work; files that were written before stay.
    Failed(String),
}

/// A name for a file out of small letters, digits and underscores.
pub fn file_name(name: &str) -> String {
    let mut file = String::new();
    for letter in name.to_lowercase().chars() {
        let plain = match letter {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            'a'..='z' | '0'..='9' => letter,
            _ => '_',
        };
        if plain != '_' || !(file.is_empty() || file.ends_with('_')) {
            file.push(plain);
        }
    }
    let file = file.trim_end_matches('_');
    if file.is_empty() {
        "efekt".to_owned()
    } else {
        file.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::Preset;

    #[test]
    fn cells_fill_the_sheet_without_a_rest() {
        let cell = |columns, rows, size| {
            let options = FlipbookOptions {
                columns,
                rows,
                size,
                ..FlipbookOptions::default()
            };
            options.is_possible().then(|| options.cell())
        };
        assert_eq!(cell(8, 8, 2048), Some(256));
        assert_eq!(cell(6, 6, 1024), Some(170));
        assert_eq!(cell(8, 4, 4096), Some(512));
        assert_eq!(cell(1, 2, 4096), Some(2048));
        assert_eq!(
            [cell(0, 4, 1024), cell(17, 1, 4096), cell(1, 1, 1024), cell(4, 4, 32)],
            [None; 4]
        );
    }

    #[test]
    fn every_example_has_a_file_of_its_own() {
        assert_eq!(file_name("Pożar mały"), "pozar_maly");
        assert_eq!(file_name("  Seria (10 strzałów)…"), "seria_10_strzalow");
        assert_eq!(file_name("?"), "efekt");
        let names: HashSet<String> = Preset::ALL.iter().map(|preset| file_name(preset.label())).collect();
        assert_eq!(names.len(), Preset::ALL.len());
    }
}
