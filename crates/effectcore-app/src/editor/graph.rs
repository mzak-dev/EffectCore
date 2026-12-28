use effectcore_core::{Graph, Link, Node, NodeId, NodeKind, PortType};
use wui::scene::{DotGrid, Primitive};
use wui::{
    App, ClickEvent, Context, Div, DragEvent, DragPhase, Entity, InteractiveElement as _, LayoutStyled as _, Menu,
    MenuDismissed, MenuItem, Overlay, ParentElement as _, Placement, Point, Rect, Role, ScrollEvent, Styled as _,
    canvas, div, text,
};

use super::{Editor, Step};
use crate::theme::{self, Lines};

const NODE_WIDTH: f32 = 160.0;
const HEADER: f32 = 28.0;
const PORT_ROW: f32 = 20.0;
const PORT: f32 = 5.0;
/// How close the mouse has to be to a port or a link, in pixels.
const REACH: f32 = 12.0;
/// How close a new link has to come to a port that fits.
const SNAP: f32 = 24.0;
const LINK_REACH: f32 = 6.0;
const LEAST_ZOOM: f32 = 0.15;
const MOST_ZOOM: f32 = 2.0;
const ZOOM_PER_PIXEL: f32 = 0.002;
const DOTS: f32 = 24.0;
/// Free space around the nodes when all of them are shown.
const MARGIN: f32 = 24.0;

/// The place where a link starts or ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Port {
    Output(NodeId),
    Input(NodeId, usize),
}

/// What the mouse moves.
#[derive(Debug, Clone, Copy)]
enum Drag {
    View,
    /// The place inside of the node where the mouse holds it.
    Node(NodeId, Point),
    Link {
        /// The end that stays.
        fixed: Port,
        /// The link that was taken off a port.
        old: Option<Link>,
        /// The other end, as a place in the graph.
        end: Point,
    },
}

/// What part of the graph is seen, and what is done with it.
#[derive(Debug)]
pub(super) struct GraphView {
    pan: Point,
    zoom: f32,
    /// Where the graph was painted last.
    area: Rect,
    /// Whether the next picture shows all nodes.
    pub(super) must_fit: bool,
    drag: Option<Drag>,
    link: Option<Link>,
    /// Whether the last thing that was selected is a node or a link, and not a key.
    pub(super) is_active: bool,
    menu: Option<(Entity<Menu>, Placement)>,
}

impl Default for GraphView {
    fn default() -> Self {
        Self {
            pan: Point::default(),
            zoom: 1.0,
            area: Rect::default(),
            must_fit: true,
            drag: None,
            link: None,
            is_active: false,
            menu: None,
        }
    }
}

impl GraphView {
    /// The place in the graph below a place in the window.
    fn place(&self, position: Point) -> Point {
        Point::new(
            (position.x - self.area.x - self.pan.x) / self.zoom,
            (position.y - self.area.y - self.pan.y) / self.zoom,
        )
    }

    /// Shows all nodes, but never larger than they are.
    fn fit(&mut self, graph: &Graph) {
        let all = graph.nodes().iter().map(bounds_of).reduce(|all, node| all.union(&node));
        let Some(all) = all else { return };
        let room = self.area.inflate(-MARGIN);
        self.zoom = (room.width / all.width)
            .min(room.height / all.height)
            .clamp(LEAST_ZOOM, 1.0);
        let center = all.center();
        self.pan = Point::new(
            self.area.width / 2.0 - center.x * self.zoom,
            self.area.height / 2.0 - center.y * self.zoom,
        );
    }

    fn zoom_at(&mut self, position: Point, factor: f32) {
        let place = self.place(position);
        self.zoom = (self.zoom * factor).clamp(LEAST_ZOOM, MOST_ZOOM);
        self.pan = Point::new(
            position.x - self.area.x - place.x * self.zoom,
            position.y - self.area.y - place.y * self.zoom,
        );
    }
}

fn bounds_of(node: &Node) -> Rect {
    let rows = node.kind.inputs().len().max(1) as f32;
    Rect::new(node.x, node.y, NODE_WIDTH, HEADER + rows * PORT_ROW + 8.0)
}

