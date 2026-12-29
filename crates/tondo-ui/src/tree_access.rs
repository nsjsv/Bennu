//! 给读屏软件的树（AccessKit）：从控件树里挑出读得出的控件（[`Widget::accessibility`]），纯排版的
//! 不出现、它的子控件挂到上一层；没显示的（大小为零）不出现。按钮、列表项这些自己没写名字的，名字
//! 用它里面的字。

use tondo::accesskit::{self, Node, Role, TreeId, TreeInfo, TreeUpdate};

use super::{NodeId, Surface, Tree};
use crate::widget::{access_id, access_rect, AccessCx, Widget};

/// 窗口本身在读屏软件那边的编号：控件的编号是位置加代数，碰不到全是 1 的这一个。
pub(crate) const WINDOW_NODE: accesskit::NodeId = accesskit::NodeId(u64::MAX);

/// 名字取自里面的字的角色：它们自己一般不写名字（按钮上的字、列表项里的文件名是子控件）。
const NAMED_BY_CONTENT: [Role; 7] = [
    Role::Button,
    Role::ListBoxOption,
    Role::MenuItem,
    Role::Tab,
    Role::CheckBox,
    Role::Switch,
    Role::RadioButton,
];

impl<S: 'static> Tree<S> {
    /// 整棵树：根是窗口（名字是 `title`），焦点在 `focused` 或它往上第一个读得出的控件上；列表有焦点时
    /// 在光标那一项上（[`Node::active_descendant`]）。
    pub(crate) fn accessibility(&self, title: &str, focused: Option<NodeId>) -> TreeUpdate {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        if let Some(root) = self.root {
            self.gather_accessible(
                root,
                &mut children,
                &mut nodes,
                &mut None,
                &mut String::new(),
            );
        }
        let mut window = Node::new(Role::Window);
        window.set_label(title);
        window.set_children(children);
        nodes.push((WINDOW_NODE, window));
        let focus = focused
            .and_then(|id| {
                self.path_to(id)
                    .into_iter()
                    .rev()
                    .map(access_id)
                    .find_map(|id| nodes.iter().find(|(node, _)| *node == id))
            })
            .map_or(WINDOW_NODE, |(id, node)| {
                // 光标那一项可以没露着（窗口窄得没有它的地方），没报出去的不能指。
                let reported = |item: &accesskit::NodeId| nodes.iter().any(|(id, _)| id == item);
                node.active_descendant().filter(reported).unwrap_or(*id)
            });
        let mut tree = TreeInfo::new(WINDOW_NODE);
        tree.toolkit_name = Some("Tondo".to_owned());
        TreeUpdate {
            nodes,
            tree: Some(tree),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    /// `id` 这一支挂到上一层的 `siblings` 里：读得出的自己挂上去，读不出的把子孙挂上去。`name` 是上面
    /// 给下面第一个读得出的控件起的名字，用了就拿走；读得出的字攒进 `text`（上面的按钮拿它当名字）。
    fn gather_accessible(
        &self,
        id: NodeId,
        siblings: &mut Vec<accesskit::NodeId>,
        nodes: &mut Vec<(accesskit::NodeId, Node)>,
        name: &mut Option<String>,
        text: &mut String,
    ) {
        let bounds = self.bounds(id);
        if bounds.is_empty() || self.node(id).inert {
            return;
        }
        let widget: &dyn Widget<S> = self.widget(id);
        // 起的名字只给自己里面的：里面没有要名字的，不留给后面不相干的控件。
        let mut own = widget.accessible_name().map(str::to_owned);
        let name = if own.is_some() { &mut own } else { name };
        let cx = AccessCx {
            tree: self,
            node: id,
        };
        let Some(mut node) = widget.accessibility(&cx) else {
            for child in self.children(id) {
                self.gather_accessible(*child, siblings, nodes, name, text);
            }
            return;
        };
        let name = name.take();
        let (dx, dy) = self.surface_offset(self.surface(id));
        let mut children = Vec::new();
        let mut inside = String::new();
        for (index, mut part) in widget.accessible_parts(&cx).into_iter().enumerate() {
            if let Some(shown) = part.bounds() {
                part.set_bounds(
                    shown.with_origin((shown.x0 + f64::from(dx), shown.y0 + f64::from(dy))),
                );
            }
            children.push(cx.part(index));
            nodes.push((cx.part(index), part));
        }
        for child in self.children(id) {
            self.gather_accessible(*child, &mut children, nodes, &mut None, &mut inside);
        }
        if node.label().is_none() && NAMED_BY_CONTENT.contains(&node.role()) && !inside.is_empty() {
            node.set_label(inside.as_str());
        }
        // 自己有字的（「检查更新」这种按钮）照念，外面给的跟在后面。
        if let Some(name) = name {
            match node.label() {
                None => node.set_label(name),
                Some(_) => node.set_description(name),
            }
        }
        let said = node.label().or(node.value()).unwrap_or(inside.as_str());
        if !said.is_empty() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(said);
        }
        node.set_bounds(access_rect(bounds.translate(dx, dy)));
        node.set_children(children);
        siblings.push(access_id(id));
        nodes.push((access_id(id), node));
    }

    /// 面的左上角在窗口里的哪（物理像素）：菜单的面按合成器摆的位置一层层加上去。
    fn surface_offset(&self, surface: Surface) -> (i32, i32) {
        let Surface::Popup(float) = surface else {
            return (0, 0);
        };
        let (x, y) = self.node(float).popup_origin.unwrap_or_default();
        let parent = self
            .parent(float)
            .map_or((0, 0), |owner| self.surface_offset(self.surface(owner)));
        (parent.0 + x, parent.1 + y)
    }
}
