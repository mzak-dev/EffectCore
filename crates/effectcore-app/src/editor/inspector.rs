use effectcore_core::{Node, ParamKind, ParamSpec};
use wui::{
    App, ClickEvent, Context, Div, InteractiveElement as _, LayoutStyled as _, ParentElement as _, Styled as _, button,
    div, icon, text,
};

use super::Editor;
use crate::theme;

const WIDTH: f32 = 300.0;

impl Editor {
    /// The parameters of the selected node.
    pub(super) fn inspector(&self, cx: &Context<'_, Self>) -> Div {
        let panel = div()
            .flex_col()
            .no_shrink()
            .w(WIDTH)
            .h_full()
            .border_l(1.0)
            .border_color(theme::BORDER)
            .bg(theme::SURFACE);
        let Some(node) = self.selected.and_then(|id| self.project.graph.node(id)) else {
            return panel.p(16.0).child(
                div()
                    .text_color(theme::MUTED)
                    .wrap_text()
                    .child(text("Wybierz element efektu, żeby zobaczyć jego parametry.")),
            );
        };
        let mut content = div().flex_col().flex_1().min_h(0.0).gap(14.0).p(16.0).scroll_y().child(
            div()
                .flex()
                .items_center()
                .gap(8.0)
                .text_size(15.0)
                .weight(600)
                .child(div().size(9.0).rounded(3.0).bg(theme::node_color(node.kind)))
                .child(text(node.kind.label())),
        );
        for spec in node.kind.params() {
            content = content.child(match spec.kind {
                ParamKind::Number => self.number(node, spec, cx),
                ParamKind::Choice(names) => self.choice(node, spec, names, cx),
            });
        }
        panel.child(content)
    }

    fn number(&self, node: &Node, spec: &'static ParamSpec, cx: &Context<'_, Self>) -> Div {
        let value = node.at(spec.param, self.frame() as f32);
        let (id, editor) = (node.id, cx.weak());
        let set = move |share: f32, cx: &mut App| {
            editor.update(cx, |this, cx| this.set(id, spec.param, spec.at_share(share), cx));
        };
        let key = spec.is_keyable().then(|| self.key_button(node, spec, cx));
        theme::labeled_slider(spec.label, with_unit(value, spec), spec.share_of(value), key, set)
    }

    /// The diamond in front of a parameter: full at a key, bright between keys.
    fn key_button(&self, node: &Node, spec: &'static ParamSpec, cx: &Context<'_, Self>) -> Div {
        let keys = node.value(spec.param);
        let is_keyed = keys.is_some_and(|value| !value.keys().is_empty());
        let is_key = keys.is_some_and(|value| value.key(self.frame()).is_some());
        let (outline, label) = if is_key {
            (&self.icons.diamond, format!("Usuń klucz: {}", spec.label))
        } else {
            (&self.icons.diamond_line, format!("Dodaj klucz: {}", spec.label))
        };
        let track = (node.id, spec.param);
        button((spec.label, 1000_usize), label)
            .flex()
            .items_center()
            .justify_center()
            .size(18.0)
            .rounded(4.0)
            .text_color(if is_keyed { theme::BUSY } else { theme::MUTED })
            .hover(|style| style.bg(theme::PRESSED))
            .focus_visible(|style| style.bg(theme::PRESSED))
            .on_click(cx.listener(move |this, _: &ClickEvent, cx| this.toggle_key(track, cx)))
            .children(outline.as_ref().map(|outline| icon(outline, 10.0, 10.0)))
    }

    fn choice(&self, node: &Node, spec: &'static ParamSpec, names: &[&'static str], cx: &Context<'_, Self>) -> Div {
        let value = node.at(spec.param, self.frame() as f32).round();
        let id = node.id;
        let mut row = theme::segments();
        for (index, name) in names.iter().enumerate() {
            let own = index as f32;
            row = row.child(
                theme::segment((spec.label, index), name, (value - own).abs() < 0.5)
                    .flex_1()
                    .on_click(cx.listener(move |this, _: &ClickEvent, cx| this.set(id, spec.param, own, cx))),
            );
        }
        div().flex_col().gap(6.0).child(text(spec.label)).child(row)
    }
}

/// With as many decimals as the range of the parameter makes useful.
pub(super) fn with_unit(value: f32, spec: &ParamSpec) -> String {
    let decimals = match spec.max - spec.min {
        span if span > 100.0 => 0,
        span if span > 9.0 => 1,
        _ => 2,
    };
    let number = format!("{value:.decimals$}").replace('.', ",");
    match spec.unit {
        "" => number,
        "°" => format!("{number}°"),
        unit => format!("{number} {unit}"),
    }
}
