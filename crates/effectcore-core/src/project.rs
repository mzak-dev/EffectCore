use serde::{Deserialize, Serialize};

use crate::{Graph, Plan, PlanError, Preset, Timeline};

/// Counted up when older editors cannot read the files anymore.
const VERSION: u32 = 1;
const FORMAT: &str = "effectcore";
/// No effect needs more, and a wrong file cannot stop the engine for hours.
const MAX_FRAMES: u32 = 3000;

/// Why a file is not a project.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProjectError {
    /// It is something else, or damaged.
    #[error("the file is not a project: {0}")]
    Unreadable(#[from] serde_json::Error),
    /// It comes from a newer editor.
    #[error("the project has version {0}, which is newer than this editor")]
    Newer(u32),
}

/// Everything that is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    format: String,
    version: u32,
    /// Length and speed.
    #[serde(default)]
    pub timeline: Timeline,
    /// The nodes.
    pub graph: Graph,
}

impl From<Preset> for Project {
    fn from(preset: Preset) -> Self {
        preset.project()
    }
}

impl Project {
    /// A new project.
    pub fn new(graph: Graph, timeline: Timeline) -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            timeline,
            graph,
        }
    }

    /// The effect for the engine.
    ///
    /// # Errors
    ///
    /// Returns an error when the graph gives no picture.
    pub fn plan(&self) -> Result<Plan, PlanError> {
        Plan::compile(&self.graph, self.timeline)
    }

    /// The text of a file.
    ///
    /// # Errors
    ///
    /// Returns an error when a number cannot be written.
    pub fn to_json(&self) -> Result<String, ProjectError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Reads the text of a file and repairs what does not fit.
    ///
    /// # Errors
    ///
    /// Returns an error when it is not a project or comes from a newer editor.
    pub fn from_json(json: &str) -> Result<Self, ProjectError> {
        #[derive(Deserialize)]
        struct Header {
            format: String,
            version: u32,
        }
        let header: Header = serde_json::from_str(json)?;
        if header.format != FORMAT {
            return Err(ProjectError::Unreadable(serde::de::Error::custom("unknown format")));
        }
        if header.version > VERSION {
            return Err(ProjectError::Newer(header.version));
        }
        let mut project: Self = serde_json::from_str(json)?;
        project.graph.repair();
        project.timeline.frames = project.timeline.frames.clamp(1, MAX_FRAMES);
        project.timeline.rate = project.timeline.rate.clamp(1, 120);
        Ok(project)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_survive_the_way_through_a_file() {
        for preset in Preset::ALL {
            let project = Project::from(preset);
            let json = project.to_json().expect("written");
            assert_eq!(Project::from_json(&json).expect("read"), project);
        }
    }

    #[test]
    fn strange_files_are_refused_or_repaired() {
        let json = Project::from(Preset::Smoke).to_json().expect("written");
        assert!(matches!(
            Project::from_json(&json.replacen("\"version\": 1", "\"version\": 99", 1)),
            Err(ProjectError::Newer(99))
        ));
        assert!(Project::from_json("{}").is_err());
        assert!(Project::from_json(&json.replacen("effectcore", "other", 1)).is_err());
        let long = json.replacen("\"frames\": 150", "\"frames\": 4000000000", 1);
        assert_eq!(Project::from_json(&long).expect("read").timeline.frames, MAX_FRAMES);
        let far = json.replacen("\"x\": ", "\"x\": 1e30, \"unused\": ", 1);
        let project = Project::from_json(&far).expect("read");
        assert!(project.graph.nodes().iter().all(|node| node.x <= 100_000.0));
        let wrong = json.replace("\"input\": 1", "\"input\": 7");
        let project = Project::from_json(&wrong).expect("read");
        assert_eq!(project.graph.links().len(), 4, "two links lead nowhere");
    }
}
