use std::fmt::Write as _;

use effectcore_core::{Interpolation, Key, Node, NodeId, Param, ParamSpec, Value};
use wui::{
    App, ClickEvent, Color, Context, CursorStyle, Div, DragEvent, DragPhase, InteractiveElement as _,
    LayoutStyled as _, ParentElement as _, Point, Rect, Role, Styled as _, canvas, div, text,
};

use super::inspector::with_unit;
use super::{Editor, Step};
use crate::theme::{self, Lines};

const LABELS: f32 = 190.0;
const RULER: f32 = 26.0;
const ROW: f32 = 26.0;
/// Room beside the first and the last frame.
const SIDE: f32 = 12.0;
/// Half of the size of a key.
const KEY: f32 = 5.0;
/// How far from a key the mouse still takes hold of it.
const REACH: f32 = 8.0;
/// Most numbers on the ruler.
const MOST_NUMBERS: u32 = 12;

/// A parameter with keys.
pub(super) type Track = (NodeId, Param);

/// What the timeline shows.
#[derive(Debug, Default)]
pub(super) struct TimelineView {
    pub(super) shows_curve: bool,
    pub(super) track: Option<Track>,
    /// Frame of the selected key of the track.
    pub(super) key: Option<u32>,
    drag: Option<Drag>,
    /// The values that fit into the curve, kept while something is dragged.
    range: Option<(f32, f32)>,
}

/// What the mouse holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drag {
    Playhead,
    Key,
    Before,
    After,
}

/// Where frames and values are in an area.
#[derive(Debug, Clone, Copy)]
struct Axes {
    area: Rect,
    last: f32,
    range: (f32, f32),
}

impl Axes {
    fn new(area: Rect, last: u32, range: (f32, f32)) -> Self {
        Self {
            area,
            last: last.max(1) as f32,
            range,
        }
    }

    fn x(&self, frame: f32) -> f32 {
        self.area.x + SIDE + frame / self.last * (self.area.width - 2.0 * SIDE)
    }

    fn y(&self, value: f32) -> f32 {
        let share = (value - self.range.0) / (self.range.1 - self.range.0);
        self.area.bottom() - share * self.area.height
    }

    fn time(&self, x: f32) -> f32 {
        (x - self.area.x - SIDE) / (self.area.width - 2.0 * SIDE).max(1.0) * self.last
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 0 and the last frame"
    )]
    fn frame(&self, x: f32) -> u32 {
        self.time(x).round().clamp(0.0, self.last) as u32
    }

    fn value(&self, y: f32) -> f32 {
        self.range.0 + (self.area.bottom() - y) / self.area.height.max(1.0) * (self.range.1 - self.range.0)
    }

    fn place(&self, key: &Key) -> Point {
        Point::new(self.x(key.frame as f32), self.y(key.value))
    }

    /// Ends of the handles that the curve uses.
    fn handles(&self, value: &Value, frame: u32) -> (Option<Point>, Option<Point>) {
        let keys = value.keys();
        let Some(index) = keys.iter().position(|key| key.frame == frame) else {
            return (None, None);
        };
        let key = &keys[index];
        let end = |handle: effectcore_core::Handle| {
            Point::new(
                self.x(key.frame as f32 + handle.frames),
                self.y(key.value + handle.value),
            )
        };
        let bends = |key: Option<&Key>| key.is_some_and(|key| key.interpolation == Interpolation::Bezier);
        let before = bends(index.checked_sub(1).and_then(|before| keys.get(before)));
        let after = bends(Some(key)) && index + 1 < keys.len();
        (before.then(|| end(key.before)), after.then(|| end(key.after)))
    }
}

impl Editor {
    /// Parameters with keys, in the order of the nodes.
    fn tracks(&self) -> impl Iterator<Item = (&Node, &'static ParamSpec, &Value)> {
        self.project.graph.nodes().iter().flat_map(|node| {
            let specs = node.kind.params().iter();
            specs.filter_map(move |spec| {
                let value = node.value(spec.param)?;
                (!value.keys().is_empty()).then_some((node, spec, value))
            })
        })
    }

    /// The selected track, as long as it has keys.
    fn track(&self) -> Option<(&Node, &'static ParamSpec, &Value)> {
        let track = self.timeline.track?;
        self.tracks().find(|(node, spec, _)| (node.id, spec.param) == track)
    }

