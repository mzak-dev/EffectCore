use effectcore_core::Interpolation;
use wui::{
    ClickEvent, Context, Div, InteractiveElement as _, LayoutStyled as _, ParentElement as _, Styled as _, div, text,
};

use super::{Editor, Step};
use crate::theme;

const HEIGHT: f32 = 40.0;
/// By how much a click changes the length.
const LENGTH_STEP: u32 = 10;
const LONGEST: u32 = 600;

const INTERPOLATIONS: [(Interpolation, &str); 4] = [
    (Interpolation::Constant, "Stała"),
    (Interpolation::Linear, "Liniowa"),
    (Interpolation::Smooth, "Gładka"),
    (Interpolation::Bezier, "Beziera"),
];

impl Editor {
    /// Buttons for playing and for the selected key, above the timeline.
    pub(super) fn transport(&self, cx: &Context<'_, Self>) -> Div {
        let icons = &self.icons;
        let (label, icon) = if self.state.is_playing() {
            ("Pauza", &icons.pause)
        } else {
            ("Odtwórz", &icons.play)
        };
        let bar = div()
            .flex()
            .items_center()
            .no_shrink()
            .gap(4.0)
            .h(HEIGHT)
            .px(10.0)
            .bg(theme::SURFACE)
            .child(
                theme::icon_button("play-restart", "Od początku", icons.rewind.as_ref())
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.seek(0, cx))),
            )
            .child(
                theme::icon_button("play-back", "Poprzednia klatka", icons.step_back.as_ref())
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.step(false, cx))),
            )
            .child(
                theme::icon_button("play", label, icon.as_ref())
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.toggle_playing(cx))),
            )
            .child(
                theme::icon_button("play-step", "Następna klatka", icons.step.as_ref())
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.step(true, cx))),
            )
            .child(
                theme::icon_button("play-loop", "Pętla", icons.repeat.as_ref())
                    .checked(self.project.timeline.loops)
                    .checked_style(|style| style.text_color(theme::ACCENT))
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| {
                        this.edit(None, |project| project.timeline.loops = !project.timeline.loops, cx);
                    })),
            )
            .child(
                div()
                    .mx(8.0)
                    .mono()
                    .no_wrap()
                    .text_size(theme::SMALL)
                    .child(text(format!("klatka {}", self.frame()))),
            )
            .child(div().flex_1());
        let bar = bar.children(self.key_buttons(cx));
        let page = |id, label, shows_curve: bool| {
            theme::segment(id, label, self.timeline.shows_curve == shows_curve).on_click(cx.listener(
                move |this, _: &ClickEvent, cx| {
                    this.timeline.shows_curve = shows_curve;
                    cx.notify();
                },
            ))
        };
        bar.child(
            theme::segments()
                .ml(8.0)
                .child(page("timeline-keys", "Klucze", false))
                .child(page("timeline-curve", "Krzywa", true)),
        )
    }

    /// What can be done with the selected key.
    fn key_buttons(&self, cx: &Context<'_, Self>) -> Option<Div> {
        let ((node, param), frame) = (self.timeline.track?, self.timeline.key?);
        let key = *self.project.graph.node(node)?.value(param)?.key(frame)?;
        let mut choices = theme::segments();
        for (index, (interpolation, label)) in INTERPOLATIONS.into_iter().enumerate() {
            choices = choices.child(
                theme::segment(("interpolation", index), label, key.interpolation == interpolation).on_click(
                    cx.listener(move |this, _: &ClickEvent, cx| {
                        this.edit_value(
                            None,
                            (node, param),
                            |value| value.set_interpolation(frame, interpolation),
                            cx,
                        );
                    }),
                ),
            );
        }
        Some(
            div().flex().items_center().gap(4.0).child(choices).child(
                theme::icon_button("key-delete", "Usuń klucz", self.icons.trash.as_ref())
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.delete_key(cx))),
            ),
        )
    }

    /// The frame at the playhead. While the simulation still catches up, the picture shows an earlier one.
    pub(super) fn frame(&self) -> u32 {
        let frame = if self.state.is_playing() {
            self.header.frame
        } else {
            self.state.seek_frame
        };
        frame.min(self.last_frame())
    }

    pub(super) fn last_frame(&self) -> u32 {
        self.project.timeline.frames.saturating_sub(1)
    }

    pub(super) fn toggle_playing(&mut self, cx: &mut Context<'_, Self>) {
        if self.state.is_playing() {
            self.seek(self.frame(), cx);
            self.change(|state| state.set_playing(false), cx);
        } else {
            if self.frame() == self.last_frame() {
                self.seek(0, cx);
            }
            self.change(|state| state.set_playing(true), cx);
        }
    }

    pub(super) fn seek(&mut self, frame: u32, cx: &mut Context<'_, Self>) {
        let last = self.last_frame();
        self.change(|state| state.seek(frame.min(last)), cx);
    }

    /// Stops at a frame.
    pub(super) fn scrub(&mut self, frame: u32, cx: &mut Context<'_, Self>) {
        if self.state.is_playing() || frame != self.frame() {
            self.state.set_playing(false);
            self.seek(frame, cx);
        }
    }

    pub(super) fn step(&mut self, forward: bool, cx: &mut Context<'_, Self>) {
        let frame = self.frame();
        self.scrub(if forward { frame + 1 } else { frame.saturating_sub(1) }, cx);
    }

    pub(super) fn change_length(&mut self, longer: bool, cx: &mut Context<'_, Self>) {
        self.edit(
            Some(Step::Length),
            |project| {
                let frames = &mut project.timeline.frames;
                *frames = if longer {
                    (*frames + LENGTH_STEP).min(LONGEST)
                } else {
                    frames.saturating_sub(LENGTH_STEP).max(LENGTH_STEP)
                };
            },
            cx,
        );
        if self.state.seek_frame > self.last_frame() {
            self.seek(self.last_frame(), cx);
        }
    }
}
