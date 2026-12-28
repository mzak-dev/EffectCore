//! Looks at single frames of movements, and checks that everything comes to rest.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use wui::scene::{Primitive, Scene};
use wui::{
    Color, Context, Div, Harness, InteractiveElement, IntoElement, LayoutStyled, Modifiers, Motion, Overlay,
    ParentElement, Point, Rect, Render, Role, Size, Styled, div,
};

const BUBBLE: Color = Color::hex(0xff0000);
const PANEL: Color = Color::hex(0x00ff00);
const FRAME: Duration = Duration::from_millis(16);

/// The boxes of a color, found by its hue, and their opacity.
fn boxes(scene: &Scene, color: Color) -> Vec<(Rect, f32)> {
    let same = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let quads = scene.primitives().iter().filter_map(|(_, primitive)| match primitive {
        Primitive::Quad(quad) => Some(quad),
        _ => None,
    });
    quads
        .filter(|quad| {
            let background = quad.background;
            same(background.r, color.r) && same(background.g, color.g) && same(background.b, color.b)
        })
        .map(|quad| (quad.rect, quad.background.a))
        .collect()
}

fn bubble(harness: &Harness) -> Option<(Rect, f32)> {
    boxes(harness.scene(), BUBBLE).first().copied()
}

struct Root<F>(F);

impl<F: Fn() -> Div + 'static> Render for Root<F> {
    fn render(&mut self, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        (self.0)()
    }
}

fn window(root: impl Fn() -> Div + 'static) -> Harness {
    let mut harness = Harness::new(Size::new(600.0, 300.0), 2.0);
    let root = harness.cx.new_entity(|_| Root(root));
    harness.cx.set_root(root);
    harness.settle();
    harness
}

fn place(name: &'static str, left: f32, width: f32) -> Div {
    div()
        .id(name)
        .role(Role::Button, name)
        .absolute()
        .left(left)
        .top(20.0)
        .w(40.0)
        .h(20.0)
        .tooltip(move |_| div().w(width).h(20.0).bg(BUBBLE))
}

/// Two elements with a gap between them, and one far below without a tooltip.
fn places() -> Harness {
    window(|| {
        div()
            .size_full()
            .child(place("First", 100.0, 60.0))
            .child(place("Second", 160.0, 120.0))
    })
}

const FIRST: Point = Point::new(120.0, 30.0);
const BETWEEN: Point = Point::new(150.0, 30.0);
const SECOND: Point = Point::new(180.0, 30.0);
const OUTSIDE: Point = Point::new(400.0, 250.0);

#[test]
fn a_tooltip_glides_to_the_next_element() {
    let mut harness = places();
    harness.hover(FIRST);
    harness.wait(Duration::from_millis(400));
    assert!(bubble(&harness).is_none(), "too early");
    harness.wait(Duration::from_millis(400));
    let first = Rect::new(90.0, 46.0, 60.0, 20.0);
    assert_eq!(bubble(&harness), Some((first, 1.0)));

    // It stays on the way through the gap.
    harness.cx.mouse_move(BETWEEN, Modifiers::default());
    harness.step(FRAME);
    harness.step(FRAME * 3);
    assert_eq!(bubble(&harness), Some((first, 1.0)));

    let second = Rect::new(120.0, 46.0, 120.0, 20.0);
    harness.cx.mouse_move(SECOND, Modifiers::default());
    let mut last = first;
    harness.step(FRAME);
    for _ in 0..8 {
        harness.step(FRAME);
        let (now, opacity) = bubble(&harness).expect("the bubble never disappears");
        assert!((opacity - 1.0).abs() < 1e-3);
        assert!(now.x > last.x && now.width > last.width && now.x < second.x, "{now:?}");
        assert_eq!(boxes(harness.scene(), BUBBLE).len(), 1);
        last = now;
    }
    harness.settle();
    assert_eq!(bubble(&harness), Some((second, 1.0)));
}

#[test]
fn a_tooltip_leaves_with_the_mouse_and_comes_back_at_once() {
    let mut harness = places();
    harness.hover(FIRST);
    harness.wait(Duration::from_millis(800));
    harness.hover(OUTSIDE);
    harness.step(Duration::from_millis(160));
    harness.step(Duration::from_millis(45));
    let (_, opacity) = bubble(&harness).expect("fades");
    assert!(opacity > 0.1 && opacity < 0.9, "{opacity}");
    harness.settle();
    assert!(bubble(&harness).is_none());

    // Someone who is reading tooltips does not wait again.
    harness.hover(SECOND);
    assert!(bubble(&harness).is_some());
    harness.hover(OUTSIDE);
    harness.wait(Duration::from_secs(2));
    harness.hover(FIRST);
    assert!(bubble(&harness).is_none());
}

#[test]
fn a_press_closes_the_tooltip() {
    let mut harness = places();
    harness.hover(FIRST);
    harness.wait(Duration::from_millis(800));
    harness.click_at(FIRST);
    assert!(bubble(&harness).is_none());
}

