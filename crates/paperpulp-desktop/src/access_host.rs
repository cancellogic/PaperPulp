//! The desk's accessibility tree (`paperpulp_core::access`) translated for AccessKit, which hands it to VoiceOver,
//! Narrator or Orca.
//!
//! Function roadmap
//! ----------------
//! The window is the root; the desk's nodes hang under it as the core built them (parents first). Each PaperPulp
//! role maps to the nearest AccessKit role, the description's name, value and alarm become label, value and
//! description, switches get their toggled state, numbers and sliders their range, and long text (a book's open pages,
//! a log's last run) is the description a screen reader offers on request. Bounds go from the desk's logical units to
//! the window's physical pixels. One extra node is the announcement line: a live region whose text is the latest
//! thing said (a bubble, an alarm); a screen reader speaks it when it changes, interrupting for alarms.

use accesskit::{Action, Live, Node, NodeId, Rect as AkRect, Role as AkRole, Toggled, TreeId, TreeInfo, TreeUpdate};
use paperpulp_core::access::{AccessAction, AccessTree, LIVE_ID, ROOT_ID};
use paperpulp_core::describe::Role;

fn role(r: Role) -> AkRole {
    match r {
        Role::Generic => AkRole::GenericContainer,
        Role::Button => AkRole::Button,
        Role::Switch => AkRole::Switch,
        Role::Number => AkRole::SpinButton,
        Role::Slider => AkRole::Slider,
        Role::Gauge => AkRole::Meter,
        Role::Indicator => AkRole::Status,
        Role::Clock => AkRole::Timer,
        Role::TextField => AkRole::TextInput,
        Role::Document => AkRole::Document,
        Role::Log => AkRole::Log,
        Role::Chart => AkRole::Figure,
        Role::Group => AkRole::Group,
        Role::Label => AkRole::Label,
    }
}

/// The whole tree for AccessKit. `announce` is the latest line for the live region, and whether it interrupts.
pub fn tree_update(tree: &AccessTree, title: &str, scale: f64, announce: Option<&(String, bool)>) -> TreeUpdate {
    let mut nodes: Vec<(NodeId, Node)> = Vec::with_capacity(tree.nodes.len() + 2);
    let mut root = Node::new(AkRole::Window);
    root.set_label(title.to_string());
    let mut children: Vec<NodeId> = tree.children_of(ROOT_ID).into_iter().map(NodeId).collect();
    children.push(NodeId(LIVE_ID));
    root.set_children(children);
    nodes.push((NodeId(ROOT_ID), root));

    let mut live = Node::new(AkRole::Status);
    match announce {
        Some((line, interrupt)) => {
            live.set_label(line.clone());
            live.set_live(if *interrupt { Live::Assertive } else { Live::Polite });
        }
        None => live.set_live(Live::Polite),
    }
    nodes.push((NodeId(LIVE_ID), live));

    for n in &tree.nodes {
        let d = &n.desc;
        let mut node = Node::new(role(d.role));
        node.set_label(d.name.clone());
        if let Some(v) = &d.value {
            node.set_value(v.clone());
        }
        let mut about = Vec::new();
        if let Some(a) = &d.alarm {
            about.push(a.clone());
        }
        if let Some(t) = d.text.as_ref().filter(|t| !t.trim().is_empty()) {
            about.push(t.clone());
        }
        if !about.is_empty() {
            node.set_description(about.join(". "));
        }
        if let Some(on) = d.toggled {
            node.set_toggled(if on { Toggled::True } else { Toggled::False });
        }
        if let Some(num) = d.numeric {
            node.set_numeric_value(num.value);
            node.set_min_numeric_value(num.min);
            node.set_max_numeric_value(num.max);
            if num.step > 0.0 {
                node.set_numeric_value_step(num.step);
            }
        }
        let r = n.rect;
        node.set_bounds(AkRect {
            x0: r.x as f64 * scale,
            y0: r.y as f64 * scale,
            x1: (r.x + r.w) as f64 * scale,
            y1: (r.y + r.h) as f64 * scale,
        });
        if n.focusable {
            node.add_action(Action::Focus);
        }
        if d.actions.click {
            node.add_action(Action::Click);
        }
        if d.actions.increment {
            node.add_action(Action::Increment);
        }
        if d.actions.decrement {
            node.add_action(Action::Decrement);
        }
        if d.actions.pages {
            // VoiceOver pages with scroll gestures (and adjusts with VO+Up / Down): both turn pages.
            node.add_action(Action::ScrollDown);
            node.add_action(Action::ScrollUp);
            if !d.actions.increment {
                node.add_action(Action::Increment);
                node.add_action(Action::Decrement);
            }
        }
        let kids: Vec<NodeId> = tree.children_of(n.id).into_iter().map(NodeId).collect();
        if !kids.is_empty() {
            node.set_children(kids);
        }
        nodes.push((NodeId(n.id), node));
    }

    let mut info = TreeInfo::new(NodeId(ROOT_ID));
    info.toolkit_name = Some("PaperPulp".into());
    info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
    TreeUpdate {
        nodes,
        tree: Some(info),
        tree_id: TreeId::ROOT,
        focus: NodeId(tree.focus.unwrap_or(ROOT_ID)),
    }
}

/// A screen reader's request, as the desk understands it.
pub fn action(a: Action) -> Option<AccessAction> {
    match a {
        Action::Focus => Some(AccessAction::Focus),
        Action::Click => Some(AccessAction::Click),
        Action::Increment => Some(AccessAction::Increment),
        Action::Decrement => Some(AccessAction::Decrement),
        Action::ScrollDown => Some(AccessAction::NextPage),
        Action::ScrollUp => Some(AccessAction::PreviousPage),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paperpulp_core::access::AccessNode;
    use paperpulp_core::describe::Description;
    use paperpulp_core::geom::Rect;

    #[test]
    fn every_node_is_reachable_from_the_root_and_carries_its_meaning() {
        let gauge = Description::new(Role::Gauge, "Boiler").value("163 PSI").alarm("alarm").numeric(163.0, 0.0, 200.0, 0.0);
        let tree = AccessTree {
            nodes: vec![
                AccessNode { id: 500, parent: ROOT_ID, rect: Rect::new(0.0, 0.0, 100.0, 50.0), desc: Description::new(Role::Group, "Column"), focusable: false },
                AccessNode { id: 501, parent: 500, rect: Rect::new(10.0, 10.0, 80.0, 30.0), desc: gauge, focusable: true },
            ],
            focus: Some(501),
        };
        let line = ("Boiler: alarm, 163 PSI".to_string(), true);
        let up = tree_update(&tree, "Bench", 2.0, Some(&line));
        let find = |id: u64| up.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n).unwrap();
        assert_eq!(find(ROOT_ID).children(), [NodeId(500), NodeId(LIVE_ID)]);
        assert_eq!(find(500).children(), [NodeId(501)]);
        let g = find(501);
        assert_eq!(g.role(), AkRole::Meter);
        assert_eq!(g.value(), Some("163 PSI"));
        assert_eq!(g.description(), Some("alarm"));
        assert_eq!(g.bounds().map(|b| (b.x0, b.x1)), Some((20.0, 180.0)), "logical units to physical pixels");
        assert_eq!(find(LIVE_ID).live(), Some(Live::Assertive));
        assert_eq!(up.focus, NodeId(501));
    }
}
