//! 新描述来了：和上一棵树对上（同一种、同一个 key 的留着节点，换上新属性），多出来的建、少了的拿掉；自己管
//! 子控件的（列表滚动）直接换一串。

use tondo::Rect;

use super::{Node, NodeId, Surface, Tree, Vacated};
use crate::element::{Element, Key};
use crate::units::Extent;
#[cfg(debug_assertions)]
use crate::widget::Change;
use crate::widget::{Children, Layer, Slot};

impl<S: 'static> Tree<S> {
    /// 用新描述更新整棵树。
    pub fn reconcile_root(&mut self, element: Element<S>, app: &S) {
        let root = self.reconcile(self.root, element, None, app);
        self.root = Some(root);
    }

    /// 同一种控件、同一个 key 就沿用原来的节点，换上新属性；否则整棵子树换掉。
    fn reconcile(
        &mut self,
        existing: Option<NodeId>,
        element: Element<S>,
        parent: Option<NodeId>,
        app: &S,
    ) -> NodeId {
        let reusable = existing.filter(|id| {
            let node = self.node(*id);
            node.key == element.key
                && node
                    .widget
                    .as_deref()
                    .map(|widget| widget.as_any().type_id())
                    == Some(element.widget.as_any().type_id())
        });
        let Some(id) = reusable else {
            if let Some(old) = existing {
                self.remove_subtree(old);
            }
            return self.create(element, parent, app);
        };
        self.node_mut(id).keyboard_target = element.keyboard_target;
        let mut widget = self.take_widget(id);
        let change = widget.merge(element.widget);
        let children = widget.children(app);
        self.put_widget(id, widget);
        self.apply(id, change);
        match children {
            Children::Given => self.reconcile_children(id, element.children, &[], app),
            Children::New(children) => self.reconcile_children(id, children, &[], app),
            Children::Lingering { now, gone } => self.reconcile_children(id, now, &gone, app),
            // `lazy` 的依赖没变也是原样留着，那时控件不要求重新排版。
            Children::Keep => {
                self.awaits_swap |= change.relayouts();
                #[cfg(debug_assertions)]
                if let Some(again) = self.widget(id).describe_again(app) {
                    self.check_kept(self.children(id)[0], again, app);
                }
            }
        }
        id
    }

    /// 原样留着的 `id` 照 `again`（同一块现描述的）一个个对：哪个控件不一样，就是那一块看了没算进依赖的东西。
    #[cfg(debug_assertions)]
    fn check_kept(&mut self, id: NodeId, again: Element<S>, app: &S) {
        let (kept, described) = (self.widget(id).kind(), again.widget.kind());
        let missed = "留着的一块变了：描述它时看了没算进依赖的东西";
        assert_eq!(kept, described, "{missed}");
        assert_eq!(self.node(id).key, again.key, "{missed}（{kept}）");
        let mut widget = self.take_widget(id);
        let change = widget.merge(again.widget);
        let children = widget.children(app);
        self.put_widget(id, widget);
        assert_eq!(change, Change::NONE, "{missed}（{kept}）");
        let children = match children {
            Children::Given => again.children,
            Children::New(children) | Children::Lingering { now: children, .. } => children,
            Children::Keep => return,
        };
        // 动画已经走了一步、还没重排的，里面的停在上一帧，等排版时才跟上：现在比的是两个时刻。
        if self.node(id).needs_layout {
            return;
        }
        let kept_children = self.children(id).to_vec();
        assert!(children.len() <= kept_children.len(), "{missed}（{kept}）");
        for (child, again) in kept_children.into_iter().zip(children) {
            self.check_kept(child, again, app);
        }
    }

    fn create(&mut self, element: Element<S>, parent: Option<NodeId>, app: &S) -> NodeId {
        let node = Node {
            widget: Some(element.widget),
            key: element.key,
            keyboard_target: element.keyboard_target,
            parent,
            children: Vec::new(),
            origin: (0.0, 0.0),
            size: Extent::ZERO,
            bounds: Rect::default(),
            surface: Surface::Window,
            clip: Rect::default(),
            extent: Rect::default(),
            settled: None,
            drawn_as: None,
            measured: None,
            needs_layout: true,
            painted: None,
            pattern: None,
            dirty: false,
            opacity: 1.0,
            cut: 0,
            detour: (0, 0),
            confined: false,
            lifted: false,
            laid_over: false,
            aloft: false,
            inert: false,
            frozen: false,
            left_at: None,
            animating: false,
            closing: false,
            popup_origin: None,
            popup_scale: None,
        };
        let index = match self.free.pop() {
            Some(slot) => {
                self.nodes[slot as usize] = Some(node);
                slot
            }
            None => {
                self.nodes.push(Some(node));
                self.generations.push(0);
                self.nodes.len() as u32 - 1
            }
        };
        let id = NodeId {
            index,
            generation: self.generations[index as usize],
        };
        self.mark_dirty(id);
        // 新建的控件推一步动画：出现时有过渡的（菜单淡入）从这里开始，别的推一步就停。
        self.start_animating(id);
        if self.widget(id).wants_focus() {
            self.focus_requests.push((id, true));
        }
        if self.widget(id).wants_reveal() {
            self.reveal_requests.push(id);
        }
        if let Some(parent) = parent {
            self.mark_layout(parent);
        }
        let mut widget = self.take_widget(id);
        let children = widget.children(app);
        self.put_widget(id, widget);
        let children = match children {
            Children::Given => element.children,
            Children::New(children) | Children::Lingering { now: children, .. } => children,
            Children::Keep => Vec::new(),
        };
        let created: Vec<NodeId> = children
            .into_iter()
            .map(|child| self.create(child, Some(id), app))
            .collect();
        self.node_mut(id).children = created;
        id
    }

    /// 从树里拿掉一棵子树。里面弹出的菜单先留着淡出（见 [`Self::begin_closing`]）。
    fn remove_subtree(&mut self, id: NodeId) {
        if matches!(self.layer(id), Some(Layer::Menu(_))) {
            return self.begin_closing(id);
        }
        let mut node = self.free_node(id);
        let leaving = node.widget.as_mut().expect("控件在").leave();
        self.farewells.extend(leaving.tell);
        for child in node.children {
            self.remove_subtree(child);
        }
    }

    pub(super) fn drop_subtree(&mut self, id: NodeId) {
        let node = self.free_node(id);
        for child in node.children {
            self.drop_subtree(child);
        }
    }

    /// 节点从存储里拿走（编号作废），它上次画的地方记下要重画。
    fn free_node(&mut self, id: NodeId) -> Node<S> {
        let node = self.nodes[id.index as usize]
            .take()
            .expect("编号指向活着的节点");
        if node.drawn_as.is_some() {
            self.morphs.lose_some();
        }
        self.generations[id.index as usize] += 1;
        if let Some(painted) = node.painted {
            self.vacated.push(Vacated {
                surface: node.surface,
                area: painted,
                above: None,
            });
        }
        self.free.push(id.index);
        node
    }

    /// 子控件换成这几个：有 key 的按 key 对上原来的，没 key 的按在没 key 的兄弟里的位置。没对上的拿掉，key 在 `gone` 里的
    /// 停在现在的样子跟在后面（[`Children::Lingering`]）。
    fn reconcile_children(
        &mut self,
        parent: NodeId,
        elements: Vec<Element<S>>,
        gone: &[Key],
        app: &S,
    ) {
        let old = std::mem::take(&mut self.node_mut(parent).children);
        let mut unused: Vec<Option<NodeId>> = old.iter().copied().map(Some).collect();
        // 先记下来：对上了、却换了种类的，对的过程中就拿掉了。
        let keys: Vec<Option<Key>> = old.iter().map(|id| self.node(*id).key).collect();
        let unkeyed: Vec<usize> = (0..keys.len())
            .filter(|index| keys[*index].is_none())
            .collect();
        let mut next_unkeyed = 0;
        let mut children = Vec::with_capacity(elements.len());
        for element in elements {
            let slot = match element.key {
                // 多半没多没少，先看原来的位置。
                Some(key) => match keys.get(children.len()) == Some(&Some(key)) {
                    true => Some(children.len()),
                    false => keys.iter().position(|old| *old == Some(key)),
                },
                None => {
                    let slot = unkeyed.get(next_unkeyed).copied();
                    next_unkeyed += 1;
                    slot
                }
            };
            let existing = slot.and_then(|slot| unused[slot].take());
            children.push(self.reconcile(existing, element, Some(parent), app));
        }
        for key in gone {
            let left = keys.iter().position(|old| *old == Some(*key));
            let left = left.and_then(|slot| unused[slot].take());
            let left = left.expect("留下来淡掉的，上一次还在");
            self.freeze(left);
            children.push(left);
        }
        for leftover in unused.into_iter().flatten() {
            self.remove_subtree(leftover);
        }
        if children != old {
            self.mark_layout(parent);
            self.restack(&old, &children);
        }
        self.node_mut(parent).children = children;
    }

    /// 排版中途给子控件换上新描述，和重新生成描述时一样对上新旧：同一种控件、同一个 key 就留着
    /// 原来的节点只动变了的；换了种类或 key 就是新的一个（原来的删掉、换掉父控件里的那一项）。
    /// 返回现在的节点。
    pub fn update(&mut self, id: NodeId, element: Element<S>, app: &S) -> NodeId {
        let parent = self.parent(id);
        let now = self.reconcile(Some(id), element, parent, app);
        if let (true, Some(parent)) = (now != id, parent) {
            for child in &mut self.node_mut(parent).children {
                if *child == id {
                    *child = now;
                }
            }
        }
        now
    }

    /// 排版中途换掉子控件（列表滚到新的几行）：留下的原样留着，没留下的删掉，新的建出来。
    pub fn set_children(&mut self, parent: NodeId, slots: Vec<Slot<S>>, app: &S) {
        let old = std::mem::take(&mut self.node_mut(parent).children);
        let kept: Vec<NodeId> = slots
            .iter()
            .filter_map(|slot| match slot {
                Slot::Keep(id) => Some(*id),
                Slot::New(_) => None,
            })
            .collect();
        for id in &old {
            if !kept.contains(id) {
                self.remove_subtree(*id);
            }
        }
        let children: Vec<NodeId> = slots
            .into_iter()
            .map(|slot| match slot {
                Slot::Keep(id) => id,
                Slot::New(element) => self.create(element, Some(parent), app),
            })
            .collect();
        self.restack(&old, &children);
        self.node_mut(parent).children = children;
    }
}
