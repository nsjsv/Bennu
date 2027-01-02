//! 键盘焦点：谁要、谁能拿、对话框把它圈在哪里。

use crate::widget::{Layer, Widget};

use super::{NodeId, Tree};

impl<S: 'static> Tree<S> {
    pub fn take_focus_requests(&mut self) -> Vec<(NodeId, bool)> {
        std::mem::take(&mut self.focus_requests)
    }

    /// 按树的顺序列出能拿焦点的节点（Tab 换焦点用）；对话框开着时只列它里面的。退场中的不列。
    pub fn focusable(&self) -> Vec<NodeId> {
        self.in_reach(&|widget: &dyn Widget<S>| widget.focusable())
    }

    /// 键盘够得着的 `wanted`：对话框开着时只有它里面的，退场中的不算。
    fn in_reach(&self, wanted: &dyn Fn(&dyn Widget<S>) -> bool) -> Vec<NodeId> {
        let mut found = Vec::new();
        if let Some(scope) = self.open_dialog().or(self.root) {
            self.collect_into(scope, &wanted, &mut found);
        }
        found.retain(|id| !self.node(*id).inert);
        found
    }

    /// 开着的对话框（好几个时取描述里最后那个，它画在最上面）。退场中的不算。
    pub fn open_dialog(&self) -> Option<NodeId> {
        self.collect(|widget| widget.layer() == Some(Layer::Dialog { modal: true }))
            .into_iter()
            .rfind(|id| !self.node(*id).inert)
    }

    /// 唯一一处翻页键能滚的（对话框开着时只在它里面找）；不止一处时说不准是要滚哪个，不算。
    pub fn only_pages(&self) -> Option<NodeId> {
        match self.in_reach(&|widget: &dyn Widget<S>| widget.turns_pages())[..] {
            [only] => Some(only),
            _ => None,
        }
    }

    /// `id` 在 `ancestor` 里面（或者就是它）。
    pub fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(node) = current {
            if node == ancestor {
                return true;
            }
            current = self.parent(node);
        }
        false
    }
}
