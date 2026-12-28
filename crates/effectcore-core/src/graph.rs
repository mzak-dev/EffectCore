use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{NodeKind, Param, Value};

/// Tells the nodes of a graph apart. Numbers of deleted nodes are not used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u32);

/// A node and the values of its parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Its number.
    pub id: NodeId,
    /// What it does.
    pub kind: NodeKind,
    /// Left edge in the editor.
    #[serde(default = "nowhere")]
    pub x: f32,
    /// Upper edge in the editor.
    #[serde(default = "nowhere")]
    pub y: f32,
    #[serde(default)]
    values: BTreeMap<Param, Value>,
}

/// A place that [`Graph::repair`] replaces with a good one.
fn nowhere() -> f32 {
    f32::NAN
}

impl Node {
    /// The value of a parameter, or `None` when the node does not have it.
    pub fn value(&self, param: Param) -> Option<&Value> {
        self.values.get(&param)
    }

    /// Changes a parameter.
    pub fn value_mut(&mut self, param: Param) -> Option<&mut Value> {
        self.values.get_mut(&param)
    }

    /// The number a parameter has at a time in frames, inside of its limits.
    pub fn at(&self, param: Param, frame: f32) -> f32 {
        match (self.values.get(&param), self.kind.param(param)) {
            (Some(value), Some(spec)) => value.at(frame).clamp(spec.min, spec.max),
            _ => 0.0,
        }
    }
}

/// Leads from the output of a node to an input of another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Link {
    /// The node with the output.
    pub from: NodeId,
    /// The node with the input.
    pub to: NodeId,
    /// Index of the input.
    pub input: usize,
}

/// Why two ports cannot be connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkError {
    /// A node or port that is not there.
    #[error("there is no such port")]
    Missing,
    /// The ports carry different things.
    #[error("the ports do not fit together")]
    WrongType,
    /// The nodes would wait for each other.
    #[error("the link would close a circle")]
    Circle,
}

/// Farthest place of a node in the editor. Beyond it, small steps would get lost in the rounding.
const FARTHEST: f32 = 100_000.0;
/// No effect needs more, and a wrong file cannot hold up the editor.
const MOST_NODES: usize = 256;
const MOST_LINKS: usize = 1024;
/// Distance between nodes that get a place.
const COLUMN: f32 = 200.0;
const ROW: f32 = 130.0;

/// Nodes and links.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    nodes: Vec<Node>,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    next: u32,
}

impl Graph {
    /// The nodes, from the back to the front of the editor.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The links.
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// One of the nodes.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// Changes one of the nodes.
    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    /// The first node of a kind.
    pub fn first(&self, kind: NodeKind) -> Option<&Node> {
        self.nodes.iter().find(|node| node.kind == kind)
    }

    /// Adds a node with the usual values.
    pub fn add(&mut self, kind: NodeKind, x: f32, y: f32) -> NodeId {
        let id = NodeId(self.next);
        self.next += 1;
        let values = kind.params().iter().map(|spec| (spec.param, spec.default.into()));
        self.nodes.push(Node {
            id,
            kind,
            x,
            y,
            values: values.collect(),
        });
        id
    }

    /// Removes a node and its links.
    pub fn remove(&mut self, id: NodeId) {
        self.nodes.retain(|node| node.id != id);
        self.links.retain(|link| link.from != id && link.to != id);
    }

    /// Whether [`connect`](Self::connect) would work.
    ///
    /// # Errors
    ///
    /// Returns why it would not.
    pub fn check(&self, link: Link) -> Result<(), LinkError> {
        let from = self.node(link.from).ok_or(LinkError::Missing)?;
        let to = self.node(link.to).ok_or(LinkError::Missing)?;
        let output = from.kind.output().ok_or(LinkError::Missing)?;
        let (input, _) = to.kind.inputs().get(link.input).ok_or(LinkError::Missing)?;
        if output != *input {
            return Err(LinkError::WrongType);
        }
        if self.leads_to(link.to, link.from) {
            return Err(LinkError::Circle);
        }
        Ok(())
    }

    /// Connects an output with an input, in place of the old link of an input that takes only one.
    ///
    /// # Errors
    ///
    /// Returns an error when the ports do not fit; the graph stays as it was.
    pub fn connect(&mut self, link: Link) -> Result<(), LinkError> {
        self.check(link)?;
        let takes_many = self.node(link.to).is_some_and(|to| to.kind.takes_many(link.input));
        self.links
            .retain(|old| *old != link && (takes_many || (old.to, old.input) != (link.to, link.input)));
        self.links.push(link);
        Ok(())
    }

