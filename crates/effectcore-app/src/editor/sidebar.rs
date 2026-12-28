use effectcore_core::{Preset, PresetGroup};
use effectcore_protocol::DebugCommand;
use wui::{
    ClickEvent, Context, Div, InteractiveElement as _, LayoutStyled as _, ParentElement as _, Placement, Styled as _,
    div,
};

use super::Editor;
use super::files::Next;
use crate::theme;

const WIDTH: f32 = 236.0;

impl Editor {
    /// The effects to start with and the nodes of the current one.
    pub(super) fn sidebar(&self, cx: &Context<'_, Self>) -> Div {
        let mut list = div().flex_col().flex_1().min_h(0.0).gap(2.0).p(10.0).scroll_y();
        for (index, group) in PresetGroup::ALL.into_iter().enumerate() {
            let is_open = self.open_group == Some(group);
            list = list.child(
                theme::group_row(("group", index), group.label(), is_open).on_click(cx.listener(
                    move |this, _: &ClickEvent, cx| {
                        this.open_group = (this.open_group != Some(group)).then_some(group);
                        cx.notify();
                    },
                )),
            );
            let presets = Preset::ALL.into_iter().enumerate();
            for (index, preset) in presets.filter(|(_, preset)| is_open && preset.group() == group) {
                let is_chosen = self.preset == Some(preset);
                list = list.child(
                    theme::list_row(("preset", index), preset.label(), theme::ACCENT, is_chosen)
                        .on_click(cx.listener(move |this, _: &ClickEvent, cx| this.leave(Next::Preset(preset), cx))),
                );
            }
        }
        list = list.child(theme::section("Elementy efektu").mt(12.0));
        for node in self.project.graph.nodes() {
            let id = node.id;
            let color = theme::node_color(node.kind);
            list = list.child(
                theme::list_row(
                    ("node", u64::from(id.0)),
                    node.kind.label(),
                    color,
                    self.selected == Some(id),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, cx| {
                    this.selected = Some(id);
                    this.graph.is_active = true;
                    cx.notify();
                })),
            );
        }
        let panel = div()
            .flex_col()
            .no_shrink()
            .w(WIDTH)
            .h_full()
            .border_r(1.0)
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .child(list)
            .child(
                div()
                    .no_shrink()
                    .p(10.0)
                    .border_t(1.0)
                    .border_color(theme::BORDER)
                    .child(
                        theme::secondary_button("add-node", "Dodaj node")
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.open_menu(Placement::AboveStart, cx)))
                            .maybe_overlay(self.menu_overlay(false)),
                    ),
            );
        if !self.shows_debug_buttons {
            return panel;
        }
        let misbehave = |id, label, command| {
            theme::secondary_button(id, label).on_click(cx.listener(move |this, _: &ClickEvent, _| {
                this.engine.misbehave(command);
            }))
        };
        panel.child(
            div()
                .flex_col()
                .no_shrink()
                .gap(8.0)
                .p(10.0)
                .border_t(1.0)
                .border_color(theme::BORDER)
                .child(theme::section("Test odporności"))
                .child(misbehave("hang", "Zawieś silnik", DebugCommand::HangCpu))
                .child(misbehave("long-job", "Długie zadanie GPU", DebugCommand::LongGpuJob))
                .child(misbehave("crash", "Wywołaj awarię silnika", DebugCommand::Crash)),
        )
    }
}