/// The ports of a node with their types and places in the graph.
fn ports_of(node: &Node) -> impl Iterator<Item = (Port, PortType, Point)> {
    let at = |x: f32, row: usize| Point::new(node.x + x, node.y + HEADER + 4.0 + (row as f32 + 0.5) * PORT_ROW);
    let inputs = node.kind.inputs().iter().enumerate();
    let inputs = inputs.map(move |(row, (ty, _))| (Port::Input(node.id, row), *ty, at(0.0, row)));
    let output = node.kind.output();
    inputs.chain(output.map(|ty| (Port::Output(node.id), ty, at(NODE_WIDTH, 0))))
}

fn port_at(graph: &Graph, port: Port) -> Option<(PortType, Point)> {
    let (Port::Output(id) | Port::Input(id, _)) = port;
    let found = ports_of(graph.node(id)?).find(|(other, ..)| *other == port);
    found.map(|(_, ty, place)| (ty, place))
}

fn link_between(a: Port, b: Port) -> Option<Link> {
    match (a, b) {
        (Port::Output(from), Port::Input(to, input)) | (Port::Input(to, input), Port::Output(from)) => {
            Some(Link { from, to, input })
        }
        _ => None,
    }
}

fn fits(graph: &Graph, a: Port, b: Port) -> bool {
    link_between(a, b).is_some_and(|link| graph.check(link).is_ok())
}

/// The nearest port that a new link may end at.
fn target(graph: &Graph, fixed: Port, end: Point, reach: f32) -> Option<(Port, Point)> {
    let ports = graph.nodes().iter().flat_map(ports_of);
    ports
        .filter(|(port, _, place)| place.distance(end) < reach && fits(graph, fixed, *port))
        .min_by(|a, b| a.2.distance(end).total_cmp(&b.2.distance(end)))
        .map(|(port, _, place)| (port, place))
}

/// The four points of the curve between an output and an input.
fn curve(from: Point, to: Point) -> [Point; 4] {
    let reach = ((to.x - from.x).abs() * 0.5).max(30.0);
    [
        from,
        Point::new(from.x + reach, from.y),
        Point::new(to.x - reach, to.y),
        to,
    ]
}

fn on_curve(points: [Point; 4], part: f32) -> Point {
    let rest = 1.0 - part;
    let weights = [
        rest * rest * rest,
        3.0 * rest * rest * part,
        3.0 * rest * part * part,
        part * part * part,
    ];
    let mut place = Point::default();
    for (point, weight) in points.iter().zip(weights) {
        place.x += point.x * weight;
        place.y += point.y * weight;
    }
    place
}

impl Editor {
    /// The nodes and their links on a grid of dots.
    pub(super) fn graph(&self, height: f32, cx: &Context<'_, Self>) -> Div {
        let mut nodes = div().absolute().inset_0();
        for node in self.project.graph.nodes() {
            nodes = nodes.child(self.node(node));
        }
        let menu = self.menu_overlay(true);
        div()
            .id("graph")
            .role(Role::Group, "Graf")
            .no_shrink()
            .w_full()
            .h(height)
            .overflow_hidden()
            .border_t(1.0)
            .border_color(theme::BORDER)
            .bg(theme::CANVAS)
            .on_drag(cx.listener(|this, event: &DragEvent, cx| this.on_graph(event, cx)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, cx| {
                let factor = (event.delta.y * ZOOM_PER_PIXEL).exp();
                this.graph.zoom_at(event.position, factor);
                cx.notify();
            }))
            .on_right_click(cx.listener(|this, event: &ClickEvent, cx| {
                this.open_menu(Placement::At(event.position), cx);
            }))
            .child(self.links(cx))
            .child(nodes)
            .child(div().absolute().right(8.0).top(8.0).child(
                theme::icon_button("graph-fit", "Pokaż wszystkie node'y", self.icons.maximize.as_ref()).on_click(
                    cx.listener(|this, _: &ClickEvent, cx| {
                        this.graph.must_fit = true;
                        cx.notify();
                    }),
                ),
            ))
            .maybe_overlay(menu)
    }

