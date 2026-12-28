use std::collections::HashSet;

use serde_json::{Map, Value as Json};

use crate::{Graph, Link, Node, NodeId, NodeKind, Param, ParamKind, ParamSpec, Project, ProjectError};

/// Reads the text of a project like [`Project::from_json`], and tells what was repaired or cannot be meant that way.
///
/// The editor repairs files without a word. Whoever writes them by hand or with a program wants to know.
///
/// # Errors
///
/// Returns an error when it is not a project or comes from a newer editor.
pub fn review(json: &str) -> Result<(Project, Vec<String>), ProjectError> {
    let project = Project::from_json(json)?;
    let file: Json = serde_json::from_str(json)?;
    let mut notes = Vec::new();
    if let Some(file) = file.as_object() {
        unknown(
            file,
            &["format", "version", "timeline", "graph"],
            "the project",
            &mut notes,
        );
    }
    if let Some(timeline) = file["timeline"].as_object() {
        unknown(timeline, &["frames", "rate", "loops"], "timeline", &mut notes);
        for (name, used) in [("frames", project.timeline.frames), ("rate", project.timeline.rate)] {
            if let Some(wanted) = timeline.get(name).and_then(Json::as_u64)
                && wanted != u64::from(used)
            {
                notes.push(format!("timeline: {name} is {wanted}, but {used} is used"));
            }
        }
    }
    if let Some(graph) = file["graph"].as_object() {
        unknown(graph, &["nodes", "links", "next"], "graph", &mut notes);
    }
    let mut seen = HashSet::new();
    for file in file["graph"]["nodes"].as_array().into_iter().flatten() {
        let id = file["id"].as_u64().and_then(|id| u32::try_from(id).ok()).map(NodeId);
        let Some(node) = id.and_then(|id| project.graph.node(id)) else {
            notes.push(format!("node {}: left out, there are too many nodes", file["id"]));
            continue;
        };
        if !seen.insert(node.id) {
            notes.push(format!("{}: left out, another node has the same id", name_of(node)));
            continue;
        }
        review_node(node, file, project.timeline.frames, &mut notes);
    }
    for file in file["graph"]["links"].as_array().into_iter().flatten() {
        if let Some(file) = file.as_object() {
            unknown(file, &["from", "to", "input"], "a link", &mut notes);
        }
        if let Ok(link) = serde_json::from_value::<Link>(file.clone())
            && !project.graph.links().contains(&link)
        {
            let reason = match project.graph.check(link) {
                Err(error) => error.to_string(),
                Ok(()) => "a later link goes into the same input, which takes only one".to_owned(),
            };
            notes.push(format!(
                "link from {} to input {} of {}: left out, {reason}",
                link.from.0, link.input, link.to.0
            ));
        }
    }
    review_meaning(&project, &mut notes);
    Ok((project, notes))
}

fn name_of(node: &Node) -> String {
    format!("node {} ({})", node.id.0, word(&node.kind))
}

/// The word that stands for something in a file.
fn word(value: &impl serde::Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Json::String(word)) => word,
        _ => String::new(),
    }
}

fn unknown(file: &Map<String, Json>, known: &[&str], place: &str, notes: &mut Vec<String>) {
    for name in file.keys().filter(|name| !known.contains(&name.as_str())) {
        notes.push(format!(
            "{place}: `{name}` means nothing here; known are {}",
            known.join(", ")
        ));
    }
}