    pub(super) fn timeline(&self, height: f32, cx: &Context<'_, Self>) -> Div {
        let content = if self.timeline.shows_curve {
            self.curve(cx)
        } else {
            self.keys(cx)
        };
        div()
            .flex_col()
            .no_shrink()
            .h(height)
            .border_t(1.0)
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .child(self.transport(cx))
            .child(self.ruler(cx))
            .child(content)
    }

    /// Numbers of the frames, and below them what the engine remembers.
    fn ruler(&self, cx: &Context<'_, Self>) -> Div {
        let (last, playhead) = (self.last_frame(), self.frame());
        let ready = (self.header.ready_from, self.header.ready_to.min(last + 1));
        let step = [1, 2, 5, 10, 20, 30, 50, 100]
            .into_iter()
            .find(|step| last / step <= MOST_NUMBERS)
            .unwrap_or(200);
        let marks = canvas(move |area, cx| {
            let axes = Axes::new(area, last, (0.0, 1.0));
            let scene = cx.scene();
            for frame in (0..=last).step_by(step as usize) {
                let mark = Rect::new(axes.x(frame as f32), area.y + 4.0, 1.0, 14.0);
                scene.fill(mark, theme::BORDER_STRONG, 0.0);
            }
            if ready.1 > ready.0 {
                let (from, to) = (axes.x(ready.0 as f32), axes.x((ready.1 - 1) as f32));
                let bar = Rect::new(from, area.bottom() - 4.0, (to - from).max(3.0), 3.0);
                scene.fill(bar, theme::GOOD.opacity(0.75), 1.5);
            }
            paint_playhead(&axes, playhead, true, cx);
        });
        let mut numbers = div().absolute().left(SIDE).right(SIDE).top(3.0).h(16.0);
        for frame in (0..=last).step_by(step as usize) {
            // As wide as the way to the frame, so its end is where the number belongs.
            numbers = numbers.child(
                div()
                    .absolute()
                    .left(0.0)
                    .w_relative(frame as f32 / last.max(1) as f32)
                    .flex()
                    .justify_end()
                    .child(div().w(0.0).pl(4.0).no_wrap().child(text(frame.to_string()))),
            );
        }
        let track = div()
            .id("ruler")
            .role(Role::Slider, "Linijka klatek")
            .flex_1()
            .min_w(0.0)
            .h_full()
            .overflow_hidden()
            .cursor(CursorStyle::Pointer)
            .text_size(10.0)
            .text_color(theme::MUTED)
            .on_drag(cx.listener(|this, event: &DragEvent, cx| {
                let axes = Axes::new(event.bounds, this.last_frame(), (0.0, 1.0));
                this.scrub(axes.frame(event.position.x), cx);
            }))
            .child(numbers)
            .child(marks);
        div()
            .flex()
            .no_shrink()
            .h(RULER)
            .border_t(1.0)
            .border_b(1.0)
            .border_color(theme::BORDER)
            .bg(theme::CANVAS)
            .child(
                div()
                    .flex()
                    .items_center()
                    .no_shrink()
                    .w(LABELS)
                    .h_full()
                    .pl(12.0)
                    .pr(4.0)
                    .border_r(1.0)
                    .border_color(theme::BORDER)
                    .text_size(11.0)
                    .text_color(theme::MUTED)
                    .child(div().flex_1().no_wrap().child(text(self.memory_label())))
                    .child(
                        theme::icon_button("length-less", "Skróć o 10 klatek", self.icons.minus.as_ref())
                            .size(22.0)
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.change_length(false, cx))),
                    )
                    .child(
                        theme::icon_button("length-more", "Wydłuż o 10 klatek", self.icons.plus.as_ref())
                            .size(22.0)
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.change_length(true, cx))),
                    ),
            )
            .child(track)
    }

    fn memory_label(&self) -> String {
        let frames = self.project.timeline.frames;
        format!("w pamięci {} z {frames}", self.header.ready_to.min(frames))
    }

    /// A line for every parameter with keys.
    fn keys(&self, cx: &Context<'_, Self>) -> Div {
        let mut rows = div().id("tracks").flex_col().flex_1().min_h(0.0).scroll_y();
        let mut is_empty = true;
        for (index, (node, spec, value)) in self.tracks().enumerate() {
            is_empty = false;
            let track = (node.id, spec.param);
            let is_chosen = self.timeline.track == Some(track);
            let name = format!("{} · {}", node.kind.label(), spec.label);
            let label = theme::track_label(
                ("track-label", index),
                name.clone(),
                theme::node_color(node.kind),
                is_chosen,
            )
            .w(LABELS)
            .on_click(cx.listener(move |this, _: &ClickEvent, cx| this.select_track(track, cx)));
            let (last, playhead) = (self.last_frame(), self.frame());
            let selected = self.timeline.key.filter(|_| is_chosen);
            let keys: Vec<Key> = value.keys().to_vec();
            let diamond = self.icons.diamond.clone();
            let marks = canvas(move |area, cx| {
                let axes = Axes::new(area, last, (0.0, 1.0));
                let middle = area.center().y;
                if let [first, .., end] = keys.as_slice() {
                    let (from, to) = (axes.x(first.frame as f32), axes.x(end.frame as f32));
                    cx.scene()
                        .fill(Rect::new(from, middle - 1.0, to - from, 2.0), theme::BORDER_STRONG, 1.0);
                }
                paint_playhead(&axes, playhead, false, cx);
                if let Some(diamond) = &diamond {
                    for key in &keys {
                        let origin = Point::new(axes.x(key.frame as f32) - KEY, middle - KEY);
                        let color = key_color(selected == Some(key.frame));
                        cx.scene().shape(diamond, origin, KEY / 5.0, color);
                    }
                }
            });
            rows = rows.child(
                div()
                    .flex()
                    .no_shrink()
                    .h(ROW)
                    .border_b(1.0)
                    .border_color(theme::BORDER)
                    .child(label)
                    .child(
                        div()
                            .id(("track", index))
                            .role(Role::Slider, format!("Ścieżka: {name}"))
                            .flex_1()
                            .min_w(0.0)
                            .h_full()
                            .overflow_hidden()
                            .on_drag(cx.listener(move |this, event: &DragEvent, cx| this.on_track(track, event, cx)))
                            .child(marks),
                    ),
            );
        }
        if is_empty {
            return hint("Żaden parametr nie ma kluczy. Kliknij romb obok parametru po prawej, żeby dodać pierwszy.");
        }
        rows
    }

    /// The curve of the selected track.
    fn curve(&self, cx: &Context<'_, Self>) -> Div {
        let Some((node, spec, value)) = self.track() else {
            return hint("Wybierz ścieżkę w widoku „Klucze”, żeby zobaczyć jej krzywą.");
        };
        let range = self.timeline.range.unwrap_or_else(|| self.curve_range(spec, value));
        let (last, playhead, selected) = (self.last_frame(), self.frame(), self.timeline.key);
        let (value, lines, diamond) = (value.clone(), self.lines.clone(), self.icons.diamond.clone());
        let color = theme::node_color(node.kind);
        let label = move |value: f32| {
            div()
                .text_size(11.0)
                .text_color(theme::MUTED)
                .child(text(with_unit(value, spec)))
        };
        let picture = canvas(move |area, cx| {
            let axes = Axes::new(area, last, range);
            for part in 1..4 {
                let y = area.y + area.height * part as f32 / 4.0;
                cx.scene()
                    .fill(Rect::new(area.x, y, area.width, 1.0), theme::BORDER, 0.0);
            }
            paint_playhead(&axes, playhead, false, cx);
            paint_curve(&axes, &value, color, &lines, cx);
            if let Some(key) = selected.and_then(|frame| value.key(frame)) {
                let (before, after) = axes.handles(&value, key.frame);
                for end in [before, after].into_iter().flatten() {
                    paint_line(axes.place(key), end, theme::MUTED, &lines, cx);
                    cx.scene()
                        .fill(Rect::new(end.x - 4.0, end.y - 4.0, 8.0, 8.0), theme::TEXT, 4.0);
                }
            }
            if let Some(diamond) = &diamond {
                for key in value.keys() {
                    let place = axes.place(key);
                    let origin = Point::new(place.x - KEY, place.y - KEY);
                    cx.scene()
                        .shape(diamond, origin, KEY / 5.0, key_color(selected == Some(key.frame)));
                }
            }
        });
        let name = format!("{} · {}", node.kind.label(), spec.label);
        div()
            .flex()
            .flex_1()
            .min_h(0.0)
            .child(
                div()
                    .flex_col()
                    .justify_between()
                    .no_shrink()
                    .w(LABELS)
                    .h_full()
                    .px(12.0)
                    .py(6.0)
                    .border_r(1.0)
                    .border_color(theme::BORDER)
                    .child(label(range.1))
                    .child(div().wrap_text().child(text(name)))
                    .child(label(range.0)),
            )
            .child(
                div()
                    .id("curve")
                    .role(Role::Slider, "Krzywa")
                    .flex_1()
                    .min_w(0.0)
                    .h_full()
                    .overflow_hidden()
                    .bg(theme::CANVAS)
                    .on_drag(cx.listener(|this, event: &DragEvent, cx| this.on_curve(event, cx)))
                    .child(picture),
            )
    }

    /// Smallest and largest value to show, with some room around the curve.
    fn curve_range(&self, spec: &ParamSpec, value: &Value) -> (f32, f32) {
        let mut range = (f32::MAX, f32::MIN);
        let mut include = |number: f32| range = (range.0.min(number), range.1.max(number));
        for frame in 0..=self.last_frame() {
            include(value.at(frame as f32));
        }
        for key in value.keys() {
            include(key.value);
            include(key.value + key.before.value);
            include(key.value + key.after.value);
        }
        let room = ((range.1 - range.0) * 0.15).max((spec.max - spec.min) * 0.03);
        (range.0 - room, range.1 + room)
    }

    fn select_track(&mut self, track: Track, cx: &mut Context<'_, Self>) {
        if self.timeline.track != Some(track) {
            self.timeline.key = None;
        }
        self.timeline.track = Some(track);
        self.graph.is_active = false;
        self.selected = Some(track.0);
        cx.notify();
    }

    fn on_track(&mut self, track: Track, event: &DragEvent, cx: &mut Context<'_, Self>) {
        let axes = Axes::new(event.bounds, self.last_frame(), (0.0, 1.0));
        if event.phase == DragPhase::Start {
            self.select_track(track, cx);
            let distance = |key: &Key| (axes.x(key.frame as f32) - event.position.x).abs();
            let key = self.key_near(distance);
            self.take(key, event, &axes, cx);
        }
        self.drag(event, &axes, cx);
    }

    fn on_curve(&mut self, event: &DragEvent, cx: &mut Context<'_, Self>) {
        let Some((_, spec, value)) = self.track() else { return };
        let range = self.timeline.range.unwrap_or_else(|| self.curve_range(spec, value));
        let axes = Axes::new(event.bounds, self.last_frame(), range);
        if event.phase == DragPhase::Start {
            let is_near = |end: Option<Point>| end.is_some_and(|end| end.distance(event.position) < REACH);
            let (before, after) = self
                .timeline
                .key
                .map_or((None, None), |frame| axes.handles(value, frame));
            let handle = match (is_near(after), is_near(before)) {
                (true, _) => Some(Drag::After),
                (_, true) => Some(Drag::Before),
                _ => None,
            };
            let key = self.key_near(|key| axes.place(key).distance(event.position));
            self.graph.is_active = false;
            // The range stays as it is, or the curve would run away from the mouse.
            self.timeline.range = Some(range);
            if handle.is_some() {
                self.timeline.drag = handle;
            } else {
                self.take(key, event, &axes, cx);
            }
        }
        self.drag(event, &axes, cx);
    }

    /// The nearest key of the selected track that the mouse can take hold of.
    fn key_near(&self, distance: impl Fn(&Key) -> f32) -> Option<u32> {
        let (_, _, value) = self.track()?;
        let key = value.keys().iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        (distance(key) < REACH).then_some(key.frame)
    }

    /// Starts to move a key, or the playhead where there is none. A double click makes a key.
    fn take(&mut self, key: Option<u32>, event: &DragEvent, axes: &Axes, cx: &mut Context<'_, Self>) {
        let mut key = key;
        if key.is_none() && event.click_count == 2 {
            let frame = axes.frame(event.position.x);
            if let Some(track) = self.timeline.track {
                self.add_key(track, frame, cx);
                key = Some(frame);
            }
        }
        self.timeline.key = key;
        self.timeline.drag = Some(if key.is_some() { Drag::Key } else { Drag::Playhead });
        cx.notify();
    }

    fn drag(&mut self, event: &DragEvent, axes: &Axes, cx: &mut Context<'_, Self>) {
        let has_moved = event.start.distance(event.position) > 2.0;
        match self.timeline.drag {
            Some(Drag::Playhead) => self.scrub(axes.frame(event.position.x), cx),
            Some(held) if has_moved => self.drag_key(held, event.position, axes, cx),
            _ => {}
        }
        if event.phase == DragPhase::End {
            self.timeline.drag = None;
            self.timeline.range = None;
            self.history.finish();
            cx.notify();
        }
    }

    fn drag_key(&mut self, held: Drag, position: Point, axes: &Axes, cx: &mut Context<'_, Self>) {
        let (Some(track), Some(frame)) = (self.timeline.track, self.timeline.key) else {
            return;
        };
        let Some((_, spec, _)) = self.track() else { return };
        let is_curve = self.timeline.shows_curve;
        let number = axes.value(position.y).clamp(spec.min, spec.max);
        let mut place = frame;
        self.edit_value(
            Some(Step::Key),
            track,
            |value| {
                if held == Drag::Key {
                    place = value.move_key(frame, axes.frame(position.x)).unwrap_or(frame);
                }
                let Some(mut key) = value.key(place).copied() else {
                    return;
                };
                let handle = effectcore_core::Handle {
                    frames: axes.time(position.x) - place as f32,
                    value: axes.value(position.y) - key.value,
                };
                match held {
                    Drag::Key if is_curve => key.value = number,
                    Drag::Before => {
                        key.before = handle;
                        key.before.frames = handle.frames.min(0.0);
                    }
                    Drag::After => {
                        key.after = handle;
                        key.after.frames = handle.frames.max(0.0);
                    }
                    Drag::Key | Drag::Playhead => {}
                }
                value.set_key(key);
            },
            cx,
        );
        self.timeline.key = Some(place);
    }

    /// Adds a key with the value the parameter has there anyway.
    fn add_key(&mut self, track: Track, frame: u32, cx: &mut Context<'_, Self>) {
        self.edit_value(
            None,
            track,
            |value| {
                let number = value.at(frame as f32);
                value.set_at(frame, number);
                if value.key(frame).is_none() {
                    value.set_key(Key::new(frame, number, Interpolation::default()));
                }
            },
            cx,
        );
    }

    /// Adds a key at the playhead, or removes the one there.
    pub(super) fn toggle_key(&mut self, track: Track, cx: &mut Context<'_, Self>) {
        let frame = self.frame();
        self.select_track(track, cx);
        let value = self.project.graph.node(track.0).and_then(|node| node.value(track.1));
        if value.is_some_and(|value| value.key(frame).is_some()) {
            self.timeline.key = Some(frame);
            self.delete_key(cx);
        } else {
            self.add_key(track, frame, cx);
            self.timeline.key = Some(frame);
        }
    }

    pub(super) fn delete_key(&mut self, cx: &mut Context<'_, Self>) {
        if let (Some(track), Some(frame)) = (self.timeline.track, self.timeline.key.take()) {
            let remove = |value: &mut Value| {
                value.remove_key(frame);
            };
            self.edit_value(None, track, remove, cx);
        }
    }
}