#[test]
fn overlays_leave_a_picture_that_fades() {
    let open = Rc::new(Cell::new(false));
    let is_open = Rc::clone(&open);
    let mut harness = window(move || {
        let overlay = is_open
            .get()
            .then(|| Overlay::new(div().role(Role::Dialog, "Panel").size(100.0).bg(PANEL)));
        div().child(div().w(50.0).h(20.0).maybe_overlay(overlay))
    });
    open.set(true);
    harness.cx.refresh();
    harness.step(FRAME);
    harness.step(FRAME * 2);
    let (rect, opacity) = boxes(harness.scene(), PANEL)[0];
    assert!(opacity > 0.0 && opacity < 1.0 && rect.width < 100.0 && rect.width > 95.0);
    // Where it is does not depend on how it is painted.
    assert_eq!(harness.bounds("Panel").map(|bounds| bounds.width), Some(100.0));
    harness.settle();
    assert_eq!(
        boxes(harness.scene(), PANEL),
        [(Rect::new(8.0, 24.0, 100.0, 100.0), 1.0)]
    );

    open.set(false);
    harness.cx.refresh();
    harness.step(FRAME);
    harness.step(FRAME * 2);
    let (_, opacity) = boxes(harness.scene(), PANEL)[0];
    assert!(opacity > 0.0 && opacity < 1.0);
    assert!(harness.find("Panel").is_none(), "only a picture");
    harness.settle();
    assert_eq!(boxes(harness.scene(), PANEL), []);
    assert!(!harness.cx.needs_frame());
}

#[test]
fn the_box_behind_a_choice_glides() {
    let chosen = Rc::new(Cell::new(0));
    let current = Rc::clone(&chosen);
    let mut harness = window(move || {
        div()
            .flex()
            .child(div().w(50.0).h(20.0))
            .child(div().w(80.0).h(20.0))
            .indicator(Some(current.get()), |s| s.bg(PANEL))
    });
    assert_eq!(boxes(harness.scene(), PANEL), [(Rect::new(0.0, 0.0, 50.0, 20.0), 1.0)]);
    chosen.set(1);
    harness.cx.refresh();
    harness.step(FRAME);
    harness.step(FRAME * 2);
    let (rect, _) = boxes(harness.scene(), PANEL)[0];
    assert!(rect.x > 0.0 && rect.x < 50.0 && rect.width > 50.0 && rect.width < 80.0);
    harness.settle();
    assert_eq!(boxes(harness.scene(), PANEL), [(Rect::new(50.0, 0.0, 80.0, 20.0), 1.0)]);
}

#[test]
fn nothing_moves_for_those_who_do_not_want_it() {
    let mut harness = places();
    harness.cx.set_reduced_motion(true);
    harness.hover(FIRST);
    harness.wait(Duration::from_millis(800));
    harness.cx.mouse_move(SECOND, Modifiers::default());
    harness.step(FRAME);
    let (rect, _) = bubble(&harness).expect("shown");
    assert_eq!(rect, Rect::new(120.0, 46.0, 120.0, 20.0));
}

#[test]
fn elements_that_disappear_can_slide_away() {
    let shown = Rc::new(Cell::new(true));
    let is_shown = Rc::clone(&shown);
    let mut harness = window(move || {
        let message = is_shown.get().then(|| {
            div()
                .id("message")
                .size(20.0)
                .bg(PANEL)
                .motion(Motion::slide(Point::new(30.0, 0.0)))
        });
        div().children(message)
    });
    shown.set(false);
    harness.cx.refresh();
    harness.step(FRAME);
    harness.step(FRAME * 4);
    let (rect, opacity) = boxes(harness.scene(), PANEL)[0];
    assert!(rect.x > 1.0 && rect.x < 30.0 && opacity < 1.0);
    harness.settle();
    assert_eq!(boxes(harness.scene(), PANEL), []);
}

#[test]
fn elements_glide_when_others_make_place() {
    let is_first_shown = Rc::new(Cell::new(true));
    let shown = Rc::clone(&is_first_shown);
    let mut harness = window(move || {
        let first = shown.get().then(|| div().size(40.0));
        let second = div().id("second").size(20.0).bg(PANEL).glide(200);
        div().flex_col().children(first).child(second)
    });
    is_first_shown.set(false);
    harness.cx.refresh();
    harness.step(FRAME);
    assert!((boxes(harness.scene(), PANEL)[0].0.y - 40.0).abs() < 0.01, "no jump");
    harness.step(FRAME * 3);
    let (rect, _) = boxes(harness.scene(), PANEL)[0];
    assert!(rect.y > 0.0 && rect.y < 40.0);
    harness.settle();
    assert_eq!(boxes(harness.scene(), PANEL), [(Rect::new(0.0, 0.0, 20.0, 20.0), 1.0)]);
}