fn review_node(node: &Node, file: &Json, frames: u32, notes: &mut Vec<String>) {
    let name = name_of(node);
    if let Some(file) = file.as_object() {
        unknown(file, &["id", "kind", "x", "y", "values"], &name, notes);
    }
    for (word, file) in file["values"].as_object().into_iter().flatten() {
        let place = format!("{name}, {word}");
        let param = serde_json::from_value::<Param>(Json::String(word.clone())).ok();
        let Some(spec) = param.and_then(|param| node.kind.param(param)) else {
            notes.push(format!("{place}: left out, this kind of node does not have it"));
            continue;
        };
        if let Some(file) = file.as_object() {
            unknown(file, &["constant", "keys"], &place, notes);
        }
        let known = ["frame", "value", "interpolation", "before", "after"];
        for key in file["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_object)
        {
            unknown(key, &known, &place, notes);
        }
        if let Some(value) = node.value(spec.param) {
            let count = file["keys"].as_array().map_or(0, Vec::len);
            if value.keys().len() < count {
                notes.push(format!("{place}: some keys are left out, only one can be at a frame"));
            }
            if let Some(key) = value.keys().iter().find(|key| key.frame > frames) {
                notes.push(format!(
                    "{place}: the key at frame {} is after the last frame, {}",
                    key.frame,
                    frames - 1
                ));
            }
            if !value.keys().is_empty() && !spec.is_keyable() {
                notes.push(format!(
                    "{place}: it stays the same for the whole effect, so only frame 0 counts"
                ));
            }
            let numbers = value.keys().iter().map(|key| key.value);
            let constant = value.keys().is_empty().then_some(value.constant);
            for number in numbers.chain(constant) {
                review_number(spec, number, &place, notes);
            }
        }
    }
}

fn review_number(spec: &ParamSpec, number: f32, place: &str, notes: &mut Vec<String>) {
    let used = number.clamp(spec.min, spec.max);
    if (used - number).abs() > 1.0e-6 * number.abs() {
        notes.push(format!(
            "{place}: {number} is outside of {} to {}, so {used} is used",
            spec.min, spec.max
        ));
    } else if matches!(spec.kind, ParamKind::Choice(_)) && number.fract().abs() > 1.0e-6 {
        notes.push(format!(
            "{place}: {number} should be a whole number, it is one of several choices"
        ));
    }
}

/// Finds what a file may say, but nobody can want.
fn review_meaning(project: &Project, notes: &mut Vec<String>) {
    let graph = &project.graph;
    if graph
        .nodes()
        .iter()
        .filter(|node| node.kind == NodeKind::Render)
        .count()
        > 1
    {
        notes.push("there is more than one render node, only the first one counts".to_owned());
    }
    let useful = graph.first(NodeKind::Render).map(|render| behind(graph, render.id));
    for node in graph.nodes() {
        let name = name_of(node);
        if useful.as_ref().is_some_and(|useful| !useful.contains(&node.id)) {
            notes.push(format!(
                "{name}: does nothing, no link leads from it to the render node"
            ));
        } else if matches!(node.kind, NodeKind::Emitter | NodeKind::Particles)
            && !behind(graph, node.id)
                .iter()
                .any(|id| graph.node(*id).is_some_and(|node| node.kind == NodeKind::Shape))
        {
            notes.push(format!("{name}: does nothing, it needs a shape at its input"));
        }
    }
    let Ok(plan) = project.plan() else { return };
    let frames = || (0..project.timeline.frames).map(|frame| plan.at(frame as f32));
    if plan.at(0.0).combustion.is_none()
        && frames().any(|now| now.emitters.iter().any(|emitter| emitter.fuel * emitter.strength > 0.0))
    {
        notes.push("an emitter gives fuel, but no combustion node burns it".to_owned());
    }
    let is_outside = frames().any(|now| {
        let [half, height] = [now.simulation.width * 0.5, now.simulation.height];
        now.emitters.iter().any(|emitter| {
            let [x, y, z] = emitter.shape.position;
            emitter.strength > 0.0 && (x.abs() > half || z.abs() > half || y > height)
        })
    });
    if is_outside {
        notes.push("an emitter is outside of the box, which reaches from -width/2 to width/2 along x and z".to_owned());
    }
}

/// The nodes from which links lead to this one, and itself.
fn behind(graph: &Graph, id: NodeId) -> HashSet<NodeId> {
    let mut seen = HashSet::new();
    let mut open = vec![id];
    while let Some(id) = open.pop() {
        if seen.insert(id) {
            open.extend(graph.links().iter().filter(|link| link.to == id).map(|link| link.from));
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Preset;

    #[test]
    fn nothing_is_wrong_with_the_examples() {
        for preset in Preset::ALL {
            let json = Project::from(preset).to_json().expect("written");
            let mut notes = review(&json).expect("read").1;
            // Some of their curves are cut at a limit on purpose.
            notes.retain(|note| !note.contains("is outside of"));
            assert_eq!(notes, Vec::<String>::new(), "{preset:?}");
        }
    }

    #[test]
    fn short_files_are_enough() {
        let json = r#"{"format": "effectcore", "version": 1, "graph": {"nodes": [
            {"id": 1, "kind": "shape", "values": {"radius": 1}},
            {"id": 2, "kind": "emitter", "values": {"smoke": {"keys": [{"frame": 0, "value": 9.5}]}}},
            {"id": 3, "kind": "simulation"}, {"id": 4, "kind": "render"}
        ], "links": [{"from": 1, "to": 2, "input": 0}, {"from": 2, "to": 3, "input": 0},
                     {"from": 3, "to": 4, "input": 0}]}}"#;
        let (project, notes) = review(json).expect("read");
        assert_eq!(notes, Vec::<String>::new());
        let now = project.plan().expect("a whole effect").at(0.0);
        assert_eq!((now.emitters[0].smoke, now.emitters[0].shape.half_size[0]), (9.5, 1.0));
        let places: HashSet<_> = project.graph.nodes().iter().map(|node| node.x.to_bits()).collect();
        assert_eq!(places.len(), 4, "every node is in a column of its own");
        assert_eq!(
            Project::from_json(&project.to_json().expect("written")).expect("read"),
            project
        );
    }

    #[test]
    fn mistakes_are_told() {
        let json = r#"{"format": "effectcore", "version": 1, "timeline": {"frames": 30, "fps": 60}, "graph": {"nodes": [
            {"id": 1, "kind": "shape", "values": {"radius": 100, "fuel": 1, "form": 0.5}},
            {"id": 2, "kind": "emitter", "values": {"fuel": {"keys": [{"frame": 90, "value": 5, "easing": 1}]}}},
            {"id": 3, "kind": "simulation", "values": {"width": {"keys": [{"frame": 0, "value": 4}]}}},
            {"id": 4, "kind": "render"}, {"id": 5, "kind": "light"}, {"id": 6, "kind": "emitter"}
        ], "links": [{"from": 1, "to": 2, "input": 0}, {"from": 2, "to": 3, "input": 0}, {"from": 6, "to": 3, "input": 0},
                     {"from": 3, "to": 4, "input": 0}, {"from": 1, "to": 4, "input": 1}]}}"#;
        let notes = review(json).expect("read").1.join("\n");
        for part in [
            "timeline: `fps` means nothing",
            "node 1 (shape), radius: 100 is outside of 0.01 to 20",
            "node 1 (shape), fuel: left out",
            "node 1 (shape), form: 0.5 should be a whole number",
            "node 2 (emitter), fuel: `easing` means nothing",
            "node 2 (emitter), fuel: the key at frame 90 is after the last frame, 29",
            "node 3 (simulation), width: it stays the same",
            "link from 1 to input 1 of 4: left out, the ports do not fit",
            "node 5 (light): does nothing",
            "node 6 (emitter): does nothing, it needs a shape",
            "no combustion node burns it",
        ] {
            assert!(notes.contains(part), "`{part}` is missing in:\n{notes}");
        }
    }
}