    /// Everything below the nodes: the dots and the links.
    fn links(&self, cx: &Context<'_, Self>) -> wui::Canvas {
        let editor = cx.weak();
        let graph = &self.project.graph;
        let mut curves = Vec::new();
        let old = match self.graph.drag {
            Some(Drag::Link { fixed, old, end }) => {
                if let Some((ty, start)) = port_at(graph, fixed) {
                    let end = target(graph, fixed, end, SNAP / self.graph.zoom).map_or(end, |(_, place)| place);
                    let (from, to) = match fixed {
                        Port::Output(_) => (start, end),
                        Port::Input(..) => (end, start),
                    };
                    curves.push((curve(from, to), theme::port_color(ty), 2.0));
                }
                old
            }
            _ => None,
        };
        for link in graph.links().iter().filter(|link| Some(**link) != old) {
            let ends = (
                port_at(graph, Port::Output(link.from)),
                port_at(graph, Port::Input(link.to, link.input)),
            );
            if let (Some((ty, from)), Some((_, to))) = ends {
                let is_selected = self.graph.link == Some(*link);
                let (color, width) = if is_selected {
                    (theme::TEXT, 3.0)
                } else {
                    (theme::port_color(ty), 2.0)
                };
                curves.push((curve(from, to), color, width));
            }
        }
        let (pan, zoom, lines) = (self.graph.pan, self.graph.zoom, self.lines.clone());
        canvas(move |area, cx| {
            editor.update(cx, |this, cx| {
                this.graph.area = area;
                if std::mem::take(&mut this.graph.must_fit) {
                    this.graph.fit(&this.project.graph);
                    // This picture has the old view; the next one is right.
                    cx.defer(|_, cx| cx.notify());
                }
            });
            let origin = Point::new(area.x + pan.x, area.y + pan.y);
            cx.scene().push(Primitive::DotGrid(DotGrid {
                rect: area,
                origin,
                spacing: DOTS * zoom.max(0.5),
                radius: 1.0,
                color: theme::BORDER_STRONG,
            }));
            for (points, color, width) in curves {
                paint_link(points, origin, zoom, width * zoom.clamp(0.6, 1.4), color, &lines, cx);
            }
        })
    }

    fn node(&self, node: &Node) -> Div {
        let (zoom, pan) = (self.graph.zoom, self.graph.pan);
        let bounds = bounds_of(node);
        let color = theme::node_color(node.kind);
        let is_selected = self.selected == Some(node.id);
        let mut content = div()
            .id(("graph-node", u64::from(node.id.0)))
            .role(Role::Group, format!("Node: {}", node.kind.label()))
            .absolute()
            .left(pan.x + bounds.x * zoom)
            .top(pan.y + bounds.y * zoom)
            .w(bounds.width * zoom)
            .h(bounds.height * zoom)
            .rounded(8.0 * zoom)
            .border(1.0)
            .border_color(if is_selected {
                theme::ACCENT
            } else {
                theme::BORDER_STRONG
            })
            .bg(theme::RAISED)
            .text_size(theme::TEXT_SIZE * zoom)
            .child(
                div()
                    .absolute()
                    .left(0.0)
                    .right(0.0)
                    .top(0.0)
                    .h(HEADER * zoom)
                    .flex()
                    .items_center()
                    .gap(8.0 * zoom)
                    .px(12.0 * zoom)
                    .weight(600)
                    .no_wrap()
                    .child(div().size(8.0 * zoom).no_shrink().rounded(3.0 * zoom).bg(color))
                    .child(text(node.kind.label())),
            );
        for (port, ty, place) in ports_of(node) {
            let (x, y) = ((place.x - node.x) * zoom - 1.0, (place.y - node.y) * zoom - 1.0);
            let label = match port {
                Port::Input(_, row) => node.kind.inputs().get(row).map_or("", |(_, label)| *label),
                Port::Output(_) => theme::port_label(ty),
            };
            let row = div()
                .absolute()
                .left(12.0 * zoom)
                .right(12.0 * zoom)
                .top(y - PORT_ROW * zoom / 2.0)
                .h(PORT_ROW * zoom)
                .flex()
                .items_center()
                .no_wrap()
                .text_size(11.0 * zoom)
                .text_color(theme::MUTED);
            let row = if matches!(port, Port::Output(_)) {
                row.justify_end()
            } else {
                row
            };
            // While a link is drawn, only the ports it may end at stay bright.
            let (size, opacity) = match self.graph.drag {
                Some(Drag::Link { fixed, .. }) if fixed == port => (PORT, 1.0),
                Some(Drag::Link { fixed, .. }) if fits(&self.project.graph, fixed, port) => (PORT * 1.4, 1.0),
                Some(Drag::Link { .. }) => (PORT, 0.25),
                _ => (PORT, 1.0),
            };
            let size = size * zoom;
            content = content.child(row.child(text(label))).child(
                div()
                    .absolute()
                    .left(x - size)
                    .top(y - size)
                    .size(size * 2.0)
                    .rounded(size)
                    .border(1.0)
                    .border_color(theme::CANVAS)
                    .bg(theme::port_color(ty).opacity(opacity)),
            );
        }
        content
    }

