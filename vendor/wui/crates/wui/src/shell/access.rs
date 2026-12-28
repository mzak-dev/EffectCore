//! Tells screen readers and other assistive technology what is in the window.

use std::collections::HashSet;

use accesskit::{Action, ActionRequest, Live, Node, NodeId, Rect, Toggled, TreeId, TreeInfo, TreeUpdate};

use crate::app::App;
use crate::frame::{AccessNode, Role};

/// Elements never get this id, because theirs are hashes that skip it.
const WINDOW: NodeId = NodeId(0);

/// Describes the last frame.
pub(super) fn tree(cx: &App, title: &str) -> TreeUpdate {
    let nodes = cx.access_nodes();
    let scale = f64::from(cx.scale().0);
    let ids = unique_ids(nodes);
    let mut children: Vec<Vec<NodeId>> = vec![Vec::new(); nodes.len()];
    let mut root = Node::new(accesskit::Role::Window);
    root.set_label(title);
    for (node, id) in nodes.iter().zip(&ids) {
        match node.parent {
            Some(parent) => children[parent].push(*id),
            None => root.push_child(*id),
        }
    }
    let focus = cx.focused_access_node().map_or(WINDOW, |index| ids[index]);
    let described = nodes.iter().zip(ids).zip(children);
    let mut described: Vec<(NodeId, Node)> = described
        .map(|((node, id), children)| (id, describe(node, children, scale)))
        .collect();
    described.push((WINDOW, root));
    TreeUpdate {
        nodes: described,
        tree: Some(TreeInfo::new(WINDOW)),
        tree_id: TreeId::ROOT,
        focus,
    }
}

/// Carries out what assistive technology asks for.
pub(super) fn perform(cx: &mut App, request: &ActionRequest) {
    let index = {
        let ids = unique_ids(cx.access_nodes());
        ids.iter().position(|id| *id == request.target_node)
    };
    let Some(index) = index else { return };
    match request.action {
        Action::Click => cx.press_access_node(index),
        Action::Focus => cx.focus_access_node(index),
        _ => {}
    }
}

/// The ids have to be unique, or the whole tree is refused.
fn unique_ids(nodes: &[AccessNode]) -> Vec<NodeId> {
    let mut taken = HashSet::from([WINDOW.0]);
    let ids = nodes.iter().map(|node| {
        let mut id = node.id.as_u64();
        while !taken.insert(id) {
            id = id.wrapping_add(1);
        }
        NodeId(id)
    });
    ids.collect()
}

fn describe(node: &AccessNode, children: Vec<NodeId>, scale: f64) -> Node {
    let mut described = Node::new(role(node.role));
    if node.role == Role::Text {
        // Static text is read from its value.
        described.set_value(&*node.label);
    } else {
        described.set_label(&*node.label);
    }
    if let Some(value) = &node.value {
        described.set_value(&**value);
    }
    let bounds = node.bounds;
    described.set_bounds(Rect {
        x0: f64::from(bounds.x) * scale,
        y0: f64::from(bounds.y) * scale,
        x1: f64::from(bounds.right()) * scale,
        y1: f64::from(bounds.bottom()) * scale,
    });
    described.set_children(children);
    if !node.enabled {
        described.set_disabled();
    }
    match (node.role, node.checked) {
        (Role::Checkbox | Role::Switch, Some(on)) => described.set_toggled(Toggled::from(on)),
        (_, Some(selected)) => described.set_selected(selected),
        (_, None) => {}
    }
    match node.role {
        Role::Dialog => described.set_modal(),
        Role::Status => described.set_live(Live::Polite),
        _ => {}
    }
    if node.enabled && node.is_clickable {
        described.add_action(Action::Click);
    }
    if node.enabled && node.focus.is_some() && (node.takes_focus || node.role == Role::TextField) {
        described.add_action(Action::Focus);
    }
    described
}

fn role(role: Role) -> accesskit::Role {
    match role {
        Role::Button => accesskit::Role::Button,
        Role::Checkbox => accesskit::Role::CheckBox,
        Role::Switch => accesskit::Role::Switch,
        Role::TextField => accesskit::Role::TextInput,
        Role::Tab => accesskit::Role::Tab,
        Role::List => accesskit::Role::List,
        Role::ListItem => accesskit::Role::ListItem,
        Role::TreeItem => accesskit::Role::TreeItem,
        Role::MenuItem => accesskit::Role::MenuItem,
        Role::Group => accesskit::Role::Group,
        Role::Dialog => accesskit::Role::Dialog,
        Role::Label | Role::Text => accesskit::Role::Label,
        Role::Status => accesskit::Role::Status,
        Role::Image => accesskit::Role::Image,
        Role::Splitter => accesskit::Role::Splitter,
        Role::Slider => accesskit::Role::Slider,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use wui_scene::{Color, Size};

    use super::*;
    use crate::{
        ClickEvent, Context, Entity, Harness, InteractiveElement, IntoElement, LayoutStyled, ParentElement, Render,
        TextField, TextFieldStyle, button, div, text, text_field, toggle,
    };

    struct Form {
        field: Entity<TextField>,
        pressed: Rc<RefCell<u32>>,
    }

    impl Render for Form {
        fn render(&mut self, cx: &mut Context<'_, Self>) -> impl IntoElement {
            let pressed = Rc::clone(&self.pressed);
            let style = TextFieldStyle {
                caret: Color::WHITE,
                selection: Color::WHITE,
                placeholder: Color::WHITE,
            };
            div()
                .flex_col()
                .size_full()
                .role(Role::Dialog, "Order")
                .child(text("Who gets it?"))
                .child(text_field(&self.field, style, cx).h(30.0))
                .child(toggle("gift", "Gift", true).h(20.0).child(text("Gift")))
                .child(
                    button("send", "Send")
                        .h(20.0)
                        .on_click(move |_: &ClickEvent, _| *pressed.borrow_mut() += 1)
                        .child(text("Send")),
                )
        }
    }

    #[test]
    fn a_form_can_be_read_and_used() {
        let mut harness = Harness::new(Size::new(300.0, 200.0), 2.0);
        let pressed = Rc::default();
        let field = harness.cx.new_entity(|cx| {
            let mut field = TextField::new(cx).placeholder("Name");
            field.set_text("Ada", cx);
            field
        });
        let form = Form {
            field,
            pressed: Rc::clone(&pressed),
        };
        let form = harness.cx.new_entity(|_| form);
        harness.cx.set_root(form);
        harness.settle();
        let update = tree(&harness.cx, "Shop");
        let find = |label: &str| {
            let mut nodes = update.nodes.iter();
            nodes
                .find(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
                .expect(label)
        };
        assert_eq!(find("Shop").1.children(), [find("Order").0]);
        // The words on a button are not read twice.
        let inside = [find("Who gets it?").0, find("Name").0, find("Gift").0, find("Send").0];
        assert_eq!(find("Order").1.children(), inside);
        assert_eq!(find("Send").1.children().len(), 0);
        assert_eq!(find("Name").1.value(), Some("Ada"));
        assert_eq!(find("Gift").1.toggled(), Some(Toggled::True));
        assert_eq!(update.focus, WINDOW);

        let request = |action, target_node| ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data: None,
        };
        perform(&mut harness.cx, &request(Action::Click, find("Send").0));
        assert_eq!(*pressed.borrow(), 1);
        perform(&mut harness.cx, &request(Action::Focus, find("Name").0));
        harness.settle();
        assert_eq!(tree(&harness.cx, "Shop").focus, find("Name").0);
    }
}