fn hint(label: &'static str) -> Div {
    div()
        .flex()
        .flex_1()
        .min_h(0.0)
        .items_center()
        .justify_center()
        .px(16.0)
        .text_color(theme::MUTED)
        .child(div().wrap_text().text_center().child(text(label)))
}

fn key_color(is_selected: bool) -> Color {
    if is_selected { theme::BUSY } else { theme::TEXT }
}

fn paint_playhead(axes: &Axes, frame: u32, has_head: bool, cx: &mut App) {
    let x = axes.x(frame as f32);
    let area = axes.area;
    cx.scene()
        .fill(Rect::new(x - 0.5, area.y, 1.5, area.height), theme::ACCENT, 0.0);
    if has_head {
        cx.scene()
            .fill(Rect::new(x - 4.5, area.y, 9.5, 8.0), theme::ACCENT, 2.0);
    }
}

fn paint_line(from: Point, to: Point, color: Color, lines: &Lines, cx: &mut App) {
    let path = format!("M{:.1} {:.1}L{:.1} {:.1}", from.x, from.y, to.x, to.y);
    lines.paint(path, Point::default(), 1.0, color, cx);
}

/// A point for every second pixel; steps stay steps because every key adds the points around it.
fn paint_curve(axes: &Axes, value: &Value, color: Color, lines: &Lines, cx: &mut App) {
    let area = axes.area;
    let mut times = Vec::new();
    let mut x = area.x;
    while x < area.right() {
        times.push(axes.time(x));
        x += 2.0;
    }
    for key in value.keys() {
        times.extend([key.frame as f32 - 0.001, key.frame as f32]);
    }
    times.sort_by(f32::total_cmp);
    let mut path = String::with_capacity(times.len() * 14);
    for (index, time) in times.into_iter().enumerate() {
        let command = if index == 0 { 'M' } else { 'L' };
        // Writing into a string cannot fail.
        let _ = write!(path, "{command}{:.1} {:.1}", axes.x(time), axes.y(value.at(time)));
    }
    lines.paint(path, Point::default(), 2.0, color, cx);
}