    /// Removes a link.
    pub fn disconnect(&mut self, link: Link) {
        self.links.retain(|old| *old != link);
    }

    /// The nodes whose outputs lead to an input.
    pub fn sources(&self, to: NodeId, input: usize) -> impl Iterator<Item = &Node> {
        self.links
            .iter()
            .filter(move |link| (link.to, link.input) == (to, input))
            .filter_map(|link| self.node(link.from))
    }

    fn leads_to(&self, from: NodeId, to: NodeId) -> bool {
        let mut seen = HashSet::new();
        let mut open = vec![from];
        while let Some(id) = open.pop() {
            if id == to {
                return true;
            }
            if seen.insert(id) {
                open.extend(self.links.iter().filter(|link| link.from == id).map(|link| link.to));
            }
        }
        false
    }

    /// Gives nodes without a place one in the order of the links, from the left to the right.
    fn place_nodes(&mut self) {
        let mut columns: HashMap<NodeId, u16> = self.nodes.iter().map(|node| (node.id, 0)).collect();
        // There are no circles, so the longest way has fewer links than there are nodes.
        for _ in 0..self.nodes.len() {
            let mut is_done = true;
            for link in &self.links {
                let after = columns.get(&link.from).map_or(0, |column| column + 1);
                if let Some(column) = columns.get_mut(&link.to).filter(|column| **column < after) {
                    *column = after;
                    is_done = false;
                }
            }
            if is_done {
                break;
            }
        }
        let mut rows: HashMap<u16, u16> = HashMap::new();
        for node in &mut self.nodes {
            let column = columns.get(&node.id).copied().unwrap_or_default();
            let row = rows.entry(column).or_default();
            if !(node.x.is_finite() && node.y.is_finite()) {
                (node.x, node.y) = (f32::from(column) * COLUMN, f32::from(*row) * ROW);
            }
            *row += 1;
            node.x = node.x.clamp(-FARTHEST, FARTHEST);
            node.y = node.y.clamp(-FARTHEST, FARTHEST);
        }
    }

    /// Makes a graph from a file usable: unknown parameters and impossible links go, missing parameters and places
    /// come.
    pub(crate) fn repair(&mut self) {
        let mut seen = HashSet::new();
        self.nodes.retain(|node| seen.insert(node.id));
        self.nodes.truncate(MOST_NODES);
        self.links.truncate(MOST_LINKS);
        for node in &mut self.nodes {
            let mut old = std::mem::take(&mut node.values);
            for spec in node.kind.params() {
                let mut value = old.remove(&spec.param).unwrap_or_else(|| spec.default.into());
                if !value.constant.is_finite() {
                    value.constant = spec.default;
                }
                value.repair();
                node.values.insert(spec.param, value);
            }
        }
        for link in std::mem::take(&mut self.links) {
            // Links that do not fit are left out.
            let _ = self.connect(link);
        }
        self.place_nodes();
        let last = self.nodes.iter().map(|node| node.id.0).max();
        self.next = self.next.max(last.map_or(0, |last| last.saturating_add(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fitting_ports_can_be_connected() {
        let mut graph = Graph::default();
        let shape = graph.add(NodeKind::Shape, 0.0, 0.0);
        let noise = graph.add(NodeKind::Noise, 0.0, 0.0);
        let other = graph.add(NodeKind::Noise, 0.0, 0.0);
        let render = graph.add(NodeKind::Render, 0.0, 0.0);
        let link = |from, to| Link { from, to, input: 0 };
        assert_eq!(graph.connect(link(shape, render)), Err(LinkError::WrongType));
        assert_eq!(graph.connect(link(render, shape)), Err(LinkError::Missing));
        assert_eq!(graph.connect(link(noise, noise)), Err(LinkError::Circle));
        assert_eq!(graph.connect(link(noise, other)), Ok(()));
        assert_eq!(graph.connect(link(other, noise)), Err(LinkError::Circle));
        assert_eq!(graph.connect(link(shape, other)), Ok(()));
        assert_eq!(
            graph.links(),
            [link(shape, other)],
            "an input for one link has only one"
        );
        graph.remove(shape);
        assert_eq!(graph.links(), []);
        assert!(
            graph.add(NodeKind::Shape, 0.0, 0.0) > render,
            "numbers are not used again"
        );
    }
}