    fn on_graph(&mut self, event: &DragEvent, cx: &mut Context<'_, Self>) {
        let place = self.graph.place(event.position);
        if event.phase == DragPhase::Start {
            self.take_in_graph(place);
        }
        match &mut self.graph.drag {
            Some(Drag::View) => {
                self.graph.pan.x += event.delta.x;
                self.graph.pan.y += event.delta.y;
            }
            Some(Drag::Node(id, hold)) if event.start.distance(event.position) > 2.0 => {
                let (id, x, y) = (*id, place.x - hold.x, place.y - hold.y);
                let change = |project: &mut effectcore_core::Project| {
                    if let Some(node) = project.graph.node_mut(id) {
                        (node.x, node.y) = (x.round(), y.round());
                    }
                };
                self.edit(Some(Step::Node(id)), change, cx);
            }
            Some(Drag::Link { end, .. }) => *end = place,
            Some(Drag::Node(..)) | None => {}
        }
        if event.phase == DragPhase::End {
            if let Some(Drag::Link { fixed, old, end }) = self.graph.drag {
                self.drop_link(fixed, old, end, cx);
            }
            self.graph.drag = None;
            self.history.finish();
        }
        cx.notify();
    }

    /// Decides what the mouse takes hold of: a port, a node, a link or the whole graph.
    fn take_in_graph(&mut self, place: Point) {
        let graph = &self.project.graph;
        let reach = REACH / self.graph.zoom;
        self.graph.is_active = true;
        self.graph.link = None;
        self.timeline.key = None;
        let ports = graph.nodes().iter().flat_map(ports_of);
        let port = ports
            .map(|(port, _, at)| (port, at.distance(place)))
            .filter(|(_, distance)| *distance < reach)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((port, _)) = port {
            // A link that ends here comes off, so that it can be put somewhere else.
            let old = match port {
                Port::Input(to, input) => graph
                    .links()
                    .iter()
                    .rfind(|link| (link.to, link.input) == (to, input))
                    .copied(),
                Port::Output(_) => None,
            };
            self.graph.drag = Some(Drag::Link {
                fixed: old.map_or(port, |link| Port::Output(link.from)),
                old,
                end: place,
            });
            return;
        }
        // The last ones are in front.
        let node = graph.nodes().iter().rfind(|node| bounds_of(node).contains(place));
        if let Some(node) = node {
            self.selected = Some(node.id);
            self.graph.drag = Some(Drag::Node(node.id, Point::new(place.x - node.x, place.y - node.y)));
            return;
        }
        let is_near = |link: &&Link| {
            let from = port_at(graph, Port::Output(link.from));
            let to = port_at(graph, Port::Input(link.to, link.input));
            let (Some((_, from)), Some((_, to))) = (from, to) else {
                return false;
            };
            let points = curve(from, to);
            (0_u8..=64)
                .any(|part| on_curve(points, f32::from(part) / 64.0).distance(place) < LINK_REACH / self.graph.zoom)
        };
        self.graph.link = graph.links().iter().find(is_near).copied();
        self.selected = None;
        self.graph.drag = Some(Drag::View);
    }

    /// Connects the ports, or leaves an old link disconnected when there is no port that fits.
    fn drop_link(&mut self, fixed: Port, old: Option<Link>, end: Point, cx: &mut Context<'_, Self>) {
        let target = target(&self.project.graph, fixed, end, SNAP / self.graph.zoom);
        let new = target.and_then(|(port, _)| link_between(fixed, port));
        if new == old {
            return;
        }
        let change = |project: &mut effectcore_core::Project| {
            if let Some(old) = old {
                project.graph.disconnect(old);
            }
            if let Some(new) = new
                && let Err(error) = project.graph.connect(new)
            {
                tracing::error!(%error, "a link that fits was refused");
            }
        };
        self.edit(None, change, cx);
    }

    /// The menu with all kinds of nodes. A node goes to where the menu is, or to the middle of the graph.
    pub(super) fn open_menu(&mut self, placement: Placement, cx: &mut Context<'_, Self>) {
        let position = match placement {
            Placement::At(position) => position,
            _ => self.graph.area.center(),
        };
        let mut place = self.graph.place(position);
        if !matches!(placement, Placement::At(_)) {
            place = Point::new(place.x - NODE_WIDTH / 2.0, place.y - HEADER);
        }
        let mut items = Vec::new();
        for kind in NodeKind::ALL {
            let editor = cx.weak();
            // Only the first of several pictures would be shown.
            let is_used_up = kind == NodeKind::Render && self.project.graph.first(kind).is_some();
            let add = move |cx: &mut App| {
                editor.update(cx, |this, cx| this.add_node(kind, place, cx));
            };
            items.push(MenuItem::new(kind.label(), add).disabled(is_used_up));
        }
        let menu = cx.new_entity(|cx| Menu::new(items, cx));
        cx.subscribe(&menu, |this, _, _: &MenuDismissed, cx| {
            this.graph.menu = None;
            cx.notify();
        });
        self.graph.menu = Some((menu, placement));
        cx.notify();
    }

    /// The open menu, either the one at the mouse or the one below its button.
    pub(super) fn menu_overlay(&self, is_at_mouse: bool) -> Option<Overlay> {
        let (menu, placement) = self.graph.menu.clone()?;
        let closing = menu.clone();
        (matches!(placement, Placement::At(_)) == is_at_mouse).then(|| {
            Overlay::new(menu).placement(placement).on_dismiss(move |cx| {
                closing.update(cx, Menu::dismiss);
            })
        })
    }

    fn add_node(&mut self, kind: NodeKind, place: Point, cx: &mut Context<'_, Self>) {
        let mut place = Point::new(place.x.round(), place.y.round());
        let nodes = self.project.graph.nodes();
        while nodes
            .iter()
            .any(|node| Point::new(node.x, node.y).distance(place) < 10.0)
        {
            place = Point::new(place.x + DOTS, place.y + DOTS);
        }
        let mut id = None;
        self.edit(None, |project| id = Some(project.graph.add(kind, place.x, place.y)), cx);
        self.selected = id;
        self.graph.link = None;
        self.graph.is_active = true;
    }

    /// Deletes what was selected last.
    pub(super) fn delete(&mut self, cx: &mut Context<'_, Self>) {
        if !self.graph.is_active {
            self.delete_key(cx);
        } else if let Some(link) = self.graph.link.take() {
            self.edit(None, |project| project.graph.disconnect(link), cx);
        } else if let Some(id) = self.selected.take() {
            self.edit(None, |project| project.graph.remove(id), cx);
        }
    }
}

/// Paths start at the output, so moving the whole graph draws the same shapes again.
fn paint_link(
    points: [Point; 4],
    origin: Point,
    zoom: f32,
    width: f32,
    color: wui::Color,
    lines: &Lines,
    cx: &mut App,
) {
    let [start, a, b, end] = points;
    let from = |point: Point| ((point.x - start.x) * zoom, (point.y - start.y) * zoom);
    let ((ax, ay), (bx, by), (x, y)) = (from(a), from(b), from(end));
    let path = format!("M0 0C{ax:.1} {ay:.1} {bx:.1} {by:.1} {x:.1} {y:.1}");
    let origin = Point::new(origin.x + start.x * zoom, origin.y + start.y * zoom);
    lines.paint(path, origin, width, color, cx);
}
